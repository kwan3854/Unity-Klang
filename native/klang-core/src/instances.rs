//! Event instances (SPEC 04 sections 1.3 and 3): polyphony, cooldown, culling and stealing, decided
//! before any voice exists. Control thread only; what an instance sounds like is in `modulation`.
//!
//! [`Instances::begin`] decides first and changes something afterwards, so a refusal leaves no
//! trace. Everything it needs has a fixed size and is allocated with the first definition.

use crate::abi::*;
use crate::dsp::{SILENCE_DB, gain_to_db};
use crate::hdr::{Hdr, Outlook};
use crate::modulation::{
    Begin, Definitions, Message, OWN_MODULATORS, OWN_RTPCS, ROUTES, Route, Shared, index_of, split,
    splitmix64,
};
use crate::parts::{Desk, Extra, Outcome, check};
use crate::source::strike_level;
use crate::spatial_stage::place;
use crate::valid;
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;
float_math!();

pub const CAPABILITIES: u32 = KLANG_CAP_EVENT_INSTANCES;

const EVENTS: usize = KLANG_MAX_EVENTS as usize;
const INSTANCES: usize = KLANG_MAX_INSTANCES as usize;
const GROUPS: usize = KLANG_MAX_POLYPHONY_GROUPS as usize;
/// Entries of the table with the last start per emitter, and how many of them one key may use.
const EMITTERS: usize = 4_096;
const PROBES: usize = 8;
/// Clips whose loudest moment is remembered.
const CLIPS: usize = 1_024;
/// Voices that may be waiting for their end before the list grows.
const LINKS: usize = 2 * KLANG_MAX_VIRTUAL_VOICES as usize;
/// Routes are handed out in blocks of this many.
const UNIT: usize = 4;
const UNITS: usize = ROUTES / UNIT;
/// A tail may read a route this long after its instance has ended.
const QUARANTINE_MS: u64 = 250;
/// Smaller changes of loudness than this do not reorder equals.
const LOUDNESS_STEP_DB: f32 = 0.1;

/// No start so far.
const NEVER: u64 = u64::MAX;

// ---- Rules --------------------------------------------------------------------------------------

/// Rules of an event, and where its routes are.
#[derive(Clone, Copy, Debug)]
struct Event {
    defined: bool,
    flags: u8,
    steal: u8,
    per_emitter: bool,
    group: u8,
    priority: u8,
    most: u16,
    routes: Span,
    cooldown: u32,
    cull_db: f32,
    max_distance: f32,
    content_db: f32,
    hdr_db: f32,
    fade_ms: f32,
}

impl Event {
    const NONE: Self = Self {
        defined: false,
        flags: 0,
        steal: 0,
        per_emitter: false,
        group: 0,
        priority: 128,
        most: 0,
        routes: Span::EMPTY,
        cooldown: 0,
        cull_db: SILENCE_DB,
        max_distance: 0.0,
        content_db: 0.0,
        hdr_db: 0.0,
        fade_ms: 0.0,
    };

    fn has(&self, flag: u32) -> bool {
        u32::from(self.flags) & flag != 0
    }
}

/// A limit that several events share. `most` is 0 for a group without one.
#[derive(Clone, Copy, Debug, Default)]
struct Group {
    most: u16,
    steal: u8,
}

// ---- Routes -------------------------------------------------------------------------------------

/// Routes of one event in the shared table: whole units from `unit` on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    unit: u16,
    count: u8,
}

impl Span {
    const EMPTY: Self = Self { unit: 0, count: 0 };

    fn units(self) -> core::ops::Range<usize> {
        let first = usize::from(self.unit);
        first..first + usize::from(self.count).div_ceil(UNIT)
    }

    fn first_route(self) -> usize {
        usize::from(self.unit) * UNIT
    }

    fn routes(self, shared: &Shared) -> impl Iterator<Item = Route> + '_ {
        let first = self.first_route();
        (first..first + usize::from(self.count)).filter_map(|index| shared.route(index))
    }
}

/// Who uses which part of the route table. The definition of an event and each of its instances hold
/// their span, and nobody writes to a span that is held.
#[derive(Debug)]
struct Book {
    taken: Box<[bool]>,
    /// Holders of the span that starts here, and whether an instance was ever among them.
    holders: Box<[u16]>,
    played: Box<[bool]>,
    /// Spans that a tail may still read, and until when.
    leaving: Vec<(Span, u64)>,
    quarantine: u64,
    /// Where to look first.
    next: usize,
}

impl Book {
    fn new(sample_rate: u32) -> Self {
        Self {
            taken: vec![false; UNITS].into_boxed_slice(),
            holders: vec![0; UNITS].into_boxed_slice(),
            played: vec![false; UNITS].into_boxed_slice(),
            leaving: Vec::with_capacity(INSTANCES),
            quarantine: u64::from(sample_rate) * QUARANTINE_MS / 1_000,
            next: 0,
        }
    }

    fn heap_bytes(&self) -> usize {
        UNITS * 4 + self.leaving.capacity() * size_of::<(Span, u64)>()
    }

    fn sweep(&mut self, now: u64) {
        let taken = &mut self.taken;
        self.leaving.retain(|(span, until)| {
            let stays = now < *until;
            if !stays {
                taken[span.units()].fill(false);
            }
            stays
        });
    }

    /// Finds room for `count` routes and holds it.
    fn take(&mut self, count: usize, now: u64) -> Outcome<Span> {
        if count == 0 {
            return Ok(Span::EMPTY);
        }
        self.sweep(now);
        let units = count.div_ceil(UNIT);
        let fits = |first: usize| {
            let part = self.taken.get(first..first + units);
            part.is_some_and(|part| part.iter().all(|taken| !taken))
        };
        let first = (self.next..UNITS).chain(0..self.next).find(|x| fits(*x));
        let first = first.ok_or(KlangStatus::CapacityExceeded)?;
        self.taken[first..first + units].fill(true);
        (self.holders[first], self.played[first]) = (1, false);
        self.next = (first + units) % UNITS;
        Ok(Span {
            unit: first as u16,
            count: count as u8,
        })
    }

    /// For an instance.
    fn hold(&mut self, span: Span) {
        if span.count > 0 {
            self.holders[usize::from(span.unit)] += 1;
            self.played[usize::from(span.unit)] = true;
        }
    }

    fn drop(&mut self, span: Span, now: u64) {
        if span.count == 0 {
            return;
        }
        let first = usize::from(span.unit);
        self.holders[first] -= 1;
        if self.holders[first] > 0 {
            return;
        }
        if self.played[first] {
            self.leaving.push((span, now + self.quarantine));
        } else {
            self.taken[span.units()].fill(false);
        }
    }
}

// ---- Instances ----------------------------------------------------------------------------------

/// What the rules compare. Kept close together, because every start looks at all of them.
#[derive(Clone, Copy, Debug)]
struct Live {
    emitter: u64,
    /// Loudness at the listener without the HDR window, and the level the event has in it.
    audible_db: f32,
    hdr_db: f32,
    distance: f32,
    /// Counts up with every start.
    order: u32,
    event: u16,
    /// Index of its [`Record`].
    record: u16,
    group: u8,
    bus: u8,
    /// Stolen or stopped, and only fading. It counts for nobody any more.
    leaving: bool,
}

const _: () = assert!(size_of::<Live>() == 32);

/// The rest of an instance.
#[derive(Clone, Copy, Debug)]
struct Record {
    /// 0 for a free place.
    id: KlangInstanceId,
    generation: u32,
    user_data: u64,
    /// Voices that have not ended.
    voices: u16,
    /// Index in the list of live ones.
    place: u16,
    routes: Span,
    priority: u8,
    keep_open: bool,
    /// It got a voice at some time.
    used: bool,
    /// `KLANG_END_*` for its event.
    reason: u8,
    /// Level of its loudest source times its own gain.
    source_db: f32,
    /// What the last update has found on the way to the listener, over all voices.
    way_db: f32,
}

impl Record {
    const FREE: Self = Self {
        id: 0,
        generation: 0,
        user_data: 0,
        voices: 0,
        place: 0,
        routes: Span::EMPTY,
        priority: 128,
        keep_open: false,
        used: false,
        reason: KLANG_END_FINISHED as u8,
        source_db: 0.0,
        way_db: SILENCE_DB,
    };
}

