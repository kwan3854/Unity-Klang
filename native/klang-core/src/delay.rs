//! Stereo, ping-pong and tape delay (section 5.7).

use crate::abi::*;
use crate::dsp::{
    DelayLine, StereoSvf, SvfCoefficients, SvfKind, db_to_gain, soft_clip, t90_coefficient,
};
use crate::rt::{ANTI_DENORMAL, QUANTUM, Stereo, at, limit};
use core::f32::consts::FRAC_1_SQRT_2;
float_math!();

const MAX_SECONDS: f32 = 2.0;
/// Time to move between two delay times in the stereo and ping-pong modes.
const CROSSFADE_MS: f32 = 50.0;

/// One delay of the pool.
#[derive(Clone, Debug)]
pub struct Delay {
    lines: [DelayLine; 2],
    sample_rate: f32,
    mode: u32,
    /// Delay in samples now playing, the one fading out, and the latest request.
    time: [f32; 2],
    old_time: [f32; 2],
    wanted: [f32; 2],
    /// Progress of the crossfade from `old_time`, 1 when done.
    blend: f32,
    feedback: [f32; 2],
    drive: [f32; 2],
    wow_depth: [f32; 2],
    wow_step: f32,
    wow_phase: f32,
    /// Share of the crossed (ping-pong) feedback path.
    cross: [f32; 2],
    low: SvfCoefficients,
    high: SvfCoefficients,
    filters: [StereoSvf; 2],
    wet: f32,
}

impl Delay {
    pub fn new(sample_rate: f32) -> Self {
        let frames = (sample_rate * (MAX_SECONDS + 0.05)) as usize;
        Self {
            lines: [DelayLine::new(frames), DelayLine::new(frames)],
            sample_rate,
            mode: KLANG_DELAY_MODE_STEREO,
            time: [0.0; 2],
            old_time: [0.0; 2],
            wanted: [1.0; 2],
            blend: 1.0,
            feedback: [0.0; 2],
            drive: [1.0; 2],
            wow_depth: [0.0; 2],
            wow_step: 0.0,
            wow_phase: 0.0,
            cross: [0.0; 2],
            low: SvfCoefficients::THROUGH,
            high: SvfCoefficients::THROUGH,
            filters: [StereoSvf::default(); 2],
            wet: 1.0,
        }
    }

    pub fn heap_bytes(&self) -> usize {
        self.lines.iter().map(DelayLine::heap_bytes).sum()
    }

    pub fn reset(&mut self) {
        self.lines.iter_mut().for_each(DelayLine::clear);
        self.time = [0.0; 2];
        self.blend = 1.0;
        self.filters = [StereoSvf::default(); 2];
        self.wow_phase = 0.0;
    }

    /// `beat` is the length of one beat in samples, if a music clock runs.
    pub fn configure(&mut self, mode: u32, p: &[f32; 16], beat: Option<f64>) {
        let value = |index: u32| at(p, index as usize);
        let fs = self.sample_rate;
        let longest = MAX_SECONDS * fs;
        let samples = |ms: f32| limit(ms * 0.001 * fs, 2.0, longest);
        self.mode = mode;
        self.wanted = [
            samples(value(KLANG_DELAY_P_TIME_L_MS)),
            samples(value(KLANG_DELAY_P_TIME_R_MS)),
        ];
        let beats = value(KLANG_DELAY_P_SYNC_BEATS);
        if let (Some(beat), true) = (beat, beats > 0.0) {
            self.wanted = [limit((beat * f64::from(beats)) as f32, 2.0, longest); 2];
        }
        self.feedback[1] = limit(value(KLANG_DELAY_P_FEEDBACK), 0.0, 0.98);
        self.drive[1] = db_to_gain(limit(value(KLANG_DELAY_P_DRIVE_DB), 0.0, 48.0));
        self.cross[1] = f32::from(mode == KLANG_DELAY_MODE_PING_PONG);
        self.wow_depth[1] = if mode == KLANG_DELAY_MODE_TAPE {
            limit(value(KLANG_DELAY_P_WOW_DEPTH_MS), 0.0, 10.0) * 0.001 * fs
        } else {
            0.0
        };
        self.wow_step = limit(value(KLANG_DELAY_P_WOW_RATE_HZ), 0.0, 20.0) / fs;
        let q = FRAC_1_SQRT_2;
        let filter =
            |kind, index: u32| SvfCoefficients::new(kind, value(index), 0.0, q, self.sample_rate);
        self.high = filter(SvfKind::HighPass, KLANG_DELAY_P_HIGHPASS_HZ);
        self.low = filter(SvfKind::LowPass, KLANG_DELAY_P_LOWPASS_HZ);
        if self.time[0] == 0.0 {
            // First use: nothing to crossfade from.
            self.time = self.wanted;
            self.feedback[0] = self.feedback[1];
            self.drive[0] = self.drive[1];
            self.wow_depth[0] = self.wow_depth[1];
            self.cross[0] = self.cross[1];
            self.filters = [StereoSvf::new(self.high), StereoSvf::new(self.low)];
        }
    }

