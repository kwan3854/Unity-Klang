use crate::{DistanceParams, OPEN_LPF_HZ, Occlusion, dsp::*};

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
    pitch: PitchDelay,
    target: [f32; 4],
    current: [f32; 4],
    coef: Ramp<4>,
    poles: [f32; 3],
    countdown: u8,
    rates: [f32; 3],
    started: bool,
}

impl PropagationProcessor {
    pub fn new(sample_rate: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        let init = [1., OPEN_LPF_HZ.ln(), 1., OPEN_LPF_HZ.ln()];
        Some(Self {
            fs,
            pitch: PitchDelay::new(fs),
            target: init,
            current: init,
            coef: Ramp::new([1., 0., 1., 0.]),
            poles: [0.; 3],
            countdown: 0,
            rates: [0.010, 0.020, 0.080].map(|t| 1. - (-16. / (fs * t)).exp()),
            started: false,
        })
    }

    /// Air absorption uses the SPEC_02 ISO 9613-inspired loss at 8 kHz.
    /// The wall pressure and cutoff come from the energy-weighted ray mix.
    pub fn set_params(
        &mut self,
        params: DistanceParams,
        distance_m: f32,
        wall: Occlusion,
    ) -> Option<()> {
        let path = params.evaluate(distance_m)?;
        if !(0.0..=1.0).contains(&wall.factor) || !(180.0..=OPEN_LPF_HZ).contains(&wall.lpf_hz) {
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
        self.pitch.target = if teleport { 1. } else { ratio };
        if teleport {
            self.pitch.ratio = 1.;
        }
        let wet = (self.pitch.target - 1.).abs() > 0.00001;
        self.pitch
            .wet
            .set([if wet { 1. } else { 0. }], (self.fs * 0.030) as u32);
        Some(())
    }

    pub fn pitch_ratio(&self) -> f32 {
        self.pitch.ratio
    }

    fn coefficients(&self) -> [f32; 4] {
        let [distance, air, transmission, wall] = self.current;
        // Smoothly fade to an exact bypass at the upper cutoff.
        let a = |log: f32| {
            if log >= OPEN_LPF_HZ.ln() {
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
        self.coef.set(self.coefficients(), 16);
    }

    pub fn process(&mut self, mono: &mut [f32]) {
        self.started |= !mono.is_empty();
        // Common stationary path. Keep writing the dry history so motion
        // can begin without either a discontinuity or a cold pitch shifter.
        if self.pitch.wet.settled()
            && self.pitch.wet.value[0] == 0.
            && self.current == self.target
            && self.coef.settled()
        {
            let [distance, air, transmission, wall] = self.coef.value;
            for sample in mono {
                let x = input(*sample);
                self.pitch.history.push(x);
                let y = low(&mut self.poles[0], x, air) * distance;
                let y = low(&mut self.poles[1], y, wall);
                *sample = clean(low(&mut self.poles[2], y, wall) * transmission);
            }
            self.countdown = 0;
            return;
        }
        for x in mono {
            if self.countdown == 0 {
                self.update();
            }
            self.countdown = (self.countdown + 1) & 15;
            let [distance, air, transmission, wall] = self.coef.next();
            let y = self.pitch.tick(input(*x));
            let y = low(&mut self.poles[0], y, air) * distance;
            let y = low(&mut self.poles[1], y, wall);
            *x = clean(low(&mut self.poles[2], y, wall) * transmission);
        }
    }
}