/// A voice of an instance.
#[derive(Clone, Copy, Debug)]
struct Link {
    voice: KlangVoiceId,
    record: u16,
    state: State,
    /// Fade of a theft that has not reached the audio thread yet, or negative.
    fade_ms: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Playing,
    /// Its slot says so, but the event with the reason is still on its way.
    Gone,
    Ended(u8),
}

/// Last start of an event at one emitter.
#[derive(Clone, Copy, Debug)]
struct Start {
    emitter: u64,
    at: u64,
    event: u32,
}

/// Everything admission needs, from the first definition on.
#[derive(Debug)]
struct Tables {
    events: Box<[Event]>,
    groups: [Group; GROUPS],
    /// Last start per event, and per event and emitter.
    starts: Box<[u64]>,
    emitters: Box<[Start]>,
    live: Vec<Live>,
    records: Box<[Record]>,
    free: Vec<u16>,
    links: Vec<Link>,
    /// Loudest moment of clips, by the low bits of their id.
    clips: Box<[(KlangClipId, f32)]>,
    book: Book,
    order: u32,
    seed: u64,
}

/// Rules, groups and live instances.
#[derive(Debug, Default)]
pub struct Instances {
    tables: Option<Box<Tables>>,
}

/// A candidate for making room.
#[derive(Clone, Copy, Debug)]
struct Victim {
    /// Index in the list of live ones.
    place: usize,
    level: f32,
    distance: f32,
    order: u32,
}

impl Victim {
    /// Whether the policy would rather take this one than `other`. Ties go to the older one.
    fn before(&self, other: &Self, steal: u8) -> bool {
        let older = (self.order.wrapping_sub(other.order) as i32) < 0;
        match u32::from(steal) {
            KLANG_STEAL_QUIETEST if self.level != other.level => self.level < other.level,
            KLANG_STEAL_FURTHEST if self.distance != other.distance => {
                self.distance > other.distance
            }
            _ => older,
        }
    }
}

/// The newcomer as the policies see it.
#[derive(Clone, Copy, Debug)]
struct Newcomer {
    level: f32,
    distance: f32,
}

impl Newcomer {
    /// Whether it may take the place of `victim`.
    fn beats(&self, victim: &Victim, steal: u8) -> bool {
        match u32::from(steal) {
            KLANG_STEAL_REJECT => false,
            KLANG_STEAL_QUIETEST => self.level > victim.level,
            KLANG_STEAL_FURTHEST => self.distance < victim.distance,
            _ => true,
        }
    }
}

impl Tables {
    fn new(config: &KlangEngineConfig) -> Self {
        Self {
            events: vec![Event::NONE; EVENTS].into_boxed_slice(),
            groups: [Group::default(); GROUPS],
            starts: vec![NEVER; EVENTS].into_boxed_slice(),
            emitters: vec![
                Start {
                    emitter: 0,
                    at: NEVER,
                    event: 0,
                };
                EMITTERS
            ]
            .into_boxed_slice(),
            live: Vec::with_capacity(INSTANCES),
            records: vec![Record::FREE; INSTANCES].into_boxed_slice(),
            free: (0..INSTANCES as u16).rev().collect(),
            links: Vec::with_capacity(LINKS),
            clips: vec![(0, 0.0); CLIPS].into_boxed_slice(),
            book: Book::new(config.sample_rate),
            order: 0,
            seed: config.random_seed,
        }
    }

    fn heap_bytes(&self) -> usize {
        size_of::<Self>()
            + size_of_val(&*self.events)
            + size_of_val(&*self.starts)
            + size_of_val(&*self.emitters)
            + self.live.capacity() * size_of::<Live>()
            + size_of_val(&*self.records)
            + self.free.capacity() * size_of::<u16>()
            + self.links.capacity() * size_of::<Link>()
            + size_of_val(&*self.clips)
            + self.book.heap_bytes()
    }

    // ---- Cooldown ---------------------------------------------------------------------------

    /// The places where the last start of `event` at `emitter` may be.
    fn probes(event: u32, emitter: u64) -> impl Iterator<Item = usize> {
        let first = splitmix64(emitter ^ u64::from(event) << 52) as usize;
        (0..PROBES).map(move |step| first.wrapping_add(step) % EMITTERS)
    }

    /// Frames until the event may start again.
    fn cooldown_left(&self, index: u32, emitter: u64, now: u64) -> u64 {
        let event = &self.events[index as usize];
        if event.cooldown == 0 {
            return 0;
        }
        let last = if event.per_emitter {
            Self::probes(index, emitter)
                .map(|at| &self.emitters[at])
                .find(|start| start.at != NEVER && start.event == index && start.emitter == emitter)
                .map_or(NEVER, |start| start.at)
        } else {
            self.starts[index as usize]
        };
        if last == NEVER {
            return 0;
        }
        u64::from(event.cooldown).saturating_sub(now.saturating_sub(last))
    }

    fn remember_start(&mut self, index: u32, emitter: u64, now: u64) {
        self.starts[index as usize] = now;
        if !self.events[index as usize].per_emitter || self.events[index as usize].cooldown == 0 {
            return;
        }
        // Its own entry, else a free one, else the oldest.
        let rank = |start: &Start| match start.at {
            NEVER => (1, 0),
            _ if start.event == index && start.emitter == emitter => (0, 0),
            at => (2, at),
        };
        let at = Self::probes(index, emitter).min_by_key(|at| rank(&self.emitters[*at]));
        if let Some(at) = at {
            self.emitters[at] = Start {
                emitter,
                at: now,
                event: index,
            };
        }
    }

    // ---- Loudness ---------------------------------------------------------------------------

    /// Level of the loudest part of a clip.
    fn clip_db(&mut self, id: KlangClipId, desk: &Desk<'_>) -> Outcome<f32> {
        let clip = desk.clips.get(id).ok_or(KlangStatus::InvalidHandle)?;
        let entry = &mut self.clips[id as usize % CLIPS];
        if entry.0 != id {
            // Each look covers two entries of the table, 4,096 frames each.
            let last = clip.frames.min(u64::from(u32::MAX)) as u32;
            let looks = (0..last).step_by(8_192);
            let loudest = looks.fold(0f32, |loudest, at| loudest.max(clip.rms_at(at, false)));
            *entry = (id, gain_to_db(loudest));
        }
        Ok(entry.1)
    }

    /// Level of the source of a new instance, before its gain.
    fn content_db(&mut self, desc: &KlangInstanceDesc, desk: &Desk<'_>) -> Outcome<f32> {
        match desc.source_kind {
            _ if desc.source == 0 => Ok(self.events[desc.event as usize].content_db),
            KLANG_SOURCE_CLIP => self.clip_db(desc.source, desk),
            // How hard it is hit is in the gain.
            KLANG_SOURCE_MODAL => Ok(gain_to_db(strike_level(&KlangModalTrigger {
                velocity_mps: 6.0,
                gain: 1.0,
                ..Default::default()
            }))),
            _ => Ok(self.events[desc.event as usize].content_db),
        }
    }

    // ---- Who has to go ----------------------------------------------------------------------

    /// Counts live instances that `in_scope` accepts and finds the first victim among them.
    fn survey(
        &self,
        steal: u8,
        outlook: &Outlook,
        in_scope: impl Fn(&Live) -> bool,
    ) -> (usize, Option<Victim>) {
        let (mut count, mut victim) = (0, None::<Victim>);
        for (place, live) in self.live.iter().enumerate() {
            if live.leaving || !in_scope(live) {
                continue;
            }
            count += 1;
            let next = Victim {
                place,
                level: outlook.level(live.audible_db, live.hdr_db, u32::from(live.bus)),
                distance: live.distance,
                order: live.order,
            };
            if victim.is_none_or(|victim| next.before(&victim, steal)) {
                victim = Some(next);
            }
        }
        (count, victim)
    }

    // ---- Ends -------------------------------------------------------------------------------

    /// Fades the voices of an instance out. What a full command ring refuses is sent again by the
    /// next update.
    fn steal(&mut self, record: u16, fade_ms: f32, desk: &mut Desk<'_>) {
        let entry = &mut self.records[usize::from(record)];
        entry.reason = KLANG_END_STOLEN as u8;
        let place = usize::from(entry.place);
        self.live[place].leaving = true;
        for link in self.links.iter_mut().filter(|link| link.record == record) {
            if link.state == State::Playing {
                let sent = desk.end_voice(link.voice, fade_ms, KLANG_END_STOLEN);
                link.fade_ms = if sent.is_ok() { -1.0 } else { fade_ms };
            }
        }
        desk.stats.instances.stolen += 1;
        if self.records[usize::from(record)].voices == 0 {
            self.finish(record, desk);
        }
    }

