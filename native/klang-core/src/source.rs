//! Procedural voice sources (SPEC 02 sections 1 and 2).
//!
//! These are compact reference renderers, driven by the control functions of `klang-synth`. The voice
//! pool only uses `start`, `strike`, `render`, `skip` and `level`, so `klang_synth::ModalVoice`,
//! `ContinuousFrictionSynth`, `FluidWindSynth` and `FormantGibberishSynth` can take their place
//! behind the same calls.

use crate::abi::*;
use crate::delay::parabolic_sine;
use crate::dsp::{Svf, SvfCoefficients, SvfKind};
use crate::rt::{ANTI_DENORMAL, Block, QUANTUM, Rng, at, limit};
use core::f32::consts::{PI, TAU};
use klang_synth::{
    Emotion, FlowKind, FlowParams, FrictionParams, GibberishParams, MATERIALS, Reaction,
};

const MODES: usize = KLANG_MAX_MODES as usize;

/// A modal body.
#[derive(Clone, Copy, Debug)]
pub struct Patch {
    count: usize,
    hz: [f32; MODES],
    gain: [f32; MODES],
    t60: [f32; MODES],
    /// Contact time at medium speed; 0 derives it from the hardness.
    contact_ms: f32,
    noise: f32,
    mass: f32,
    body: f32,
    hardness: f32,
}

impl Patch {
    /// Built-in patch of a material.
    pub fn preset(material: u32) -> Option<Self> {
        let preset = MATERIALS.get(material as usize)?;
        let mut patch = Self {
            count: preset.modes.len(),
            hz: [0.0; MODES],
            gain: [0.0; MODES],
            t60: [0.0; MODES],
            contact_ms: 0.0,
            noise: 0.0,
            mass: preset.reference_mass_kg,
            body: 1.0,
            hardness: preset.hardness,
        };
        let slots = patch.hz.iter_mut().zip(&mut patch.gain).zip(&mut patch.t60);
        for (((hz, gain), t60), mode) in slots.zip(&preset.modes) {
            (*hz, *gain, *t60) = (mode.hz, mode.gain, mode.t60_s);
        }
        Some(patch)
    }

    pub fn from_desc(desc: &KlangSynthPatchDesc) -> Result<Self, KlangStatus> {
        if desc.struct_size as usize != size_of::<KlangSynthPatchDesc>() {
            return Err(KlangStatus::AbiMismatch);
        }
        let count = desc.mode_count as usize;
        let base = Self::preset(desc.base_material).ok_or(KlangStatus::InvalidArgument)?;
        let modes = desc.freq_hz.iter().zip(&desc.gain).zip(&desc.t60_s);
        let valid = (1..=MODES).contains(&count)
            && desc.reserved == 0
            && modes.take(count).all(|((hz, gain), t60)| {
                (10.0..=96_000.0).contains(hz)
                    && (0.0..=16.0).contains(gain)
                    && (0.001..=60.0).contains(t60)
            })
            && (0.0..=100.0).contains(&desc.contact_ms)
            && (0.0..=4.0).contains(&desc.noise_gain)
            && desc.reference_mass_kg > 0.0
            && desc.reference_mass_kg <= 1e6
            && (0.0..=16.0).contains(&desc.body_gain);
        if !valid {
            return Err(KlangStatus::InvalidArgument);
        }
        Ok(Self {
            count,
            hz: desc.freq_hz,
            gain: desc.gain,
            t60: desc.t60_s,
            contact_ms: desc.contact_ms,
            noise: desc.noise_gain,
            mass: desc.reference_mass_kg,
            body: desc.body_gain,
            hardness: base.hardness,
        })
    }

    fn longest(&self) -> f32 {
        let modes = self.t60.iter().take(self.count);
        modes.fold(0f32, |longest, t60| longest.max(*t60))
    }
}

/// Ranges the header states, and generous ones where it states none: [`Modal::strike`] bounds what
/// it uses.
pub fn valid_trigger(t: &KlangModalTrigger) -> bool {
    let unit = |x: f32| (0.0..=1.0).contains(&x);
    let scale = |x: f32| x > 0.0 && x <= 1_000.0;
    t.striker_material < KLANG_MATERIAL_COUNT
        && t.target_material < KLANG_MATERIAL_COUNT
        && t.surface_modifier < 6
        && t.max_modes <= KLANG_MAX_MODES
        && (0.0..=1e6).contains(&t.velocity_mps)
        && t.mass_kg > 0.0
        && t.mass_kg <= 1e6
        && unit(t.hardness)
        && unit(t.strike_position)
        && scale(t.size_scale)
        && scale(t.damping_scale)
        && (0.0..=1_000.0).contains(&t.brightness)
        && unit(t.wetness)
        && (0.0..=1_000.0).contains(&t.gain)
}

