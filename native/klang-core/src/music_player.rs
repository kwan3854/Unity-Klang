//! Interactive music (section 7.3): tracks of aligned stems, transitions, stingers and the events of
//! the musical grid.
//!
//! A deck plays one track. All its stems share one read position, so they cannot drift apart. Bars
//! are a function of the source position: the grid is anchored again on every loop pass, from the
//! number of the pass and never from the last anchor.

use crate::abi::*;
use crate::clip::{ClipData, ClipFeed, LoopRegion};
use crate::dsp::{Fade, HalfBand, Playhead};
use crate::encoded::{Place, Reader};
use crate::events::Outbox;
use crate::lane::{Context, STEAL_MS};
use crate::live::Stage;
use crate::mixer::mix;
use crate::music::MusicClock;
use crate::resample::{Cursor, Resampler, Scratch};
use crate::rt::{QUANTUM, SILENCE, Stereo, at, limit};
use crate::store::{Assets, Kind};
use crate::stream::apply_fade;
use crate::voice::{Edge, NEVER, slot_of};
use alloc::boxed::Box;
use core::sync::atomic::Ordering::Acquire;
float_math!();

const STEMS: usize = KLANG_MAX_MUSIC_STEMS as usize;
/// Decks that may sound at once, one of them a spare for fast changes.
const DECKS: usize = 5;
const STINGERS: usize = 4;
pub const MARKERS: u32 = 256;
/// Shorter loops are a mistake, not music.
const SHORTEST_LOOP: u64 = 256;
const EDGE_MS: f32 = 1.0;

/// A track as the audio thread sees it.
#[derive(Debug)]
pub struct Track {
    bus: usize,
    count: usize,
    stems: [u64; STEMS],
    gains: [f32; STEMS],
    regions: [LoopRegion; STEMS],
    frames: u64,
    /// Engine samples per source frame as a fraction.
    rates: (u32, u32),
    /// The grid, not anchored yet.
    clock: MusicClock,
    downbeat: u64,
    looped: Option<(u64, u64)>,
    /// Sorted by frame.
    markers: Box<[KlangMusicMarker]>,
    user_data: u64,
}

impl Track {
    /// `clips` finds the stems. Bus and struct size are the caller's business.
    pub fn build<'a>(
        desc: &KlangMusicTrackDesc,
        markers: &[KlangMusicMarker],
        sample_rate: u32,
        clips: impl Fn(u64) -> Option<&'a ClipData>,
    ) -> Result<Self, KlangStatus> {
        let invalid = KlangStatus::InvalidArgument;
        let count = desc.stem_count as usize;
        if !(1..=STEMS).contains(&count) || desc.reserved != 0 || desc.marker_count > MARKERS {
            return Err(invalid);
        }
        let clock = MusicClock::new(
            &KlangMusicClockDesc {
                bpm: desc.bpm,
                beats_per_bar: desc.beats_per_bar,
                beat_unit: desc.beat_unit,
                subdivisions: desc.subdivisions,
                ..Default::default()
            },
            sample_rate,
        )
        .ok_or(invalid)?;
        let first = clips(desc.stems[0]).ok_or(KlangStatus::InvalidHandle)?;
        let looped = match (desc.loop_start_frame, desc.loop_end_frame) {
            (_, 0) => None,
            (start, end)
                if end <= first.frames
                    && end.checked_sub(start).is_some_and(|n| n >= SHORTEST_LOOP) =>
            {
                Some((start, end))
            }
            _ => return Err(invalid),
        };
        let mut regions = [LoopRegion::default(); STEMS];
        for (index, region) in regions.iter_mut().enumerate().take(count) {
            let clip = clips(desc.stems[index]).ok_or(KlangStatus::InvalidHandle)?;
            if (clip.frames, clip.sample_rate) != (first.frames, first.sample_rate) {
                return Err(invalid);
            }
            if let Some((start, end)) = looped {
                *region = clip.loop_region(start, end).ok_or(invalid)?;
            }
        }
        let sorted = markers.is_sorted_by_key(|marker| marker.frame);
        let inside = markers.iter().all(|marker| {
            marker.frame <= first.frames && marker.flags == 0 && marker.marker_id != 0
        });
        let gains_ok = desc.stem_gain[..count]
            .iter()
            .all(|gain| (0.0..=4.0).contains(gain));
        if !sorted || !inside || !gains_ok || desc.first_downbeat_frame > first.frames {
            return Err(invalid);
        }
        Ok(Self {
            bus: desc.bus as usize,
            count,
            stems: desc.stems,
            gains: desc.stem_gain,
            regions,
            frames: first.frames,
            rates: (sample_rate, first.sample_rate),
            clock,
            downbeat: desc.first_downbeat_frame,
            looped,
            markers: markers.into(),
            user_data: desc.user_data,
        })
    }

    pub fn heap_bytes(&self) -> usize {
        size_of_val(&*self.markers)
    }

    pub fn stems(&self) -> &[u64] {
        self.stems.get(..self.count).unwrap_or_default()
    }

    fn bounds(&self) -> (u32, u32) {
        self.looped
            .map_or((0, self.frames as u32), |(a, b)| (a as u32, b as u32))
    }

    fn passes(&self, entry: u64) -> u32 {
        if self.looped.is_some_and(|(_, end)| entry < end) {
            u32::MAX
        } else {
            0
        }
    }

    /// Source frames of one tick.
    fn frames_per_tick(&self) -> f64 {
        self.clock.samples_per_tick * f64::from(self.rates.1) / f64::from(self.rates.0.max(1))
    }

    /// First tick at or after a source frame. A tick belongs to the frame it is nearest to, because
    /// loops and entries are drawn on whole frames.
    fn tick_at(&self, frame: u64) -> u64 {
        let past = frame as f64 - self.downbeat as f64 - 0.5;
        (past / self.frames_per_tick()).ceil().max(0.0) as u64
    }

    pub fn has_marker(&self, id: u32) -> bool {
        self.marker(id).is_some()
    }

    fn marker(&self, id: u32) -> Option<&KlangMusicMarker> {
        self.markers.iter().find(|marker| marker.marker_id == id)
    }
}

