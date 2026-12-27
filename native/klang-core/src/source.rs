//! Procedural voice sources (SPEC 02 sections 1 and 2): the renderers of `klang-synth` behind the
//! numbers of the C ABI.
//!
//! Every source is a plain value, so it moves between a lane and the bank of a virtual voice without
//! the heap. `render` makes sound, and `skip` lets time pass for almost nothing.

use crate::abi::*;
use crate::dsp::t90_coefficient;
use crate::rt::{Block, QUANTUM, limit};
#[cfg(test)]
use alloc::vec::Vec;
use klang_synth::{
    ContinuousFrictionSynth, Emotion, FlowKind, FlowParams, FluidWindSynth, FormantGibberishSynth,
    FrictionParams, GibberishParams, Material, MaterialPair, ModalPatch, ModalTrigger, ModalVoice,
    Mode, Reaction, SurfaceModifier,
};
float_math!();

const MODES: usize = KLANG_MAX_MODES as usize;

/// A modal body.
#[derive(Clone, Copy, Debug)]
pub struct Patch {
    modes: [Mode; MODES],
    count: usize,
    /// What its surface is made of.
    material: Material,
    /// Contact time at medium speed; 0 derives it from the hardness.
    contact_ms: f32,
    noise: f32,
    mass: f32,
    body: f32,
}

impl Patch {
    /// Built-in patch of a material.
    pub fn preset(material: u32) -> Option<Self> {
        let material = Material::from_id(material)?;
        let preset = ModalPatch::preset(material);
        let mut patch = Self {
            modes: [Mode {
                hz: 1_000.0,
                gain: 0.0,
                t60_s: 0.1,
            }; MODES],
            count: preset.modes.len().min(MODES),
            material,
            contact_ms: preset.contact_ms,
            noise: preset.noise,
            mass: preset.mass_kg,
            body: preset.body,
        };
        for (slot, mode) in patch.modes.iter_mut().zip(preset.modes) {
            *slot = *mode;
        }
        Some(patch)
    }

    pub fn from_desc(desc: &KlangSynthPatchDesc) -> Result<Self, KlangStatus> {
        if desc.struct_size as usize != size_of::<KlangSynthPatchDesc>() {
            return Err(KlangStatus::AbiMismatch);
        }
        let count = desc.mode_count as usize;
        let base = Self::preset(desc.base_material).ok_or(KlangStatus::InvalidArgument)?;
        let mut modes = [Mode {
            hz: 1_000.0,
            gain: 0.0,
            t60_s: 0.1,
        }; MODES];
        let given = desc.freq_hz.iter().zip(&desc.gain).zip(&desc.t60_s);
        for (mode, ((hz, gain), t60_s)) in modes.iter_mut().zip(given).take(count) {
            (mode.hz, mode.gain, mode.t60_s) = (*hz, *gain, *t60_s);
        }
        let valid = (1..=MODES).contains(&count)
            && desc.reserved == 0
            && modes.iter().all(|mode| {
                (10.0..=96_000.0).contains(&mode.hz)
                    && (0.0..=16.0).contains(&mode.gain)
                    && (0.001..=60.0).contains(&mode.t60_s)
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
            modes,
            count,
            material: base.material,
            contact_ms: desc.contact_ms,
            // On top of the contact noise every body of this material has.
            noise: base.noise + desc.noise_gain,
            mass: desc.reference_mass_kg,
            body: desc.body_gain,
        })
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
    0.1 * (trigger.velocity_mps / 6.0).min(1.0).sqrt() * trigger.gain.min(LOUDEST)
}

/// A struck body.
#[derive(Clone, Copy, Debug)]
pub struct Modal {
    /// `None` only at sample rates no engine accepts.
    voice: Option<ModalVoice>,
    /// Nothing is audible from this sample on, as far as the last hit tells.
    pub ends: u64,
}

impl Modal {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            voice: ModalVoice::new(sample_rate),
            ends: 0,
        }
    }

    /// Hits the body at sample `now`. It keeps the energy it has.
    pub fn strike(&mut self, patch: &Patch, hit: &KlangModalTrigger, now: u64) {
        let Some(voice) = &mut self.voice else { return };
        let count = match hit.max_modes as usize {
            0 => patch.count,
            most => patch.count.min(most),
        };
        let trigger = ModalTrigger {
            pair: MaterialPair {
                striker: Material::from_id(hit.striker_material).unwrap_or(patch.material),
                target: patch.material,
                modifier: SurfaceModifier::from_id(hit.surface_modifier)
                    .unwrap_or(SurfaceModifier::Dry),
            },
            mass_kg: hit.mass_kg,
            velocity_mps: hit.velocity_mps,
            position: hit.strike_position,
            wetness: hit.wetness,
            striker_hardness: hit.hardness,
        };
        let body = ModalPatch {
            modes: patch.modes.get(..count).unwrap_or(&patch.modes),
            size_scale: limit(hit.size_scale, 0.05, 20.0),
            damping_scale: limit(hit.damping_scale, 0.1, 20.0),
            brightness: limit(hit.brightness, 0.0, 4.0),
            mass_kg: limit(patch.mass, 1e-6, 1e6),
            contact_ms: patch.contact_ms,
            noise: patch.noise,
            body: patch.body,
            gain: limit(hit.gain, 0.0, LOUDEST),
        };
        // Every value is in range by now, so this cannot fail.
        let _ = voice.trigger_patch(trigger, body, hit.seed);
        self.ends = now + u64::from(voice.remaining());
    }

    /// Overwrites `out`. `ratio` scales the pitch.
    pub fn render(&mut self, ratio: f32, out: &mut [f32]) {
        match &mut self.voice {
            Some(voice) => {
                voice.set_pitch(ratio);
                voice.render(out);
            }
            None => out.fill(0.0),
        }
    }

    /// Lets `frames` samples pass in closed form.
    pub fn skip(&mut self, frames: u64) {
        if let Some(voice) = &mut self.voice {
            voice.skip(frames);
        }
    }

    /// Samples until it is silent. A body that has lost its energy is silent before `ends`.
    pub fn remaining(&self) -> u64 {
        self.voice
            .as_ref()
            .map_or(0, |voice| u64::from(voice.remaining()))
    }
}

