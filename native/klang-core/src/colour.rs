//! Saturator, radio and chorus (section 5.8).

use crate::abi::*;
use crate::delay::offset_sine;
use crate::dsp::{
    DelayLine, HalfBand, StereoSvf, SvfCoefficients, SvfKind, db_to_gain, soft_clip,
    t90_coefficient,
};
use crate::rt::{ANTI_DENORMAL, Block, QUANTUM, Rng, SILENCE, Stereo, at, limit};
use core::f32::consts::{FRAC_1_SQRT_2, PI};
float_math!();

const EVEN: usize = HalfBand::EVEN_HISTORY;
const ODD: usize = HalfBand::ODD_HISTORY;

/// Position of sample `index` in a linear ramp over one quantum.
#[inline(always)]
fn progress(index: usize) -> f32 {
    (index + 1) as f32 * (1.0 / QUANTUM as f32)
}

#[inline(always)]
fn ramp([from, to]: [f32; 2], t: f32) -> f32 {
    from + (to - from) * t
}

/// History of one channel at both rates.
#[derive(Clone, Copy, Debug)]
struct Oversampled {
    input: [f32; EVEN],
    even: [f32; EVEN],
    odd: [f32; ODD],
}

/// Soft clipper at twice the engine rate. Its dry path is delayed by the same 23 samples as the wet
/// one, so `wet` blends without a comb.
#[derive(Clone, Copy, Debug)]
pub struct Saturator {
    sample_rate: f32,
    channels: [Oversampled; 2],
    drive: [f32; 2],
    bias: [f32; 2],
    output: [f32; 2],
    tone: StereoSvf,
    tone_target: SvfCoefficients,
    blocker: [[f32; 2]; 2],
    pole: f32,
    wet: f32,
    fresh: bool,
}

impl Saturator {
    /// Samples from input to output.
    pub const LATENCY: usize = HalfBand::DELAY;

    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            channels: [Oversampled {
                input: [0.0; EVEN],
                even: [0.0; EVEN],
                odd: [0.0; ODD],
            }; 2],
            drive: [1.0; 2],
            bias: [0.0; 2],
            output: [1.0; 2],
            tone: StereoSvf::default(),
            tone_target: SvfCoefficients::THROUGH,
            blocker: [[0.0; 2]; 2],
            pole: 1.0 - 2.0 * PI * 10.0 / sample_rate,
            wet: 1.0,
            fresh: true,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.sample_rate);
    }

    pub fn configure(&mut self, p: &[f32; 16]) {
        let value = |index: u32| at(p, index as usize);
        self.drive[1] = db_to_gain(limit(value(KLANG_SAT_P_DRIVE_DB), -24.0, 48.0));
        self.bias[1] = limit(value(KLANG_SAT_P_BIAS), -1.0, 1.0);
        self.output[1] = db_to_gain(limit(value(KLANG_SAT_P_OUTPUT_DB), -48.0, 24.0));
        let hz = value(KLANG_SAT_P_TONE_HZ);
        let tone =
            |hz| SvfCoefficients::new(SvfKind::LowPass, hz, 0.0, FRAC_1_SQRT_2, self.sample_rate);
        self.tone_target = if hz >= 20_000.0 {
            tone(20_000.0).through()
        } else {
            tone(hz)
        };
        if core::mem::take(&mut self.fresh) {
            self.drive[0] = self.drive[1];
            self.bias[0] = self.bias[1];
            self.output[0] = self.output[1];
            self.tone.reset(self.tone_target);
        }
    }

    pub fn process(&mut self, half_band: &HalfBand, wet: f32, audio: &mut Stereo) {
        let mut shaped = SILENCE;
        let mut dry = SILENCE;
        let (drive, bias) = (self.drive, self.bias);
        for (channel, state) in self.channels.iter_mut().enumerate() {
            let mut input = [0f32; EVEN + QUANTUM];
            let source = audio.get(channel).unwrap_or(&[0.0; QUANTUM]);
            let joined = state.input.iter().chain(source);
            input.iter_mut().zip(joined).for_each(|(y, x)| *y = *x);

            // The samples themselves are the odd phase, the new ones halfway between them the even
            // phase, so the output is centred on original samples.
            let mut between: Block = [0.0; QUANTUM];
            half_band.between(&input, &mut between);
            let curve = |x: f32, t: f32| {
                let bias = ramp(bias, t);
                soft_clip(x * ramp(drive, t) + bias) - soft_clip(bias)
            };
            let mut even = [0f32; EVEN + QUANTUM];
            let mut odd = [0f32; ODD + QUANTUM];
            even.iter_mut().zip(&state.even).for_each(|(y, x)| *y = *x);
            odd.iter_mut().zip(&state.odd).for_each(|(y, x)| *y = *x);
            for (index, (y, x)) in even.iter_mut().skip(EVEN).zip(&between).enumerate() {
                *y = curve(*x, progress(index));
            }
            let centred = input.iter().skip(11);
            for (index, (y, x)) in odd.iter_mut().skip(ODD).zip(centred).enumerate() {
                *y = curve(*x, progress(index));
            }
            let (Some(out), Some(dry)) = (shaped.get_mut(channel), dry.get_mut(channel)) else {
                continue;
            };
            half_band.decimate(&even, &odd, out);
            dry.iter_mut().zip(&input).for_each(|(y, x)| *y = *x);

            let keep = |to: &mut [f32], from: &[f32]| {
                to.iter_mut()
                    .zip(from.iter().skip(QUANTUM))
                    .for_each(|(y, x)| *y = *x);
            };
            keep(&mut state.input, &input);
            keep(&mut state.even, &even);
            keep(&mut state.odd, &odd);
        }
        // An asymmetric curve makes DC out of music.
        for (block, [x1, y1]) in shaped.iter_mut().zip(&mut self.blocker) {
            for x in block {
                let y = *x - *x1 + self.pole * *y1 + ANTI_DENORMAL;
                (*x1, *y1) = (*x, y);
                *x = y;
            }
        }
        self.tone.process(self.tone_target, &mut shaped);
        let mix = [core::mem::replace(&mut self.wet, wet), wet];
        for ((out, wet), dry) in audio.iter_mut().zip(&shaped).zip(&dry) {
            for (index, ((y, wet), dry)) in out.iter_mut().zip(wet).zip(dry).enumerate() {
                let t = progress(index);
                *y = dry + (wet * ramp(self.output, t) - dry) * ramp(mix, t);
            }
        }
        for pair in [&mut self.drive, &mut self.bias, &mut self.output] {
            pair[0] = pair[1];
        }
    }
}

