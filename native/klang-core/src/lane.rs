//! Sound of one voice (section 4): source, filters, edges, spatial stage, sends.
//!
//! Only real voices and fading tails own a [`Lane`], which is all the state needed to make sound.
//!
//! A voice takes three steps in every quantum: [`begin`] makes its sound and puts it into a [`Take`],
//! [`Batch::filter`] filters the takes of several voices side by side, and [`deliver`] does the rest
//! for one take after the other.

use crate::abi::*;
use crate::batch::{Filter, Filters, Group, LANES, alone, settle};
use crate::clip::{ClipFeed, SAMPLE_LIMIT};
use crate::dsp::{HalfBand, SvfCoefficients, SvfKind};
use crate::encoded::{Place, Reader};
use crate::events::Outbox;
use crate::kernels::{Kernels, Simd};
use crate::live::Stage;
use crate::mixer::{Mixer, apply_matrix, matrix, mix};
use crate::parts::{Parts, Shape};
use crate::resample::{Cursor, Resampler, Scratch};
use crate::rt::{Block, QUANTUM, SILENCE, Stereo, at, limit};
use crate::source::{Modal, Patch, Synth, strike_level};
use crate::spatial_stage::{Curves, Listener, Outlet, SpatialLane};
use crate::store::Assets;
use crate::stream::{StreamPlan, apply_fade};
use crate::voice::{Edge, NEVER, NEW_VOICE, NO_LANE, Sound, Voice};
use alloc::boxed::Box;
use core::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_4, PI, SQRT_2, TAU};
float_math!();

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
    /// Low-pass and high-pass.
    pub filters: [Filter; 2],
    pub filtering: [bool; 2],
    /// Cutoffs in octaves that the filters stand at.
    octaves: [f32; 2],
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
            filters: [Filter::low(), Filter::high()],
            filtering: [false; 2],
            octaves: [0.0; 2],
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

    /// The filters that run in this quantum.
    fn filters(&mut self, on: [bool; 2]) -> Filters<'_> {
        let [low, high] = &mut self.filters;
        [on[0].then_some(low), on[1].then_some(high)]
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

// Follow the resampler through a pause, seek, pitch glide or late start.
fn taper(voice: &Voice, frames: u64, offset: usize, [left, right]: &mut Stereo) {
    if voice.fade_span <= 0.0 {
        return;
    }
    let end = frames << 32;
    let mut head = voice.head;
    let delta = voice.delta();
    let scale = 1.0 / voice.fade_span.max(1.0);
    for (l, r) in left.iter_mut().zip(right).skip(offset) {
        head.advance(1, delta);
        let gain = (end.saturating_sub(head.position) as f32 * scale).min(1.0);
        *l *= gain;
        *r *= gain;
    }
}

/// Writes one quantum of the source of a voice to `audio`, which is silent, and returns the number of
/// its channels, or `None` if there is nothing to hear.
#[allow(clippy::too_many_arguments)]
fn sound(
    lane: &mut Lane,
    voice: &mut Voice,
    plan: Option<&StreamPlan>,
    hits: Option<&mut [Hit; HITS]>,
    offset: usize,
    kit: &mut Kit,
    cx: &mut Context<'_>,
    audio: &mut Stereo,
) -> Option<usize> {
    let now = cx.now;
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
                    return lane.levels.map(|_| channels);
                };
                lane.resampler.render(
                    &feed,
                    &cursor,
                    &kit.half_band,
                    &mut kit.scratch,
                    audio,
                    offset,
                );
                taper(voice, clip.frames, offset, audio);
                if let Some(fade) = feed.fade {
                    apply_fade(audio, fade);
                }
                return Some(channels);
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
                audio,
                offset,
            );
            taper(voice, clip.frames, offset, audio);
        }
        Sound::Stream => {
            let source = cx.assets.streams.get(voice.source)?;
            channels = source.channels();
            if plan.is_some_and(|plan| !plan.running) {
                // Filters and walls ring on while the stream rests.
                return lane.levels.map(|_| channels);
            }
            let feed = voice.stream.feed(source, plan);
            let mut cursor = cursor;
            cursor.head.position = cursor.head.position.wrapping_add(feed.preview);
            lane.resampler.render(
                &feed,
                &cursor,
                &kit.half_band,
                &mut kit.scratch,
                audio,
                offset,
            );
            let gate = plan.map_or(lane.gate, |plan| plan.gate);
            if source.voice_chat {
                chat(lane, gate, kit.rumble, audio);
            }
            if let Some(fade) = plan.and_then(|plan| plan.fade) {
                apply_fade(audio, fade);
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
                let [left, _] = &mut *audio;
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
            let [left, _] = &mut *audio;
            synth.render(&voice.params, &voice.elapsed, voice.ratio(), left, offset);
            voice.pitch_hz = synth.pitch_hz;
        }
    }
    Some(channels)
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

