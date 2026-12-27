use crate::{DirectPath, DistanceParams, OPEN_LPF_HZ, Occlusion, dsp::*};
float_math!();

#[path = "portals.rs"]
pub mod portals;

#[derive(Debug)]
struct PitchDelay {
    history: History,
    span: f32,
    offset: f32,
    ratio: f32,
    target: f32,
    slew: f32,
    wet: Ramp<1>,
}

impl PitchDelay {
    fn reset(&mut self) {
        self.history.clear();
        self.offset = 0.;
        self.ratio = 1.;
        self.target = 1.;
        self.wet = Ramp::new([0.]);
    }

    fn new(fs: f32) -> Self {
        let span = (fs * 0.040).round();
        Self {
            history: History::new(span as usize + 2),
            span,
            offset: 0.,
            ratio: 1.,
            target: 1.,
            slew: 1. - (-1. / (fs * 0.030)).exp(),
            wet: Ramp::new([0.]),
        }
    }

    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        self.history.push(x);
        let [mix] = self.wet.next();
        if mix == 0. {
            self.ratio = 1.;
            return x;
        }
        self.ratio += self.slew * (self.target - self.ratio);
        // Two heads half a window apart. The head that wraps always has
        // zero weight. d(delay)/dn = 1-ratio, so d(read)/dn = ratio.
        self.offset += 1. - self.ratio;
        if self.offset < 0. {
            self.offset += self.span;
        }
        if self.offset >= self.span {
            self.offset -= self.span;
        }
        let half = 0.5 * self.span;
        let second = if self.offset < half {
            self.offset + half
        } else {
            self.offset - half
        };
        let t = (self.offset / half - 1.).abs().min(1.);
        let w = t * t * (3. - 2. * t);
        let a = self.history.cubic(2. + self.offset);
        let b = self.history.cubic(2. + second);
        x + mix * (a + (b - a) * w - x)
    }
}

/// In-place mono processor before the split into direct and room paths.
/// Stationary sources have no resampling latency. Source and listener speeds
/// are signed projections in m/s onto the listener-to-source axis.
#[derive(Debug)]
pub struct PropagationProcessor {
    fs: f32,
    pitch: Option<PitchDelay>,
    target: [f32; 4],
    current: [f32; 4],
    coef: Ramp<4>,
    poles: [f32; 3],
    countdown: usize,
    rates: [f32; 3],
    started: bool,
}

/// Samples between two steps of the filters towards their settings.
const CONTROL: usize = 64;

/// Distance gain, log cutoff of the air, gain and log cutoff of the wall.
const CLEAR: [f32; 4] = [1., OPEN_LN, 1., OPEN_LN];
/// Logarithm of [`OPEN_LPF_HZ`].
const OPEN_LN: f32 = 9.903_487;

impl PropagationProcessor {
    pub fn new(sample_rate: u32) -> Option<Self> {
        let mut path = Self::without_doppler(sample_rate)?;
        path.pitch = Some(PitchDelay::new(path.fs));
        Some(path)
    }

    /// For sources that already play at the shifted pitch. Needs no delay memory.
    pub fn without_doppler(sample_rate: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        Some(Self {
            fs,
            pitch: None,
            target: CLEAR,
            current: CLEAR,
            coef: Ramp::new([1., 0., 1., 0.]),
            poles: [0.; 3],
            countdown: 0,
            rates: [0.010, 0.020, 0.080].map(|t| 1. - (-(CONTROL as f32) / (fs * t)).exp()),
            started: false,
        })
    }

    /// Forgets what it heard. The next path applies immediately.
    pub fn reset(&mut self) {
        if let Some(pitch) = &mut self.pitch {
            pitch.reset();
        }
        self.target = CLEAR;
        self.current = CLEAR;
        self.coef = Ramp::new([1., 0., 1., 0.]);
        self.poles = [0.; 3];
        self.countdown = 0;
        self.started = false;
    }

    /// Air absorption uses the SPEC_02 ISO 9613-inspired loss at 8 kHz.
    /// The wall pressure and cutoff come from the energy-weighted ray mix.
    pub fn set_params(
        &mut self,
        params: DistanceParams,
        distance_m: f32,
        wall: Occlusion,
    ) -> Option<()> {
        self.set_path(params.evaluate(distance_m)?, wall)
    }

    /// [`Self::set_params`] for a path that is already evaluated.
    pub fn set_path(&mut self, path: DirectPath, wall: Occlusion) -> Option<()> {
        let open = |hz: f32| (180.0..=OPEN_LPF_HZ).contains(&hz);
        if !(0.0..=1.0).contains(&wall.factor)
            || !open(wall.lpf_hz)
            || !open(path.air_lpf_hz)
            || !(0.0..=16.0).contains(&path.gain)
        {
            return None;
        }
        self.target = [
            path.gain,
            path.air_lpf_hz.ln(),
            1. - wall.factor,
            wall.lpf_hz.ln(),
        ];
        if !self.started {
            self.current = self.target;
            self.coef = Ramp::new(self.coefficients());
        }
        Some(())
    }

