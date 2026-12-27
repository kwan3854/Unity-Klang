//! Compressor, gate and ducker (sections 5.4 and 5.5). One detector and one gain stage serve all
//! three; they differ only in how a level becomes a target reduction.

use crate::abi::*;
use crate::dsp::{StereoSvf, SvfCoefficients, SvfKind, gain_to_db, t90_coefficient};
use crate::rt::{QUANTUM, Stereo, at, limit};
use core::f32::consts::{FRAC_1_SQRT_2, LN_10};
float_math!();

/// The gain is computed every `STEP` samples and interpolated in between.
const STEP: usize = 8;

#[derive(Clone, Copy, Debug)]
struct Curve {
    threshold: f32,
    ratio: f32,
    knee: f32,
    hysteresis: f32,
    /// Resting reduction of a closed gate, or the duck depth. In dB, 0 or less.
    depth: f32,
}

/// One dynamics processor of the pool.
#[derive(Clone, Copy, Debug)]
pub struct Dynamics {
    kind: u32,
    peak_mode: bool,
    curve: Curve,
    attack: f32,
    release: f32,
    hold_steps: u32,
    window: f32,
    makeup: f32,
    key_filter: StereoSvf,
    key_target: Option<SvfCoefficients>,
    /// Smoothed power (RMS) of the key.
    power: f32,
    /// Current reduction in dB, 0 or less.
    reduction: f32,
    held: u32,
    open: bool,
    /// Gain and wet amount at the end of the last quantum.
    gain: f32,
    wet: f32,
    deepest: f32,
}

impl Default for Dynamics {
    fn default() -> Self {
        Self {
            kind: KLANG_DSP_NONE,
            peak_mode: false,
            curve: Curve {
                threshold: 0.0,
                ratio: 1.0,
                knee: 0.0,
                hysteresis: 0.0,
                depth: 0.0,
            },
            attack: 1.0,
            release: 1.0,
            hold_steps: 0,
            window: 1.0,
            makeup: 0.0,
            key_filter: StereoSvf::default(),
            key_target: None,
            power: 0.0,
            reduction: 0.0,
            held: 0,
            open: true,
            gain: 1.0,
            wet: 1.0,
            deepest: 0.0,
        }
    }
}

impl Dynamics {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn configure(&mut self, kind: u32, mode: u32, p: &[f32; 16], sample_rate: f32) {
        let value = |index: u32| at(p, index as usize);
        let rate = sample_rate / STEP as f32;
        let time = |ms: f32| t90_coefficient(ms, rate);
        let steps = |ms: f32| (ms * 0.001 * rate) as u32;
        if kind != self.kind {
            // A gate starts closed only once it has heard silence.
            self.open = true;
        }
        self.kind = kind;
        // What the control thread rejects anyway; here it keeps every exponent finite.
        let level = |index: u32| limit(value(index), -144.0, 24.0);
        let depth = |index: u32| limit(value(index), -144.0, 0.0);
        self.makeup = 0.0;
        self.peak_mode = false;
        self.window = t90_coefficient(10.0, sample_rate);
        let key_hz = match kind {
            KLANG_DSP_COMPRESSOR => {
                self.peak_mode = mode == KLANG_COMP_MODE_PEAK;
                self.curve = Curve {
                    threshold: level(KLANG_COMP_P_THRESHOLD_DB),
                    ratio: limit(value(KLANG_COMP_P_RATIO), 1.0, 1000.0),
                    knee: limit(value(KLANG_COMP_P_KNEE_DB), 0.0, 48.0),
                    hysteresis: 0.0,
                    depth: 0.0,
                };
                self.attack = time(value(KLANG_COMP_P_ATTACK_MS));
                self.release = time(value(KLANG_COMP_P_RELEASE_MS));
                self.hold_steps = steps(value(KLANG_COMP_P_HOLD_MS));
                self.makeup = limit(value(KLANG_COMP_P_MAKEUP_DB), -48.0, 48.0);
                self.window =
                    t90_coefficient(value(KLANG_COMP_P_RMS_WINDOW_MS).max(0.1), sample_rate);
                value(KLANG_COMP_P_KEY_HPF_HZ)
            }
            KLANG_DSP_GATE => {
                self.curve = Curve {
                    threshold: level(KLANG_GATE_P_THRESHOLD_DB),
                    ratio: 1.0,
                    knee: 0.0,
                    hysteresis: limit(value(KLANG_GATE_P_HYSTERESIS_DB), 0.0, 60.0),
                    depth: depth(KLANG_GATE_P_RANGE_DB),
                };
                // For a gate, "attack" is the time to open.
                self.attack = time(value(KLANG_GATE_P_ATTACK_MS));
                self.release = time(value(KLANG_GATE_P_RELEASE_MS));
                self.hold_steps = steps(value(KLANG_GATE_P_HOLD_MS));
                value(KLANG_GATE_P_KEY_HPF_HZ)
            }
            _ => {
                self.curve = Curve {
                    threshold: level(KLANG_DUCK_P_THRESHOLD_DB),
                    ratio: 1.0,
                    knee: 0.0,
                    hysteresis: 0.0,
                    depth: depth(KLANG_DUCK_P_DUCK_DB),
                };
                self.attack = time(value(KLANG_DUCK_P_ATTACK_MS));
                self.release = time(value(KLANG_DUCK_P_RELEASE_MS));
                self.hold_steps = steps(value(KLANG_DUCK_P_HOLD_MS));
                value(KLANG_DUCK_P_KEY_HPF_HZ)
            }
        };
        self.key_target = (key_hz > 10.0).then(|| {
            SvfCoefficients::new(SvfKind::HighPass, key_hz, 0.0, FRAC_1_SQRT_2, sample_rate)
        });
    }