pub fn valid_continuous(p: &KlangContinuousSynthParams) -> bool {
    let unit = |x: f32| (0.0..=1.0).contains(&x);
    p.model <= KLANG_CONTINUOUS_GIBBERISH
        && p.body_material < KLANG_MATERIAL_COUNT
        && p.surface_material < KLANG_MATERIAL_COUNT
        && p.flags == 0
        && (-1e6..=1e6).contains(&p.slide_speed_mps)
        && (0.0..=1e6).contains(&p.normal_force_n)
        && unit(p.roughness)
        && unit(p.tension)
        && (0.0..=1e6).contains(&p.flow_rate_lps)
        && (0.0..=1e6).contains(&p.splash_litres)
        && (0.0..=1e6).contains(&p.nozzle_pressure_kpa)
        && unit(p.turbulence)
        && (0.0..=20_000.0).contains(&p.pitch_hz)
        && (0.0..=100.0).contains(&p.syllable_rate_hz)
        && (0.0..=16.0).contains(&p.formant_shift)
        && unit(p.breathiness)
        && p.phrase <= 2
        && p.emotion <= 2
        && (0.0..=1e6).contains(&p.smoothing_ms)
        && (0.0..=1_000.0).contains(&p.gain)
}

/// Highest gain of a single hit (+24 dB).
const LOUDEST: f32 = 16.0;

/// Loudness to expect from a hit, for the voice score before anything was measured.
pub fn strike_level(trigger: &KlangModalTrigger) -> f32 {
    0.2 * (trigger.velocity_mps / 6.0).min(1.0).sqrt() * trigger.gain.min(LOUDEST)
}

/// Modal bank with its exciter.
#[derive(Clone, Copy, Debug)]
pub struct Modal {
    /// Mode frequency in turns per sample and decay in nepers per sample.
    turns: [f32; MODES],
    decay: [f32; MODES],
    cos: [f32; MODES],
    sin: [f32; MODES],
    gain: [f32; MODES],
    u: [f32; MODES],
    z: [f32; MODES],
    ratio: f32,
    body: f32,
    click: f32,
    /// Pole and state of the contact low-pass, and the impulse waiting to enter it.
    contact: f32,
    x: f32,
    kick: f32,
    /// Noise burst of the surface.
    burst: f32,
    burst_decay: f32,
    band: Svf,
    band_target: SvfCoefficients,
    rng: Rng,
    /// Nothing is audible from this sample on.
    pub ends: u64,
}

impl Modal {
    pub fn new() -> Self {
        Self {
            turns: [0.0; MODES],
            decay: [0.0; MODES],
            cos: [0.0; MODES],
            sin: [0.0; MODES],
            gain: [0.0; MODES],
            u: [0.0; MODES],
            z: [0.0; MODES],
            ratio: 1.0,
            body: 0.0,
            click: 0.0,
            contact: 0.0,
            x: 0.0,
            kick: 0.0,
            burst: 0.0,
            burst_decay: 0.0,
            band: Svf::new(SvfCoefficients::THROUGH),
            band_target: SvfCoefficients::THROUGH,
            rng: Rng::new(1),
            ends: 0,
        }
    }