/// Where a continuous voice is in its life.
#[derive(Clone, Copy, Debug, Default)]
pub struct Elapsed {
    /// Samples it has played, without its pauses.
    pub played: u64,
    /// Splashes so far, and `played` at the last one.
    pub splashes: u32,
    pub splashed: u64,
}

fn friction(p: &KlangContinuousSynthParams) -> Option<klang_synth::FrictionDrive> {
    let mut drive = FrictionParams {
        slide_speed_mps: p.slide_speed_mps,
        normal_force_n: p.normal_force_n,
        roughness: p.roughness,
        tension: p.tension,
    }
    .drive()?;
    if p.model == KLANG_CONTINUOUS_ROPE_CREAK {
        // A rope sticks for longer and gives less hiss.
        drive.slips_hz *= 0.2;
        drive.noise_gain *= 0.4;
    }
    Some(drive)
}

/// `litres` is the splash that starts now.
fn flow(p: &KlangContinuousSynthParams, litres: f32) -> Option<(FlowKind, klang_synth::FlowDrive)> {
    let kind = match p.model {
        KLANG_CONTINUOUS_WATER => FlowKind::Water,
        KLANG_CONTINUOUS_WIND => FlowKind::Wind,
        _ => FlowKind::AirJet,
    };
    let mut drive = FlowParams {
        kind,
        flow_lps: p.flow_rate_lps,
        splash_litres: litres,
        nozzle_pressure_kpa: p.nozzle_pressure_kpa,
    }
    .drive()?;
    drive.turbulence_gain *= 0.5 + p.turbulence;
    Some((kind, drive))
}

fn utterance(p: &KlangContinuousSynthParams) -> GibberishParams {
    let reaction = match p.phrase {
        0 => Reaction::Aha,
        1 => Reaction::Hm,
        _ => Reaction::UhOh,
    };
    let emotion = match p.emotion {
        1 => Emotion::Excited,
        2 => Emotion::Weary,
        _ => Emotion::Neutral,
    };
    let or = |x: f32, default: f32| if x > 0.0 { x } else { default };
    GibberishParams {
        reaction,
        base_pitch_hz: or(p.pitch_hz, 180.0),
        syllables_per_s: or(p.syllable_rate_hz, 4.0),
        contour_st: reaction.contour(emotion),
    }
}