/// Where a deck entered its track. Turns source frames into samples without adding up errors.
#[derive(Clone, Copy, Debug, Default)]
struct Anchor {
    start: u64,
    entry: u64,
    /// Loop passes finished so far.
    pass: u64,
    /// Number of the first tick beyond this pass.
    tick_end: u64,
    /// Sample at which this pass ends: the loop end or the end of the track.
    until: u64,
}

impl Anchor {
    /// Time of a source frame in this pass, as a sample and a fraction.
    fn time(&self, track: &Track, frame: u64) -> (i64, f64) {
        let length = track.looped.map_or(0, |(start, end)| end - start);
        let frames =
            i128::from(frame) - i128::from(self.entry) + i128::from(self.pass) * i128::from(length);
        let rate = i128::from(track.rates.1.max(1));
        let scaled = frames * i128::from(track.rates.0);
        // Rounds down for negative times too.
        let mut whole = scaled / rate;
        let mut rest = scaled % rate;
        if rest < 0 {
            whole -= 1;
            rest += rate;
        }
        let whole = (self.start as i64).saturating_add(whole as i64);
        (whole, rest as f64 / rate as f64)
    }

    fn sample(&self, track: &Track, frame: u64) -> u64 {
        let (whole, fraction) = self.time(track, frame);
        whole.saturating_add(i64::from(fraction >= 0.5)).max(0) as u64
    }

    fn clock(&self, track: &Track) -> MusicClock {
        let (whole, fraction) = self.time(track, track.downbeat);
        track.clock.anchored(whole, fraction)
    }

    /// Fills in the end of the pass.
    fn close(mut self, track: &Track) -> Self {
        let end = track.looped.map_or(track.frames, |(_, end)| end);
        // An entry behind the loop end plays on to the end of the track.
        let end = if self.pass == 0 && self.entry >= end {
            track.frames
        } else {
            end
        };
        self.until = self.sample(track, end);
        self.tick_end = track.tick_at(end);
        self
    }

    fn loops(&self, track: &Track) -> bool {
        track
            .looped
            .is_some_and(|(_, end)| self.pass > 0 || self.entry < end)
    }

    fn next(&self, track: &Track) -> Self {
        Self {
            pass: self.pass + 1,
            ..*self
        }
        .close(track)
    }
}

/// S-curve of a stem gain.
#[derive(Clone, Copy, Debug)]
struct Glide {
    from: f32,
    to: f32,
    start: u64,
    frames: f32,
}

impl Glide {
    fn value(&self, now: u64) -> f32 {
        let t = now.saturating_sub(self.start) as f32 / self.frames.max(1.0);
        self.from + (self.to - self.from) * Fade::SCurve.gain(t)
    }
}

/// The control side sends changes for dormant segments too. Keep the latest
/// target and any future quantized change independently of deck lifetimes.
#[derive(Clone, Copy, Debug, Default)]
struct Setting {
    gain: Option<f32>,
    next: Option<Glide>,
}