    /// Hits the body at sample `now`. It keeps the energy it has.
    pub fn strike(&mut self, patch: &Patch, hit: &KlangModalTrigger, sample_rate: f32, now: u64) {
        let speed = limit(hit.velocity_mps / 6.0, 0.0, 1.0).sqrt();
        let wet = hit.wetness;
        let hard = (hit.hardness * patch.hardness).sqrt();
        let bright = (0.25 + 0.75 * speed) * hard * (1.0 - 0.3 * wet) * hit.brightness;
        let bright = limit(bright, 0.0, 1.0);
        let contact_s = if patch.contact_ms > 0.0 {
            patch.contact_ms * 0.001 * (1.0 - 2.0 * speed).exp2()
        } else {
            0.0001 * 80f32.powf(1.0 - bright)
        };
        let corner = (1.0 / contact_s.max(1e-6)).min(0.45 * sample_rate);
        self.contact = (-TAU * corner / sample_rate).exp();

        let mass = limit(hit.mass_kg, 0.01, 1_000.0);
        let pitch =
            limit((patch.mass / mass).cbrt(), 0.25, 4.0) / limit(hit.size_scale, 0.05, 20.0);
        let count = match hit.max_modes as usize {
            0 => patch.count,
            most => patch.count.min(most),
        };
        let ring = (1.0 - 0.35 * wet) / limit(hit.damping_scale, 0.1, 20.0);
        let force = speed * hit.gain.min(LOUDEST);
        let slope = 0.25 + 0.75 * bright;
        let mut total = 0f32;
        for index in 0..MODES {
            let turns = at(&patch.hz, index) * pitch / sample_rate;
            let used = index < count && turns < 0.45;
            let shape = 0.15 + 0.85 * (PI * (index + 1) as f32 * hit.strike_position).sin().abs();
            let tilt = slope.powf(index as f32 / count.saturating_sub(1).max(1) as f32);
            let gain = if used {
                at(&patch.gain, index) * shape * tilt
            } else {
                0.0
            };
            total += gain;
            let t60 = (at(&patch.t60, index) * ring).max(0.001);
            let slots = (
                self.turns.get_mut(index),
                self.decay.get_mut(index),
                self.gain.get_mut(index),
            );
            if let (Some(t), Some(d), Some(g)) = slots
                && (used || *g == 0.0)
            {
                *t = turns;
                *d = 0.001f32.ln() / (t60 * sample_rate);
                *g = gain;
            }
        }
        self.body = 0.35 * patch.body / total.max(1.0);
        self.click = 0.20 + 0.13 * hard;
        self.kick += force;
        let (overlay, hz, ms) = match hit.surface_modifier {
            0 => (0.0, 2_000.0, 30.0),
            1 => (0.32 * wet, 1_400.0, 90.0),
            2 => (0.26, 3_600.0, 60.0),
            3 => (0.21, 620.0, 80.0),
            4 => (0.17, 2_300.0, 70.0),
            _ => (0.11, 950.0, 50.0),
        };
        self.burst += (overlay + 0.35 * patch.noise) * force;
        self.burst_decay = 0.001f32.powf(1.0 / (ms * 0.001 * sample_rate));
        self.band_target = SvfCoefficients::new(SvfKind::BandPass, hz, 0.0, 1.0, sample_rate);
        self.rng = Rng::new(hit.seed ^ self.rng.next_u32());
        self.tune(self.ratio);
        let longest = (patch.longest() * ring).max(0.1);
        self.ends = now + (1.5 * longest * sample_rate) as u64;
    }

    /// Recomputes the poles for a pitch ratio.
    fn tune(&mut self, ratio: f32) {
        self.ratio = ratio;
        let poles = self.cos.iter_mut().zip(&mut self.sin);
        for (((cos, sin), turns), decay) in poles.zip(&self.turns).zip(&self.decay) {
            let turns = turns * ratio;
            let radius = if turns < 0.45 { decay.exp() } else { 0.0 };
            let (s, c) = (TAU * turns).sin_cos();
            (*cos, *sin) = (radius * c, radius * s);
        }
    }

    #[inline(always)]
    fn tick(&mut self, drive: f32) -> f32 {
        let mut sum = 0f32;
        for index in 0..MODES {
            let (u, z) = (self.u[index], self.z[index]);
            self.u[index] = self.cos[index] * u - self.sin[index] * z + self.gain[index] * drive;
            self.z[index] = self.sin[index] * u + self.cos[index] * z + ANTI_DENORMAL;
            sum += self.z[index];
        }
        sum
    }

    /// Overwrites `out`, at most one quantum. `ratio` scales the pitch.
    pub fn render(&mut self, ratio: f32, out: &mut [f32]) {
        if (ratio - self.ratio).abs() > 1e-4 * self.ratio {
            self.tune(ratio);
        }
        let mut noise = [0f32; QUANTUM];
        if self.burst > 1e-6 {
            for x in noise.iter_mut().take(out.len()) {
                *x = self.rng.bipolar() * self.burst;
                self.burst *= self.burst_decay;
            }
            self.band.process(self.band_target, &mut noise);
        }
        for (y, noise) in out.iter_mut().zip(&noise) {
            self.x = self.contact * self.x + (1.0 - self.contact) * self.kick;
            self.kick = 0.0;
            *y = self.tick(self.x) * self.body + self.x * self.click + noise;
        }
    }