/// Loudness to expect from these settings, for the voice score.
pub fn continuous_level(p: &KlangContinuousSynthParams) -> f32 {
    let level = match p.model {
        KLANG_CONTINUOUS_FRICTION | KLANG_CONTINUOUS_ROPE_CREAK => {
            friction(p).map_or(0.0, |drive| {
                let slips = if drive.slips_hz > 0.0 {
                    drive.impulse
                } else {
                    0.0
                };
                0.12 * (slips + drive.noise_gain)
            })
        }
        KLANG_CONTINUOUS_GIBBERISH => 0.15,
        _ => flow(p, 0.0).map_or(0.0, |(_, drive)| {
            let bubbles = if drive.bubbles_hz > 0.0 { 0.03 } else { 0.0 };
            let splash = if p.splash_litres > 0.0 { 0.08 } else { 0.0 };
            0.15 * drive.turbulence_gain + bubbles + splash
        }),
    };
    level * p.gain
}

#[derive(Clone, Copy, Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "a box would allocate on the audio thread"
)]
enum Model {
    Silent,
    Friction(ContinuousFrictionSynth),
    Flow(FluidWindSynth),
    Speech(FormantGibberishSynth),
}

impl Model {
    fn new(p: &KlangContinuousSynthParams, sample_rate: u32, seed: u32) -> Self {
        let material = |id| Material::from_id(id).unwrap_or(Material::WoodHard);
        let model = match p.model {
            KLANG_CONTINUOUS_FRICTION | KLANG_CONTINUOUS_ROPE_CREAK => {
                let pair = (material(p.surface_material), material(p.body_material));
                ContinuousFrictionSynth::new(sample_rate, pair.0, pair.1, seed).map(Self::Friction)
            }
            KLANG_CONTINUOUS_GIBBERISH => FormantGibberishSynth::new(sample_rate).map(Self::Speech),
            _ => FluidWindSynth::new(sample_rate, seed).map(Self::Flow),
        };
        model.unwrap_or(Self::Silent)
    }

    fn suits(&self, model: u32) -> bool {
        match self {
            Self::Silent => false,
            Self::Friction(_) => {
                matches!(
                    model,
                    KLANG_CONTINUOUS_FRICTION | KLANG_CONTINUOUS_ROPE_CREAK
                )
            }
            Self::Flow(_) => matches!(
                model,
                KLANG_CONTINUOUS_WATER | KLANG_CONTINUOUS_WIND | KLANG_CONTINUOUS_AIR_JET
            ),
            Self::Speech(_) => model == KLANG_CONTINUOUS_GIBBERISH,
        }
    }
}

/// Friction, creaks, water, wind, air jets and gibberish.
#[derive(Clone, Copy, Debug)]
pub struct Continuous {
    model: Model,
    sample_rate: u32,
    seed: u32,
    /// Settings the model follows.
    params: Option<KlangContinuousSynthParams>,
    /// Splashes it has heard of.
    splashes: u32,
    gain: f32,
    /// Glottal pitch while voiced.
    pub pitch_hz: f32,
    pub finished: bool,
}

impl Continuous {
    pub fn new(sample_rate: u32, seed: u32) -> Self {
        Self {
            model: Model::Silent,
            sample_rate,
            seed,
            params: None,
            splashes: 0,
            gain: 0.0,
            pitch_hz: 0.0,
            finished: false,
        }
    }

    /// Length of an utterance in seconds, `None` for the models without an end.
    pub fn duration(params: &KlangContinuousSynthParams) -> Option<f32> {
        if params.model != KLANG_CONTINUOUS_GIBBERISH {
            return None;
        }
        Some(utterance(params).frame(0.0)?.duration_s)
    }

