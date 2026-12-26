//! Sound of one voice (section 4): source, filters, edges, spatial stage, sends.
//!
//! Only real voices and fading tails own a [`Lane`], which is all the state needed to make sound.

use crate::abi::*;
use crate::clip::{ClipFeed, SAMPLE_LIMIT};
use crate::dsp::{HalfBand, StereoSvf, SvfCoefficients, SvfKind};
use crate::encoded::{Place, Reader};
use crate::events::Outbox;
use crate::live::Stage;
use crate::mixer::{Mixer, apply_matrix, matrix, mix};
use crate::parts::{Parts, Shape};
use crate::resample::{Cursor, Resampler, Scratch};
use crate::rt::{Block, QUANTUM, SILENCE, Stereo, at, limit};
use crate::source::{Modal, Patch, Synth, strike_level};
use crate::spatial_stage::{Curves, Listener, Outlet, SpatialLane};
use crate::store::Assets;
use crate::stream::{StreamFeed, StreamPlan, apply_fade};
use crate::voice::{Edge, NEVER, NEW_VOICE, Sound, Voice};
use core::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_4, SQRT_2, TAU};

/// Frames between two looks at positions, loudness and priorities.
pub(crate) const TICK: u64 = 256;
pub(crate) const STEAL_MS: f32 = 5.0;
/// Shortest fade at a start or stop.
const EDGE_MS: f32 = 1.0;
const LOWPASS_OFF: f32 = 20_000.0;
const HIGHPASS_OFF: f32 = 10.0;
/// Strikes a modal voice can wait for.
pub(crate) const HITS: usize = 4;

/// Outside state a voice needs.
#[derive(Debug)]
pub struct Context<'a> {
    pub now: u64,
    pub assets: &'a Assets,
    pub mixer: &'a mut Mixer,
    pub outbox: &'a mut Outbox,
    pub curves: &'a Curves,
    pub listener: &'a Listener,
    /// Acoustics for voices without their own.
    pub room: Option<&'a KlangAcousticState>,
    /// Gain from each bus to the output.
    pub chain: &'a [f32; KLANG_MAX_BUSES as usize],
    pub parts: &'a mut Parts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    Free,
    Voice,
    /// Fades out on its own.
    Tail,
    /// The sound is over, and only the walls still answer. Reads no asset.
    Echo,
}

/// Gains of a lane at a quantum edge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Levels {
    /// Direct part: left from left, left from right, right from left, right from right.
    pub flat: [f32; 4],
    /// Spatial part.
    pub space: f32,
    pub reverb: f32,
    pub delay: f32,
}

/// Everything a voice needs to be heard.
#[derive(Debug)]
pub(crate) struct Lane {
    /// Its place in the pool.
    pub index: u16,
    pub owner: Owner,
    /// The voice at the moment it was detached, for tails.
    pub voice: Voice,
    pub fade: Option<Edge>,
    pub levels: Option<Levels>,
    /// Modulation and HDR of this quantum.
    pub shape: Shape,
    pub resampler: Resampler,
    pub low: StereoSvf,
    pub high: StereoSvf,
    pub filtering: [bool; 2],
    pub space: SpatialLane,
    /// Has to be silent at the end of this quantum.
    pub hurry: bool,
    /// Loudest sample of the last quantum, for lanes without a voice.
    pub peak: f32,
    pub synth: Synth,
    /// Voice chat: low band taken out, and the gate.
    pub rumble: f32,
    pub gate: f32,
}

impl Lane {
    pub fn new(sample_rate: u32, index: u16) -> Self {
        Self {
            index,
            owner: Owner::Free,
            voice: NEW_VOICE,
            fade: None,
            levels: None,
            shape: Shape::NEUTRAL,
            resampler: Resampler::default(),
            low: StereoSvf::default(),
            high: StereoSvf::default(),
            filtering: [false; 2],
            space: SpatialLane::new(sample_rate),
            hurry: false,
            peak: 0.0,
            synth: Synth::None,
            rumble: 0.0,
            gate: 0.0,
        }
    }

    pub fn begin(&mut self, owner: Owner, fade: Option<Edge>, synth: Synth) {
        self.owner = owner;
        self.fade = fade;
        self.levels = None;
        self.shape = Shape::NEUTRAL;
        self.resampler.reset();
        self.filtering = [false; 2];
        self.space.reset();
        self.hurry = false;
        self.peak = 0.0;
        self.synth = synth;
        self.rumble = 0.0;
        self.gate = 0.0;
    }

