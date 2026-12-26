use crate::{
    FrictionParams, Material, MaterialPair, ModalTrigger, Pole, SurfaceModifier, dsp::*,
    modal::Bank,
};
use std::f32::consts::TAU;

/// Persistent stick/slip state for one collider pair. The second material
/// resonates, and the first sets the contact hardness.
#[derive(Debug)]
pub struct ContinuousFrictionSynth {
    fs: f32,
    bank: Bank,
    poles: [Pole; 8],
    radii: [f32; 8],
    angles: [f32; 8],
    norm: f32,
    noise: Noise,
    contact: f32,
    lp: f32,
    dc: f32,
    dc_pole: f32,
    band: Band,
    drive: Ramp<6>,
    phase: f32,
    jitter: f32,
    control: u8,
    pitch_log: f32,
}

impl ContinuousFrictionSynth {
    pub fn new(sample_rate: u32, striker: Material, target: Material, seed: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        let plan = ModalTrigger {
            pair: MaterialPair {
                striker,
                target,
                modifier: SurfaceModifier::Dry,
            },
            mass_kg: target.preset().reference_mass_kg,
            velocity_mps: 3.0,
            position: 0.37,
            wetness: 0.,
            striker_hardness: striker.preset().hardness,
        }
        .plan(sample_rate)?;
        let poles = plan.poles;
        let norm = 1.0 / poles.iter().map(|p| p.gain).sum::<f32>().max(1.);
        Some(Self {
            fs,
            bank: Bank::default(),
            poles,
            radii: poles.map(|p| p.re.hypot(p.im)),
            angles: target.preset().modes.map(|m| TAU * m.hz / fs),
            norm,
            noise: Noise(seed.max(1)),
            contact: pole(fs, plan.exciter_cutoff_hz),
            lp: 0.,
            dc: 0.,
            dc_pole: pole(fs, 32.),
            band: Band::default(),
            drive: Ramp::new([0., 0., 0., 200., 0., 0.]),
            phase: 0.,
            jitter: 1.,
            control: 0,
            pitch_log: -1.,
        })
    }

    pub fn set_params(&mut self, params: FrictionParams) -> Option<()> {
        let d = params.drive()?;
        self.drive.set(
            [
                d.slips_hz,
                d.impulse,
                d.noise_gain,
                d.band_hz,
                d.body_pitch.log2(),
                params.tension.clamp(0., 1.),
            ],
            (self.fs * 0.01) as u32,
        );
        Some(())
    }

    fn retune(&mut self, log: f32) {
        let pitch = log.exp2();
        let poles: [Pole; 8] = std::array::from_fn(|i| {
            let angle = self.angles[i] * pitch;
            if angle >= 0.45 * TAU {
                return Pole::default();
            }
            let (s, c) = angle.sin_cos();
            Pole {
                re: c * self.radii[i],
                im: s * self.radii[i],
                gain: self.poles[i].gain,
            }
        });
        self.bank.tune(&poles, self.norm);
        self.pitch_log = log;
    }

    pub fn render(&mut self, out: &mut [f32]) {
        for sample in out {
            let [rate, impulse, gain, hz, pitch_log, tension] = self.drive.next();
            if self.control == 0 {
                if self.pitch_log != pitch_log {
                    self.retune(pitch_log);
                }
                self.band.tune(self.fs, hz, 1. + 3. * tension);
            }
            self.control = (self.control + 1) & 15;
            // Perturb the distance between surface asperities. Tight fibres
            // slip in more regular groups than a rough plank.
            self.phase += rate * self.jitter / self.fs;
            let strike = if self.phase >= 1. {
                self.phase -= 1.;
                self.jitter = 1. + (0.40 - 0.34 * tension) * self.noise.white();
                impulse * (1. + 0.2 * self.noise.white())
            } else {
                0.
            };
            let grit = self.band.tick(self.noise.white()) * gain;
            let x = low(&mut self.lp, strike + grit, self.contact);
            let body = self.bank.tick(x);
            let y = 0.36 * body + 1.4 * grit;
            let ac = y - low(&mut self.dc, y, self.dc_pole);
            *sample = clean(0.8 * (1.3 * ac).tanh());
        }
    }
}