/// Where the filters of a voice go in this quantum. Returns which of them have to run.
///
/// Each one glides in from and out to its own all-pass setting.
fn aim(lane: &mut Lane, voice: &Voice, sample_rate: f32, simple: bool) -> [bool; 2] {
    let shape = lane.shape;
    let (bottom, top) = (HIGHPASS_OFF.log2(), LOWPASS_OFF.log2());
    let low = moved(voice.lowpass.value, shape.lowpass, bottom + 1.0, top);
    let high = moved(voice.highpass.value, shape.highpass, bottom, top);
    let first = lane.levels.is_none();
    let aim = |kind, on: bool, octave: f32, index: usize| {
        let filter = &mut lane.filters[index];
        let was = core::mem::replace(&mut lane.filtering[index], on);
        let stood = core::mem::replace(&mut lane.octaves[index], octave);
        if on && was {
            // Most filters stand still, and of the others only the cutoff moves.
            if octave != stood {
                filter.sweep(sweep(octave.exp2(), sample_rate));
            }
        } else if on || was {
            let setting =
                SvfCoefficients::new(kind, octave.exp2(), 0.0, FRAC_1_SQRT_2, sample_rate);
            if !was {
                filter.reset(if first { setting } else { setting.through() });
            }
            filter.glide(if on { setting } else { setting.through() });
        }
        on || was
    };
    let mut aim = aim;
    [
        aim(SvfKind::LowPass, !simple && low < top - 1e-3, low, 0),
        aim(SvfKind::HighPass, !simple && high > bottom + 1e-3, high, 1),
    ]
}

/// The `g` of [`SvfCoefficients::new`] for a low-pass or a high-pass.
fn sweep(hz: f32, sample_rate: f32) -> f32 {
    (PI * limit(hz, 10.0, sample_rate * 0.49) / sample_rate).tan()
}

/// One quantum of a voice on its way from the source to the buses.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Take {
    audio: Stereo,
    /// None if there is nothing to hear.
    channels: usize,
    /// Filters that have to run.
    on: [bool; 2],
    /// Its place in the pool.
    pub lane: u16,
    /// Slot of the voice, unless the lane fades out on its own.
    pub slot: Option<u16>,
    /// When the sound was over, if it ends in this quantum.
    pub ended: Option<u64>,
}

impl Take {
    const EMPTY: Self = Self {
        audio: SILENCE,
        channels: 0,
        on: [false; 2],
        lane: NO_LANE,
        slot: None,
        ended: None,
    };

    /// Nothing to hear, and no lane.
    pub fn mute(&mut self) {
        *self = Self::EMPTY;
    }

    /// Filter channels.
    fn width(&self) -> usize {
        if self.on == [false; 2] {
            0
        } else {
            self.channels
        }
    }
}

/// First step: the sound of the source, and where the filters go.
#[expect(clippy::too_many_arguments, reason = "internal, two callers")]
pub(crate) fn begin(
    lane: &mut Lane,
    voice: &mut Voice,
    plan: Option<&StreamPlan>,
    hits: Option<&mut [Hit; HITS]>,
    offset: usize,
    kit: &mut Kit,
    cx: &mut Context<'_>,
    take: &mut Take,
) {
    *take = Take {
        lane: lane.index,
        channels: 1,
        ..Take::EMPTY
    };
    if lane.owner != Owner::Echo {
        let heard = sound(lane, voice, plan, hits, offset, kit, cx, &mut take.audio);
        take.channels = heard.unwrap_or(0);
        if heard.is_none() {
            return;
        }
    }
    // Borrowed clips and renderers from outside may hold anything. The filters below must not.
    let wild = guard(take.audio.get_mut(..take.channels).unwrap_or_default());
    cx.mixer.sanitized += u64::from(wild);
    // Glide the SVFs to unity when the mono one-pole takes over. A
    // partially spatial voice still needs its filters on the flat signal.
    let simple = voice
        .placement
        .is_some_and(|p| !p.flat && p.blend == 1.0 && cx.parts.tier.target.simple(p.distance));
    take.on = aim(lane, voice, kit.sample_rate as f32, simple);
    cx.parts.lap(Stage::Sources);
}

/// Takes that wait for the filters. They leave in the order in which they came, so voices mix and
/// report in the same order whether they are filtered together or alone.
#[derive(Debug)]
pub(crate) struct Batch {
    takes: [Take; TAKES],
    count: usize,
    /// Lanes that the waiting takes need.
    width: usize,
    group: Group,
    /// Silence for lanes that nobody needs.
    spare: [Block; LANES],
}

/// Enough for a full group with as many voices without filters in between.
const TAKES: usize = 2 * LANES;
/// Fewer lanes are not worth a group.
const FEW: usize = 3;

impl Batch {
    pub fn new() -> Box<Self> {
        Box::new(Self {
            takes: [Take::EMPTY; TAKES],
            count: 0,
            width: 0,
            group: Group::default(),
            spare: [[0.0; QUANTUM]; LANES],
        })
    }