/// Two-way radio: band-pass, drive, sample-hold, bit reduction, hiss. The hiss follows the signal
/// like the squelch of a real set, so an idle channel is silent.
#[derive(Clone, Copy, Debug)]
pub struct Radio {
    sample_rate: f32,
    filters: [StereoSvf; 2],
    targets: [SvfCoefficients; 2],
    drive: [f32; 2],
    noise: [f32; 2],
    /// Quantisation step, 0 when off.
    step: f32,
    hold_rate: f32,
    hold_phase: f32,
    held: [f32; 2],
    squelch: f32,
    rng: Rng,
    wet: f32,
    fresh: bool,
}

impl Radio {
    pub fn new(sample_rate: f32, seed: u32) -> Self {
        Self {
            sample_rate,
            filters: [StereoSvf::default(); 2],
            targets: [SvfCoefficients::THROUGH; 2],
            drive: [1.0; 2],
            noise: [0.0; 2],
            step: 0.0,
            hold_rate: 1.0,
            hold_phase: 1.0,
            held: [0.0; 2],
            squelch: 0.0,
            rng: Rng::new(seed),
            wet: 1.0,
            fresh: true,
        }
    }

    pub fn reset(&mut self) {
        *self = Self {
            rng: self.rng,
            ..Self::new(self.sample_rate, 1)
        };
    }

    pub fn configure(&mut self, p: &[f32; 16]) {
        let value = |index: u32| at(p, index as usize);
        let filter = |kind, index: u32| {
            SvfCoefficients::new(kind, value(index), 0.0, FRAC_1_SQRT_2, self.sample_rate)
        };
        self.targets = [
            filter(SvfKind::HighPass, KLANG_RADIO_P_LOW_HZ),
            filter(SvfKind::LowPass, KLANG_RADIO_P_HIGH_HZ),
        ];
        self.drive[1] = db_to_gain(limit(value(KLANG_RADIO_P_DRIVE_DB), 0.0, 48.0));
        let noise = value(KLANG_RADIO_P_NOISE_DB);
        self.noise[1] = if noise <= -120.0 {
            0.0
        } else {
            db_to_gain(limit(noise, -120.0, 0.0))
        };
        let bits = limit(value(KLANG_RADIO_P_BITS), 2.0, 24.0);
        self.step = if bits >= 24.0 {
            0.0
        } else {
            (1.0 - bits).exp2()
        };
        self.hold_rate =
            limit(value(KLANG_RADIO_P_HOLD_RATE_HZ), 500.0, self.sample_rate) / self.sample_rate;
        if core::mem::take(&mut self.fresh) {
            self.drive[0] = self.drive[1];
            self.noise[0] = self.noise[1];
            self.filters = self.targets.map(StereoSvf::new);
        }
    }