    /// Lets `frames` samples pass in closed form.
    pub fn skip(&mut self, frames: u64) {
        // Whatever still waited to enter the body has entered by now.
        let kick = core::mem::take(&mut self.kick);
        self.x = 0.0;
        let states = self.u.iter_mut().zip(&mut self.z).zip(&self.gain);
        for (((u, z), gain), (turns, decay)) in states.zip(self.turns.iter().zip(&self.decay)) {
            let start = *u + gain * kick;
            let turns = f64::from(turns * self.ratio) * frames as f64;
            let radius = if frames == 0 || turns < 0.45 * frames as f64 {
                (decay * frames as f32).exp()
            } else {
                0.0
            };
            let (sin, cos) = ((turns.fract() * core::f64::consts::TAU) as f32).sin_cos();
            (*u, *z) = (
                radius * (cos * start - sin * *z),
                radius * (sin * start + cos * *z),
            );
        }
        self.burst *= self.burst_decay.powf(frames as f32);
    }
}

impl Default for Modal {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Bubble {
    /// Turns so far and per sample.
    phase: f32,
    speed: f32,
    level: f32,
}

const BUBBLES: usize = 16;
const PINK: usize = 6;

/// Control values of the continuous models after smoothing.
#[derive(Clone, Copy, Debug, Default)]
struct Drive {
    gain: f32,
    /// Slips, bubbles or the glottis.
    pulse_hz: f32,
    pulse: f32,
    noise: f32,
    band_hz: f32,
    /// Friction: Q of the noise band. Flow: share of pink noise.
    shape: f32,
    pitch: f32,
}

impl Drive {
    fn of(p: &KlangContinuousSynthParams) -> Self {
        match p.model {
            KLANG_CONTINUOUS_FRICTION | KLANG_CONTINUOUS_ROPE_CREAK => {
                let drive = FrictionParams {
                    slide_speed_mps: p.slide_speed_mps,
                    normal_force_n: p.normal_force_n,
                    roughness: p.roughness,
                    tension: p.tension,
                }
                .drive();
                let rope = p.model == KLANG_CONTINUOUS_ROPE_CREAK;
                drive.map_or_else(Self::default, |drive| Self {
                    gain: p.gain,
                    // A rope sticks for longer and gives less hiss.
                    pulse_hz: drive.slips_hz * if rope { 0.2 } else { 1.0 },
                    pulse: drive.impulse,
                    noise: drive.noise_gain * if rope { 0.4 } else { 1.0 },
                    band_hz: drive.band_hz,
                    shape: 1.0 + 3.0 * p.tension,
                    pitch: drive.body_pitch,
                })
            }
            KLANG_CONTINUOUS_GIBBERISH => Self {
                gain: p.gain,
                noise: p.breathiness,
                pitch: 1.0,
                ..Self::default()
            },
            model => {
                let drive = FlowParams {
                    kind: match model {
                        KLANG_CONTINUOUS_WATER => FlowKind::Water,
                        KLANG_CONTINUOUS_WIND => FlowKind::Wind,
                        _ => FlowKind::AirJet,
                    },
                    flow_lps: p.flow_rate_lps,
                    splash_litres: p.splash_litres,
                    nozzle_pressure_kpa: p.nozzle_pressure_kpa,
                }
                .drive();
                drive.map_or_else(Self::default, |drive| Self {
                    gain: p.gain,
                    pulse_hz: drive.bubbles_hz,
                    pulse: 0.25,
                    noise: drive.turbulence_gain * (0.5 + p.turbulence),
                    band_hz: drive.band_hz,
                    shape: drive.pink_mix,
                    pitch: 1.0,
                })
            }
        }
    }

