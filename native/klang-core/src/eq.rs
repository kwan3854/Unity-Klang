//! Four-band parametric EQ on zero-delay-feedback state-variable filters (section 5.3).

use crate::abi::*;
use crate::dsp::{SvfCoefficients, SvfKind};
use crate::rt::{QUANTUM, Stereo, at};

const BANDS: usize = 4;

#[derive(Clone, Copy, Debug)]
struct Band {
    current: SvfCoefficients,
    target: SvfCoefficients,
    s1: [f32; 2],
    s2: [f32; 2],
    /// Contributes to the output now or did in the last quantum.
    on: bool,
}

/// One EQ of the pool.
#[derive(Clone, Copy, Debug)]
pub struct Eq4 {
    bands: [Band; BANDS],
    wet: f32,
}

impl Default for Eq4 {
    fn default() -> Self {
        Self {
            bands: [Band {
                current: SvfCoefficients::THROUGH,
                target: SvfCoefficients::THROUGH,
                s1: [0.0; 2],
                s2: [0.0; 2],
                on: false,
            }; BANDS],
            wet: 1.0,
        }
    }
}

fn kind(value: u32) -> Option<SvfKind> {
    Some(match value {
        KLANG_EQ_BAND_LOWPASS => SvfKind::LowPass,
        KLANG_EQ_BAND_HIGHPASS => SvfKind::HighPass,
        KLANG_EQ_BAND_BANDPASS => SvfKind::BandPass,
        KLANG_EQ_BAND_PEAK => SvfKind::Peak,
        KLANG_EQ_BAND_LOW_SHELF => SvfKind::LowShelf,
        KLANG_EQ_BAND_HIGH_SHELF => SvfKind::HighShelf,
        _ => return None,
    })
}

impl Eq4 {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Sets the targets for the end of the next quantum. `mode` packs the four band types. With
    /// `snap` the filters start there, for a module that has just been inserted.
    pub fn configure(&mut self, mode: u32, p: &[f32; 16], sample_rate: f32, snap: bool) {
        for (index, band) in self.bands.iter_mut().enumerate() {
            let value = |field: u32| at(p, index * KLANG_EQ_P_STRIDE as usize + field as usize);
            band.target = match kind(mode >> (8 * index) & 0xFF) {
                Some(kind) => {
                    let target = SvfCoefficients::new(
                        kind,
                        value(KLANG_EQ_P_FREQ_HZ),
                        value(KLANG_EQ_P_GAIN_DB),
                        value(KLANG_EQ_P_Q),
                        sample_rate,
                    );
                    if !band.on {
                        // Fades in from the dry signal at the new frequency.
                        band.current = target.through();
                    }
                    band.on = true;
                    target
                }
                None => band.current.through(),
            };
            if snap {
                band.current = band.target;
            }
        }
    }

    pub fn process(&mut self, wet: f32, [left, right]: &mut Stereo) {
        let from = core::mem::replace(&mut self.wet, wet);
        let gliding = self.bands.iter().any(|band| band.current != band.target);
        // Running all bands inside one sample loop lets their recursions overlap in the pipeline.
        let mut active = [Band {
            on: false,
            ..self.bands[0]
        }; BANDS];
        let mut count = 0;
        for band in self.bands.iter().filter(|band| band.on) {
            if let Some(slot) = active.get_mut(count) {
                *slot = *band;
                count += 1;
            }
        }
        let bands = active.get_mut(..count).unwrap_or_default();
        let mut feedback = [[0f32; 3]; BANDS];
        for (a, band) in feedback.iter_mut().zip(bands.iter()) {
            *a = band.current.feedback();
        }
        for (index, (l, r)) in left.iter_mut().zip(right).enumerate() {
            let t = (index + 1) as f32 * (1.0 / QUANTUM as f32);
            let dry = [*l, *r];
            let mut x = dry;
            for (band, a) in bands.iter_mut().zip(&feedback) {
                let (c, a) = if gliding {
                    let c = band.current.lerp(band.target, t);
                    (c, c.feedback())
                } else {
                    (band.current, *a)
                };
                for ch in 0..2 {
                    let v3 = x[ch] - band.s2[ch];
                    let v1 = a[0] * band.s1[ch] + a[1] * v3;
                    let v2 = band.s2[ch] + a[1] * band.s1[ch] + a[2] * v3;
                    band.s1[ch] = 2.0 * v1 - band.s1[ch];
                    band.s2[ch] = 2.0 * v2 - band.s2[ch];
                    x[ch] = c.m0 * x[ch] + c.m1 * v1 + c.m2 * v2;
                }
            }
            let mix = from + (wet - from) * t;
            *l = dry[0] + (x[0] - dry[0]) * mix;
            *r = dry[1] + (x[1] - dry[1]) * mix;
        }
        let mut done = bands.iter();
        for band in self.bands.iter_mut().filter(|band| band.on) {
            if let Some(state) = done.next() {
                (band.s1, band.s2) = (state.s1, state.s2);
            }
            band.current = band.target;
            if band.target == band.target.through() {
                // Fully dry now: skip it until it is switched on again.
                band.on = false;
                (band.s1, band.s2) = ([0.0; 2], [0.0; 2]);
            }
        }
    }
}