    /// Deepest reduction since the last call in dB, 0 or more. Make-up gain does not count.
    pub fn take_reduction(&mut self) -> f32 {
        -core::mem::take(&mut self.deepest)
    }

    #[inline]
    fn step(&mut self, level: f32) {
        let c = self.curve;
        match self.kind {
            KLANG_DSP_COMPRESSOR => {
                let over = level - c.threshold;
                let slope = 1.0 / c.ratio - 1.0;
                let target = if 2.0 * over < -c.knee {
                    0.0
                } else if 2.0 * over.abs() <= c.knee && c.knee > 0.0 {
                    let into = over + 0.5 * c.knee;
                    slope * into * into / (2.0 * c.knee)
                } else {
                    slope * over
                };
                if target < self.reduction {
                    self.held = self.hold_steps;
                    self.reduction += (target - self.reduction) * self.attack;
                } else if self.held > 0 {
                    self.held -= 1;
                } else {
                    self.reduction += (target - self.reduction) * self.release;
                }
            }
            KLANG_DSP_GATE => {
                if level > c.threshold {
                    self.open = true;
                    self.held = self.hold_steps;
                } else if level < c.threshold - c.hysteresis && self.open {
                    if self.held > 0 {
                        self.held -= 1;
                    } else {
                        self.open = false;
                    }
                }
                let (target, speed) = if self.open {
                    (0.0, self.attack)
                } else {
                    (c.depth, self.release)
                };
                self.reduction += (target - self.reduction) * speed;
            }
            _ => {
                if level > c.threshold {
                    self.held = self.hold_steps;
                    self.open = false;
                } else if self.held > 0 {
                    self.held -= 1;
                } else {
                    self.open = true;
                }
                let target = if self.open { 0.0 } else { c.depth };
                let speed = if target < self.reduction {
                    self.attack
                } else {
                    self.release
                };
                self.reduction += (target - self.reduction) * speed;
            }
        }
    }

    /// Processes one quantum. `key` is the sidechain, or `None` for the input itself.
    pub fn process(&mut self, wet: f32, audio: &mut Stereo, key: Option<&Stereo>) {
        let mut key = *key.unwrap_or(audio);
        if let Some(target) = self.key_target {
            self.key_filter.process(target, &mut key);
        }
        let from_wet = core::mem::replace(&mut self.wet, wet);
        let [left, right] = audio;
        let (key_l, key_r) = (key[0].as_chunks::<STEP>().0, key[1].as_chunks::<STEP>().0);
        let blocks = left
            .as_chunks_mut::<STEP>()
            .0
            .iter_mut()
            .zip(right.as_chunks_mut::<STEP>().0);
        for (index, ((l, r), (kl, kr))) in blocks.zip(key_l.iter().zip(key_r)).enumerate() {
            let level = if self.peak_mode {
                let peak = kl.iter().chain(kr).fold(0f32, |peak, x| peak.max(x.abs()));
                gain_to_db(peak)
            } else {
                for (x, y) in kl.iter().zip(kr) {
                    let power = (x * x).max(y * y);
                    self.power += (power - self.power) * self.window;
                }
                0.5 * gain_to_db(self.power)
            };
            self.step(level);
            self.deepest = self.deepest.min(self.reduction);
            let mix =
                from_wet + (wet - from_wet) * ((index + 1) * STEP) as f32 * (1.0 / QUANTUM as f32);
            let full = ((self.reduction + self.makeup) * (LN_10 / 20.0)).exp();
            let target = 1.0 + (full - 1.0) * mix;
            let slope = (target - self.gain) * (1.0 / STEP as f32);
            for (offset, (x, y)) in l.iter_mut().zip(r).enumerate() {
                let gain = self.gain + slope * (offset + 1) as f32;
                *x *= gain;
                *y *= gain;
            }
            self.gain = target;
        }
    }
}