    fn approach(&mut self, to: &Self, k: f32) {
        let step = |a: &mut f32, b: f32| *a += (b - *a) * k;
        step(&mut self.gain, to.gain);
        step(&mut self.pulse_hz, to.pulse_hz);
        step(&mut self.pulse, to.pulse);
        step(&mut self.noise, to.noise);
        step(&mut self.band_hz, to.band_hz);
        step(&mut self.shape, to.shape);
        step(&mut self.pitch, to.pitch);
    }
}

/// Loudness to expect from these settings, for the voice score.
pub fn continuous_level(p: &KlangContinuousSynthParams) -> f32 {
    let drive = Drive::of(p);
    let level = match p.model {
        KLANG_CONTINUOUS_GIBBERISH => 0.15,
        _ => {
            let pulses = if drive.pulse_hz > 0.0 {
                drive.pulse
            } else {
                0.0
            };
            0.3 * (pulses + drive.noise) + if p.splash_litres > 0.0 { 0.1 } else { 0.0 }
        }
    };
    level * p.gain
}

fn syllable_rate(params: &KlangContinuousSynthParams) -> f32 {
    if params.syllable_rate_hz > 0.0 {
        params.syllable_rate_hz
    } else {
        4.0
    }
}

/// Friction, creaks, water, wind, air jets and gibberish.
#[derive(Clone, Copy, Debug)]
pub struct Continuous {
    drive: Option<Drive>,
    material: u32,
    splash: f32,
    phase: f32,
    body: Modal,
    band: Svf,
    formants: [Svf; 3],
    brown: f32,
    pink: [f32; PINK],
    blocked: f32,
    bubbles: [Bubble; BUBBLES],
    next_bubble: usize,
    /// Bubbles of a splash still to come.
    splashing: u32,
    age: u64,
    rng: Rng,
    /// Glottal pitch while voiced.
    pub pitch_hz: f32,
    pub finished: bool,
}

impl Continuous {
    pub fn new(seed: u32) -> Self {
        Self {
            drive: None,
            material: u32::MAX,
            splash: 0.0,
            phase: 0.0,
            body: Modal::new(),
            band: Svf::new(SvfCoefficients::THROUGH),
            formants: [Svf::new(SvfCoefficients::THROUGH); 3],
            brown: 0.0,
            pink: [0.0; PINK],
            blocked: 0.0,
            bubbles: [Bubble::default(); BUBBLES],
            next_bubble: 0,
            splashing: 0,
            age: 0,
            rng: Rng::new(seed),
            pitch_hz: 0.0,
            finished: false,
        }
    }

    pub fn skip(&mut self, frames: u64) {
        self.age += frames;
    }

    /// Length of an utterance in seconds, `None` for the models without an end.
    pub fn duration(params: &KlangContinuousSynthParams) -> Option<f32> {
        (params.model == KLANG_CONTINUOUS_GIBBERISH).then(|| {
            let syllables = if params.phrase == 1 { 1.0 } else { 2.0 };
            syllables / limit(syllable_rate(params), 1.0, 12.0)
        })
    }

    /// Writes the samples from `offset` on. The newest `params` win.
    pub fn render(
        &mut self,
        params: &KlangContinuousSynthParams,
        ratio: f32,
        sample_rate: f32,
        out: &mut Block,
        offset: usize,
    ) {
        let target = Drive::of(params);
        let ms = if params.smoothing_ms > 0.0 {
            params.smoothing_ms
        } else {
            10.0
        };
        let k = crate::dsp::t90_coefficient(ms, sample_rate / QUANTUM as f32);
        let from = self.drive.unwrap_or(Drive {
            gain: 0.0,
            ..target
        });
        let mut drive = from;
        drive.approach(&target, k);
        self.drive = Some(drive);
        let Some(audio) = out.get_mut(offset..) else {
            return;
        };
        match params.model {
            KLANG_CONTINUOUS_FRICTION | KLANG_CONTINUOUS_ROPE_CREAK => {
                self.friction(params, &drive, ratio, sample_rate, audio);
            }
            KLANG_CONTINUOUS_GIBBERISH => {
                self.gibberish(params, &drive, ratio, sample_rate, audio);
            }
            _ => self.flow(params, &drive, ratio, sample_rate, audio),
        }
        let step = (drive.gain - from.gain) * (1.0 / QUANTUM as f32);
        for (index, y) in audio.iter_mut().enumerate() {
            *y *= from.gain + step * (index + offset + 1) as f32;
        }
        self.age += audio.len() as u64;
    }

