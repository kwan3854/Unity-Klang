use crate::{
    FrictionDrive, FrictionParams, Material, MaterialPair, ModalPatch, ModalTrigger, PRESET_MODES,
    Partial, SurfaceModifier, dsp::*, modal::Bank,
};
float_math!();

/// Persistent stick/slip state for one collider pair. The second material
/// resonates, and the first sets the contact hardness.
#[derive(Clone, Copy, Debug)]
pub struct ContinuousFrictionSynth {
    fs: f32,
    materials: [Material; 2],
    bank: Bank,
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
    pitch: f32,
    /// Pitch the bank is tuned to.
    tuned: f32,
}

/// The modes of the second material as the first one strikes them, and the pole of the contact.
fn body(fs: f32, [striker, target]: [Material; 2]) -> Option<(Bank, f32)> {
    let mut partials = [Partial::default(); PRESET_MODES];
    let (contact_s, _) = ModalTrigger {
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
    .prepare(fs as u32, ModalPatch::preset(target), &mut partials)?;
    let norm = 1.0 / partials.iter().map(|p| p.gain).sum::<f32>().max(1.);
    let mut bank = Bank::default();
    bank.load(&partials, norm);
    Some((bank, pole(fs, 1.0 / contact_s)))
}

impl ContinuousFrictionSynth {
    pub fn new(sample_rate: u32, striker: Material, target: Material, seed: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        let materials = [striker, target];
        let (bank, contact) = body(fs, materials)?;
        Some(Self {
            fs,
            materials,
            bank,
            noise: Noise(seed.max(1)),
            contact,
            lp: 0.,
            dc: 0.,
            dc_pole: pole(fs, 32.),
            band: Band::default(),
            drive: Ramp::new([0., 0., 0., 200., 0., 0.]),
            phase: 0.,
            jitter: 1.,
            control: 0,
            pitch: 1.,
            tuned: 0.,
        })
    }

    /// Goes on with another pair, for a rope or a crate that comes to a new surface.
    pub fn set_materials(&mut self, striker: Material, target: Material) {
        let materials = [striker, target];
        if materials != self.materials
            && let Some((bank, contact)) = body(self.fs, materials)
        {
            self.materials = materials;
            self.bank.adopt(&bank);
            self.contact = contact;
            self.tuned = 0.;
        }
    }

    /// Changes take 10 ms.
    pub fn set_params(&mut self, params: FrictionParams) -> Option<()> {
        self.set_drive(params.drive()?, params.tension, 0.01);
        Some(())
    }

    /// The same with adjusted control values, and with the seconds a change takes.
    pub fn set_drive(&mut self, d: FrictionDrive, tension: f32, glide_s: f32) {
        self.drive.set(
            [
                d.slips_hz,
                d.impulse,
                d.noise_gain,
                d.band_hz,
                d.body_pitch.log2(),
                tension.clamp(0., 1.),
            ],
            (self.fs * glide_s) as u32,
        );
    }

    /// Scales every frequency.
    pub fn set_pitch(&mut self, ratio: f32) {
        self.pitch = ratio;
    }

    pub fn render(&mut self, out: &mut [f32]) {
        for sample in out {
            let [rate, impulse, gain, hz, pitch_log, tension] = self.drive.next();
            if self.control == 0 {
                let pitch = self.pitch * pitch_log.exp2();
                if self.tuned != pitch {
                    self.bank.tune(pitch);
                    self.tuned = pitch;
                }
                self.bank.flush();
                self.band.flush();
                flush([&mut self.lp, &mut self.dc]);
                self.band.tune(self.fs, hz * self.pitch, 1. + 3. * tension);
            }
            self.control = (self.control + 1) & 15;
            // Perturb the distance between surface asperities. Tight fibres
            // slip in more regular groups than a rough plank.
            self.phase += rate * self.pitch * self.jitter / self.fs;
            let strike = if self.phase >= 1. {
                self.phase -= self.phase.floor();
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
            *sample = clean(0.8 * squash(1.3 * ac));
        }
    }
}