    /// Seconds after which the echo of the last input is 100 dB down.
    pub fn tail_seconds(&self) -> f32 {
        let time = self.wanted[0].max(self.wanted[1]) / self.sample_rate;
        let per_pass = -20.0 * self.feedback[1].max(1e-5).log10();
        limit(time * (1.0 + 100.0 / per_pass.max(0.1)), 0.1, 240.0)
    }

    pub fn process(&mut self, wet: f32, audio: &mut Stereo) {
        let tape = self.mode == KLANG_DELAY_MODE_TAPE;
        if !tape && self.blend >= 1.0 && self.time != self.wanted {
            self.old_time = self.time;
            self.time = self.wanted;
            self.blend = 0.0;
        }
        let blend_step = 1000.0 / (CROSSFADE_MS * self.sample_rate);
        let glide = t90_coefficient(200.0, self.sample_rate);
        let from_wet = core::mem::replace(&mut self.wet, wet);
        let ramp = |[from, to]: [f32; 2], t: f32| from + (to - from) * t;

        let [left, right] = audio;
        for (index, (l, r)) in left.iter_mut().zip(right).enumerate() {
            let t = (index + 1) as f32 * (1.0 / QUANTUM as f32);
            if tape {
                for (time, wanted) in self.time.iter_mut().zip(self.wanted) {
                    // At most one sample per sample: a long way goes an octave up or stands still
                    // instead of scrubbing at many times the speed.
                    *time += limit((wanted - *time) * glide, -1.0, 1.0);
                }
            }
            self.wow_phase += self.wow_step;
            self.wow_phase -= self.wow_phase.floor();
            let wow = (0.5 + 0.5 * parabolic_sine(self.wow_phase)) * ramp(self.wow_depth, t);
            let mut heard = [0f32; 2];
            for ch in 0..2 {
                // The read happens before this sample's push, so tap(d - 1) is d samples old.
                heard[ch] = self.lines[ch].hermite(self.time[ch] + wow - 1.0);
                if self.blend < 1.0 {
                    let old = self.lines[ch].hermite(self.old_time[ch] - 1.0);
                    heard[ch] = old + (heard[ch] - old) * self.blend.max(0.0);
                }
            }
            if self.blend < 1.0 {
                self.blend += blend_step;
            }
            let [high, low] = &mut self.filters;
            let mut back = heard;
            high.tick(self.high, t, &mut back);
            low.tick(self.low, t, &mut back);
            let drive = ramp(self.drive, t);
            let feedback = ramp(self.feedback, t);
            let back = back.map(|x| soft_clip(x * drive) / drive * feedback + ANTI_DENORMAL);
            let dry = [*l, *r];
            // In ping-pong the input enters on the left and the echoes cross over.
            let cross = ramp(self.cross, t);
            let straight = [dry[0] + back[0], dry[1] + back[1]];
            let crossed = [0.5 * (dry[0] + dry[1]) + back[1], back[0]];
            for ch in 0..2 {
                self.lines[ch].push(straight[ch] + (crossed[ch] - straight[ch]) * cross);
            }
            let mix = from_wet + (wet - from_wet) * t;
            *l = dry[0] + (heard[0] - dry[0]) * mix;
            *r = dry[1] + (heard[1] - dry[1]) * mix;
        }
        let [high, low] = &mut self.filters;
        high.settle(self.high);
        low.settle(self.low);
        for pair in [
            &mut self.feedback,
            &mut self.drive,
            &mut self.wow_depth,
            &mut self.cross,
        ] {
            pair[0] = pair[1];
        }
    }
}

/// Sine of `phase` turns for a slow modulator, within 0.1 %.
#[inline(always)]
pub fn parabolic_sine(phase: f32) -> f32 {
    let x = phase - (phase + 0.5).floor(); // -0.5..0.5
    let y = x * (8.0 - 16.0 * x.abs());
    y * (0.775 + 0.225 * y.abs())
}

/// Same as [`parabolic_sine`] for a phase in degrees added to one in turns.
#[inline(always)]
pub fn offset_sine(phase: f32, degrees: f32) -> f32 {
    parabolic_sine(phase + degrees * (1.0 / 360.0))
}