    fn friction(
        &mut self,
        params: &KlangContinuousSynthParams,
        drive: &Drive,
        ratio: f32,
        sample_rate: f32,
        out: &mut [f32],
    ) {
        if self.material != params.body_material {
            self.material = params.body_material;
            if let Some(patch) = Patch::preset(params.body_material) {
                // A silent hit sets the body up; the slips below play it.
                let hit = KlangModalTrigger {
                    velocity_mps: 2.0,
                    mass_kg: patch.mass,
                    hardness: MATERIALS
                        .get(params.surface_material as usize)
                        .map_or(0.5, |surface| surface.hardness),
                    strike_position: 0.37,
                    size_scale: 1.0,
                    damping_scale: 1.0,
                    brightness: 1.0,
                    ..Default::default()
                };
                self.body.strike(&patch, &hit, sample_rate, 0);
            }
        }
        let pitch = drive.pitch * ratio;
        if (pitch - self.body.ratio).abs() > 1e-3 * self.body.ratio {
            self.body.tune(pitch);
        }
        let band = SvfCoefficients::new(
            SvfKind::BandPass,
            drive.band_hz * ratio,
            0.0,
            drive.shape,
            sample_rate,
        );
        let mut noise = [0f32; QUANTUM];
        noise.iter_mut().for_each(|x| *x = self.rng.bipolar());
        self.band.process(band, &mut noise);
        let slip = drive.pulse_hz * ratio / sample_rate;
        // Many slips per ring time pile up in the body.
        let pile = 1.0 / (1.0 + drive.pulse_hz * 0.05).sqrt();
        for (y, noise) in out.iter_mut().zip(&noise) {
            self.phase += slip;
            let mut push = noise * drive.noise;
            if self.phase >= 1.0 {
                self.phase -= self.phase.floor();
                push += drive.pulse * (1.0 + 0.2 * self.rng.bipolar());
            }
            let body = &mut self.body;
            body.x = body.contact * body.x + (1.0 - body.contact) * push;
            let hiss = 0.25 * noise * drive.noise;
            *y = 4.0 * (body.tick(body.x) * body.body * pile + hiss + 0.2 * body.x);
        }
    }

    fn flow(
        &mut self,
        params: &KlangContinuousSynthParams,
        drive: &Drive,
        ratio: f32,
        sample_rate: f32,
        out: &mut [f32],
    ) {
        if params.splash_litres != self.splash {
            self.splash = params.splash_litres;
            let size = limit(params.splash_litres / 8.0, 0.0, 1.0).sqrt();
            if params.model == KLANG_CONTINUOUS_WATER {
                self.splashing = (16.0 * size).ceil() as u32;
            }
        }
        let pole = |hz: f32| (-TAU * hz / sample_rate).exp();
        // Low-passed noise is brought back to the power of the white noise.
        let level = |a: f32| (1.0 - a) * ((1.0 + a) / (1.0 - a).max(1e-6)).sqrt();
        let brown = pole(24.0);
        let bands: [f32; PINK] = core::array::from_fn(|i| pole(32.0 * 3f32.powi(i as i32)));
        let levels = bands.map(|a| level(a) / PINK as f32);
        let brown_level = level(brown);
        let mut noise = [0f32; QUANTUM];
        for x in &mut noise {
            let white = self.rng.bipolar();
            self.brown = brown * self.brown + brown_level * white;
            let mut pink = 0f32;
            for ((state, a), level) in self.pink.iter_mut().zip(&bands).zip(&levels) {
                *state = a * *state + level * white;
                pink += *state;
            }
            *x = self.brown + (pink - self.brown) * drive.shape;
        }
        let band = SvfCoefficients::new(
            SvfKind::BandPass,
            drive.band_hz * ratio,
            0.0,
            0.8,
            sample_rate,
        );
        self.band.process(band, &mut noise);
        let rate = drive.pulse_hz / sample_rate;
        let splash_rate = 200.0 / sample_rate;
        let fade = 0.001f32.powf(1.0 / (0.060 * sample_rate));
        let rise = 1.3f32.powf(1.0 / (0.045 * sample_rate));
        let block = 1.0 - pole(20.0);
        for (y, noise) in out.iter_mut().zip(&noise) {
            self.phase += rate + if self.splashing > 0 { splash_rate } else { 0.0 };
            if self.phase >= 1.0 {
                self.phase -= self.phase.floor();
                self.splashing = self.splashing.saturating_sub(1);
                let hz = 420.0 * (1.5 * (self.rng.bipolar() + 1.0)).exp2() * ratio;
                if let Some(bubble) = self.bubbles.get_mut(self.next_bubble) {
                    *bubble = Bubble {
                        phase: 0.0,
                        speed: (hz / sample_rate).min(0.4),
                        level: drive.pulse * (0.6 + 0.4 * self.rng.bipolar()),
                    };
                }
                self.next_bubble = (self.next_bubble + 1) % BUBBLES;
            }
            let mut sum = noise * drive.noise;
            for bubble in &mut self.bubbles {
                if bubble.level.abs() < 1e-5 {
                    continue;
                }
                bubble.phase += bubble.speed;
                bubble.phase -= bubble.phase.floor();
                bubble.speed = (bubble.speed * rise).min(0.45);
                bubble.level *= fade;
                sum += parabolic_sine(bubble.phase) * bubble.level;
            }
            self.blocked += (sum - self.blocked) * block;
            *y = sum - self.blocked;
        }
    }

