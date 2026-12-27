use crate::{
    MAX_MODES, Material, ModalTrigger, Mode, PRESET_MODES, Partial, Pole, StepPlan,
    SurfaceModifier, dsp::*, fluid::Drops,
};
use core::f32::consts::{PI, TAU};
float_math!();

/// Supply up to sixteen modes, or truncate the slice for a diagnostic patch.
/// No borrow survives trigger_patch.
#[derive(Clone, Copy, Debug)]
pub struct ModalPatch<'a> {
    pub modes: &'a [Mode],
    pub size_scale: f32,
    pub damping_scale: f32,
    pub brightness: f32,
    /// Mass at which the mode frequencies hold.
    pub mass_kg: f32,
    /// Contact time at medium speed. 0 derives it from the hardness.
    pub contact_ms: f32,
    /// Level of the contact noise and of the modes, 1 for the presets.
    pub noise: f32,
    pub body: f32,
    /// Gain of this hit. The modes that still ring keep theirs.
    pub gain: f32,
}

impl ModalPatch<'static> {
    pub fn preset(material: Material) -> Self {
        Self {
            modes: &material.preset().modes,
            size_scale: 1.0,
            damping_scale: 1.0,
            brightness: 1.0,
            mass_kg: material.preset().reference_mass_kg,
            contact_ms: 0.0,
            noise: 1.0,
            body: 1.0,
            gain: 1.0,
        }
    }
}

// Two eight-wide banks keep the common preset path independent of the
// extended bank. Separate state arrays let the compiler vectorize rotations.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Bank {
    turns: [f32; 8],
    decay: [f32; 8],
    c: [f32; 8],
    s: [f32; 8],
    g: [f32; 8],
    u: [f32; 8],
    z: [f32; 8],
}

impl Bank {
    /// Takes over the modes that have a gain. The others get no more input and ring on.
    pub fn load(&mut self, partials: &[Partial; 8], gain: f32) {
        for (i, partial) in partials.iter().enumerate() {
            self.g[i] = clean(partial.gain * gain);
            if partial.gain != 0.0 {
                self.turns[i] = partial.turns;
                self.decay[i] = partial.decay;
            }
        }
    }

    /// Takes over the modes of `other` and keeps ringing.
    pub fn adopt(&mut self, other: &Self) {
        *self = Self {
            u: self.u,
            z: self.z,
            ..*other
        };
    }

    fn partial(&self, i: usize) -> Partial {
        Partial {
            turns: self.turns[i & 7],
            decay: self.decay[i & 7],
            gain: 1.0,
        }
    }

    /// Computes the poles for a pitch ratio.
    pub fn tune(&mut self, ratio: f32) {
        for i in 0..8 {
            let Pole { re, im, .. } = self.partial(i).pole(ratio);
            (self.c[i], self.s[i]) = (re, im);
        }
    }

    #[inline(always)]
    pub fn tick(&mut self, x: f32) -> f32 {
        for i in 0..8 {
            let u = self.u[i];
            let z = self.z[i];
            self.u[i] = self.c[i] * u - self.s[i] * z + self.g[i] * x;
            self.z[i] = self.s[i] * u + self.c[i] * z;
        }
        let z = self.z;
        ((z[0] + z[4]) + (z[2] + z[6])) + ((z[1] + z[5]) + (z[3] + z[7]))
    }

    /// Adds the response to `drive`.
    fn add(&mut self, drive: &[f32; BLOCK], out: &mut [f32]) {
        let mut bank = *self;
        for (y, x) in out.iter_mut().zip(drive) {
            *y += bank.tick(*x);
        }
        *self = bank;
        self.flush();
    }

    /// Takes out what has decayed to nothing, which some processors are slow to work with.
    pub fn flush(&mut self) {
        for x in self.u.iter_mut().chain(&mut self.z) {
            *x = clean(*x);
        }
    }

    fn energy(&self) -> f32 {
        self.u.iter().zip(self.z).map(|(u, z)| u * u + z * z).sum()
    }

    /// The state `frames` samples on. The input is `drive * pole^k` at sample k = 1, 2, ...
    fn skip(&mut self, ratio: f32, frames: u32, drive: f32, pole: f32) {
        let faded = pole.powf(frames as f32);
        for i in 0..8 {
            let partial = self.partial(i);
            let turns = f64::from(partial.turns * ratio) * f64::from(frames);
            let Pole { re, im, .. } = partial.pole(ratio);
            let radius = if re == 0.0 && im == 0.0 {
                0.0
            } else {
                (partial.decay * frames as f32).exp()
            };
            let (sin, cos) = ((turns.fract() * core::f64::consts::TAU) as f32).sin_cos();
            let (c, s) = (radius * cos, radius * sin);
            // The input is a pole of its own, so the driven part is a geometric series.
            let gain = self.g[i] * drive * pole;
            let (x, y) = (re - pole, im);
            let scale = gain / (x * x + y * y).max(1e-12);
            let (u, z) = (self.u[i], self.z[i]);
            self.u[i] = clean(c * u - s * z + scale * ((c - faded) * x + s * y));
            self.z[i] = clean(s * u + c * z + scale * (s * x - (c - faded) * y));
        }
    }
}