    /// Writes the samples from `offset` on. The newest `params` win.
    pub fn render(
        &mut self,
        params: &KlangContinuousSynthParams,
        elapsed: &Elapsed,
        ratio: f32,
        out: &mut Block,
        offset: usize,
    ) {
        let ms = if params.smoothing_ms > 0.0 {
            params.smoothing_ms
        } else {
            10.0
        };
        // Another kind of model waits until this one has faded.
        let silent = self.gain < 1e-4 || matches!(self.model, Model::Silent);
        if !self.model.suits(params.model) && silent {
            self.model = Model::new(params, self.sample_rate, self.seed);
            self.params = None;
            self.gain = 0.0;
        }
        let suits = self.model.suits(params.model);
        if suits {
            self.steer(params, elapsed, ms * 0.001);
        }
        let from = self.gain;
        let to = if suits { params.gain } else { 0.0 };
        let share = t90_coefficient(ms, self.sample_rate as f32 / QUANTUM as f32);
        self.gain += (to - from) * share;
        if (self.gain - to).abs() < 1e-6 {
            self.gain = to;
        }
        let Some(audio) = out.get_mut(offset..) else {
            return;
        };
        self.pitch_hz = 0.0;
        match &mut self.model {
            Model::Silent => audio.fill(0.0),
            Model::Friction(synth) => {
                synth.set_pitch(ratio);
                synth.render(audio);
            }
            Model::Flow(synth) => {
                synth.set_pitch(ratio);
                synth.render(audio);
            }
            Model::Speech(synth) => {
                synth.set_pitch(ratio);
                self.pitch_hz = synth.render(audio).pitch_hz;
                self.finished = synth.is_finished();
            }
        }
        let step = (self.gain - from) * (1.0 / QUANTUM as f32);
        for (index, y) in audio.iter_mut().enumerate() {
            *y *= from + step * (index + offset + 1) as f32;
        }
    }