    pub fn process(&mut self, wet: f32, audio: &mut Stereo) {
        let dry = *audio;
        let peak = audio
            .as_flattened()
            .iter()
            .fold(0f32, |p, x| p.max(x.abs()));
        let open = if peak > 1e-5 { 1.0 } else { 0.0 };
        let rate = t90_coefficient(
            if open > self.squelch { 5.0 } else { 100.0 },
            self.sample_rate,
        );
        for (filter, target) in self.filters.iter_mut().zip(self.targets) {
            filter.process(target, audio);
        }
        let mix = [core::mem::replace(&mut self.wet, wet), wet];
        let [left, right] = audio;
        for (index, (l, r)) in left.iter_mut().zip(right).enumerate() {
            let t = progress(index);
            let drive = ramp(self.drive, t);
            self.hold_phase += self.hold_rate;
            if self.hold_phase >= 1.0 {
                self.hold_phase -= self.hold_phase.floor();
                for (held, x) in self.held.iter_mut().zip([*l, *r]) {
                    let x = soft_clip(x * drive);
                    *held = if self.step > 0.0 && x.abs() > 1e-6 {
                        // Triangular dither turns the error into noise.
                        let dither = 0.5 * (self.rng.bipolar() + self.rng.bipolar());
                        let steps = x / self.step + dither;
                        (steps + 0.5).floor() * self.step
                    } else {
                        x
                    };
                }
            }
            self.squelch += (open - self.squelch) * rate;
            let hiss = ramp(self.noise, t) * self.squelch * self.rng.bipolar();
            let wet = ramp(mix, t);
            *l = dry[0][index] + (self.held[0] + hiss - dry[0][index]) * wet;
            *r = dry[1][index] + (self.held[1] + hiss - dry[1][index]) * wet;
        }
        self.drive[0] = self.drive[1];
        self.noise[0] = self.noise[1];
    }
}

/// Stereo chorus with two modulated taps per side.
#[derive(Clone, Debug)]
pub struct Chorus {
    sample_rate: f32,
    lines: [DelayLine; 2],
    phase: f32,
    step: f32,
    depth: [f32; 2],
    delay: [f32; 2],
    feedback: [f32; 2],
    offset: [f32; 2],
    wet: f32,
    fresh: bool,
}

impl Chorus {
    pub fn new(sample_rate: f32) -> Self {
        let line = || DelayLine::new((0.05 * sample_rate) as usize);
        Self {
            sample_rate,
            lines: [line(), line()],
            phase: 0.0,
            step: 0.0,
            depth: [0.0; 2],
            delay: [0.0; 2],
            feedback: [0.0; 2],
            offset: [0.0; 2],
            wet: 1.0,
            fresh: true,
        }
    }

    pub fn heap_bytes(&self) -> usize {
        self.lines.iter().map(DelayLine::heap_bytes).sum()
    }

    pub fn reset(&mut self) {
        self.lines.iter_mut().for_each(DelayLine::clear);
        self.phase = 0.0;
        self.fresh = true;
    }

    pub fn configure(&mut self, p: &[f32; 16]) {
        let value = |index: u32| at(p, index as usize);
        let samples = |ms: f32| ms * 0.001 * self.sample_rate;
        let delay = limit(value(KLANG_CHORUS_P_DELAY_MS), 1.0, 40.0);
        // The read head stays behind the write head and inside the line.
        let depth = limit(value(KLANG_CHORUS_P_DEPTH_MS), 0.0, 10.0).min(delay - 0.5);
        self.step = limit(value(KLANG_CHORUS_P_RATE_HZ), 0.0, 20.0) / self.sample_rate;
        self.delay[1] = samples(delay);
        self.depth[1] = samples(depth);
        self.feedback[1] = limit(value(KLANG_CHORUS_P_FEEDBACK), -0.95, 0.95);
        self.offset[1] = limit(value(KLANG_CHORUS_P_PHASE_DEG), 0.0, 360.0);
        if core::mem::take(&mut self.fresh) {
            for pair in [
                &mut self.delay,
                &mut self.depth,
                &mut self.feedback,
                &mut self.offset,
            ] {
                pair[0] = pair[1];
            }
        }
    }

    pub fn process(&mut self, wet: f32, audio: &mut Stereo) {
        let mix = [core::mem::replace(&mut self.wet, wet), wet];
        let [left, right] = audio;
        for (index, (l, r)) in left.iter_mut().zip(right).enumerate() {
            let t = progress(index);
            self.phase += self.step;
            self.phase -= self.phase.floor();
            let (delay, depth) = (ramp(self.delay, t), ramp(self.depth, t));
            let feedback = ramp(self.feedback, t);
            let offset = ramp(self.offset, t);
            let wet = ramp(mix, t);
            for (channel, (x, line)) in [l, r].into_iter().zip(&mut self.lines).enumerate() {
                let turn = if channel == 0 { 0.0 } else { offset };
                let tap = |degrees: f32| {
                    line.hermite(delay + depth * offset_sine(self.phase, turn + degrees))
                };
                // Two voices a half turn apart: one rises in pitch while the other falls.
                let heard = FRAC_1_SQRT_2 * (tap(0.0) + tap(180.0));
                line.push(soft_clip(0.5 * feedback * heard) * 2.0 + *x + ANTI_DENORMAL);
                *x += (heard - *x) * wet;
            }
        }
        for pair in [
            &mut self.delay,
            &mut self.depth,
            &mut self.feedback,
            &mut self.offset,
        ] {
            pair[0] = pair[1];
        }
    }
}