#[derive(Clone, Copy, Debug)]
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
                self.drops.restart(seed);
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

    fn skip(&mut self, frames: u32) {
        self.drops.skip(frames);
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
#[derive(Clone, Copy, Debug)]
pub struct ModalVoice {
    fs: f32,
    banks: [Bank; 2],
    extended: bool,
    active: bool,
    age: u32,
    end: u32,
    release: u32,
    /// The attack is over at this age.
    settled: u32,
    pitch: f32,
    layers: [f32; 3],
    /// Loudest hit since the last silence, at least 1. Scales the soft limit.
    loud: f32,
    contact: f32,
    lp: f32,
    pulse: f32,
    noise: Noise,
    transient: Band,
    transient_hz: f32,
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
            settled: (0.060 * fs) as u32,
            pitch: 1.,
            layers: [0.; 3],
            loud: 1.,
            contact: 0.,
            lp: 0.,
            pulse: 0.,
            noise: Noise(1),
            transient: Band::default(),
            transient_hz: 0.,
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

    /// Samples until the voice is silent, unless it is hit again. It may be over earlier.
    pub fn remaining(&self) -> u32 {
        if self.active {
            self.end.saturating_sub(self.age)
        } else {
            0
        }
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
            || !(0.1..=20.).contains(&patch.damping_scale)
            || !(0.0..=4.).contains(&patch.brightness)
            || !(1e-6..=1e6).contains(&patch.mass_kg)
            || !(0.0..=100.).contains(&patch.contact_ms)
            || !(0.0..=8.).contains(&patch.noise)
            || !(0.0..=16.).contains(&patch.body)
            || !(0.0..=16.).contains(&patch.gain)
            || patch.modes.iter().any(|m| {
                !(1.0..=96_000.).contains(&m.hz)
                    || !(0.0..=16.0).contains(&m.gain)
                    || !(0.001..=60.).contains(&m.t60_s)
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
        let mut partials = [[Partial::default(); PRESET_MODES]; 2];
        let (contact, layers) = hit.prepare(self.fs as u32, patch, partials.as_flattened_mut())?;
        let layers = [
            layers[0] * patch.gain,
            layers[1] * patch.gain * patch.body,
            layers[2] * patch.gain,
        ];
        if layers == [0.0; 3] {
            return Some(());
        }
        if !self.active {
            self.banks = Default::default();
            self.lp = 0.;
            self.thud = 0.;
            self.pulse = 0.;
            self.loud = 1.;
            self.extended = false;
        }
        let gains = partials.as_flattened().iter().map(|p| p.gain);
        let norm = gains.sum::<f32>().max(1.);
        for (bank, partials) in self.banks.iter_mut().zip(&partials) {
            bank.load(partials, layers[1] / norm);
            bank.tune(self.pitch);
        }
        self.extended |= patch.modes.len() > PRESET_MODES;
        self.layers = layers;
        self.loud = self.loud.max(patch.gain);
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
        self.transient_hz = (center + 4200. * brightness) * pitch;
        self.transient
            .tune(self.fs, self.transient_hz * self.pitch, 0.78);
        self.noise_amp = level * (0.36 + 1.15 * brightness) * patch.noise;
        self.noise_decay = 0.001_f32.powf(1. / (duration * self.fs));
        self.thud_gain = thud_gain;
        let longest = patch
            .modes
            .iter()
            .zip(partials.as_flattened())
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

    /// Scales every frequency of the body, for the Doppler effect and pitch changes.
    pub fn set_pitch(&mut self, ratio: f32) {
        if (ratio - self.pitch).abs() <= 1e-5 * self.pitch {
            return;
        }
        self.pitch = ratio;
        if self.active {
            self.banks.iter_mut().for_each(|bank| bank.tune(ratio));
            self.texture.drops.set_pitch(ratio);
            if self.age < self.settled {
                self.transient
                    .tune(self.fs, self.transient_hz * ratio, 0.78);
            }
        }
    }

    /// Lets time pass without rendering it. The modes are then where rendering would have
    /// brought them, whatever the number of samples, which costs as much as a few of them.
    pub fn skip(&mut self, frames: u64) {
        if !self.active || frames == 0 {
            return;
        }
        if frames >= u64::from(self.remaining()) {
            self.active = false;
            return;
        }
        let frames = frames as u32;
        let from = self.age as f32 / self.fs;
        self.age += frames;
        let to = self.age as f32 / self.fs;
        // The low-pass of the contact holds this much, counted as if its first sample were next.
        let pole = self.contact.max(1e-6);
        let drive = self.lp + self.pulse * (1. - pole) / pole;
        self.pulse = 0.;
        self.lp = clean(drive * pole.powf(frames as f32));
        for bank in &mut self.banks {
            bank.skip(self.pitch, frames, drive, pole);
        }
        self.noise_amp *= self.noise_decay.powf(frames as f32);
        self.transient.rest();
        self.thud = 0.;
        let sweep = 580. / 105. * ((-from * 105.).exp() - (-to * 105.).exp());
        self.phase += TAU * (200. * (to - from) + sweep);
        self.texture.skip(frames);
    }

    fn onset(&mut self, age: u32, contact: f32) -> f32 {
        let noise = self.transient.tick(self.noise.white()) * self.noise_amp;
        self.noise_amp *= self.noise_decay;
        let t = age as f32 / self.fs;
        let mut x = noise * (t * 4000.).min(1.);
        if self.palm {
            // A hand lands in stages as the palm, pad and fingers make
            // contact. A second short burst avoids a single pitched tick.
            let pad = (1. - ((t - 0.0065) * 380.).abs()).max(0.);
            let fingers = (1. - ((t - 0.014) * 255.).abs()).max(0.);
            x *= 0.84 + 1.15 * pad + 1.6 * fingers;
        }
        if self.suction {
            self.phase += TAU * self.pitch * (200. + 580. * (-t * 105.).exp()) / self.fs;
            x += 0.88 * self.phase.sin() * (-t * 110.).exp() * (t * 1000.).min(1.);
        }
        x += 1.6 * contact * (t * 8000.).min(1.);
        if self.thud_gain != 1. {
            x += (self.thud_gain - 1.) * low(&mut self.thud, x, self.thud_pole);
        }
        squash(x) * self.layers[0]
    }

    /// Overwrite with mono PCM. The sleep test uses complex energy rather
    /// than a zero crossing of the summed pressure signal.
    pub fn render(&mut self, out: &mut [f32]) {
        let mut rest = out;
        while self.active && !rest.is_empty() {
            // Blocks end where the age is a multiple of their length, however the caller splits
            // time.
            let most = BLOCK - self.age as usize % BLOCK;
            let count = most.min(self.remaining() as usize).min(rest.len());
            let Some((block, tail)) = rest.split_at_mut_checked(count) else {
                return;
            };
            self.block(block);
            rest = tail;
        }
        rest.fill(0.);
    }

    fn block(&mut self, out: &mut [f32]) {
        let mut drive = [0f32; BLOCK];
        if self.pulse != 0. || self.lp != 0. {
            for x in drive.iter_mut().take(out.len()) {
                *x = low(&mut self.lp, self.pulse, self.contact);
                self.pulse = 0.;
            }
            if self.lp.abs() < 1e-12 {
                self.lp = 0.;
            }
        }
        out.fill(0.);
        let [first, second] = &mut self.banks;
        first.add(&drive, out);
        if self.extended {
            second.add(&drive, out);
        }
        if self.age < self.settled {
            for ((age, y), x) in (self.age..self.settled).zip(out.iter_mut()).zip(&drive) {
                *y += self.onset(age, *x);
            }
            self.transient.flush();
            flush([&mut self.thud, &mut self.noise_amp]);
        }
        if self.age < self.texture.end {
            for (age, y) in (self.age..self.texture.end).zip(out.iter_mut()) {
                *y += self.texture.tick(age, &mut self.noise) * self.layers[2];
            }
            self.texture.grain.flush();
        }
        let left = self.remaining();
        if left < self.release + out.len() as u32 {
            for (y, left) in out.iter_mut().zip((0..=left).rev()) {
                *y *= (left as f32 / self.release as f32).min(1.);
            }
        }
        bound(self.loud, out);
        self.age += out.len() as u32;
        self.active = self.age < self.end;
        if (self.age as usize).is_multiple_of(BLOCK)
            && self.age >= self.settled.max(self.texture.end)
            && self.remaining() > self.release
            && self.banks.iter().map(Bank::energy).sum::<f32>() < 1e-9
        {
            self.end = self.age + self.release;
        }
    }
}
