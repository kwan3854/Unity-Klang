use crate::{
    MAX_MODES, Material, ModalTrigger, Mode, Pole, StepPlan, SurfaceModifier, dsp::*, fluid::Drops,
};
use std::f32::consts::{PI, TAU};

/// Supply up to sixteen modes, or truncate the slice for a diagnostic patch.
/// No borrow survives trigger_patch.
#[derive(Clone, Copy, Debug)]
pub struct ModalPatch<'a> {
    pub modes: &'a [Mode],
    pub size_scale: f32,
    pub damping_scale: f32,
    pub brightness: f32,
}

impl ModalPatch<'static> {
    pub fn preset(material: Material) -> Self {
        Self {
            modes: &material.preset().modes,
            size_scale: 1.0,
            damping_scale: 1.0,
            brightness: 1.0,
        }
    }
}

// Two eight-wide banks keep the common preset path independent of the
// extended bank. Separate state arrays let the compiler vectorize rotations.
#[derive(Default, Debug)]
pub(crate) struct Bank {
    c: [f32; 8],
    s: [f32; 8],
    g: [f32; 8],
    u: [f32; 8],
    z: [f32; 8],
}

impl Bank {
    pub fn tune(&mut self, poles: &[Pole], gain: f32) {
        for i in 0..8 {
            let p = poles.get(i).copied().unwrap_or_default();
            self.c[i] = p.re;
            self.s[i] = p.im;
            self.g[i] = clean(p.gain * gain);
            if p.gain == 0.0 {
                self.u[i] = 0.0;
                self.z[i] = 0.0;
            }
        }
    }

    #[inline(always)]
    pub fn tick(&mut self, x: f32) -> f32 {
        for i in 0..8 {
            let u = self.u[i];
            let z = self.z[i];
            self.u[i] = clean(self.c[i] * u - self.s[i] * z + self.g[i] * x);
            self.z[i] = clean(self.s[i] * u + self.c[i] * z);
        }
        let z = self.z;
        ((z[0] + z[4]) + (z[2] + z[6])) + ((z[1] + z[5]) + (z[3] + z[7]))
    }

    fn energy(&self) -> f32 {
        self.u.iter().zip(self.z).map(|(u, z)| u * u + z * z).sum()
    }
}

#[derive(Debug)]
struct Texture {
    modifier: SurfaceModifier,
    drops: Drops,
    grain: Band,
    starts: [u32; 8],
    window: f32,
    end: u32,
}

impl Texture {
    fn new(fs: f32) -> Self {
        Self {
            modifier: SurfaceModifier::Dry,
            drops: Drops::new(fs, 1),
            grain: Band::default(),
            starts: [0; 8],
            window: 0.020 * fs,
            end: 0,
        }
    }

    fn trigger(&mut self, fs: f32, modifier: SurfaceModifier, seed: u32, noise: &mut Noise) {
        self.modifier = modifier;
        self.end = (0.080 * fs) as u32;
        let hz = match modifier {
            SurfaceModifier::Dry => {
                self.end = 0;
                return;
            }
            SurfaceModifier::Wet => {
                self.drops = Drops::new(fs, seed);
                self.drops.burst(12);
                self.end = (0.162 * fs) as u32;
                return;
            }
            SurfaceModifier::Gravel => 3600.,
            SurfaceModifier::Snow => 620.,
            SurfaceModifier::Grass => 2300.,
            SurfaceModifier::Dust => 950.,
        };
        self.grain = Band::default();
        self.grain.tune(fs, hz, 1.0);
        for (i, t) in self.starts.iter_mut().enumerate() {
            *t = ((i as f32 + 0.5 + 0.5 * noise.white()) * 0.0075 * fs) as u32;
        }
    }

    fn tick(&mut self, age: u32, noise: &mut Noise) -> f32 {
        if self.modifier == SurfaceModifier::Wet {
            return self.drops.tick();
        }
        let mut x = 0.0;
        for t in self.starts {
            let dt = age.wrapping_sub(t) as f32;
            if dt < self.window {
                x += noise.white() * (PI * dt / self.window).sin().powi(2);
            }
        }
        self.grain.tick(x)
    }
}