    pub fn set_velocity(
        &mut self,
        listener_mps: f32,
        source_mps: f32,
        teleport: bool,
    ) -> Option<()> {
        let ratio = crate::doppler_target(listener_mps, source_mps)?;
        let pitch = self.pitch.as_mut()?;
        pitch.target = if teleport { 1. } else { ratio };
        if teleport {
            pitch.ratio = 1.;
        }
        let wet = (pitch.target - 1.).abs() > 0.00001;
        pitch
            .wet
            .set([if wet { 1. } else { 0. }], (self.fs * 0.030) as u32);
        Some(())
    }

    pub fn pitch_ratio(&self) -> f32 {
        self.pitch.as_ref().map_or(1., |pitch| pitch.ratio)
    }

    fn coefficients(&self) -> [f32; 4] {
        let [distance, air, transmission, wall] = self.current;
        // Smoothly fade to an exact bypass at the upper cutoff.
        let a = |log: f32| {
            if log >= OPEN_LN {
                return 0.;
            }
            let hz = log.exp();
            pole(self.fs, hz) * ((OPEN_LPF_HZ - hz) / 500.).clamp(0., 1.)
        };
        [distance, a(air), transmission, a(wall)]
    }

    fn update(&mut self) {
        if self.current == self.target {
            return;
        }
        for (i, (x, &target)) in self.current.iter_mut().zip(&self.target).enumerate() {
            let speed = if i < 2 {
                0
            } else if target < *x {
                1
            } else {
                2
            };
            let diff = target - *x;
            let next = *x + self.rates[speed] * diff;
            *x = if diff.abs() < 0.00002 || next == *x {
                target
            } else {
                clean(next)
            };
        }
        self.coef.set(self.coefficients(), CONTROL as u32);
    }

    pub fn process(&mut self, mono: &mut [f32]) {
        self.started |= !mono.is_empty();
        for x in mono.iter_mut() {
            *x = input(*x);
        }
        // Common stationary path. Keep writing the dry history so motion
        // can begin without either a discontinuity or a cold pitch shifter.
        let pitched = self
            .pitch
            .as_ref()
            .is_some_and(|pitch| !pitch.wet.settled() || pitch.wet.value[0] != 0.);
        if !pitched && self.current == self.target && self.coef.settled() {
            if let Some(pitch) = &mut self.pitch {
                mono.iter().for_each(|x| pitch.history.push(*x));
            }
            let slope = self.coef.advance(mono.len()).1;
            self.filter(mono, &slope);
            self.countdown = 0;
        } else {
            let mut rest = &mut *mono;
            while !rest.is_empty() {
                if self.countdown == 0 {
                    self.update();
                }
                let most = (CONTROL - self.countdown).min(rest.len());
                let (count, slope) = self.coef.advance(most);
                let Some((part, tail)) = rest.split_at_mut_checked(count.max(1)) else {
                    break;
                };
                if let Some(pitch) = &mut self.pitch {
                    part.iter_mut().for_each(|x| *x = pitch.tick(*x));
                }
                self.filter(part, &slope);
                self.countdown = (self.countdown + count) % CONTROL;
                rest = tail;
            }
        }
        flush(&mut self.poles);
        flush(mono);
    }

    /// Runs the filters that do something.
    fn filter(&mut self, mono: &mut [f32], slope: &Slope<4>) {
        let [mut first, mut second, mut third] = self.poles;
        let last = |mono: &[f32], state: f32| mono.last().copied().unwrap_or(state);
        if slope.rests(1, 0.) {
            first = last(mono, first);
            if !slope.rests(0, 1.) {
                for (x, [gain]) in mono.iter_mut().zip(slope.walk([0])) {
                    *x *= gain;
                }
            }
        } else {
            for (x, [gain, air]) in mono.iter_mut().zip(slope.walk([0, 1])) {
                *x = low(&mut first, *x, air) * gain;
            }
        }
        if slope.rests(3, 0.) {
            second = last(mono, second);
            third = second;
            if !slope.rests(2, 1.) {
                for (x, [gain]) in mono.iter_mut().zip(slope.walk([2])) {
                    *x *= gain;
                }
            }
        } else {
            for (x, [gain, wall]) in mono.iter_mut().zip(slope.walk([2, 3])) {
                let y = low(&mut second, *x, wall);
                *x = low(&mut third, y, wall) * gain;
            }
        }
        self.poles = [first, second, third];
    }
}
