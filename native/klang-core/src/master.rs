//! End of the chain: master gain, true-peak limiter and the meters of the output (sections 5.9, 6).

use crate::abi::*;
use crate::dsp::{Limiter, LoudnessMeter, TruePeakDetector, gain_to_db};
use crate::rt::{QUANTUM, Stereo};
use crate::snapshots::{Params, Target};
float_math!();

#[derive(Clone, Copy, Debug, Default)]
struct Window {
    energy: [f64; 2],
    peak: [f32; 2],
    true_peak: [f32; 2],
    frames: u32,
    /// Largest `1 - gain` of the limiter.
    depth: f32,
}

#[derive(Debug)]
pub struct Master {
    sample_rate: f32,
    gain: f32,
    limiter: Limiter,
    loudness: LoudnessMeter,
    true_peak: [TruePeakDetector; 2],
    window: Window,
}

fn setting(params: &Params, field: u32) -> f32 {
    params.get(Target::Engine { field })
}

impl Master {
    pub fn new(params: &Params, sample_rate: f32) -> Self {
        Self {
            sample_rate,
            gain: setting(params, KLANG_ENGINE_P_MASTER_GAIN),
            limiter: Limiter::new(
                setting(params, KLANG_ENGINE_P_LIMITER_CEILING_DB),
                setting(params, KLANG_ENGINE_P_LIMITER_RELEASE_MS),
                sample_rate,
            ),
            loudness: LoudnessMeter::new(sample_rate),
            true_peak: Default::default(),
            window: Window::default(),
        }
    }

    pub const HEAP_BYTES: usize = Limiter::HEAP_BYTES + LoudnessMeter::HEAP_BYTES;

    /// Frames from input to output.
    pub fn latency(&self) -> usize {
        self.limiter.latency()
    }

    pub fn configure(&mut self, params: &Params) {
        self.limiter.configure(
            setting(params, KLANG_ENGINE_P_LIMITER_CEILING_DB),
            setting(params, KLANG_ENGINE_P_LIMITER_RELEASE_MS),
            self.sample_rate,
        );
    }

    /// Turns the mix into the output, in place.
    pub fn process(&mut self, params: &Params, audio: &mut Stereo) {
        let to = setting(params, KLANG_ENGINE_P_MASTER_GAIN);
        let from = core::mem::replace(&mut self.gain, to);
        let step = (to - from) * (1.0 / QUANTUM as f32);
        let window = &mut self.window;
        let [left, right] = audio;
        for (index, (l, r)) in left.iter_mut().zip(right).enumerate() {
            let gain = from + step * (index + 1) as f32;
            let frame = self.limiter.process([*l * gain, *r * gain]);
            [*l, *r] = frame;
            self.loudness.push(frame);
            for (channel, x) in frame.into_iter().enumerate() {
                window.energy[channel] += f64::from(x) * f64::from(x);
                window.peak[channel] = window.peak[channel].max(x.abs());
                window.true_peak[channel] =
                    window.true_peak[channel].max(self.true_peak[channel].push(x));
            }
            window.depth = window.depth.max(1.0 - self.limiter.last_gain());
        }
        window.frames += QUANTUM as u32;
    }

    /// `[momentary, short-term, integrated]` in LUFS.
    pub fn loudness(&self) -> [f32; 3] {
        [
            self.loudness.momentary(),
            self.loudness.short_term(),
            self.loudness.integrated(),
        ]
    }

    /// Levels since the last call, and the true peak in dBTP.
    pub fn take_meter(&mut self, now: u64) -> (KlangMeterFrame, f32) {
        let window = core::mem::take(&mut self.window);
        let rms = window
            .energy
            .map(|sum| (sum / f64::from(window.frames.max(1))).sqrt() as f32);
        let [momentary, short_term, integrated] = self.loudness();
        let frame = KlangMeterFrame {
            sample_time: now,
            bus: KLANG_BUS_MASTER,
            rms_l: rms[0],
            rms_r: rms[1],
            peak_l: window.peak[0],
            peak_r: window.peak[1],
            true_peak_l: window.true_peak[0],
            true_peak_r: window.true_peak[1],
            lufs_momentary: momentary,
            lufs_short_term: short_term,
            lufs_integrated: integrated,
            gain_reduction_db: -gain_to_db(1.0 - window.depth),
            ..Default::default()
        };
        (
            frame,
            gain_to_db(window.true_peak[0].max(window.true_peak[1])),
        )
    }
}