    /// Frees an instance and reports its end.
    fn finish(&mut self, index: u16, desk: &mut Desk<'_>) {
        let record = &mut self.records[usize::from(index)];
        let old = core::mem::replace(
            record,
            Record {
                generation: record.generation,
                ..Record::FREE
            },
        );
        desk.inbox.event(KlangEvent {
            kind: KLANG_EVENT_INSTANCE_ENDED,
            detail: u32::from(old.reason),
            sample_time: desk.now,
            user_data: old.user_data,
            ..Default::default()
        });
        self.book.drop(old.routes, desk.now);
        let place = usize::from(old.place);
        self.live.swap_remove(place);
        if let Some(moved) = self.live.get(place) {
            self.records[usize::from(moved.record)].place = place as u16;
        }
        self.free.push(index);
    }

    fn find(&self, instance: KlangInstanceId) -> Outcome<u16> {
        let index = index_of(instance);
        match self.records.get(index) {
            Some(record) if instance != 0 && record.id == instance => Ok(index as u16),
            _ => Err(KlangStatus::InvalidHandle),
        }
    }

    fn count(&self, desk: &mut Desk<'_>) {
        let live = self.live.iter().filter(|live| !live.leaving).count();
        desk.stats.instances.live = live as u32;
    }

    /// Follows an instance that moves: loudness and distance as if it started now.
    fn follow(&mut self, link: &Link, slot: usize, desk: &Desk<'_>) {
        let record = &mut self.records[usize::from(link.record)];
        let live = &mut self.live[usize::from(record.place)];
        if let Some(position) = desk.issued.get(slot).and_then(|issued| issued.position) {
            let from = desk.listener.position;
            let square = |(a, b): (f32, f32)| (a - b) * (a - b);
            let sum: f32 = position.into_iter().zip(from).map(square).sum();
            live.distance = sum.sqrt();
        }
        let Some(status) = desk.board.get(slot) else {
            return;
        };
        let generation = status.generation.load(Ordering::Acquire);
        let [heard, rms] = [&status.audibility, &status.rms]
            .map(|bits| f32::from_bits(bits.load(Ordering::Relaxed)));
        if generation != crate::voice::generation_of(link.voice)
            || rms < 1e-6
            || heard <= SILENCE_DB
        {
            return;
        }
        // Distance, walls and mixer, whatever it is playing at the moment.
        record.way_db = record.way_db.max(heard - gain_to_db(rms));
    }

    /// Takes over what [`Self::follow`] has found.
    fn settle(&mut self, place: usize) {
        let live = &mut self.live[place];
        let record = &mut self.records[usize::from(live.record)];
        let way = core::mem::replace(&mut record.way_db, SILENCE_DB);
        let level = (record.source_db + way).max(SILENCE_DB);
        if way > SILENCE_DB && (level - live.audible_db).abs() > LOUDNESS_STEP_DB {
            live.audible_db = level;
        }
    }
}

impl Instances {
    fn tables(&mut self) -> Outcome<&mut Tables> {
        // Without a definition there is no event, and so no instance.
        self.tables.as_deref_mut().ok_or(KlangStatus::InvalidState)
    }

    fn open(&mut self, desk: &Desk<'_>) -> &mut Tables {
        self.tables
            .get_or_insert_with(|| Box::new(Tables::new(desk.config)))
    }

    /// `klang_event_define`. No rules remove the event.
    pub fn define_event(
        &mut self,
        event: u32,
        rules: Option<&KlangEventRules>,
        routes: &[KlangModRoute],
        modulation: &mut Definitions,
        desk: &mut Desk<'_>,
    ) -> Outcome {
        check(valid::event(event) && routes.len() <= KLANG_MAX_ROUTES as usize)?;
        if let Some(rules) = rules {
            valid::size_of_struct::<KlangEventRules>(rules.struct_size)?;
            check(valid::event_rules(rules) && routes.iter().all(valid::route))?;
            // An instance has room for so many inputs.
            let distinct = |kind: u32, own: &dyn Fn(usize) -> bool| {
                let named = |(at, route): (usize, &KlangModRoute)| {
                    let id = (route.source & 0x00FF_FFFF) as usize;
                    let new = |other: &KlangModRoute| other.source != route.source;
                    route.source >> 24 == kind && own(id) && routes[..at].iter().all(new)
                };
                routes
                    .iter()
                    .enumerate()
                    .filter(|item| named(*item))
                    .count()
            };
            let rtpcs = distinct(KLANG_MOD_SOURCE_RTPC, &|id| modulation.is_own(id));
            let modulators = distinct(KLANG_MOD_SOURCE_MODULATOR, &|_| true);
            if rtpcs > OWN_RTPCS || modulators > OWN_MODULATORS {
                return Err(KlangStatus::CapacityExceeded);
            }
        }
        let now = desk.now;
        let index = event as usize;
        let Some(rules) = rules else {
            let Some(tables) = self.tables.as_deref_mut() else {
                return Ok(());
            };
            let old = core::mem::replace(&mut tables.events[index], Event::NONE);
            tables.starts[index] = NEVER;
            tables.book.drop(old.routes, now);
            return Ok(());
        };

        let shared = modulation.open(desk)?;
        let rate = desk.config.sample_rate as f32;
        let tables = self.open(desk);
        let old = tables.events[index].routes;
        // Live editing changes numbers more often than routes. Running instances follow those.
        let stays = usize::from(old.count) == routes.len()
            && (old.routes(shared).zip(routes)).all(|(old, new)| old.may_become(&Route::new(new)));
        let span = if stays {
            old
        } else {
            let span = tables.book.take(routes.len(), now)?;
            // Instances of it have their own hold on the old ones.
            tables.book.drop(old, now);
            span
        };
        for (at, route) in (span.first_route()..).zip(routes) {
            shared.set_route(at, &Route::new(route));
        }
        tables.events[index] = Event {
            defined: true,
            flags: rules.flags as u8,
            steal: rules.steal_policy as u8,
            per_emitter: rules.scope == KLANG_SCOPE_EMITTER,
            group: rules.group as u8,
            priority: rules.priority as u8,
            most: rules.max_polyphony as u16,
            routes: span,
            cooldown: (rules.cooldown_ms * 0.001 * rate).round() as u32,
            cull_db: rules.audibility_cull_db,
            max_distance: rules.max_distance_m,
            content_db: rules.content_rms_db.max(SILENCE_DB),
            hdr_db: rules.hdr_level_db,
            fade_ms: rules.steal_fade_ms,
        };
        Ok(())
    }

    /// `klang_polyphony_group_define`
    pub fn define_group(
        &mut self,
        group: u32,
        max_instances: u32,
        steal_policy: u32,
        desk: &mut Desk<'_>,
    ) -> Outcome {
        check(valid::polyphony_group(group, max_instances, steal_policy))?;
        self.open(desk).groups[group as usize] = Group {
            most: max_instances as u16,
            steal: steal_policy as u8,
        };
        Ok(())
    }