/// Monophonic contact voice. Retrigger the same object to add a strike to
/// its ringing modes. Use a separate voice for an independent object.
#[derive(Debug)]
pub struct ModalVoice {
    fs: f32,
    banks: [Bank; 2],
    extended: bool,
    active: bool,
    age: u32,
    end: u32,
    release: u32,
    layers: [f32; 3],
    contact: f32,
    lp: f32,
    pulse: f32,
    noise: Noise,
    transient: Band,
    noise_amp: f32,
    noise_decay: f32,
    thud: f32,
    thud_gain: f32,
    thud_pole: f32,
    suction: bool,
    palm: bool,
    phase: f32,
    texture: Texture,
}

impl ModalVoice {
    pub fn new(sample_rate: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        Some(Self {
            fs,
            banks: Default::default(),
            extended: false,
            active: false,
            age: 0,
            end: 0,
            release: (0.005 * fs) as u32,
            layers: [0.; 3],
            contact: 0.,
            lp: 0.,
            pulse: 0.,
            noise: Noise(1),
            transient: Band::default(),
            noise_amp: 0.,
            noise_decay: 0.,
            thud: 0.,
            thud_gain: 1.,
            thud_pole: pole(fs, 180.),
            suction: false,
            palm: false,
            phase: 0.,
            texture: Texture::new(fs),
        })
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn trigger(&mut self, hit: ModalTrigger, seed: u32) -> Option<()> {
        self.trigger_patch(hit, ModalPatch::preset(hit.pair.target), seed)
    }

    pub fn trigger_step(&mut self, step: StepPlan, seed: u32) -> Option<()> {
        if !(0.7..=1.4).contains(&step.transient_pitch) || !(0.0..=2.0).contains(&step.thud_gain) {
            return None;
        }
        self.start(
            step.trigger,
            ModalPatch::preset(step.trigger.pair.target),
            seed,
            step.transient_pitch,
            step.thud_gain,
        )
    }

    pub fn trigger_patch(
        &mut self,
        hit: ModalTrigger,
        patch: ModalPatch<'_>,
        seed: u32,
    ) -> Option<()> {
        if !(1..=MAX_MODES).contains(&patch.modes.len())
            || !(0.05..=20.).contains(&patch.size_scale)
            || !(0.1..=10.).contains(&patch.damping_scale)
            || !(0.0..=4.).contains(&patch.brightness)
            || patch.modes.iter().any(|m| {
                !(1.0..=96_000.).contains(&m.hz)
                    || !(0.0..=1.0).contains(&m.gain)
                    || !(0.001..=12.).contains(&m.t60_s)
            })
        {
            return None;
        }
        self.start(hit, patch, seed, 1., 1.)
    }

    fn start(
        &mut self,
        hit: ModalTrigger,
        patch: ModalPatch<'_>,
        seed: u32,
        pitch: f32,
        thud_gain: f32,
    ) -> Option<()> {
        let mut poles = [Pole::default(); MAX_MODES];
        let (contact, layers) = hit.prepare(self.fs as u32, patch, &mut poles)?;
        if layers[1] == 0.0 {
            return Some(());
        }
        if !self.active {
            self.banks = Default::default();
            self.lp = 0.;
            self.thud = 0.;
        }
        let norm = poles.iter().map(|p| p.gain).sum::<f32>().max(1.);
        for (bank, chunk) in self.banks.iter_mut().zip(poles.as_chunks::<8>().0) {
            bank.tune(chunk, layers[1] / norm);
        }
        self.extended = patch.modes.len() > 8;
        self.layers = layers;
        self.pulse = (self.pulse + 1.).min(2.);
        self.contact = pole(self.fs, 1. / contact);
        self.age = 0;
        self.active = true;
        self.noise = Noise(seed.max(1));
        self.texture
            .trigger(self.fs, hit.pair.modifier, seed, &mut self.noise);
        self.suction =
            hit.pair.striker == Material::Rubber && hit.pair.target == Material::ClaySkinSlap;
        self.phase = 0.;
        let skin = hit.pair.target == Material::ClaySkinSlap;
        self.palm = skin && !self.suction;
        let (center, level, duration) = if self.suction {
            (880., 0.18, 0.021)
        } else if skin {
            (1650., 2.10, 0.062)
        } else if matches!(
            hit.pair.target,
            Material::EnamelPot | Material::ThinTin | Material::HeavySteel
        ) {
            (3100., 0.84, 0.026)
        } else {
            (1800., 0.62, 0.016)
        };
        let brightness = (0.0001 / contact).sqrt();
        self.transient = Band::default();
        self.transient
            .tune(self.fs, (center + 4200. * brightness) * pitch, 0.78);
        self.noise_amp = level * (0.36 + 1.15 * brightness);
        self.noise_decay = 0.001_f32.powf(1. / (duration * self.fs));
        self.thud_gain = thud_gain;
        let longest = patch
            .modes
            .iter()
            .zip(poles)
            .filter(|(_, p)| p.gain != 0.)
            .map(|(m, _)| m.t60_s)
            .fold(0.0, f32::max);
        let decay = longest * (1. - 0.35 * hit.wetness.clamp(0., 1.)) / patch.damping_scale;
        self.end = self
            .texture
            .end
            .max((1.5 * decay.max(0.04) * self.fs) as u32)
            + self.release;
        Some(())
    }

    fn onset(&mut self) -> f32 {
        let noise = self.transient.tick(self.noise.white()) * self.noise_amp;
        self.noise_amp *= self.noise_decay;
        let t = self.age as f32 / self.fs;
        let mut x = noise * (t * 4000.).min(1.);
        if self.palm {
            // A hand lands in stages as the palm, pad and fingers make
            // contact. A second short burst avoids a single pitched tick.
            let pad = (1. - ((t - 0.0065) * 380.).abs()).max(0.);
            let fingers = (1. - ((t - 0.014) * 255.).abs()).max(0.);
            x *= 0.84 + 1.15 * pad + 1.6 * fingers;
        }
        if self.suction {
            self.phase += TAU * (200. + 580. * (-t * 105.).exp()) / self.fs;
            x += 0.88 * self.phase.sin() * (-t * 110.).exp() * (t * 1000.).min(1.);
        }
        x += 1.6 * self.lp * (t * 8000.).min(1.);
        x += (self.thud_gain - 1.) * low(&mut self.thud, x, self.thud_pole);
        x.tanh() * self.layers[0]
    }

    /// Overwrite with mono PCM. The sleep test uses complex energy rather
    /// than a zero crossing of the summed pressure signal.
    pub fn render(&mut self, out: &mut [f32]) {
        let onset_end = (self.fs * 0.060) as u32;
        for i in 0..out.len() {
            if !self.active {
                out[i..].fill(0.);
                break;
            }
            let x = low(&mut self.lp, self.pulse, self.contact);
            self.pulse = 0.;
            let mut y = self.banks[0].tick(x);
            if self.extended {
                y += self.banks[1].tick(x);
            }
            if self.age < onset_end {
                y += self.onset();
            }
            if self.age < self.texture.end {
                y += self.texture.tick(self.age, &mut self.noise) * self.layers[2];
            }
            let left = self.end - self.age;
            if left <= self.release {
                y *= left as f32 / self.release as f32;
            } else if self.age.is_multiple_of(64)
                && self.age >= onset_end.max(self.texture.end)
                && self.banks[0].energy() + self.banks[1].energy() < 1e-9
            {
                self.end = self.age + self.release;
            }
            out[i] = bounded(y);
            self.age += 1;
            self.active = self.age < self.end;
        }
    }
}