    fn gibberish(
        &mut self,
        params: &KlangContinuousSynthParams,
        drive: &Drive,
        ratio: f32,
        sample_rate: f32,
        out: &mut [f32],
    ) {
        let reaction = match params.phrase {
            0 => Reaction::Aha,
            1 => Reaction::Hm,
            _ => Reaction::UhOh,
        };
        let emotion = match params.emotion {
            1 => Emotion::Excited,
            2 => Emotion::Weary,
            _ => Emotion::Neutral,
        };
        let or = |x: f32, default: f32| if x > 0.0 { x } else { default };
        let syllables = syllable_rate(params);
        let frame = GibberishParams {
            reaction,
            base_pitch_hz: or(params.pitch_hz, 180.0),
            syllables_per_s: syllables,
            contour_st: reaction.contour(emotion),
        }
        .frame(self.age as f32 / sample_rate);
        let Some(frame) = frame else { return };
        let length = frame.duration_s * sample_rate;
        if self.age as f32 >= length {
            self.finished = true;
            self.pitch_hz = 0.0;
            return;
        }
        self.pitch_hz = frame.pitch_hz * ratio;
        let step = self.pitch_hz / sample_rate;
        let syllable = sample_rate / limit(syllables, 1.0, 12.0);
        let block = 1.0 - (-TAU * 60.0 / sample_rate).exp();
        let mut voiced = [0f32; QUANTUM];
        for (index, x) in voiced.iter_mut().enumerate().take(out.len()) {
            self.phase += step;
            self.phase -= self.phase.floor();
            let open = if self.phase < 0.55 {
                (PI * self.phase / 0.55).sin()
            } else {
                0.0
            };
            let source = open * open + (self.rng.bipolar() * 0.5 - open * open) * drive.noise;
            self.blocked += (source - self.blocked) * block;
            let into = (self.age as f32 + index as f32) % syllable;
            let attack = limit(into / (0.008 * sample_rate), 0.0, 1.0);
            let release = limit((syllable - into) / (0.018 * sample_rate), 0.0, 1.0);
            let shape = 0.5 - 0.5 * (PI * attack.min(release)).cos();
            *x = (source - self.blocked) * shape;
        }
        out.fill(0.0);
        let shift = or(params.formant_shift, 1.0);
        let gains = [0.9f32, 0.5, 0.25];
        let widths = [90.0f32, 120.0, 180.0];
        for (index, filter) in self.formants.iter_mut().enumerate() {
            let hz = at(&frame.formants_hz, index) * shift;
            let q = hz / at(&widths, index).max(1.0);
            let band = SvfCoefficients::new(SvfKind::BandPass, hz, 0.0, q, sample_rate);
            let mut formant = voiced;
            filter.process(band, &mut formant);
            for (y, x) in out.iter_mut().zip(&formant) {
                *y += x * at(&gains, index);
            }
        }
    }
}

/// Audio state of a procedural source.
#[derive(Clone, Copy, Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "a box would allocate on the audio thread"
)]
pub enum Synth {
    None,
    Modal(Modal),
    Continuous(Continuous),
}