    /// Hands new settings to the model, which takes `glide_s` to get there.
    fn steer(&mut self, p: &KlangContinuousSynthParams, elapsed: &Elapsed, glide_s: f32) {
        let splash = elapsed.splashes != self.splashes;
        if self.params.as_ref() == Some(p) && !splash {
            return;
        }
        let first = self.params.replace(*p).is_none();
        self.splashes = elapsed.splashes;
        let material = |id| Material::from_id(id).unwrap_or(Material::WoodHard);
        match &mut self.model {
            Model::Silent => {}
            Model::Friction(synth) => {
                synth.set_materials(material(p.surface_material), material(p.body_material));
                if let Some(drive) = friction(p) {
                    synth.set_drive(drive, p.tension, glide_s);
                }
            }
            Model::Flow(synth) => {
                let litres = if splash { p.splash_litres } else { 0.0 };
                if let Some((kind, drive)) = flow(p, litres) {
                    synth.set_drive(kind, drive, litres, glide_s);
                }
                if splash {
                    // It may have begun while nobody listened.
                    synth.skip(elapsed.played.saturating_sub(elapsed.splashed));
                }
            }
            Model::Speech(synth) => {
                let shift = if p.formant_shift > 0.0 {
                    limit(p.formant_shift, 0.5, 2.0)
                } else {
                    1.0
                };
                let words = utterance(p);
                // The ranges hold, so neither call can fail.
                if first {
                    let _ = synth.trigger(words, shift, p.breathiness, self.seed);
                    synth.skip(elapsed.played);
                } else {
                    let _ = synth.set_params(words, shift, p.breathiness);
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;

    fn hit(material: u32) -> (Patch, KlangModalTrigger) {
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

    fn level(x: &[f32]) -> f32 {
        (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn a_pot_rings_at_its_modes_and_clay_does_not() {
        let decay = |material| {
            let (patch, hit) = hit(material);
            let mut modal = Modal::new(SR);
            modal.strike(&patch, &hit, 0);
            let out = ring(&mut modal, 750);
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
        let mut real = Modal::new(SR);
        real.strike(&patch, &hit, 0);
        ring(&mut real, 10);
        let mut skipped = real;
        ring(&mut real, 300);
        skipped.skip(300 * 64);
        assert_eq!(real.remaining(), skipped.remaining());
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
    fn expected_loudness_is_near_the_measured_one() {
        for material in 0..KLANG_MATERIAL_COUNT {
            let (patch, hit) = hit(material);
            let mut modal = Modal::new(SR);
            modal.strike(&patch, &hit, 0);
            let loudest = ring(&mut modal, 40)
                .chunks(256)
                .map(level)
                .fold(0.0, f32::max);
            let ratio = strike_level(&hit) / loudest;
            println!("{material:2}: {loudest:.3}, expected {ratio:.2} times as much");
            assert!((0.5..2.0).contains(&ratio), "{material}: {ratio}");
        }
    }

    fn setting(model: u32) -> KlangContinuousSynthParams {
        let params = KlangContinuousSynthParams {
            model,
            body_material: KLANG_MATERIAL_HOLLOW_PLANK,
            slide_speed_mps: 0.8,
            normal_force_n: 200.0,
            roughness: 0.6,
            tension: 0.4,
            flow_rate_lps: 12.0,
            nozzle_pressure_kpa: 200.0,
            turbulence: 0.5,
            gain: 1.0,
            ..Default::default()
        };
        assert!(valid_continuous(&params));
        params
    }

    fn run(
        synth: &mut Continuous,
        params: &KlangContinuousSynthParams,
        elapsed: &mut Elapsed,
        quanta: usize,
    ) -> Vec<f32> {
        let mut out = Vec::new();
        for _ in 0..quanta {
            let mut block = [0.0; QUANTUM];
            synth.render(params, elapsed, 1.0, &mut block, 0);
            elapsed.played += QUANTUM as u64;
            out.extend(block);
        }
        assert!(out.iter().all(|x| x.is_finite() && x.abs() < 1.5));
        out
    }

    #[test]
    fn continuous_models_sound_and_fall_silent() {
        for model in 0..=KLANG_CONTINUOUS_GIBBERISH {
            let mut params = setting(model);
            let (mut synth, mut elapsed) = (Continuous::new(SR, 3), Elapsed::default());
            let rms = level(&run(&mut synth, &params, &mut elapsed, 300));
            let ratio = continuous_level(&params) / rms;
            println!("model {model}: rms {rms:.4}, expected {ratio:.2} times as much");
            assert!(rms > 0.003, "model {model}: {rms}");
            assert!((0.5..2.0).contains(&ratio), "model {model}: {ratio}");
            params.gain = 0.0;
            run(&mut synth, &params, &mut elapsed, 200);
            assert!(level(&run(&mut synth, &params, &mut elapsed, 10)) < 1e-4);
        }
    }

    #[test]
    fn an_utterance_ends_when_its_length_says_so() {
        let params = setting(KLANG_CONTINUOUS_GIBBERISH);
        let (mut synth, mut elapsed) = (Continuous::new(SR, 3), Elapsed::default());
        let quanta = (Continuous::duration(&params).unwrap() * SR as f32 / 64.0) as usize;
        run(&mut synth, &params, &mut elapsed, quanta - 1);
        assert!(!synth.finished && synth.pitch_hz > 0.0);
        run(&mut synth, &params, &mut elapsed, 2);
        assert!(synth.finished && synth.pitch_hz == 0.0);
        // One that comes back from silence is over as well.
        let mut late = Continuous::new(SR, 3);
        run(&mut late, &params, &mut elapsed, 1);
        assert!(late.finished);
    }

    #[test]
    fn a_splash_is_heard_once_wherever_the_voice_is() {
        let still = KlangContinuousSynthParams {
            flow_rate_lps: 0.0,
            ..setting(KLANG_CONTINUOUS_WATER)
        };
        let params = KlangContinuousSynthParams {
            splash_litres: 6.0,
            ..still
        };
        let mut elapsed = Elapsed::default();
        let mut synth = Continuous::new(SR, 3);
        assert!(level(&run(&mut synth, &still, &mut elapsed, 100)) < 1e-6);
        (elapsed.splashes, elapsed.splashed) = (1, elapsed.played);
        let loud = level(&run(&mut synth, &params, &mut elapsed, 60));
        // Someone who starts to listen now hears the rest, and in four seconds nothing.
        let rest = level(&run(&mut Continuous::new(SR, 4), &params, &mut elapsed, 60));
        run(&mut synth, &params, &mut elapsed, 3_000);
        let after = level(&run(&mut synth, &params, &mut elapsed, 60));
        let late = level(&run(&mut Continuous::new(SR, 4), &params, &mut elapsed, 60));
        println!("splash {loud}, joined {rest}, over {after}, joined after it {late}");
        assert!(loud > 0.01 && rest > 0.1 * loud && rest < loud);
        assert!(after < 1e-3 * loud && late < 1e-3 * loud);
    }

    #[test]
    fn another_model_takes_over_without_a_step() {
        let (mut synth, mut elapsed) = (Continuous::new(SR, 3), Elapsed::default());
        let wind = setting(KLANG_CONTINUOUS_WIND);
        let before = run(&mut synth, &wind, &mut elapsed, 200);
        let scrape = setting(KLANG_CONTINUOUS_FRICTION);
        let after = run(&mut synth, &scrape, &mut elapsed, 200);
        assert!(level(&after[6_400..]) > 0.003);
        let step = |x: &[f32]| x.windows(2).fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
        let seam: Vec<f32> = before[12_000..].iter().chain(&after).copied().collect();
        assert!(step(&seam) <= 1.05 * step(&before).max(step(&after[6_400..])));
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