impl Setting {
    fn advance(&mut self, time: u64) {
        if let Some(next) = self.next
            && next.start <= time
        {
            self.gain = Some(next.to);
            self.next = None;
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct TrackMix {
    track: u64,
    settings: [Setting; STEMS],
}

#[derive(Clone, Copy, Debug)]
struct Stem {
    glide: Glide,
    /// Takes over at its start.
    next: Option<Glide>,
    resampler: Resampler,
    /// Its clip has been destroyed.
    dying: bool,
}

#[derive(Debug)]
struct Deck {
    /// 0 = free.
    track: u64,
    anchor: Anchor,
    head: Playhead,
    wrapped: bool,
    rise: Option<Edge>,
    fall: Option<Edge>,
    stems: [Stem; STEMS],
}

#[derive(Debug)]
struct Stinger {
    /// 0 = free.
    clip: u64,
    start: u64,
    gain: f32,
    head: Playhead,
    fall: Option<Edge>,
    resampler: Resampler,
}

#[derive(Clone, Copy, Debug)]
struct Pending {
    at: u64,
    change: KlangMusicTransition,
    deck: Option<usize>,
    /// Boundaries missed so far.
    tries: u32,
    /// How long it may go without a deck or a ring to reserve.
    retry_until: u64,
}

/// The music of one engine.
#[derive(Debug)]
pub struct Player {
    sample_rate: u32,
    decks: Box<[Deck; DECKS]>,
    /// The deck that owns the grid.
    current: Option<usize>,
    /// Grid of the current pass, or the free-running clock.
    clock: Option<MusicClock>,
    next_tick: u64,
    next_marker: usize,
    pending: Option<Pending>,
    mixes: Box<[TrackMix]>,
    rendered_until: u64,
    stingers: [Stinger; STINGERS],
    scratch: Box<Scratch>,
    half_band: HalfBand,
    /// Transitions requested so far.
    pub transitions: u64,
}

impl Player {
    pub fn new(sample_rate: u32) -> Self {
        Self::with_tracks(sample_rate, 64)
    }

    pub(crate) fn with_tracks(sample_rate: u32, tracks: usize) -> Self {
        let deck = |_| Deck {
            track: 0,
            anchor: Anchor::default(),
            head: Playhead::default(),
            wrapped: false,
            rise: None,
            fall: None,
            stems: [Stem {
                glide: Glide {
                    from: 0.0,
                    to: 0.0,
                    start: 0,
                    frames: 1.0,
                },
                next: None,
                resampler: Resampler::default(),
                dying: false,
            }; STEMS],
        };
        Self {
            sample_rate,
            decks: Box::new(core::array::from_fn(deck)),
            current: None,
            clock: None,
            next_tick: 0,
            next_marker: 0,
            pending: None,
            mixes: vec![TrackMix::default(); tracks].into_boxed_slice(),
            rendered_until: 0,
            stingers: core::array::from_fn(|_| Stinger {
                clip: 0,
                start: 0,
                gain: 0.0,
                head: Playhead::default(),
                fall: None,
                resampler: Resampler::default(),
            }),
            scratch: Scratch::new(),
            half_band: HalfBand::new(),
            transitions: 0,
        }
    }

    pub fn heap_bytes(&self) -> usize {
        size_of_val(&*self.decks) + size_of_val(&*self.mixes) + size_of::<Scratch>()
    }

    fn frames(&self, ms: f32) -> f32 {
        limit(ms, 0.0, 3.6e6) * 0.001 * self.sample_rate as f32
    }

    /// Samples per beat while a grid runs.
    pub fn beat(&self) -> Option<f64> {
        let clock = self.clock?;
        Some(clock.samples_per_tick * f64::from(clock.ticks_per_beat))
    }

    /// Whether a track sounds or is about to.
    pub fn busy(&self) -> bool {
        self.current.is_some()
            || self
                .pending
                .is_some_and(|pending| pending.change.track != 0)
    }

    /// Runs the free clock, unless a track owns the grid.
    pub fn set_clock(&mut self, clock: Option<MusicClock>, now: u64) {
        if self.current.is_some() {
            return;
        }
        self.clock = clock.map(|clock| {
            if clock.origin() == 0 {
                clock.anchored(now as i64, 0.0)
            } else {
                clock
            }
        });
        self.next_tick = self.clock.map_or(0, |clock| clock.next_tick(now, 1));
    }

    fn playing<'a>(&self, assets: &'a Assets) -> Option<(&Deck, &'a Track)> {
        let deck = self.decks.get(self.current?)?;
        Some((deck, assets.tracks.get(deck.track)?))
    }

    /// First sample at or after `sample` on a multiple of `every` ticks.
    fn boundary(&self, sample: u64, every: u32, assets: &Assets) -> Option<u64> {
        let clock = self.clock?;
        let tick = clock.next_tick(sample, every);
        if let Some((deck, track)) = self.playing(assets)
            && tick >= deck.anchor.tick_end
            && deck.anchor.loops(track)
        {
            let next = deck.anchor.next(track);
            let start = track.looped.map_or(0, |(start, _)| start);
            let every = u64::from(every.max(1));
            let first = track.tick_at(start).div_ceil(every) * every;
            return Some(next.clock(track).sample_of(first).max(sample));
        }
        Some(clock.sample_of(tick))
    }

    /// First marker `id` (0 = any) of the playing track at or after `sample`.
    fn marker(&self, sample: u64, id: u32, assets: &Assets) -> Option<u64> {
        let (deck, track) = self.playing(assets)?;
        let find = |anchor: &Anchor, from: u64, to: u64| {
            track
                .markers
                .iter()
                .filter(|marker| (id == 0 || marker.marker_id == id) && marker.frame >= from)
                .filter(|marker| marker.frame < to)
                .map(|marker| anchor.sample(track, marker.frame))
                .find(|time| *time >= sample)
        };
        let entry = if deck.anchor.pass == 0 {
            deck.anchor.entry
        } else {
            0
        };
        if !deck.anchor.loops(track) {
            return find(&deck.anchor, entry, u64::MAX);
        }
        let (start, end) = track.looped?;
        find(
            &deck.anchor,
            entry.max(if deck.anchor.pass == 0 { 0 } else { start }),
            end,
        )
        .or_else(|| find(&deck.anchor.next(track), start, end))
    }

    /// When a request made at `sample` takes effect (section 7.2).
    pub fn quantize(&self, sample: u64, quantize: u32, marker: u32, assets: &Assets) -> u64 {
        let Some(clock) = self.clock else {
            return sample;
        };
        let bar = clock.ticks_per_bar();
        let time = match quantize {
            KLANG_QUANTIZE_NEXT_BEAT => self.boundary(sample, clock.ticks_per_beat, assets),
            KLANG_QUANTIZE_NEXT_BAR => self.boundary(sample, bar, assets),
            KLANG_QUANTIZE_NEXT_MARKER => self
                .marker(sample, marker, assets)
                .or_else(|| self.boundary(sample, bar, assets)),
            _ => None,
        };
        time.unwrap_or(sample)
    }

    /// Replaces any transition that has not started.
    pub fn transition(&mut self, change: &KlangMusicTransition, now: u64, assets: &Assets) {
        self.transitions += 1;
        let at = self.quantize(now, change.quantize, change.exit_marker, assets);
        self.pending = Some(Pending {
            at,
            change: *change,
            deck: None,
            tries: 0,
            retry_until: at.saturating_add(u64::from(self.sample_rate)),
        });
    }

    pub fn set_stem_gain(&mut self, track: u64, stem: usize, gain: f32, ramp_ms: f32, start: u64) {
        let frames = self.frames(ramp_ms).max(QUANTUM as f32);
        let next = Some(Glide {
            from: 0.0,
            to: gain,
            start,
            frames,
        });
        if let Some(mix) = self.mixes.get_mut(slot_of(track)) {
            if mix.track != track {
                *mix = TrackMix {
                    track,
                    ..Default::default()
                };
            }
            if let Some(setting) = mix.settings.get_mut(stem) {
                setting.advance(self.rendered_until);
                setting.next = next;
            }
        }
        for deck in self.decks.iter_mut().filter(|deck| deck.track == track) {
            if let Some(stem) = deck.stems.get_mut(stem).filter(|stem| !stem.dying) {
                stem.next = next;
            }
        }
    }

    /// Fades out whatever plays the asset within 5 ms.
    pub fn retire(&mut self, kind: Kind, id: u64, now: u64, assets: &Assets) {
        let frames = self.frames(STEAL_MS);
        let fall = |edge: Option<Edge>| match edge {
            Some(edge) => edge.hurried(now, frames),
            None => Edge::new(now, frames, false, Fade::EqualPower),
        };
        if kind == Kind::Track {
            if self
                .pending
                .is_some_and(|pending| pending.change.track == id)
            {
                self.pending = None;
            }
            for (index, deck) in self.decks.iter_mut().enumerate() {
                if deck.track == id {
                    deck.fall = Some(fall(deck.fall));
                    if self.current == Some(index) {
                        (self.current, self.clock) = (None, None);
                    }
                }
            }
        }
        if kind != Kind::Clip {
            return;
        }
        for deck in self.decks.iter_mut().filter(|deck| deck.track != 0) {
            let Some(track) = assets.tracks.get(deck.track) else {
                continue;
            };
            for (stem, clip) in deck.stems.iter_mut().zip(track.stems()) {
                if *clip == id {
                    stem.dying = true;
                    stem.next = Some(Glide {
                        from: 0.0,
                        to: 0.0,
                        start: now,
                        frames,
                    });
                }
            }
        }
        for stinger in &mut self.stingers {
            if stinger.clip == id {
                stinger.fall = Some(fall(stinger.fall));
            }
        }
        if let Some(pending) = &mut self.pending
            && pending.change.stinger == id
        {
            pending.change.stinger = 0;
        }
    }

    /// Whether the asset may still be read at `now`.
    pub fn uses(&self, kind: Kind, id: u64, now: u64, assets: &Assets) -> bool {
        match kind {
            Kind::Track => self.decks.iter().any(|deck| deck.track == id),
            Kind::Clip => {
                let sounding = |glide: &Glide| {
                    now.saturating_sub(glide.start) as f32 <= glide.frames + QUANTUM as f32
                };
                let stem = |deck: &Deck| {
                    assets.tracks.get(deck.track).is_some_and(|track| {
                        deck.stems.iter().zip(track.stems()).any(|(stem, clip)| {
                            *clip == id && (stem.next.is_some() || sounding(&stem.glide))
                        })
                    })
                };
                self.decks.iter().any(stem)
                    || self.stingers.iter().any(|stinger| stinger.clip == id)
            }
            _ => false,
        }
    }

    /// The position at `sample`, the edge of the next quantum.
    pub fn position(&self, sample: u64, assets: &Assets) -> KlangMusicPosition {
        let Some(clock) = self.clock else {
            return KlangMusicPosition {
                sample_time: sample,
                ..Default::default()
            };
        };
        let next = |every| {
            self.boundary(sample.saturating_add(1), every, assets)
                .unwrap_or(sample)
        };
        KlangMusicPosition {
            track: self.playing(assets).map_or(0, |(deck, _)| deck.track),
            next_beat_sample: next(clock.ticks_per_beat),
            next_bar_sample: next(clock.ticks_per_bar()),
            ..clock.position(sample)
        }
    }

    // ---- Audio ------------------------------------------------------------------------------

    /// Renders one quantum into the buses and reports what happened on the grid.
    pub fn render(&mut self, cx: &mut Context<'_>) {
        let end = cx.now + QUANTUM as u64;
        if let Some(pending) = self.pending.take() {
            self.prepare(pending, end, cx);
        }
        self.rendered_until = end;
        self.report(end, cx.assets, cx.outbox);
        for index in 0..DECKS {
            self.render_deck(index, cx);
        }
        for index in 0..STINGERS {
            self.render_stinger(index, cx);
        }
        cx.parts.lap(Stage::Sources);
    }

    /// Prime at the actual entry frame. A late worker must not take the
    /// outgoing grid, trigger the stinger or start either fade.
    fn prepare(&mut self, mut pending: Pending, end: u64, cx: &mut Context<'_>) {
        let change = &pending.change;
        let time = pending.at.max(cx.now);
        let mut entry = 0;
        let (mut ready, mut full) = (true, false);
        if change.track != 0 {
            let Some(track) = cx.assets.tracks.get(change.track) else {
                return;
            };
            entry = if change.sync_position != 0 {
                self.same_position(track, time, cx.assets)
            } else {
                track
                    .marker(change.entry_marker)
                    .map_or(0, |marker| marker.frame)
            };
            // Do not short-circuit on a cold reader: start every stem together.
            for (stem, &id) in track.stems().iter().enumerate() {
                let Some(clip) = cx.assets.clips.get(id) else {
                    return;
                };
                if cx.assets.clips.is_leaving(id) {
                    return;
                }
                let Some(encoded) = clip.encoded().filter(|e| e.asset.stream()) else {
                    continue;
                };
                if encoded.asset.failed.load(Acquire) {
                    return;
                }
                let deck = pending
                    .deck
                    .or_else(|| self.decks.iter().position(|d| d.track == 0));
                pending.deck = deck;
                let filled = deck
                    .zip(cx.parts.media.get_mut())
                    .and_then(|(deck, media)| {
                        media.prepare_stem(
                            Reader::Stem { deck, stem },
                            encoded,
                            entry as u32,
                            track.passes(entry),
                            track.bounds(),
                        )
                    });
                ready &= filled == Some(true);
                full |= filled.is_none();
            }
        }
        if time < end {
            if ready {
                self.report(time, cx.assets, cx.outbox);
                self.begin(&pending, time, entry, cx);
                return;
            }
            // Without a spare reader it may never be ready, so do not hold the others for ever.
            // A slow disk is only late: the old deck plays on until the new one can take over.
            // A replacement or stop still wins.
            if !full {
                pending.retry_until = end.saturating_add(u64::from(self.sample_rate));
            } else if time >= pending.retry_until {
                return;
            }
            let mut from = end;
            if change.sync_position != 0 && self.clock.is_some() {
                // Every retry aims at a new frame and drops what the ring holds. Leave more time
                // on each, but stay in this pass: the grid is known up to the start of the next.
                let lead = u64::from(self.sample_rate / 10) << pending.tries.min(3);
                let room = self
                    .playing(cx.assets)
                    .map_or(u64::MAX, |(deck, _)| deck.anchor.until.saturating_sub(end));
                from = end.saturating_add(lead.min(room));
                pending.tries = pending.tries.saturating_add(1);
            }
            pending.at = self.quantize(from, change.quantize, change.exit_marker, cx.assets);
        }
        self.pending = Some(pending);
    }

    /// Source frame at which `next` sits on the same bar and beat as the playing track at `time`.
    fn same_position(&self, next: &Track, time: u64, assets: &Assets) -> u64 {
        let Some(mut clock) = self.clock else {
            return 0;
        };
        if let Some((deck, track)) = self.playing(assets)
            && time >= deck.anchor.until
        {
            if !deck.anchor.loops(track) {
                return 0;
            }
            clock = deck.anchor.next(track).clock(track);
        }
        let position = clock.position(time);
        let beat = f64::from(position.beat) + f64::from(position.beat_phase);
        let per_beat = next.frames_per_tick() * f64::from(next.clock.ticks_per_beat);
        let bars = f64::from(position.bar) * f64::from(next.clock.beats_per_bar);
        let frame = next.downbeat as f64 + (bars + beat) * per_beat;
        let (start, end) = next.looped.unwrap_or((next.downbeat, next.frames));
        let length = end.saturating_sub(start).max(1) as f64;
        let mut frame = frame;
        if frame >= end as f64 {
            frame = start as f64 + (frame - start as f64) % length;
        }
        (frame.round() as u64).min(next.frames)
    }

    fn begin(&mut self, pending: &Pending, time: u64, entry: u64, cx: &mut Context<'_>) {
        let change = &pending.change;
        let curve = Fade::from_abi(change.fade_curve).unwrap_or(Fade::EqualPower);
        let edge = self.frames(EDGE_MS);
        let track = cx.assets.tracks.get(change.track);
        let out = self.frames(change.fade_out_ms).max(edge);
        if let Some(old) = self
            .current
            .take()
            .and_then(|index| self.decks.get_mut(index))
        {
            old.fall = Some(Edge::new(time, out, false, curve.gentle(out, edge)));
            self.clock = None;
        }
        if let Some(track) = track {
            let place = self.free_deck(time, pending.deck);
            let fade_in = self.frames(change.fade_in_ms);
            let rise = if fade_in > 0.0 {
                let curve = curve.gentle(fade_in, edge);
                Some(Edge::new(time, fade_in.max(edge), true, curve))
            } else {
                (entry != 0).then(|| Edge::new(time, edge, true, Fade::Linear))
            };
            let anchor = Anchor {
                start: time,
                entry,
                ..Default::default()
            }
            .close(track);
            let clock = anchor.clock(track);
            if let Some(deck) = self.decks.get_mut(place) {
                deck.track = change.track;
                deck.anchor = anchor;
                deck.head = Playhead {
                    position: entry << 32,
                    step: Playhead::step_for(1.0, track.rates.1, track.rates.0),
                };
                deck.wrapped = false;
                (deck.rise, deck.fall) = (rise, None);
                let settings = self
                    .mixes
                    .get(slot_of(change.track))
                    .filter(|m| m.track == change.track)
                    .map_or_else(Default::default, |m| m.settings);
                for ((stem, authored), mut setting) in
                    deck.stems.iter_mut().zip(track.gains).zip(settings)
                {
                    setting.advance(time);
                    let gain = setting.gain.unwrap_or(authored);
                    *stem = Stem {
                        glide: Glide {
                            from: gain,
                            to: gain,
                            start: 0,
                            frames: 1.0,
                        },
                        next: setting.next,
                        resampler: Resampler::default(),
                        dying: false,
                    };
                }
            }
            self.current = Some(place);
            self.next_tick = clock.next_tick(time, 1).max(track.tick_at(entry));
            self.next_marker = track.markers.partition_point(|marker| marker.frame < entry);
            self.clock = Some(clock);
        }
        cx.outbox.event(KlangEvent {
            kind: KLANG_EVENT_MUSIC_TRANSITION,
            sample_time: time,
            track: change.track,
            user_data: track.map_or(0, |track| track.user_data),
            ..Default::default()
        });
        self.sting(change, time, cx.assets);
    }

    /// A deck for a new track. If that leaves none, the quietest of the others has to hurry.
    fn free_deck(&mut self, now: u64, reserved: Option<usize>) -> usize {
        let quietest = |decks: &[Deck; DECKS], skip: usize| {
            let level = |deck: &Deck| deck.fall.map_or(2.0, |fall| fall.position(now));
            decks
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != skip)
                .min_by(|a, b| level(a.1).total_cmp(&level(b.1)))
                .map_or(0, |(index, _)| index)
        };
        let free = |decks: &[Deck; DECKS]| decks.iter().position(|deck| deck.track == 0);
        let place = reserved
            .or_else(|| free(&self.decks))
            .unwrap_or_else(|| quietest(&self.decks, DECKS));
        let others = self.decks.iter().enumerate();
        let spare = others
            .filter(|(index, deck)| *index != place && deck.track == 0)
            .count();
        if spare == 0 {
            let frames = self.frames(STEAL_MS);
            let index = quietest(&self.decks, place);
            if let Some(deck) = self.decks.get_mut(index) {
                deck.fall = deck.fall.map(|fall| fall.hurried(now, frames));
            }
        }
        place
    }

    fn sting(&mut self, change: &KlangMusicTransition, time: u64, assets: &Assets) {
        let Some(clip) = assets.clips.get(change.stinger) else {
            return;
        };
        // The oldest one makes room if all are busy.
        let slot = self
            .stingers
            .iter_mut()
            .min_by_key(|stinger| if stinger.clip == 0 { 0 } else { stinger.start });
        if let Some(stinger) = slot {
            *stinger = Stinger {
                clip: change.stinger,
                start: time,
                gain: change.stinger_gain,
                head: Playhead {
                    position: 0,
                    step: Playhead::step_for(1.0, clip.sample_rate, self.sample_rate),
                },
                fall: None,
                resampler: Resampler::default(),
            };
        }
    }

    /// Emits every tick and marker before `end` that has not been reported yet.
    fn report(&mut self, end: u64, assets: &Assets, outbox: &mut Outbox) {
        // A loop is longer than two quanta at any rate, so this ends early.
        for _ in 0..4 {
            let Some(clock) = self.clock else { return };
            let playing = self
                .playing(assets)
                .map(|(deck, track)| (deck.anchor, track));
            let (track, until, tick_end) = match &playing {
                Some((anchor, track)) => (Some(*track), anchor.until, anchor.tick_end),
                None => (None, NEVER, NEVER),
            };
            let id = self
                .current
                .and_then(|index| self.decks.get(index))
                .map_or(0, |deck| deck.track);
            let over = until <= end;
            // At most one tick per sample, whatever the tempo.
            for _ in 0..QUANTUM {
                let time = clock.sample_of(self.next_tick);
                if self.next_tick >= tick_end || !over && time >= end {
                    break;
                }
                let (bar, beat, subdivision) = clock.split(self.next_tick);
                let kind = match (beat, subdivision) {
                    (0, 0) => KLANG_EVENT_MUSIC_BAR,
                    (_, 0) => KLANG_EVENT_MUSIC_BEAT,
                    _ => KLANG_EVENT_MUSIC_SUBDIVISION,
                };
                outbox.event(KlangEvent {
                    kind,
                    sample_time: time.min(until),
                    track: id,
                    user_data: track.map_or(0, |track| track.user_data),
                    bar,
                    beat,
                    subdivision,
                    ..Default::default()
                });
                self.next_tick += 1;
            }
            let Some((anchor, track)) = playing else {
                return;
            };
            let last = if anchor.loops(track) {
                track.looped.map_or(track.frames, |(_, end)| end)
            } else {
                u64::MAX
            };
            while let Some(marker) = track.markers.get(self.next_marker) {
                let time = anchor.sample(track, marker.frame);
                if marker.frame >= last || !over && time >= end {
                    break;
                }
                let tick = clock.next_tick(time.saturating_add(1), 1).saturating_sub(1);
                let (bar, beat, subdivision) = clock.split(tick);
                outbox.event(KlangEvent {
                    kind: KLANG_EVENT_MUSIC_MARKER,
                    sample_time: time,
                    track: id,
                    user_data: track.user_data,
                    bar,
                    beat,
                    subdivision,
                    marker_id: marker.marker_id,
                    ..Default::default()
                });
                self.next_marker += 1;
            }
            if !over {
                return;
            }
            if !anchor.loops(track) {
                // The track is over, and with it the grid.
                (self.current, self.clock) = (None, None);
                return;
            }
            let next = anchor.next(track);
            let start = track.looped.map_or(0, |(start, _)| start);
            self.next_tick = track.tick_at(start);
            self.next_marker = track.markers.partition_point(|marker| marker.frame < start);
            self.clock = Some(next.clock(track));
            if let Some(deck) = self.current.and_then(|index| self.decks.get_mut(index)) {
                deck.anchor = next;
            }
        }
    }

    fn render_deck(&mut self, index: usize, cx: &mut Context<'_>) {
        let (now, end) = (cx.now, cx.now + QUANTUM as u64);
        let Some(deck) = self.decks.get_mut(index).filter(|deck| deck.track != 0) else {
            return;
        };
        let Some(track) = cx.assets.tracks.get(deck.track) else {
            deck.track = 0;
            return;
        };
        let offset = deck.anchor.start.saturating_sub(now).min(QUANTUM as u64) as usize;
        let passes = track.passes(deck.anchor.entry);
        let cursor = Cursor {
            head: deck.head,
            ..Default::default()
        };
        if track
            .stems()
            .iter()
            .filter_map(|id| cx.assets.clips.get(*id))
            .any(|clip| clip.encoded().is_some_and(|e| e.pending()))
        {
            return;
        }
        let mut group_fade: Option<(f32, f32)> = None;
        let mut sum = SILENCE;
        for (place, stem) in deck.stems.iter_mut().enumerate().take(track.count) {
            let from = stem.glide.value(now);
            if let Some(next) = stem.next
                && next.start < end
            {
                stem.glide = Glide {
                    from: stem.glide.value(next.start),
                    ..next
                };
                stem.next = None;
            }
            let to = stem.glide.value(end);
            let clip = cx.assets.clips.get(at(&track.stems, place));
            let muted = from == 0.0 && to == 0.0;
            let Some(clip) =
                clip.filter(|c| !muted || c.encoded().is_some_and(|e| e.asset.stream()))
            else {
                // Nothing to hear, so its interpolator starts afresh later.
                stem.resampler.reset();
                continue;
            };
            let mut audio = SILENCE;
            if let Some(encoded) = clip.encoded() {
                let reader = Reader::Stem {
                    deck: index,
                    stem: place,
                };
                let place = Place {
                    cursor: &cursor,
                    passes,
                    wrapped: deck.wrapped,
                    offset,
                };
                let media = cx.parts.media.get_mut();
                let feed = media.and_then(|media| {
                    media.feed_region(reader, clip, encoded, &place, track.bounds())
                });
                // A zero fader does not virtualize a synchronized music reader.
                if muted {
                    stem.resampler.reset();
                    continue;
                }
                let Some(feed) = feed else {
                    group_fade = Some((0., 0.));
                    stem.resampler.reset();
                    continue;
                };
                stem.resampler.render(
                    &feed,
                    &cursor,
                    &self.half_band,
                    &mut self.scratch,
                    &mut audio,
                    offset,
                );
                if let Some(fade) = feed.fade
                    && group_fade.is_none_or(|(a, b)| {
                        a + b * QUANTUM as f32 > fade.0 + fade.1 * QUANTUM as f32
                    })
                {
                    group_fade = Some(fade);
                }
            } else {
                let feed = ClipFeed {
                    clip,
                    passes,
                    wrapped: deck.wrapped,
                    region: track.regions.get(place),
                };
                stem.resampler.render(
                    &feed,
                    &cursor,
                    &self.half_band,
                    &mut self.scratch,
                    &mut audio,
                    offset,
                );
            }
            if clip.channels() == 1 {
                copy_left(&mut audio);
            }
            mix(&mut sum, &audio, [from, to]);
        }
        if let Some(fade) = group_fade {
            apply_fade(&mut sum, fade);
        }
        for edge in [&deck.rise, &deck.fall].into_iter().flatten() {
            edge.apply(now, &mut sum);
        }
        if let Some(input) = cx.mixer.input(track.bus) {
            mix(input, &sum, [1.0; 2]);
        }
        deck.head.advance((QUANTUM - offset) as u64, 0);
        if passes != 0
            && let Some((start, end)) = track.looped
        {
            deck.wrapped |= deck.head.wrap(start as u32, end as u32) > 0;
        }
        if deck.rise.is_some_and(|rise| rise.done(end)) {
            deck.rise = None;
        }
        let over = passes == 0 && deck.head.position >= track.frames << 32;
        if over || deck.fall.is_some_and(|fall| fall.done(end)) {
            deck.track = 0;
            if self.current == Some(index) {
                (self.current, self.clock) = (None, None);
            }
        }
    }

    fn render_stinger(&mut self, index: usize, cx: &mut Context<'_>) {
        let (now, end) = (cx.now, cx.now + QUANTUM as u64);
        let stinger = self.stingers.get_mut(index);
        let Some(stinger) = stinger.filter(|stinger| stinger.clip != 0) else {
            return;
        };
        let Some(clip) = cx.assets.clips.get(stinger.clip) else {
            stinger.clip = 0;
            return;
        };
        if clip.encoded().is_some_and(|e| e.pending()) {
            return;
        }
        let offset = stinger.start.saturating_sub(now).min(QUANTUM as u64) as usize;
        let cursor = Cursor {
            head: stinger.head,
            ..Default::default()
        };
        let mut audio = SILENCE;
        if let Some(encoded) = clip.encoded() {
            let place = Place {
                cursor: &cursor,
                passes: 0,
                wrapped: false,
                offset,
            };
            let media = cx.parts.media.get_mut();
            let feed = media
                .and_then(|media| media.feed(Reader::Stinger { index }, clip, encoded, &place));
            match feed {
                Some(feed) => {
                    stinger.resampler.render(
                        &feed,
                        &cursor,
                        &self.half_band,
                        &mut self.scratch,
                        &mut audio,
                        offset,
                    );
                    if let Some(fade) = feed.fade {
                        apply_fade(&mut audio, fade);
                    }
                }
                None => stinger.resampler.reset(),
            }
        } else {
            let feed = ClipFeed {
                clip,
                passes: 0,
                wrapped: false,
                region: None,
            };
            stinger.resampler.render(
                &feed,
                &cursor,
                &self.half_band,
                &mut self.scratch,
                &mut audio,
                offset,
            );
        }
        if clip.channels() == 1 {
            copy_left(&mut audio);
        }
        if let Some(fall) = &stinger.fall {
            fall.apply(now, &mut audio);
        }
        if let Some(input) = cx.mixer.input(KLANG_BUS_MUSIC as usize) {
            mix(input, &audio, [stinger.gain; 2]);
        }
        stinger.head.advance((QUANTUM - offset) as u64, 0);
        let over = stinger.head.position >= clip.frames << 32;
        if over || stinger.fall.is_some_and(|fall| fall.done(end)) {
            stinger.clip = 0;
        }
    }
}

fn copy_left([left, right]: &mut Stereo) {
    *right = *left;
}
