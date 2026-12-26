use crate::{Emotion, GibberishParams, Reaction, dsp::*};
use std::f32::consts::PI;

#[derive(Clone, Copy, Default, Debug)]
pub struct SynthEnvelope {
    pub rms01: f32,
    pub peak01: f32,
    pub pitch_hz: f32,
    pub speaking: bool,
}

/// Glottal pulse with three independent zero-delay feedback formants.
/// Envelope levels have a 25 ms attack and 100 ms release.
#[derive(Debug)]
pub struct FormantGibberishSynth {
    fs: f32,
    params: GibberishParams,
    seed: Noise,
    age: u32,
    total: u32,
    syllable: u32,
    shift: f32,
    breath: f32,
    phase: f32,
    dc: f32,
    dc_pole: f32,
    bands: [Band; 3],
    meter: SynthEnvelope,
    last: f32,
    interrupted: f32,
}

impl FormantGibberishSynth {
    pub fn new(sample_rate: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        Some(Self {
            fs,
            params: GibberishParams {
                reaction: Reaction::Aha,
                base_pitch_hz: 180.,
                syllables_per_s: 4.,
                contour_st: Reaction::Aha.contour(Emotion::Neutral),
            },
            seed: Noise(1),
            age: 0,
            total: 0,
            syllable: 1,
            shift: 1.,
            breath: 0.,
            phase: 0.,
            dc: 0.,
            dc_pole: pole(fs, 60.),
            bands: Default::default(),
            meter: SynthEnvelope::default(),
            last: 0.,
            interrupted: 0.,
        })
    }

    pub fn trigger(
        &mut self,
        params: GibberishParams,
        formant_shift: f32,
        breathiness: f32,
        seed: u32,
    ) -> Option<()> {
        let start = params.frame(0.)?;
        if !(0.5..=2.0).contains(&formant_shift) || !(0.0..=1.0).contains(&breathiness) {
            return None;
        }
        self.params = params;
        self.interrupted = self.last;
        self.age = 0;
        self.total = (start.duration_s * self.fs).round() as u32;
        self.syllable = match params.reaction {
            Reaction::Hm | Reaction::Hey => self.total,
            _ => self.total.div_ceil(2),
        };
        self.seed = Noise(seed.max(1));
        self.phase = 0.;
        self.dc = 0.;
        self.bands = Default::default();
        self.shift = formant_shift;
        self.breath = breathiness;
        Some(())
    }

    pub fn envelope(&self) -> SynthEnvelope {
        self.meter
    }

    fn tick(&mut self) -> f32 {
        if self.age >= self.total {
            return 0.;
        }
        if self.age.is_multiple_of(8)
            && let Some(frame) = self.params.frame(self.age as f32 / self.fs)
        {
            self.meter.pitch_hz = frame.pitch_hz;
            for ((filter, f), bw) in self
                .bands
                .iter_mut()
                .zip(frame.formants_hz)
                .zip([90., 120., 180.])
            {
                let hz = f * self.shift;
                filter.tune(self.fs, hz, hz / bw);
            }
        }
        self.phase += self.meter.pitch_hz / self.fs;
        if self.phase >= 1. {
            self.phase -= 1.;
        }
        let pulse = if self.phase < 0.55 {
            (PI * self.phase / 0.55).sin().powi(2)
        } else {
            0.
        };
        let local = self.age % self.syllable;
        let time = local as f32 / self.fs;
        let remaining = (self.syllable - local).min(self.total - self.age) as f32 / self.fs;
        let edge = (time / 0.008).min(remaining / 0.018).min(1.);
        let mut env = 0.5 - 0.5 * (PI * edge).cos();
        if self.params.reaction == Reaction::Aha && self.age < self.syllable {
            // Leave room for the unvoiced h and accent the second syllable.
            let tail = self.syllable as f32 / self.fs * 0.38;
            env *= 0.75 * ((remaining - 0.25 * tail) / tail).clamp(0., 1.);
        }
        // Aspirate the h at the start of the second "ha" or the first "hey".
        let aspirated = (self.params.reaction == Reaction::Aha && self.age >= self.syllable)
            || self.params.reaction == Reaction::Hey;
        let air = if aspirated {
            self.breath + (1. - self.breath) * 0.72 * (1. - time / 0.048).max(0.)
        } else {
            self.breath
        };
        let x = pulse + air * (self.seed.white() - pulse);
        let x = x - low(&mut self.dc, x, self.dc_pole);
        let y = self.bands[0].tick(x) + 0.55 * self.bands[1].tick(x) + 0.28 * self.bands[2].tick(x);
        self.age += 1;
        let mix = (time / 0.005).min(1.);
        let mut x = 0.82 * env * (3.8 * y).tanh();
        if self.age <= self.syllable && self.interrupted != 0.0 {
            x = self.interrupted + mix * (x - self.interrupted);
            if mix == 1. {
                self.interrupted = 0.;
            }
        }
        clean(x)
    }

    pub fn render(&mut self, out: &mut [f32]) -> SynthEnvelope {
        if out.is_empty() {
            return self.meter;
        }
        let mut sum = 0.;
        let mut peak = 0.0_f32;
        for x in out.iter_mut() {
            *x = self.tick();
            self.last = *x;
            sum += *x * *x;
            peak = peak.max(x.abs());
        }
        let dt = out.len() as f32 / self.fs;
        let slew = |old: f32, new: f32| {
            clean(new + (old - new) * (-dt / if new > old { 0.025 } else { 0.1 }).exp())
        };
        self.meter.rms01 = slew(self.meter.rms01, (sum / out.len() as f32).sqrt());
        self.meter.peak01 = slew(self.meter.peak01, peak);
        self.meter.speaking = self.age < self.total;
        if !self.meter.speaking {
            self.meter.pitch_hz = 0.;
        }
        self.meter
    }
}