    /// `klang_instance_begin`. A refusal by the rules is `Ok` with id 0.
    pub fn begin(
        &mut self,
        desc: &KlangInstanceDesc,
        spatial: Option<&KlangSpatialParams>,
        hdr: &Hdr,
        desk: &mut Desk<'_>,
    ) -> Outcome<(KlangInstanceId, KlangAdmission)> {
        valid::size_of_struct::<KlangInstanceDesc>(desc.struct_size)?;
        check(
            valid::instance(desc)
                && desk.graph.is_active(desc.bus)
                && spatial.is_none_or(valid::spatial),
        )?;
        let tables = self.tables()?;
        let event = tables.events[desc.event as usize];
        if !event.defined {
            return Err(KlangStatus::InvalidState);
        }

        // How loud it will be.
        let (distance, space) = spatial.map_or((0.0, 1.0), |spatial| {
            let at = place(spatial, desk.listener, None, desk.curves);
            (at.distance, (1.0 - at.blend) + at.blend * at.gain)
        });
        // The mixer has not told anything before the first block.
        let chain = if desk.published.snapshot.render_calls == 0 {
            1.0
        } else {
            desk.bus_chain(desc.bus)
        };
        let source_db = tables.content_db(desc, desk)? + gain_to_db(desc.gain);
        let way = space * chain * (1.0 - desc.occlusion);
        let audible_db = (source_db + gain_to_db(way)).max(SILENCE_DB);
        let outlook = hdr.outlook(desk);
        let level = outlook.level(audible_db, event.hdr_db, desc.bus);
        let newcomer = Newcomer { level, distance };

        // Decide.
        let scope = |live: &Live| {
            u32::from(live.event) == desc.event
                && (!event.per_emitter || live.emitter == desc.emitter)
        };
        let (count, victim) = tables.survey(event.steal, &outlook, scope);
        let refuse = |result: u32, left: u64| {
            let admission = KlangAdmission {
                result,
                live: count as u32,
                audibility_db: level,
                cooldown_left_ms: left as f32 * 1_000.0 / desk.config.sample_rate as f32,
                ..Default::default()
            };
            (0, admission)
        };
        let culls =
            desc.flags & KLANG_INSTANCE_FLAG_LOOP == 0 || event.has(KLANG_RULE_FLAG_CULL_LOOPS);
        let stats = &mut desk.stats.instances;
        if culls && event.max_distance > 0.0 && distance > event.max_distance {
            stats.culled += 1;
            return Ok(refuse(KLANG_ADMIT_CULLED_DISTANCE, 0));
        }
        if culls && event.cull_db > SILENCE_DB && level < event.cull_db {
            stats.culled += 1;
            return Ok(refuse(KLANG_ADMIT_CULLED_AUDIBILITY, 0));
        }
        let left = tables.cooldown_left(desc.event, desc.emitter, desk.now);
        if left > 0 {
            stats.cooldown += 1;
            return Ok(refuse(KLANG_ADMIT_COOLDOWN, left));
        }
        let mut victims = [None::<usize>; 2];
        if event.most > 0 && count >= usize::from(event.most) {
            victims[0] = victim
                .filter(|victim| newcomer.beats(victim, event.steal))
                .map(|victim| victim.place);
            if victims[0].is_none() {
                stats.rejected += 1;
                return Ok(refuse(KLANG_ADMIT_POLYPHONY, 0));
            }
        }
        let group = tables.groups[usize::from(event.group)];
        if event.group != 0 && group.most > 0 {
            // Who goes for the event has left the group already.
            let gone = victims[0].map(|place| tables.live[place].record);
            let member = |live: &Live| live.group == event.group && Some(live.record) != gone;
            let (count, victim) = tables.survey(group.steal, &outlook, member);
            if count >= usize::from(group.most) {
                victims[1] = victim
                    .filter(|victim| newcomer.beats(victim, group.steal))
                    .map(|victim| victim.place);
                if victims[1].is_none() {
                    stats.rejected += 1;
                    return Ok(refuse(KLANG_ADMIT_GROUP, 0));
                }
            }
        }
        let Some(index) = tables.free.last().copied() else {
            stats.rejected += 1;
            return Ok(refuse(KLANG_ADMIT_CAPACITY, 0));
        };

        // Act. Only the message can fail, so it goes first.
        let generation = match tables.records[usize::from(index)]
            .generation
            .wrapping_add(1)
        {
            0 => 1,
            next => next,
        };
        let id = u64::from(generation) << 16 | (u64::from(index) + 1);
        let seed = match desc.seed {
            0 => splitmix64(tables.seed.wrapping_add(u64::from(tables.order))) as u32,
            seed => seed,
        };
        desk.post([Extra::Modulation(Message::Begin(Begin {
            instance: id,
            user_data: desc.user_data,
            seed,
            hdr_db: event.hdr_db,
            first_route: event.routes.first_route() as u16,
            routes: event.routes.count,
        }))])?;
        let gone = victims.map(|victim| victim.map(|place| tables.live[place].record));
        let stolen = gone.iter().flatten().next();
        let stolen = stolen.map_or(0, |record| tables.records[usize::from(*record)].id);
        let in_scope = victims
            .iter()
            .flatten()
            .filter(|place| scope(&tables.live[**place]))
            .count();
        // A victim without voices gives its place back at once, and would lie on top of this one.
        tables.free.pop();
        for record in gone.into_iter().flatten() {
            tables.steal(record, event.fade_ms, desk);
        }
        tables.records[usize::from(index)] = Record {
            id,
            generation,
            user_data: desc.user_data,
            place: tables.live.len() as u16,
            routes: event.routes,
            priority: event.priority,
            keep_open: event.has(KLANG_RULE_FLAG_KEEP_OPEN),
            source_db,
            ..Record::FREE
        };
        tables.live.push(Live {
            emitter: desc.emitter,
            audible_db,
            hdr_db: event.hdr_db,
            distance,
            order: tables.order,
            event: desc.event as u16,
            record: index,
            group: event.group,
            bus: desc.bus as u8,
            leaving: false,
        });
        tables.order = tables.order.wrapping_add(1);
        tables.book.hold(event.routes);
        tables.remember_start(desc.event, desc.emitter, desk.now);
        tables.count(desk);
        desk.stats.instances.started += 1;
        let admission = KlangAdmission {
            result: if stolen == 0 {
                KLANG_ADMIT_OK
            } else {
                KLANG_ADMIT_STOLE
            },
            live: (count - in_scope + 1) as u32,
            stolen,
            audibility_db: level,
            ..Default::default()
        };
        Ok((id, admission))
    }

    /// `klang_instance_stop`
    pub fn stop(
        &mut self,
        instance: KlangInstanceId,
        fade_ms: f32,
        desk: &mut Desk<'_>,
    ) -> Outcome {
        check(valid::time_ms(fade_ms))?;
        let tables = self.tables().map_err(|_| KlangStatus::InvalidHandle)?;
        let index = tables.find(instance)?;
        // Again after an error is fine: a voice that fades already only takes a shorter fade.
        for link in tables.links.iter_mut().filter(|link| link.record == index) {
            if link.state == State::Playing {
                desk.end_voice(link.voice, fade_ms, KLANG_END_STOPPED)?;
                link.fade_ms = -1.0;
            }
        }
        let record = &mut tables.records[usize::from(index)];
        let live = &mut tables.live[usize::from(record.place)];
        if !live.leaving {
            live.leaving = true;
            record.reason = KLANG_END_STOPPED as u8;
        }
        if record.voices == 0 {
            tables.finish(index, desk);
        }
        tables.count(desk);
        Ok(())
    }

    /// `klang_instance_set_rtpcs`
    pub fn set_rtpcs(
        &mut self,
        instance: KlangInstanceId,
        values: &[KlangParamValue],
        modulation: &Definitions,
        desk: &mut Desk<'_>,
    ) -> Outcome {
        check(valid::rtpc_values(values))?;
        let tables = self.tables().map_err(|_| KlangStatus::InvalidHandle)?;
        let index = tables.find(instance)?;
        let span = tables.records[usize::from(index)].routes;
        let Some(shared) = modulation.shared() else {
            return Ok(());
        };
        let uses = |id: usize| {
            modulation.is_own(id)
                && span
                    .routes(shared)
                    .any(|route| route.kind() == KLANG_MOD_SOURCE_RTPC && route.source() == id)
        };
        let (mut rtpcs, mut own, mut count) = ([0u8; OWN_RTPCS], [0f32; OWN_RTPCS], 0);
        for item in values {
            let known = rtpcs[..count]
                .iter()
                .position(|id| u32::from(*id) == item.param);
            match known {
                // Listed twice: the last value counts.
                Some(at) => own[at] = item.value,
                None if count < OWN_RTPCS && uses(item.param as usize) => {
                    (rtpcs[count], own[count]) = (item.param as u8, item.value);
                    count += 1;
                }
                None => {}
            }
        }
        if count == 0 {
            return Ok(());
        }
        desk.post([Extra::Modulation(Message::Set {
            instance,
            count: count as u8,
            rtpcs,
            values: own,
        })])
    }

    // ---- Called by `control.rs` -------------------------------------------------------------