    /// Something in here still rings after the source has ended.
    pub fn rings(&self) -> bool {
        self.filtering != [false; 2] || self.levels.is_some_and(|levels| levels.space != 0.0)
    }

    /// What becomes of a lane whose voice has faded to silence.
    pub fn fall_silent(&mut self) {
        self.owner = if self.space.rings() && !self.hurry {
            Owner::Echo
        } else {
            Owner::Free
        };
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Hit {
    pub at: u64,
    pub trigger: KlangModalTrigger,
}

/// Memory and constants for rendering one lane.
#[derive(Debug)]
pub(crate) struct Kit {
    pub sample_rate: u32,
    pub scratch: Box<Scratch>,
    pub half_band: HalfBand,
    pub steal: f32,
    pub edge: f32,
    pub rumble: f32,
}

impl Kit {
    pub fn new(sample_rate: u32) -> Self {
        let rate = sample_rate as f32;
        Self {
            sample_rate,
            scratch: Scratch::new(),
            half_band: HalfBand::new(),
            steal: STEAL_MS * 0.001 * rate,
            edge: EDGE_MS * 0.001 * rate,
            rumble: 1.0 - (-TAU * 80.0 / rate).exp(),
        }
    }
}

pub(crate) fn patch(assets: &Assets, id: u64) -> Option<Patch> {
    let base = u64::from(KLANG_SYNTH_BUILTIN_BASE);
    match id.checked_sub(base) {
        Some(material) if material < u64::from(KLANG_MATERIAL_COUNT) => {
            Patch::preset(material as u32)
        }
        _ => assets.patches.get(id).copied(),
    }
}

pub(crate) fn strike(body: &mut Modal, voice: &mut Voice, patch: &Patch, hit: &Hit) {
    body.strike(patch, &hit.trigger, hit.at);
    voice.ends = body.ends;
    voice.level = voice.level.max(strike_level(&hit.trigger));
    // 60 dB within two thirds of the time to `ends`.
    let ticks = body.ends.saturating_sub(hit.at) as f32 / (1.5 * TICK as f32);
    voice.sinking = 0.001f32.powf(1.0 / ticks.max(1.0));
}

/// One quantum of the source of a voice and the number of its channels, or `None` if there is
/// nothing to hear.
fn sound(
    lane: &mut Lane,
    voice: &mut Voice,
    plan: Option<&StreamPlan>,
    hits: Option<&mut [Hit; HITS]>,
    offset: usize,
    kit: &mut Kit,
    cx: &mut Context<'_>,
) -> Option<(Stereo, usize)> {
    let now = cx.now;
    let mut audio = SILENCE;
    let mut channels = 1;
    let cursor = Cursor {
        head: voice.head,
        delta: voice.delta(),
        next_delta: (voice.aims[1].wrapping_sub(voice.aims[0]) as i64) / QUANTUM as i64,
    };
    match voice.sound {
        Sound::Clip => {
            let assets = cx.assets;
            let clip = assets.clips.get(voice.source)?;
            channels = clip.channels();
            if let Some(encoded) = clip.encoded() {
                let reader = Reader::Lane {
                    lane: usize::from(lane.index),
                    voice: voice.id,
                };
                let place = Place {
                    cursor: &cursor,
                    passes: voice.passes,
                    wrapped: voice.wrapped,
                    offset,
                };
                let media = cx.parts.media.get_mut();
                let feed = media.and_then(|media| media.feed(reader, clip, encoded, &place));
                let Some(feed) = feed else {
                    // As for a stream that rests.
                    lane.resampler.reset();
                    return lane.levels.map(|_| (audio, channels));
                };
                lane.resampler.render(
                    &feed,
                    &cursor,
                    &kit.half_band,
                    &mut kit.scratch,
                    &mut audio,
                    offset,
                );
                if let Some(fade) = feed.fade {
                    apply_fade(&mut audio, fade);
                }
                return Some((audio, channels));
            }
            let feed = ClipFeed {
                clip,
                passes: voice.passes,
                wrapped: voice.wrapped,
                region: None,
            };
            lane.resampler.render(
                &feed,
                &cursor,
                &kit.half_band,
                &mut kit.scratch,
                &mut audio,
                offset,
            );
        }
        Sound::Stream => {
            let source = cx.assets.streams.get(voice.source)?;
            channels = source.channels();
            if plan.is_some_and(|plan| !plan.running) {
                // Filters and walls ring on while the stream rests.
                return lane.levels.map(|_| (audio, channels));
            }
            let feed = StreamFeed {
                source,
                end: voice.stream.end,
            };
            lane.resampler.render(
                &feed,
                &cursor,
                &kit.half_band,
                &mut kit.scratch,
                &mut audio,
                offset,
            );
            let gate = plan.map_or(lane.gate, |plan| plan.gate);
            if source.voice_chat {
                chat(lane, gate, kit.rumble, &mut audio);
            }
            if let Some(fade) = plan.and_then(|plan| plan.fade) {
                apply_fade(&mut audio, fade);
            }
        }
        Sound::Modal => {
            let Synth::Modal(body) = &mut lane.synth else {
                return None;
            };
            let ratio = voice.ratio();
            let mut hits = hits;
            let mut done = offset;
            for _ in 0..=HITS {
                let next = hits.as_mut().and_then(|hits| {
                    let due = |hit: &&mut Hit| hit.at < now + QUANTUM as u64;
                    hits.iter_mut().filter(due).min_by_key(|hit| hit.at)
                });
                let until = next.as_ref().map_or(QUANTUM, |hit| {
                    (hit.at.saturating_sub(now) as usize).max(done).min(QUANTUM)
                });
                let [left, _] = &mut audio;
                if let Some(part) = left.get_mut(done..until) {
                    body.render(ratio, part);
                }
                done = until;
                let Some(hit) = next else { break };
                if let Some(patch) = patch(cx.assets, voice.source) {
                    strike(body, voice, &patch, hit);
                }
                hit.at = NEVER;
            }
            if voice.ends != NEVER {
                voice.ends = now + QUANTUM as u64 + body.remaining();
            }
        }
        Sound::Continuous => {
            let Synth::Continuous(synth) = &mut lane.synth else {
                return None;
            };
            let [left, _] = &mut audio;
            synth.render(&voice.params, &voice.elapsed, voice.ratio(), left, offset);
            voice.pitch_hz = synth.pitch_hz;
        }
    }
    Some((audio, channels))
}

/// `value` moved by an offset of the modulation, which keeps it within `low..=high`.
#[inline(always)]
fn moved(value: f32, by: f32, low: f32, high: f32) -> f32 {
    if by == 0.0 {
        value
    } else {
        limit(value + by, low, high)
    }
}

/// One quantum of sound, from the source to the buses.
pub(crate) fn render_lane(
    lane: &mut Lane,
    voice: &mut Voice,
    plan: Option<&StreamPlan>,
    hits: Option<&mut [Hit; HITS]>,
    offset: usize,
    kit: &mut Kit,
    cx: &mut Context<'_>,
) {
    let (now, sample_rate) = (cx.now, kit.sample_rate as f32);
    let mut audio = SILENCE;
    let mut channels = 1;
    if lane.owner != Owner::Echo {
        match sound(lane, voice, plan, hits, offset, kit, cx) {
            Some(heard) => (audio, channels) = heard,
            None => return,
        }
    }
    // Borrowed clips and renderers from outside may hold anything. The filters below must not.
    let wild = guard(audio.get_mut(..channels).unwrap_or_default());
    cx.mixer.sanitized += u64::from(wild);
    cx.parts.lap(Stage::Sources);
    let shape = lane.shape;

    // Filters. Each one glides in from and out to its own all-pass setting.
    let (bottom, top) = (HIGHPASS_OFF.log2(), LOWPASS_OFF.log2());
    let low_octave = moved(voice.lowpass.value, shape.lowpass, bottom + 1.0, top);
    let high_octave = moved(voice.highpass.value, shape.highpass, bottom, top);
    let low = low_octave < top - 1e-3;
    let high = high_octave > bottom + 1e-3;
    let first = lane.levels.is_none();
    let aim = |on: bool, kind, octave: f32, filter: &mut StereoSvf, was: &mut bool| {
        if !on && !*was {
            return None;
        }
        let setting = SvfCoefficients::new(kind, octave.exp2(), 0.0, FRAC_1_SQRT_2, sample_rate);
        if !*was {
            filter.reset(if first { setting } else { setting.through() });
        }
        *was = on;
        Some(if on { setting } else { setting.through() })
    };
    let [low_was, high_was] = &mut lane.filtering;
    let low = aim(low, SvfKind::LowPass, low_octave, &mut lane.low, low_was);
    let high = aim(
        high,
        SvfKind::HighPass,
        high_octave,
        &mut lane.high,
        high_was,
    );
    let filters = [(&mut lane.low, low), (&mut lane.high, high)];
    if channels == 2 {
        filter(filters, &mut audio);
    } else if let Some(mono) = audio.first_chunk_mut::<1>() {
        filter(filters, mono);
    }
    let used = audio.get_mut(..channels).unwrap_or_default();

    for edge in [&voice.edge, &voice.stop, &lane.fade].into_iter().flatten() {
        edge.apply(now, used);
    }
    if lane.owner == Owner::Voice && lane.fade.is_some_and(|fade| fade.done(now)) {
        lane.fade = None;
    }
    if shape.audio_rate
        && let Some(modulation) = cx.parts.modulation.get_mut()
    {
        modulation.shape(voice.id, now, used);
    }
    cx.parts.lap(Stage::Filters);

    let gain = voice.gain.value * shape.gain;
    if voice.has(KLANG_VOICE_FLAG_EMIT_ENVELOPE) || voice.sound == Sound::Modal {
        let (mut energy, mut peak) = (0f32, 0f32);
        for channel in &*used {
            for x in channel {
                energy += x * x;
                peak = peak.max(x.abs());
            }
        }
        let mean = energy / channels as f32;
        voice.meter.energy += f64::from(mean * gain * gain);
        voice.meter.peak = voice.meter.peak.max(peak * gain);
        voice.meter.frames += QUANTUM as u32;
        if voice.sound == Sound::Modal {
            voice.level = voice.level.max((mean * (1.0 / QUANTUM as f32)).sqrt());
        }
    }

    // Direct part, spatial part and sends.
    let (flat, space) = match &voice.placement {
        None => (gain, 0.0),
        Some(at) if at.flat => {
            let share = (1.0 - at.blend) + at.blend * voice.near.value;
            (gain * share, 0.0)
        }
        Some(at) => (gain * (1.0 - at.blend), gain * at.blend * voice.near.value),
    };
    let position = moved(voice.pan.value, shape.pan, -1.0, 1.0);
    let spread = if channels == 2 {
        matrix(moved(voice.width.value, shape.width, 0.0, 2.0), position)
    } else {
        let [left, right] = pan(position);
        [left, 0.0, right, 0.0]
    };
    let to = Levels {
        flat: spread.map(|x| x * flat),
        space,
        reverb: voice.reverb.value * shape.reverb,
        delay: voice.delay.value * shape.delay,
    };
    let from = lane.levels.replace(to).unwrap_or(to);
    let mut out = SILENCE;
    if from.flat != [0.0; 4] || to.flat != [0.0; 4] {
        out = audio;
        spread_out(&mut out, channels, from.flat, to.flat);
    }
    let mut reflected = SILENCE;
    let mut rings = false;
    if let Some(placement) = &voice.placement
        && (from.space != 0.0 || to.space != 0.0)
    {
        if channels == 2 {
            let [left, right] = &mut audio;
            for (l, r) in left.iter_mut().zip(right) {
                *l = 0.5 * (*l + *r);
            }
        }
        let [mono, _] = &mut audio;
        let mut direct = SILENCE;
        let mut outlet = Outlet {
            parts: cx.parts,
            mixer: cx.mixer,
            listener: cx.listener,
            lane: usize::from(lane.index),
            voice: voice.id,
            bus: usize::from(voice.bus),
            space: [from.space, to.space],
            reverb: [from.reverb, to.reverb],
            delay: [from.delay, to.delay],
        };
        lane.space.render(
            mono,
            placement,
            &voice.echoes,
            &mut direct,
            &mut reflected,
            &mut outlet,
        );
        rings = lane.space.rings();
        mix(&mut out, &direct, [from.space, to.space]);
    } else {
        // Nothing of this may come back with the next sound.
        lane.space.reset();
    }
    let bus = usize::from(voice.bus);
    let sends = [
        (bus, [1.0; 2]),
        (KLANG_BUS_REVERB_SEND as usize, [from.reverb, to.reverb]),
        (KLANG_BUS_DELAY_SEND as usize, [from.delay, to.delay]),
    ];
    for (bus, gains) in sends {
        if let Some(input) = cx.mixer.input(bus) {
            mix(input, &out, gains);
        }
    }
    // The rooms of the reverb have walls of their own.
    if rings && let Some(input) = cx.mixer.input(bus) {
        let last = if lane.hurry { 0.0 } else { to.space };
        mix(input, &reflected, [from.space, last]);
    }
    if lane.owner != Owner::Voice {
        let loudest = |audio: &Stereo| {
            let samples = audio.as_flattened().iter();
            samples.fold(0f32, |peak, x| peak.max(x.abs()))
        };
        lane.peak = loudest(&out).max(loudest(&reflected) * to.space);
    }
    cx.parts.lap(Stage::Spatial);
}

/// Runs the filters that have a target.
fn filter<const C: usize>(
    filters: [(&mut StereoSvf, Option<SvfCoefficients>); 2],
    audio: &mut [Block; C],
) {
    match filters {
        [(low, Some(a)), (high, Some(b))] => StereoSvf::chain([(low, a), (high, b)], audio),
        [(one, Some(target)), _] | [_, (one, Some(target))] => {
            StereoSvf::chain([(one, target)], audio);
        }
        _ => {}
    }
}

/// Caps runaway samples and replaces NaN by silence. Returns how many there were.
fn guard(audio: &mut [Block]) -> u32 {
    let mut wild = 0;
    for channel in audio {
        // One comparison per sample; NaN fails it too.
        let good = channel
            .iter()
            .fold(0u32, |good, x| good + u32::from(x.abs() <= SAMPLE_LIMIT));
        let bad = (QUANTUM as u32).saturating_sub(good);
        if bad > 0 {
            wild += bad;
            for x in channel {
                *x = if x.is_nan() {
                    0.0
                } else {
                    limit(*x, -SAMPLE_LIMIT, SAMPLE_LIMIT)
                };
            }
        }
    }
    wild
}

/// Constant-power pan with unity gain in the middle.
pub(crate) fn pan(position: f32) -> [f32; 2] {
    if position == 0.0 {
        return [1.0; 2];
    }
    let (right, left) = (FRAC_PI_4 * (1.0 + limit(position, -1.0, 1.0))).sin_cos();
    [SQRT_2 * left.max(0.0), SQRT_2 * right]
}

pub(crate) fn spread_out(audio: &mut Stereo, channels: usize, from: [f32; 4], to: [f32; 4]) {
    if channels == 2 {
        if from != [1.0, 0.0, 0.0, 1.0] || to != from {
            apply_matrix(audio, from, to);
        }
        return;
    }
    let step = |i: usize| (at(&to, i) - at(&from, i)) * (1.0 / QUANTUM as f32);
    let (steps, starts) = ([step(0), step(2)], [at(&from, 0), at(&from, 2)]);
    let [left, right] = audio;
    for (index, (l, r)) in left.iter_mut().zip(right).enumerate() {
        let (x, t) = (*l, (index + 1) as f32);
        *l = x * (starts[0] + steps[0] * t);
        *r = x * (starts[1] + steps[1] * t);
    }
}

/// Voice chat: rumble filter, soft limit and gate (SPEC 02 section 4).
pub(crate) fn chat(lane: &mut Lane, gate: f32, rumble: f32, audio: &mut Stereo) {
    let from = core::mem::replace(&mut lane.gate, gate);
    let step = (gate - from) * (1.0 / QUANTUM as f32);
    // Chat is mono; a second channel shares the filter of the first.
    let [left, right] = audio;
    for (index, (l, r)) in left.iter_mut().zip(right).enumerate() {
        lane.rumble += (*l - lane.rumble) * rumble;
        let open = from + step * (index + 1) as f32;
        let shape = |x: f32| 0.9 * crate::dsp::soft_clip((x - lane.rumble) / 0.9) * open;
        (*l, *r) = (shape(*l), shape(*r));
    }
}