    /// The take that comes next. It does not count before [`Self::push`].
    pub fn next(&mut self) -> Option<&mut Take> {
        self.takes.get_mut(self.count)
    }

    pub fn push(&mut self) {
        self.width += self.takes.get(self.count).map_or(0, Take::width);
        self.count += 1;
    }

    /// A group is full, or there is no room for another take.
    pub fn is_full(&self) -> bool {
        self.count >= TAKES || self.width >= LANES
    }

    pub fn takes(&mut self) -> &mut [Take] {
        self.takes.get_mut(..self.count).unwrap_or_default()
    }

    pub fn clear(&mut self) {
        (self.count, self.width) = (0, 0);
    }

    /// Second step: filters all waiting takes.
    pub fn filter(&mut self, kernels: &Kernels, lanes: &mut [Lane]) {
        let mut rest = self.takes.get_mut(..self.count).unwrap_or_default();
        while !rest.is_empty() {
            // Stereo voices may need one lane more than there is.
            let mut width = 0;
            let fits = |take: &&Take| {
                width += take.width();
                width <= LANES
            };
            let count = rest.iter().take_while(fits).count().max(1);
            let width: usize = rest.iter().take(count).map(Take::width).sum();
            let Some((part, others)) = rest.split_at_mut_checked(count) else {
                return;
            };
            rest = others;
            if width >= FEW && kernels.simd() != Simd::Scalar {
                together(part, lanes, &mut self.group, &mut self.spare, kernels);
            } else if width > 0 {
                one_by_one(part, lanes);
            }
        }
    }
}

fn together(
    takes: &mut [Take],
    lanes: &mut [Lane],
    group: &mut Group,
    spare: &mut [Block; LANES],
    kernels: &Kernels,
) {
    group.clear();
    let mut planar = spare.each_mut();
    for take in takes.iter_mut() {
        let width = take.width();
        let Some(lane) = lanes.get_mut(usize::from(take.lane)) else {
            continue;
        };
        let filters = lane.filters(take.on);
        for (channel, block) in take.audio.iter_mut().enumerate().take(width) {
            if let Some(entry) = planar.get_mut(group.enter(channel, &filters)) {
                *entry = block;
            }
        }
    }
    group.filters(kernels, &mut planar);
    let mut place = 0;
    for take in takes {
        let width = take.width();
        let Some(lane) = lanes.get_mut(usize::from(take.lane)) else {
            continue;
        };
        let mut filters = lane.filters(take.on);
        for channel in 0..width {
            group.leave(place, channel, &mut filters);
            place += 1;
        }
        settle(&mut filters);
    }
}

fn one_by_one(takes: &mut [Take], lanes: &mut [Lane]) {
    for take in takes {
        let Some(lane) = lanes.get_mut(usize::from(take.lane)) else {
            continue;
        };
        let filters = lane.filters(take.on);
        match (take.width(), &mut take.audio) {
            (0, _) => {}
            (1, [mono, _]) => alone(filters, core::array::from_mut(mono)),
            (_, stereo) => alone(filters, stereo),
        }
    }
}

/// Third step: edges, the spatial stage and the buses.
pub(crate) fn deliver(lane: &mut Lane, voice: &mut Voice, take: &mut Take, cx: &mut Context<'_>) {
    let now = cx.now;
    let (audio, channels, shape) = (&mut take.audio, take.channels, lane.shape);
    if channels == 0 {
        return;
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
        out = *audio;
        spread_out(&mut out, channels, from.flat, to.flat);
    }
    let mut reflected = SILENCE;
    let mut rings = false;
    if let Some(placement) = &voice.placement
        && (from.space != 0.0 || to.space != 0.0)
    {
        if channels == 2 {
            let [left, right] = &mut *audio;
            for (l, r) in left.iter_mut().zip(right) {
                *l = 0.5 * (*l + *r);
            }
        }
        let [mono, _] = &mut *audio;
        let mut direct = SILENCE;
        let mut outlet = Outlet {
            parts: cx.parts,
            mixer: cx.mixer,
            listener: cx.listener,
            lane: usize::from(lane.index),
            voice: voice.id,
            bus: usize::from(voice.bus),
            space: [from.space, to.space],
            lowpass_octaves: voice.lowpass.value + shape.lowpass,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sweep_goes_where_the_full_design_of_the_filter_would() {
        for rate in [22_050.0, 48_000.0, 192_000.0] {
            for step in 0..2_000 {
                let hz = (step as f32 * (15.0 / 2_000.0)).exp2();
                for kind in [SvfKind::LowPass, SvfKind::HighPass] {
                    let full = SvfCoefficients::new(kind, hz, 0.0, FRAC_1_SQRT_2, rate);
                    assert_eq!(sweep(hz, rate).to_bits(), full.g.to_bits(), "{hz} Hz");
                }
            }
        }
    }
}