    /// Before a voice with `KLANG_VOICE_FLAG_INSTANCE` starts. Its `user_data` was built with
    /// `KLANG_INSTANCE_VOICE`. The rules of its event may change the command, for example its priority.
    pub(crate) fn admit(&self, command: &mut KlangVoiceCommand) -> Outcome {
        let (instance, layer) = split(command.user_data);
        let tables = self.tables.as_deref().ok_or(KlangStatus::InvalidHandle)?;
        let index = tables.find(instance)?;
        let record = &tables.records[usize::from(index)];
        if tables.live[usize::from(record.place)].leaving {
            return Err(KlangStatus::InvalidHandle);
        }
        check(layer < KLANG_MAX_LAYERS && command.user_data >> 48 & 0xFF == 0)?;
        let priority = (command.priority + u32::from(record.priority)).saturating_sub(128);
        command.priority = priority.min(255);
        Ok(())
    }

    /// That voice has started. `member` is its `user_data`.
    pub(crate) fn joined(&mut self, member: u64, voice: KlangVoiceId) {
        let Some(tables) = self.tables.as_deref_mut() else {
            return;
        };
        let Ok(record) = tables.find(split(member).0) else {
            return;
        };
        let entry = &mut tables.records[usize::from(record)];
        entry.used = true;
        entry.voices += 1;
        tables.links.push(Link {
            voice,
            record,
            state: State::Playing,
            fade_ms: -1.0,
        });
    }

    /// Every event of the audio thread, in order, before the application sees it.
    pub(crate) fn observe(&mut self, event: &KlangEvent) {
        if event.kind != KLANG_EVENT_VOICE_ENDED {
            return;
        }
        if let Some(tables) = self.tables.as_deref_mut()
            && let Some(link) = tables
                .links
                .iter_mut()
                .find(|link| link.voice == event.voice)
        {
            link.state = State::Ended(event.detail as u8);
        }
    }

    /// Follows voices to their end, and ends the instances that have none left.
    pub(crate) fn update(&mut self, desk: &mut Desk<'_>) {
        let Some(tables) = self.tables.as_deref_mut() else {
            return;
        };
        let mut index = 0;
        while let Some(mut link) = tables.links.get(index).copied() {
            let slot = desk.slot(link.voice);
            let ended = match (link.state, slot) {
                (State::Ended(reason), _) => Some(reason),
                // The report got lost. Nobody can say why it ended.
                (State::Gone, _) => Some(KLANG_END_FINISHED as u8),
                (State::Playing, Err(_)) => {
                    link.state = State::Gone;
                    None
                }
                (State::Playing, Ok(slot)) => {
                    if link.fade_ms >= 0.0 {
                        let sent = desk.end_voice(link.voice, link.fade_ms, KLANG_END_STOLEN);
                        if sent.is_ok() {
                            link.fade_ms = -1.0;
                        }
                    }
                    tables.follow(&link, slot, desk);
                    None
                }
            };
            let Some(reason) = ended else {
                tables.links[index] = link;
                index += 1;
                continue;
            };
            tables.links.swap_remove(index);
            let record = &mut tables.records[usize::from(link.record)];
            record.voices -= 1;
            if !tables.live[usize::from(record.place)].leaving {
                record.reason = reason;
            }
        }
        for place in (0..tables.live.len()).rev() {
            tables.settle(place);
            let live = tables.live[place];
            let record = &tables.records[usize::from(live.record)];
            if record.voices == 0 && (live.leaving || !record.keep_open) {
                tables.finish(live.record, desk);
            }
        }
        tables.book.sweep(desk.now);
        tables.count(desk);
    }

    pub fn heap_bytes(&self) -> usize {
        self.tables.as_deref().map_or(0, Tables::heap_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defaults;
    use crate::engine_tests::{Rig, command, sine};

    /// An engine whose events get their loudness from `content_rms_db` unless they name a clip.
    struct Game {
        rig: Rig,
    }

    /// Loudness in dB on top of the content, distance and emitter.
    type Place = (f32, f32, u64);

    impl Game {
        fn new() -> Self {
            Self { rig: Rig::new() }
        }

        fn define_with(
            &mut self,
            event: u32,
            routes: &[KlangModRoute],
            edit: impl FnOnce(&mut KlangEventRules),
        ) -> Outcome {
            let mut rules = KlangEventRules {
                content_rms_db: 0.0,
                ..defaults::event_rules()
            };
            edit(&mut rules);
            self.rig.control.feature(|features, desk| {
                let modulation = &mut features.modulation;
                features
                    .instances
                    .define_event(event, Some(&rules), routes, modulation, desk)
            })
        }

        fn define(&mut self, event: u32, edit: impl FnOnce(&mut KlangEventRules)) {
            self.define_with(event, &[], edit).unwrap();
        }

        fn group(&mut self, group: u32, most: u32, steal: u32) {
            let act = |features: &mut crate::parts::Features, desk: &mut Desk<'_>| {
                features.instances.define_group(group, most, steal, desk)
            };
            self.rig.control.feature(act).unwrap();
        }

        fn try_begin(
            &mut self,
            event: u32,
            (db, distance, emitter): Place,
            edit: impl FnOnce(&mut KlangInstanceDesc),
        ) -> Outcome<(KlangInstanceId, KlangAdmission)> {
            let mut desc = KlangInstanceDesc {
                struct_size: size_of::<KlangInstanceDesc>() as u32,
                event,
                emitter,
                user_data: emitter + 1_000,
                bus: KLANG_BUS_SFX,
                source_kind: KLANG_SOURCE_CLIP,
                gain: 10f32.powf(db / 20.0),
                ..Default::default()
            };
            edit(&mut desc);
            // Far away without being quieter for it.
            let spatial = KlangSpatialParams {
                position: [distance, 0.0, 0.0],
                spatial_blend: 0.0,
                ..defaults::spatial()
            };
            self.rig.control.feature(|features, desk| {
                let hdr = &features.hdr;
                features.instances.begin(&desc, Some(&spatial), hdr, desk)
            })
        }

        fn begin(&mut self, event: u32, at: Place) -> (KlangInstanceId, KlangAdmission) {
            self.try_begin(event, at, |_| {}).unwrap()
        }

        fn starts(&mut self, event: u32, at: Place) -> KlangInstanceId {
            let (id, admission) = self.begin(event, at);
            assert_ne!(id, 0, "{admission:?}");
            id
        }

        fn refused(&mut self, event: u32, at: Place) -> u32 {
            let before = self.stats();
            let (id, admission) = self.begin(event, at);
            assert_eq!((id, admission.stolen), (0, 0));
            assert_eq!(self.stats().live, before.live);
            assert_eq!(self.stats().stolen, before.stolen);
            admission.result
        }

        fn stats(&mut self) -> crate::stats::InstanceStats {
            self.rig.control.feature(|_, desk| desk.stats.instances)
        }

        fn stop(&mut self, id: KlangInstanceId, fade_ms: f32) -> Outcome {
            let act = |features: &mut crate::parts::Features, desk: &mut Desk<'_>| {
                features.instances.stop(id, fade_ms, desk)
            };
            self.rig.control.feature(act)
        }

        fn voice(&mut self, id: KlangInstanceId, layer: u32, clip: u64) -> Outcome<u64> {
            let play = KlangVoiceCommand {
                flags: KLANG_VOICE_FLAG_INSTANCE,
                user_data: instance_voice(id, layer),
                ..command(clip)
            };
            self.rig.control.play(&play, None)
        }

        /// `(user_data, reason)` of all instances that have ended.
        fn ended(&self) -> Vec<(u64, u32)> {
            let ended = self.rig.events_of(KLANG_EVENT_INSTANCE_ENDED);
            ended
                .iter()
                .map(|event| (event.user_data, event.detail))
                .collect()
        }
    }