impl Synth {
    /// Catches up with `frames` samples nobody rendered.
    pub fn skip(&mut self, frames: u64) {
        match self {
            Self::None => {}
            Self::Modal(modal) => modal.skip(frames),
            Self::Continuous(continuous) => continuous.skip(frames),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    pub fn hit(material: u32) -> (Patch, KlangModalTrigger) {
        let patch = Patch::preset(material).unwrap();
        let hit = KlangModalTrigger {
            striker_material: KLANG_MATERIAL_WOOD_HARD,
            target_material: material,
            velocity_mps: 3.0,
            mass_kg: patch.mass,
            hardness: 0.78,
            strike_position: 0.37,
            size_scale: 1.0,
            damping_scale: 1.0,
            brightness: 1.0,
            gain: 1.0,
            seed: 7,
            ..Default::default()
        };
        assert!(valid_trigger(&hit));
        (patch, hit)
    }

    fn ring(modal: &mut Modal, quanta: usize) -> Vec<f32> {
        let mut out = Vec::new();
        for _ in 0..quanta {
            let mut block = [0.0; QUANTUM];
            modal.render(1.0, &mut block);
            out.extend(block);
        }
        out
    }

    #[test]
    fn a_pot_rings_at_its_modes_and_clay_does_not() {
        let decay = |material| {
            let (patch, hit) = hit(material);
            let mut modal = Modal::new();
            modal.strike(&patch, &hit, SR, 0);
            let out = ring(&mut modal, 750);
            let level = |x: &[f32]| (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt();
            assert!(out.iter().all(|x| x.is_finite() && x.abs() < 1.0));
            (level(&out[..2_400]), level(&out[24_000..26_400]))
        };
        let (early, late) = decay(KLANG_MATERIAL_ENAMEL_POT);
        println!("pot: {early} -> {late}");
        assert!(early > 0.02 && late > 0.05 * early);
        let (early, late) = decay(KLANG_MATERIAL_CLAY_SKIN_SLAP);
        println!("clay: {early} -> {late}");
        assert!(early > 0.01 && late < 1e-4 * early);
    }

    #[test]
    fn skipping_time_equals_rendering_it() {
        let (patch, hit) = hit(KLANG_MATERIAL_HEAVY_STEEL);
        let mut real = Modal::new();
        real.strike(&patch, &hit, SR, 0);
        ring(&mut real, 10);
        let mut skipped = real;
        ring(&mut real, 300);
        skipped.x = 0.0;
        skipped.skip(300 * 64);
        let (a, b) = (ring(&mut real, 4), ring(&mut skipped, 4));
        let error = a
            .iter()
            .zip(&b)
            .fold(0f32, |e, (a, b)| e.max((a - b).abs()));
        let peak = a.iter().fold(0f32, |p, x| p.max(x.abs()));
        println!("skip error {error} of {peak}");
        assert!(error < 0.01 * peak);
    }

    #[test]
    fn continuous_models_sound_and_fall_silent() {
        for model in 0..=KLANG_CONTINUOUS_GIBBERISH {
            let mut params = KlangContinuousSynthParams {
                model,
                body_material: KLANG_MATERIAL_HOLLOW_PLANK,
                slide_speed_mps: 0.8,
                normal_force_n: 200.0,
                roughness: 0.6,
                tension: 0.4,
                flow_rate_lps: 12.0,
                splash_litres: 2.0,
                nozzle_pressure_kpa: 200.0,
                turbulence: 0.5,
                gain: 1.0,
                ..Default::default()
            };
            assert!(valid_continuous(&params));
            let mut synth = Continuous::new(3);
            let mut run = |params: &KlangContinuousSynthParams, quanta: usize| {
                let mut energy = 0f64;
                let mut peak = 0f32;
                for _ in 0..quanta {
                    let mut block = [0.0; QUANTUM];
                    synth.render(params, 1.0, SR, &mut block, 0);
                    for x in block {
                        assert!(x.is_finite());
                        energy += f64::from(x * x);
                        peak = peak.max(x.abs());
                    }
                }
                ((energy / (quanta * 64) as f64).sqrt(), peak)
            };
            let (rms, peak) = run(&params, 300);
            println!("model {model}: rms {rms:.4} peak {peak:.3}");
            assert!(rms > 0.003 && peak < 1.5, "model {model}: {rms} {peak}");
            params.gain = 0.0;
            run(&params, 200);
            assert!(run(&params, 10).0 < 1e-4);
        }
    }

    #[test]
    fn descriptions_are_validated() {
        let mut desc = KlangSynthPatchDesc {
            struct_size: 224,
            mode_count: 2,
            freq_hz: [440.0; 16],
            gain: [1.0; 16],
            t60_s: [0.5; 16],
            reference_mass_kg: 1.0,
            body_gain: 1.0,
            ..Default::default()
        };
        assert!(Patch::from_desc(&desc).is_ok());
        desc.t60_s[1] = f32::NAN;
        assert!(Patch::from_desc(&desc).is_err());
        desc.mode_count = 1;
        assert!(
            Patch::from_desc(&desc).is_ok(),
            "unused modes do not matter"
        );
        desc.mode_count = 17;
        assert!(Patch::from_desc(&desc).is_err());
        let (_, mut trigger) = hit(0);
        trigger.velocity_mps = f32::NAN;
        assert!(!valid_trigger(&trigger));
    }
}