    #[test]
    fn every_policy_has_its_victim_and_its_refusal() {
        let old = [(-6.0, 9.0, 1), (-20.0, 5.0, 2), (-12.0, 30.0, 3)];
        let quiet = (-25.0, 40.0, 9);
        let loud = (-3.0, 2.0, 9);
        let even = (-20.0, 30.0, 9);
        for (policy, newcomer, victim) in [
            (KLANG_STEAL_REJECT, loud, None),
            (KLANG_STEAL_OLDEST, quiet, Some(0)),
            (KLANG_STEAL_OLDEST, loud, Some(0)),
            (KLANG_STEAL_QUIETEST, loud, Some(1)),
            (KLANG_STEAL_QUIETEST, quiet, None),
            (KLANG_STEAL_QUIETEST, even, None),
            (KLANG_STEAL_FURTHEST, loud, Some(2)),
            (KLANG_STEAL_FURTHEST, quiet, None),
            (KLANG_STEAL_FURTHEST, even, None),
        ] {
            // Full as an event, as a group of two events, and at one emitter.
            for case in 0..3 {
                let mut game = Game::new();
                let most = if case == 1 { 0 } else { 3 };
                let scope = if case == 2 {
                    KLANG_SCOPE_EMITTER
                } else {
                    KLANG_SCOPE_GLOBAL
                };
                for event in [4, 5] {
                    game.define(event, |rules| {
                        (rules.steal_policy, rules.max_polyphony) = (policy, most);
                        (rules.scope, rules.group) = (scope, u32::from(case == 1) * 7);
                    });
                }
                if case == 1 {
                    game.group(7, 3, policy);
                }
                let of = |at: usize| if case == 1 { 4 + at as u32 % 2 } else { 4 };
                let at = |place: Place| {
                    if case == 2 {
                        (place.0, place.1, 9)
                    } else {
                        place
                    }
                };
                let ids: Vec<_> = old
                    .iter()
                    .enumerate()
                    .map(|(index, place)| game.starts(of(index), at(*place)))
                    .collect();
                // Others do not count: another emitter, or an event outside the group.
                if case == 2 {
                    game.starts(4, (-60.0, 90.0, 1));
                }
                let (id, admission) = game.begin(4, newcomer);
                let what = format!("policy {policy}, {newcomer:?}, case {case}: {admission:?}");
                if let Some(victim) = victim {
                    assert_ne!(id, 0, "{what}");
                    assert_eq!(admission.result, KLANG_ADMIT_STOLE, "{what}");
                    assert_eq!(admission.stolen, ids[victim], "{what}");
                    // The victim had no voices, so it is over at once.
                    assert_eq!(game.stop(ids[victim], 0.0), Err(KlangStatus::InvalidHandle));
                } else {
                    let full = if case == 1 {
                        KLANG_ADMIT_GROUP
                    } else {
                        KLANG_ADMIT_POLYPHONY
                    };
                    assert_eq!((id, admission.result), (0, full), "{what}");
                }
                let live = 3 + u32::from(case == 2);
                assert_eq!(game.stats().live, live, "{what}");
                assert_eq!(
                    admission.live,
                    if case == 1 {
                        2 + u32::from(id != 0 && victim == Some(1))
                    } else {
                        3
                    },
                    "{what}"
                );
            }
        }
    }

    #[test]
    fn ties_go_to_the_older_one() {
        for policy in [
            KLANG_STEAL_OLDEST,
            KLANG_STEAL_QUIETEST,
            KLANG_STEAL_FURTHEST,
        ] {
            let mut game = Game::new();
            game.define(0, |rules| {
                (rules.steal_policy, rules.max_polyphony) = (policy, 4);
            });
            let mut ids: Vec<_> = (0..4).map(|at| game.starts(0, (-20.0, 20.0, at))).collect();
            for at in 0..9 {
                let (id, admission) = game.begin(0, (-19.0 + at as f32, 19.0 - at as f32, 0));
                // The last ones have to give way to each other in the same order.
                assert_eq!(admission.stolen, ids[at], "{policy} {at}");
                ids.push(id);
            }
        }
    }

    #[test]
    fn an_event_and_its_group_may_each_send_somebody_away() {
        let mut game = Game::new();
        game.group(1, 3, KLANG_STEAL_OLDEST);
        let rules = |rules: &mut KlangEventRules| {
            (rules.max_polyphony, rules.group) = (2, 1);
        };
        game.define(0, rules);
        game.define(1, rules);
        let other = game.starts(1, (0.0, 0.0, 0));
        let loud = game.starts(0, (0.0, 0.0, 1));
        let quiet = game.starts(0, (-30.0, 0.0, 2));
        // The event gives up its quietest one, and that is enough for the group.
        let (next, admission) = game.begin(0, (-10.0, 0.0, 3));
        assert_eq!((admission.stolen, admission.live), (quiet, 2));
        assert_eq!(game.stats().live, 3);
        // The group is smaller now: whoever is oldest goes as well.
        game.group(1, 2, KLANG_STEAL_OLDEST);
        let (_, admission) = game.begin(0, (-5.0, 0.0, 4));
        assert_eq!((admission.stolen, admission.live), (next, 2));
        assert_eq!(game.stop(other, 0.0), Err(KlangStatus::InvalidHandle));
        game.stop(loud, 0.0).unwrap();
        // The event would have room, but the group says no.
        game.group(1, 1, KLANG_STEAL_REJECT);
        assert_eq!(game.refused(1, (0.0, 0.0, 5)), KLANG_ADMIT_GROUP);
        // Group 0 and a group without a limit have no rules.
        game.group(1, 0, KLANG_STEAL_REJECT);
        game.starts(1, (0.0, 0.0, 6));
    }

    #[test]
    fn a_refusal_has_no_side_effect_and_no_cooldown() {
        let mut game = Game::new();
        game.define(3, |rules| {
            rules.cooldown_ms = 100.0;
            rules.audibility_cull_db = -45.0;
            rules.max_distance_m = 50.0;
            rules.max_polyphony = 2;
            rules.steal_policy = KLANG_STEAL_REJECT;
        });
        // Distance comes before loudness, and both before the cooldown.
        assert_eq!(
            game.refused(3, (-90.0, 51.0, 0)),
            KLANG_ADMIT_CULLED_DISTANCE
        );
        assert_eq!(
            game.refused(3, (-46.0, 50.0, 0)),
            KLANG_ADMIT_CULLED_AUDIBILITY
        );
        game.starts(3, (-44.0, 50.0, 0));
        assert_eq!(
            game.refused(3, (-46.0, 0.0, 0)),
            KLANG_ADMIT_CULLED_AUDIBILITY
        );
        // The clock counts whole quanta.
        game.rig.render(2_432);
        // Without voices it has ended, but its start still counts.
        let (_, admission) = game.begin(3, (0.0, 0.0, 0));
        assert_eq!(admission.result, KLANG_ADMIT_COOLDOWN);
        assert_eq!(admission.cooldown_left_ms, 2_368.0 / 48.0);
        assert_eq!(admission.live, 0);
        game.rig.render(2_304);
        assert_eq!(game.refused(3, (0.0, 0.0, 0)), KLANG_ADMIT_COOLDOWN);
        game.rig.render(64);
        game.starts(3, (0.0, 0.0, 0));
        let stats = game.stats();
        assert_eq!((stats.started, stats.culled, stats.cooldown), (2, 3, 2));
        // One that is full says so only after the cooldown.
        game.define(3, |rules| {
            (rules.max_polyphony, rules.cooldown_ms) = (1, 0.0);
            rules.steal_policy = KLANG_STEAL_REJECT;
        });
        assert_eq!(game.refused(3, (0.0, 0.0, 0)), KLANG_ADMIT_POLYPHONY);
        assert_eq!(game.stats().rejected, 1);
    }

    #[test]
    fn a_cooldown_can_belong_to_the_emitter() {
        let mut game = Game::new();
        game.define(8, |rules| {
            (rules.scope, rules.cooldown_ms) = (KLANG_SCOPE_EMITTER, 10.0);
        });
        game.define(9, |rules| rules.cooldown_ms = 10.0);
        for emitter in 0..100 {
            game.starts(8, (0.0, 0.0, emitter));
        }
        for emitter in 0..100 {
            assert_eq!(game.refused(8, (0.0, 0.0, emitter)), KLANG_ADMIT_COOLDOWN);
        }
        game.starts(9, (0.0, 0.0, 1));
        assert_eq!(game.refused(9, (0.0, 0.0, 2)), KLANG_ADMIT_COOLDOWN);
        game.rig.render(480);
        game.starts(8, (0.0, 0.0, 5));
        assert_eq!(game.refused(8, (0.0, 0.0, 5)), KLANG_ADMIT_COOLDOWN);
    }

    #[test]
    fn a_crowded_cooldown_table_forgets_the_oldest_start() {
        let mut tables = Tables::new(&crate::engine::default_config());
        (tables.events[1].per_emitter, tables.events[1].cooldown) = (true, 1 << 30);
        let home = |emitter: u64| Tables::probes(1, emitter).next().unwrap();
        let same: Vec<u64> = (0..)
            .filter(|x| home(*x) == home(0))
            .take(PROBES + 1)
            .collect();
        for (now, emitter) in same.iter().enumerate() {
            assert_eq!(tables.cooldown_left(1, *emitter, 50), 0);
            tables.remember_start(1, *emitter, now as u64);
        }
        let left = |emitter: u64| tables.cooldown_left(1, emitter, 50) > 0;
        assert!(!left(same[0]) && same[1..].iter().all(|x| left(*x)));
    }

    #[test]
    fn loops_are_kept_however_far_away_they_start() {
        let mut game = Game::new();
        let rules = |rules: &mut KlangEventRules| {
            (rules.audibility_cull_db, rules.max_distance_m) = (-45.0, 50.0);
        };
        game.define(0, rules);
        game.define(1, |own| {
            rules(own);
            own.flags = KLANG_RULE_FLAG_CULL_LOOPS;
        });
        let looped = |desc: &mut KlangInstanceDesc| desc.flags = KLANG_INSTANCE_FLAG_LOOP;
        let (id, _) = game.try_begin(0, (-100.0, 500.0, 0), looped).unwrap();
        assert_ne!(id, 0);
        let (id, admission) = game.try_begin(1, (-100.0, 500.0, 0), looped).unwrap();
        assert_eq!((id, admission.result), (0, KLANG_ADMIT_CULLED_DISTANCE));
    }

    #[test]
    fn loudness_is_that_of_the_loudest_moment_after_walls_and_mixer() {
        let mut game = Game::new();
        game.define(0, |rules| rules.content_rms_db = -33.0);
        let mut pcm = vec![0f32; 20_000];
        pcm[8_192..12_288].copy_from_slice(&sine(1_500.0, 0.5, 4_096));
        let clip = game.rig.clip(&pcm);
        let level = |game: &mut Game, edit: &dyn Fn(&mut KlangInstanceDesc)| {
            let (_, admission) = game.try_begin(0, (-6.0, 3.0, 0), edit).unwrap();
            admission.audibility_db
        };
        // A sine of 0.5 has an RMS of -9.03 dB.
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.05, "{a} {b}");
        near(level(&mut game, &|_| {}), -39.0);
        near(level(&mut game, &|desc| desc.source = clip), -15.03);
        let hit = |desc: &mut KlangInstanceDesc| {
            (desc.source_kind, desc.source) = (KLANG_SOURCE_MODAL, 1);
        };
        near(level(&mut game, &hit), -26.0);
        let half = KlangBusParams {
            gain: 0.5,
            width: 1.0,
            ..Default::default()
        };
        game.rig
            .control
            .set_bus_params(KLANG_BUS_SFX, &half)
            .unwrap();
        game.rig.render(4_800);
        near(
            level(&mut game, &|desc| {
                (desc.source, desc.occlusion) = (clip, 0.75)
            }),
            -15.03 - 6.02 - 12.04,
        );
        let gone = game.try_begin(0, (0.0, 0.0, 0), |desc| desc.source = 99);
        assert_eq!(gone.unwrap_err(), KlangStatus::InvalidHandle);
    }

    #[test]
    fn an_instance_ends_once_after_its_last_voice() {
        let mut game = Game::new();
        game.define(0, |rules| rules.priority = 200);
        let clips = [2_000, 6_000].map(|frames| game.rig.clip(&sine(440.0, 0.2, frames)));
        let id = game.starts(0, (0.0, 0.0, 1));
        for (layer, clip) in clips.into_iter().enumerate() {
            game.voice(id, layer as u32, clip).unwrap();
        }
        game.rig.render(5_000);
        assert_eq!(game.ended(), []);
        assert_eq!(game.stats().live, 1);
        game.rig.render(3_000);
        assert_eq!(game.ended(), [(1_001, KLANG_END_FINISHED)]);
        // It comes after the voices, and they carry the user_data of their instance.
        let kinds: Vec<_> = game.rig.events.iter().map(|event| event.kind).collect();
        let voices = [KLANG_EVENT_VOICE_ENDED; 2];
        let ends: Vec<_> = kinds
            .into_iter()
            .filter(|kind| *kind != KLANG_EVENT_VOICE_STARTED)
            .collect();
        assert_eq!(ends, [voices[0], voices[1], KLANG_EVENT_INSTANCE_ENDED]);
        for event in game.rig.events_of(KLANG_EVENT_VOICE_ENDED) {
            assert_eq!(event.user_data, 1_001);
        }
        game.rig.render(48_000);
        assert_eq!(game.ended().len(), 1);
        // The place goes to another one, and the old id stays dead.
        let next = game.starts(0, (0.0, 0.0, 2));
        assert_eq!(index_of(next), index_of(id));
        assert_ne!(next, id);
        assert_eq!(game.voice(id, 0, clips[0]), Err(KlangStatus::InvalidHandle));
        assert_eq!(game.stop(id, 5.0), Err(KlangStatus::InvalidHandle));
        let layer = game.voice(next, KLANG_MAX_LAYERS, clips[0]);
        assert_eq!(layer, Err(KlangStatus::InvalidArgument));
        // One that never got a voice ends with the next update.
        game.rig.render(256);
        assert_eq!(game.ended()[1..], [(1_002, KLANG_END_FINISHED)]);
    }

    #[test]
    fn stopping_fades_all_voices_and_reports_why() {
        let mut game = Game::new();
        game.define(0, |rules| rules.max_polyphony = 1);
        let clip = game.rig.clip(&sine(440.0, 0.2, 480_000));
        let id = game.starts(0, (0.0, 0.0, 1));
        let voices = [0, 1].map(|layer| game.voice(id, layer, clip).unwrap());
        game.rig.render(1_024);
        game.stop(id, 50.0).unwrap();
        assert_eq!(game.voice(id, 2, clip), Err(KlangStatus::InvalidHandle));
        // It counts for nobody any more, so nothing has to go for the next one.
        let (next, admission) = game.begin(0, (-40.0, 0.0, 2));
        assert_eq!((admission.result, admission.live), (KLANG_ADMIT_OK, 1));
        game.voice(next, 0, clip).unwrap();
        game.rig.render(1_024);
        assert_eq!(game.ended(), []);
        // Again, and faster.
        game.stop(id, 2.0).unwrap();
        game.rig.render(1_024);
        assert_eq!(game.ended(), [(1_001, KLANG_END_STOPPED)]);
        // Theft uses the fade of the rules.
        let thief = game.starts(0, (0.0, 0.0, 3));
        game.voice(thief, 0, clip).unwrap();
        game.rig.render(1_024);
        assert_eq!(game.ended()[1..], [(1_002, KLANG_END_STOLEN)]);
        let ends = game.rig.events_of(KLANG_EVENT_VOICE_ENDED);
        let reasons: Vec<_> = ends.iter().map(|event| event.detail).collect();
        assert_eq!(
            reasons,
            [KLANG_END_STOPPED, KLANG_END_STOPPED, KLANG_END_STOLEN]
        );
        assert!(
            ends.iter()
                .take(2)
                .all(|event| voices.contains(&event.voice))
        );
    }

    #[test]
    fn an_open_instance_waits_for_its_stop() {
        let mut game = Game::new();
        game.define(0, |rules| rules.flags = KLANG_RULE_FLAG_KEEP_OPEN);
        let clip = game.rig.clip(&sine(440.0, 0.2, 1_000));
        let id = game.starts(0, (0.0, 0.0, 1));
        for _ in 0..3 {
            game.voice(id, 0, clip).unwrap();
            game.rig.render(4_800);
        }
        assert_eq!((game.ended().len(), game.stats().live), (0, 1));
        game.stop(id, 5.0).unwrap();
        game.rig.render(256);
        assert_eq!(game.ended(), [(1_001, KLANG_END_STOPPED)]);
    }

    #[test]
    fn a_sound_that_moves_away_becomes_the_next_victim() {
        let mut game = Game::new();
        game.define(0, |rules| rules.max_polyphony = 2);
        let clip = game.rig.clip(&sine(1_500.0, 0.5, 480_000));
        let at = |x: f32| KlangSpatialParams {
            position: [x, 0.0, 0.0],
            ..defaults::spatial()
        };
        let begin = |game: &mut Game, x: f32, emitter| {
            let desc = KlangInstanceDesc {
                struct_size: size_of::<KlangInstanceDesc>() as u32,
                emitter,
                bus: KLANG_BUS_SFX,
                source_kind: KLANG_SOURCE_CLIP,
                source: clip,
                gain: 1.0,
                ..Default::default()
            };
            let (id, admission) = game.rig.control.feature(|features, desk| {
                let hdr = &features.hdr;
                features
                    .instances
                    .begin(&desc, Some(&at(x)), hdr, desk)
                    .unwrap()
            });
            let play = KlangVoiceCommand {
                flags: KLANG_VOICE_FLAG_INSTANCE,
                user_data: instance_voice(id, 0),
                ..command(clip)
            };
            let voice = game.rig.control.play(&play, Some(&at(x))).unwrap();
            (id, voice, admission)
        };
        let near = begin(&mut game, 2.0, 1);
        let far = begin(&mut game, 8.0, 2);
        game.rig.render(9_600);
        game.rig.control.set_spatial(near.1, &at(40.0)).unwrap();
        game.rig.render(9_600);
        let next = begin(&mut game, 4.0, 3);
        assert_eq!(next.2.stolen, near.0);
        // An unmoved one keeps the loudness it was admitted with.
        let level = game.rig.control.feature(|features, _| {
            let tables = features.instances.tables().unwrap();
            let index = tables.find(far.0).unwrap();
            tables.live[usize::from(tables.records[usize::from(index)].place)].audible_db
        });
        assert!(
            (level - far.2.audibility_db).abs() < 0.3,
            "{level} {:?}",
            far.2
        );
    }

    #[test]
    fn definitions_reuse_their_routes() {
        let mut game = Game::new();
        let route = |target: u32, scale: f32| KlangModRoute {
            source: KLANG_MOD_SOURCE_CONSTANT << 24,
            target,
            layer_mask: 1,
            curve: KLANG_CURVE_LINEAR,
            scale,
            ..Default::default()
        };
        let gain = |scale: f32| route(KLANG_MOD_GAIN_DB, scale);
        let span = |game: &mut Game, event: usize| {
            let read = |features: &mut crate::parts::Features, _: &mut Desk<'_>| {
                features.instances.tables().unwrap().events[event].routes
            };
            game.rig.control.feature(read)
        };
        game.define_with(0, &[gain(1.0); 5], |_| {}).unwrap();
        let first = span(&mut game, 0);
        // A running instance follows other numbers, but keeps the routes it was started with.
        let id = game.starts(0, (0.0, 0.0, 0));
        game.define_with(0, &[gain(2.0); 5], |rules| rules.priority = 1)
            .unwrap();
        assert_eq!(span(&mut game, 0), first);
        let read = |features: &mut crate::parts::Features, _: &mut Desk<'_>| {
            let shared = features.modulation.shared().unwrap();
            first.routes(shared).collect::<Vec<_>>()
        };
        assert_eq!(game.rig.control.feature(read), [Route::new(&gain(2.0)); 5]);
        let pan = route(KLANG_MOD_PAN, 1.0);
        game.define_with(0, &[pan; 5], |_| {}).unwrap();
        assert_ne!(span(&mut game, 0), first);
        assert_eq!(game.rig.control.feature(read), [Route::new(&gain(2.0)); 5]);
        let taken = |game: &mut Game| {
            game.rig.control.feature(|features, _| {
                let tables = features.instances.tables().unwrap();
                tables.book.taken.iter().filter(|taken| **taken).count()
            })
        };
        assert_eq!(taken(&mut game), 4);
        game.stop(id, 0.0).unwrap();
        // Tails may read them for a while.
        game.rig.render(11_900);
        assert_eq!(taken(&mut game), 4);
        game.rig.render(1_024);
        assert_eq!(taken(&mut game), 2);
        // Thousands of edits do not use the table up, and 256 full events fit into it.
        for step in 0..5_000 {
            let target = 1 + step % 10;
            game.define_with(0, &[route(target, 1.0); 32], |_| {})
                .unwrap();
        }
        for event in 0..256 {
            game.define_with(event, &[gain(3.0); 32], |_| {}).unwrap();
        }
        let more =
            (256..600).find_map(|event| game.define_with(event, &[gain(3.0); 32], |_| {}).err());
        assert_eq!(more, Some(KlangStatus::CapacityExceeded));
        let act = |features: &mut crate::parts::Features, desk: &mut Desk<'_>| {
            let modulation = &mut features.modulation;
            features
                .instances
                .define_event(0, None, &[], modulation, desk)
        };
        game.rig.control.feature(act).unwrap();
        let gone = game.try_begin(0, (0.0, 0.0, 0), |_| {});
        assert_eq!(gone.unwrap_err(), KlangStatus::InvalidState);
    }

    #[test]
    fn an_event_has_room_for_16_values_and_8_modulators() {
        let mut game = Game::new();
        let own = KlangRtpcDesc {
            struct_size: size_of::<KlangRtpcDesc>() as u32,
            flags: KLANG_RTPC_FLAG_INSTANCE,
            max_value: 1.0,
            ..Default::default()
        };
        for id in 0..20 {
            game.rig
                .control
                .feature(|features, desk| features.modulation.define_rtpc(id, &own, desk))
                .unwrap();
        }
        let route = |kind: u32, index: usize| KlangModRoute {
            source: kind << 24 | index as u32,
            target: KLANG_MOD_PAN,
            layer_mask: 1,
            curve: KLANG_CURVE_LINEAR,
            ..Default::default()
        };
        let list = |kind: u32, distinct: usize| -> Vec<_> {
            (0..32).map(|at| route(kind, at % distinct)).collect()
        };
        for (kind, most) in [
            (KLANG_MOD_SOURCE_RTPC, OWN_RTPCS),
            (KLANG_MOD_SOURCE_MODULATOR, OWN_MODULATORS),
        ] {
            game.define_with(0, &list(kind, most), |_| {}).unwrap();
            let refused = game.define_with(0, &list(kind, most + 1), |_| {});
            assert_eq!(refused, Err(KlangStatus::CapacityExceeded));
        }
        // Values of the engine take no room in an instance.
        let global: Vec<_> = (0..32)
            .map(|at| route(KLANG_MOD_SOURCE_RTPC, 100 + at))
            .collect();
        game.define_with(0, &global, |_| {}).unwrap();
    }

    #[test]
    fn a_full_house_of_instances_stays_inside_its_budget() {
        let mut game = Game::new();
        let before = game.rig.control.info().memory_bytes;
        game.define(0, |_| {});
        for emitter in 0..1_024 {
            game.starts(0, (0.0, 0.0, emitter));
        }
        assert_eq!(game.refused(0, (0.0, 0.0, 0)), KLANG_ADMIT_CAPACITY);
        let used = game.rig.control.info().memory_bytes - before;
        println!("instances and modulation: {used} B");
        assert!(used <= 1_376_256, "{used}");
        game.rig.render(256);
        assert_eq!((game.ended().len(), game.stats().live), (1_024, 0));
        game.starts(0, (0.0, 0.0, 0));
    }

    #[test]
    fn the_window_counts_for_sounds_on_its_buses() {
        let mut game = Game::new();
        game.define(0, |rules| rules.audibility_cull_db = -45.0);
        game.define(1, |rules| {
            (rules.audibility_cull_db, rules.hdr_level_db) = (-45.0, 24.0);
        });
        let configure = |features: &mut crate::parts::Features, desk: &mut Desk<'_>| {
            features.hdr.configure(&defaults::hdr(), desk)
        };
        game.rig.control.feature(configure).unwrap();
        let clip = game.rig.clip(&sine(1_500.0, 0.3, 96_000));
        let id = game.starts(1, (0.0, 0.0, 0));
        game.voice(id, 0, clip).unwrap();
        game.rig.render(9_600);
        // 0.3 has an RMS of -13.5 dB. With 24 dB more the window is 24.5 dB above its rest.
        let (_, admission) = game.begin(0, (-10.0, 0.0, 0));
        assert!(
            (admission.audibility_db + 34.5).abs() < 0.2,
            "{admission:?}"
        );
        assert_eq!(
            game.refused(0, (-25.0, 0.0, 0)),
            KLANG_ADMIT_CULLED_AUDIBILITY
        );
        game.starts(1, (-25.0, 0.0, 0));
        let music = |desc: &mut KlangInstanceDesc| desc.bus = KLANG_BUS_MUSIC;
        let (id, admission) = game.try_begin(0, (-25.0, 0.0, 0), music).unwrap();
        assert!(id != 0 && (admission.audibility_db + 25.0).abs() < 0.01);
    }
}
