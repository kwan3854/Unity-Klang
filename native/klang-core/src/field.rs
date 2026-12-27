//! Soundfield bus (SPEC 04 section 2): 3D voices encode into one Ambisonic field per bus, which is
//! turned with the head and decoded for the ears as late as possible.
//!
//! ```text
//! control   Soundfield ── Field with a new head, or a message ──► Seat
//! audio     pool: rank ─► lane: follow, add ─► mixer: turn, settle (pass on or decode), end
//! ```
//!
//! A [`Field`] is one configuration. What has to outlive it, such as sums and histories, is its
//! [`State`], which moves from one to the next. Two heads fade into each other, and so do the two
//! ways of a voice: once a voice waits as long as the decoder does, the change from its own HRTF to
//! the field is a plain crossfade. Switching off is a configuration of order 0: all voices go back to
//! v0.1 first, and then the memory goes back to the control thread.

use crate::abi::*;
use crate::parts::{Desk, Extra, Outcome, Place, check};
use crate::rt::{Block, QUANTUM, Stereo, at, quanta};
use crate::seat::{Part, Supply};
use crate::spatial_stage::{Echoes, Listener, Placement};
use crate::stats::FieldStats;
use crate::valid;
use alloc::boxed::Box;
use alloc::sync::Arc;
#[cfg(test)]
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use klang_spatial::hrtf::{ParametricHead, dual_band, mag_ls};
use klang_spatial::soundfield::{
    self, Frames, Gains, HrtfTable, Memory, Rotation, Samples, Sums, Vec3, harmonics,
};
use klang_spatial::{Align, SOUND_SPEED_MPS, common_delay};
float_math!();

pub const CAPABILITIES: u32 = KLANG_CAP_SOUNDFIELD | KLANG_CAP_HRTF_TABLE;

pub const CHANNELS: usize = KLANG_MAX_SOUNDFIELD_CHANNELS as usize;

const BUSES: usize = KLANG_MAX_BUSES as usize;
/// Lanes that finish a sound without a voice, on top of one per real voice.
const TAILS: u32 = 32;
/// Every change of way takes this long, and half of it when the listener changes to speakers.
const FADE_MS: f32 = 20.0;
/// A voice has to be so much louder than the last direct one, for so long, to take its place.
const LEAD_DB: f32 = 3.0;
const PATIENCE_MS: f32 = 250.0;
/// Quanta between two looks at a placement. Gains move from one to the next in this time.
const GLIDE: u8 = (crate::lane::TICK / QUANTUM as u64) as u8;
/// The images of a source in the walls are found again once it has moved by this share of its
/// distance, about 5 degrees.
const MOVED: f32 = 0.09;
/// Lead of the voices whose host wants an HRTF of their own over all others.
const WISH: f32 = 10_000.0;
/// A head may take so many bytes, with the memory that makes its decoder faster.
const HEAD_BYTES: usize = 49_152;

/// Control to audio. Whole configurations travel as a new [`Field`].
#[derive(Clone, Copy, Debug)]
pub enum Message {
    /// Same head, other voices.
    Tune(Tuning),
    /// The memory may go once every voice has left.
    Release,
}

/// Which voices go where.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tuning {
    /// Voices with an HRTF of their own.
    direct: u32,
    /// Voices with early reflections, if those have a direction.
    reflecting: u32,
    /// Reflections come from the walls and not from left or right.
    deep: bool,
}

impl Tuning {
    fn of(config: &KlangSoundfieldConfig) -> Self {
        Self {
            direct: config.direct_voices,
            reflecting: config.reflection_voices,
            deep: config.reflection_order > 0,
        }
    }
}

/// What became of the field of a bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    /// No voice wrote to it.
    Empty,
    /// It went on to the parent.
    Forwarded,
    /// It is part of the sound of the bus now.
    Here,
}

/// A real voice with a place, for the choice of those that keep their own HRTF.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ranked {
    pub lane: usize,
    pub voice: KlangVoiceId,
    pub score: f32,
    /// `KLANG_SPATIAL_*` as the host asked for it.
    pub mode: u32,
}

/// What both threads know of the audio half.
#[derive(Debug, Default)]
struct Shared {
    /// Bytes of all blocks that are alive.
    bytes: AtomicUsize,
    /// Off, and nothing sounds through the field any more.
    idle: AtomicBool,
}

/// Counts a block for as long as it lives. Dropped with it, on the control thread.
#[derive(Debug)]
struct Counted {
    shared: Arc<Shared>,
    bytes: usize,
}

impl Counted {
    fn new(shared: &Arc<Shared>, bytes: usize) -> Self {
        shared.bytes.fetch_add(bytes, Ordering::Relaxed);
        Self {
            shared: Arc::clone(shared),
            bytes,
        }
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.shared.bytes.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

// ---- Audio thread: lanes ------------------------------------------------------------------------

/// Where one lane is on its way between v0.1 and the field. Times are counted in quanta. Packed, or
/// the 8 bytes of the voice would align it to 8 and leave a gap in each.
#[derive(Clone, Copy, Debug)]
#[repr(Rust, packed(4))]
struct Lane {
    voice: KlangVoiceId,
    /// Gains per channel at the end of the last quantum.
    now: Gains,
    /// Where the second way of the voice came from.
    second: Vec3,
    /// Position from the listener for which the images in the walls were found, in metres.
    imaged: Vec3,
    score: f32,
    /// When it began to be louder than a direct voice. [`NEVER`] while it is not.
    since: u32,
    /// Quanta until the gains are those of the place where the voice is.
    glide: u8,
    /// How far the common delay is in place.
    delay: u8,
    /// Share of the field, now and one quantum ago.
    field: u8,
    was: u8,
    /// Shares of the reflections with a pan and with a direction.
    walls: [u8; 2],
    mode: u8,
    /// The voice has been here before.
    known: bool,
    ranked: bool,
    direct: bool,
    reflects: bool,
    /// The panner has heard what came before.
    warm: bool,
    /// The reflections are set up for the ears alone, or for a field too.
    deep: bool,
    /// Coming from or going to speakers.
    hurry: bool,
    /// The panner may play for speakers.
    spoken: bool,
    /// It had a second way.
    branched: bool,
}

/// There is one for every voice and tail, and the budget has room for this much.
const _: () = assert!(size_of::<Lane>() <= 92);

const NEVER: u32 = u32::MAX;

const NOBODY: Lane = Lane {
    voice: 0,
    now: [0.0; CHANNELS],
    second: [0.0; 3],
    imaged: [0.0; 3],
    score: f32::MIN,
    since: NEVER,
    glide: 0,
    delay: 0,
    field: 0,
    was: 0,
    walls: [0; 2],
    mode: 0,
    known: false,
    ranked: false,
    direct: false,
    reflects: false,
    warm: false,
    deep: false,
    hurry: false,
    spoken: false,
    branched: false,
};

impl Lane {
    /// One that sounds as in v0.1.
    fn plain(&mut self) {
        (self.delay, self.field, self.was) = (0, 0, 0);
        self.walls = [u8::MAX, 0];
        self.warm = true;
        self.deep = false;
        self.hurry = false;
    }

    /// Order in which voices get an HRTF of their own: those that ask for it come first.
    fn claim(&self) -> f32 {
        if u32::from(self.mode) == KLANG_SPATIAL_HRTF_DIRECT {
            self.score + WISH
        } else {
            self.score
        }
    }

    fn may_be_direct(&self) -> bool {
        let mode = u32::from(self.mode);
        self.ranked && matches!(mode, KLANG_SPATIAL_HRTF | KLANG_SPATIAL_HRTF_DIRECT)
    }
}

/// What a lane does in one quantum. Pairs are values at its start and at its end.
#[derive(Clone, Copy, Debug)]
pub struct Way {
    /// Share of the sound that goes through the panner of the lane.
    pub own: [f32; 2],
    /// Share that goes into the field.
    pub field: [f32; 2],
    /// Gains per channel of the latter.
    pub gains: [Gains; 2],
    /// How long the panner waits.
    pub align: Align,
    /// The panner starts over, one quantum before it is heard.
    pub wakes: bool,
    /// The panner may change to speakers.
    pub speakers: bool,
    /// Head of the panner.
    pub head_radius_m: f32,
    /// Shares of the reflections with a pan and with a direction.
    pub walls: [[f32; 2]; 2],
    /// Position of the source from the listener in world axes, and whether the reflections have to
    /// be set up for it.
    pub position: Vec3,
    pub anew: bool,
    /// Frames that the reflections wait together with the direct sound.
    pub later: f32,
}

/// Moves `value` towards 0 or `most`.
#[inline]
fn step(value: &mut u8, up: bool, most: u8, by: u8) {
    *value = if up {
        value.saturating_add(by).min(most)
    } else {
        value.min(&mut { most }).saturating_sub(by)
    };
}

// ---- Audio thread: buses ------------------------------------------------------------------------

/// The field of one bus.
#[derive(Clone, Copy, Debug, Default)]
struct Meadow {
    /// A voice wrote to it in this quantum.
    fresh: bool,
    /// Quanta for which the decoder still answers.
    rings: u8,
    /// Newest block of the history, and how many of them follow each other without a gap.
    newest: u8,
    filled: u8,
    /// Quantum of the newest one.
    time: u32,
}

/// Everything that stays when the configuration changes.
#[derive(Debug)]
struct State {
    /// Sum of the voices of each bus, by ACN and in world axes.
    sums: Box<[Sums]>,
    /// The last blocks of each bus, in the axes of the head.
    past: Box<[Frames]>,
    /// Blocks per bus in `past`.
    depth: usize,
    buses: [Meadow; BUSES],
    lanes: Box<[Lane]>,
    /// The head at the end of the last quantum and of this one.
    turns: Option<[Rotation; 2]>,
    /// Quanta since it was built.
    clock: u32,
    /// Lanes of this quantum that are not as in v0.1.
    busy: u32,
    decodes: u32,
    speakers: bool,
    _bytes: Counted,
}

impl State {
    fn bytes(lanes: usize, depth: usize) -> usize {
        size_of::<Self>()
            + BUSES * (size_of::<Sums>() + depth * size_of::<Frames>())
            + lanes * size_of::<Lane>()
    }

    fn new(shared: &Arc<Shared>, lanes: usize, depth: usize) -> Box<Self> {
        let bytes = Self::bytes(lanes, depth);
        Box::new(Self {
            sums: vec![Sums::SILENCE; BUSES].into_boxed_slice(),
            past: vec![Frames::SILENCE; BUSES * depth].into_boxed_slice(),
            depth,
            buses: [Meadow::default(); BUSES],
            lanes: vec![NOBODY; lanes].into_boxed_slice(),
            turns: None,
            clock: 0,
            busy: 0,
            decodes: 0,
            speakers: false,
            _bytes: Counted::new(shared, bytes),
        })
    }

    /// Sums of `bus`, silent unless somebody wrote to them in this quantum.
    #[inline]
    fn sums(&mut self, bus: usize, channels: usize) -> Option<&mut [Samples]> {
        let state = self.buses.get_mut(bus)?;
        let sums = self.sums.get_mut(bus)?.0.get_mut(..channels)?;
        if !core::mem::replace(&mut state.fresh, true) {
            for sum in &mut *sums {
                *sum = [0.0; QUANTUM];
            }
        }
        Some(sums)
    }
}

/// Filters of a head, and what they remember of the bus that comes last.
#[derive(Debug)]
struct Head {
    table: HrtfTable,
    memory: Option<Memory>,
    /// Bus and quantum that the memory is about.
    owner: (usize, u32),
    _bytes: Counted,
}

impl Head {
    fn new(shared: &Arc<Shared>, table: HrtfTable, brief: bool) -> Box<Self> {
        let mut bytes = table.heap_bytes();
        // Order 1 is as fast without, and a head that will not stay does not need it.
        let memory = (table.order() > 1 && !brief)
            .then(|| Memory::new(table.blocks()))
            .filter(|memory| bytes + memory.heap_bytes() <= HEAD_BYTES);
        bytes += memory.as_ref().map_or(0, Memory::heap_bytes);
        Box::new(Self {
            table,
            memory,
            owner: (BUSES, 0),
            _bytes: Counted::new(shared, size_of::<Self>() + bytes),
        })
    }
}

/// Accumulators, decoder and choice of paths on the audio thread. There is one from the first use of
/// the soundfield on.
#[derive(Debug)]
pub struct Field {
    shared: Arc<Shared>,
    /// 0 sends every voice back to v0.1.
    order: u32,
    sample_rate: u32,
    tuning: Tuning,
    /// Quanta of a fade, and of the patience of [`Self::rank`].
    fade: u8,
    patience: u32,
    /// `None` on the way here if the one of the predecessor stays.
    head: Option<Box<Head>>,
    state: Option<Box<State>>,
    /// The predecessor, whose head fades out. A field that is off keeps it to give the memory back.
    old: Option<Box<Field>>,
    /// Quanta since the change of heads.
    faded: u8,
    release: bool,
    /// No voice and no decoder needs the memory any more.
    rests: bool,
    _bytes: Counted,
}

impl Part for Field {
    fn succeed(&mut self, mut old: Box<Self>) -> Option<Box<Self>> {
        // Swapping is not assigning: nothing here can free memory, which the panic proof asks for.
        old.collapse();
        if self.state.is_none() {
            core::mem::swap(&mut self.state, &mut old.state);
        }
        if self.head.is_none() {
            core::mem::swap(&mut self.head, &mut old.head);
            self.faded = self.fade;
        }
        let changes = old.head.is_some() && self.state.is_some();
        if !changes && self.order > 0 {
            return Some(old);
        }
        // Empty until now.
        core::mem::forget(self.old.replace(old));
        None
    }

    fn spent(&mut self) -> Option<Box<Self>> {
        if self.order > 0 {
            return if self.faded >= self.fade {
                self.old.take()
            } else {
                None
            };
        }
        if !self.release || !self.rests {
            return None;
        }
        let mut old = self.old.take()?;
        core::mem::swap(&mut self.state, &mut old.state);
        core::mem::swap(&mut self.head, &mut old.head);
        Some(old)
    }
}

impl Field {
    fn new(shared: &Arc<Shared>, sample_rate: u32, order: u32, tuning: Tuning) -> Self {
        let rate = sample_rate as f32;
        Self {
            order,
            sample_rate,
            tuning,
            fade: quanta(FADE_MS, rate).clamp(1, 254) as u8,
            patience: quanta(PATIENCE_MS, rate),
            head: None,
            state: None,
            old: None,
            faded: 0,
            release: false,
            rests: false,
            _bytes: Counted::new(shared, size_of::<Self>()),
            shared: Arc::clone(shared),
        }
    }

    pub fn apply(&mut self, message: &Message, _now: u64) {
        match *message {
            Message::Tune(tuning) => self.tuning = tuning,
            Message::Release => self.release = true,
        }
    }

    /// Ends a fade between two heads halfway, before a third one comes.
    fn collapse(&mut self) {
        if self.order == 0 || self.faded >= self.fade {
            return;
        }
        let share = f32::from(self.faded) / f32::from(self.fade.max(1));
        if let Some(new) = &mut self.head
            && let Some(old) = self.old.as_mut().and_then(|old| old.head.as_mut())
            && !new.table.blend(&old.table, 1.0 - share)
            && share < 0.5
        {
            // They cannot be mixed, so the louder one stays.
            core::mem::swap(new, old);
        }
        self.faded = self.fade;
    }

    /// Head that is fading out.
    fn leaving(&self) -> Option<&Head> {
        let old = self.old.as_deref().filter(|_| self.faded < self.fade)?;
        old.head.as_deref()
    }

    /// Share of the new head at the start and at the end of this quantum.
    fn shares(&self) -> [f32; 2] {
        let most = f32::from(self.fade.max(1));
        [self.faded, self.faded.saturating_add(1)].map(|x| (f32::from(x) / most).min(1.0))
    }

    /// Channels that anybody listens to.
    #[inline]
    fn channels(&self) -> usize {
        let order = |head: Option<&Head>| head.map_or(0, |head| head.table.order());
        let order = order(self.head.as_deref()).max(order(self.leaving()));
        soundfield::channels(order).min(CHANNELS)
    }

    /// Delay of the decoder at both ends of the quantum.
    fn latency(&self) -> [f32; 2] {
        let new = self
            .head
            .as_ref()
            .map_or(0.0, |head| head.table.latency_frames);
        match self.leaving() {
            Some(old) => {
                let old = old.table.latency_frames;
                self.shares().map(|share| old + (new - old) * share)
            }
            None => [new; 2],
        }
    }

    // ---- Lanes ----------------------------------------------------------------------------------

    /// Sees every real voice with a place after each choice of real voices, and decides which of them
    /// keep an HRTF of their own. Called by `pool.rs`.
    pub fn rank(&mut self, voices: impl Iterator<Item = Ranked>) {
        let Some(state) = self.state.as_deref_mut().filter(|_| self.order > 0) else {
            return;
        };
        for lane in &mut *state.lanes {
            lane.ranked = false;
        }
        let mut count = 0;
        for voice in voices {
            let Some(lane) = state.lanes.get_mut(voice.lane) else {
                continue;
            };
            if lane.voice != voice.voice {
                lane.voice = voice.voice;
                (lane.direct, lane.reflects, lane.known) = (false, false, false);
                lane.since = NEVER;
            }
            lane.ranked = true;
            lane.score = voice.score;
            lane.mode = voice.mode.min(255) as u8;
            if !lane.may_be_direct() {
                lane.direct = false;
            }
            count += 1;
        }
        let places = self.tuning.direct as usize;
        choose(&mut state.lanes, places, state.clock, self.patience);
        reflect(&mut state.lanes, count, self.tuning.reflecting as usize);
    }

    /// Moves a lane on by one quantum. `first` is true for a new sound, which starts where it
    /// belongs, and `moved` if the voice was placed anew. The panner is on its way between
    /// headphones and speakers while `switching`. Called by `spatial_stage.rs`.
    pub fn follow(
        &mut self,
        index: usize,
        voice: KlangVoiceId,
        placement: &Placement,
        listener: &Listener,
        [first, moved, switching]: [bool; 3],
    ) -> Option<Way> {
        let latency = self.latency();
        let most = self.fade.max(1);
        let state = self.state.as_deref_mut()?;
        let mut lane = state.lanes.get_mut(index)?;
        let known = lane.known && lane.voice == voice;
        if lane.voice != voice {
            // A sound that was cut goes on in another lane between two choices.
            let twin = state.lanes.iter().find(|lane| lane.voice == voice);
            let choice = twin.map(|twin| (twin.direct, twin.reflects));
            lane = state.lanes.get_mut(index)?;
            lane.voice = voice;
            lane.mode = placement.mode.min(255) as u8;
            (lane.direct, lane.reflects) = choice.unwrap_or_default();
            lane.since = NEVER;
        }
        lane.known = true;

        let on = self.order > 0 && !placement.speakers;
        let into_field = on && !lane.direct;
        let deep = on && self.tuning.deep;
        let walls = [!deep, deep && lane.reflects];
        if first {
            lane.delay = if on { most } else { 0 };
            lane.field = if into_field { most } else { 0 };
            lane.was = lane.field;
            lane.walls = walls.map(|wall| if wall { most } else { 0 });
            lane.warm = !into_field;
            lane.hurry = false;
        } else if !known {
            // The field is new here, not the voice.
            lane.plain();
        }
        lane.walls = lane.walls.map(|wall| wall.min(most));

        // Where the voice is, in the axes of the world.
        let place = placement.world(listener);
        let aim = || soundfield::aim(place, placement.cos_width());
        if first || !known {
            (lane.now, lane.glide) = (aim(), 0);
        } else if moved {
            lane.glide = GLIDE;
        }
        let from = lane.now;
        if lane.glide > 0 {
            let share = 1.0 / f32::from(lane.glide);
            for (now, aim) in lane.now.iter_mut().zip(aim()) {
                *now += (aim - *now) * share;
            }
            lane.glide -= 1;
        }

        // First the delay, then the field; and the other way back.
        if placement.speakers {
            lane.hurry = true;
        }
        let by = if lane.hurry { 2 } else { 1 };
        let own = |lane: &Lane| {
            // The panner has waited already, and what goes into the field has not.
            let late = (at(&latency, 1) / QUANTUM as f32).min(1.0);
            let (now, was) = (f32::from(lane.field), f32::from(lane.was));
            1.0 - (now - (now - was) * late) / f32::from(most)
        };
        let share = |value: u8| f32::from(value.min(most)) / f32::from(most);
        let before = (own(lane), share(lane.field), share(lane.delay));
        let alone = lane.field == 0 && lane.was == 0;
        lane.was = lane.field;
        // The panner may turn to speakers as soon as nothing goes into the field any more. While it
        // does, everything else waits.
        let speakers = placement.speakers && alone;
        let turns = core::mem::replace(&mut lane.spoken, speakers) != speakers && !first;
        let mut wakes = false;
        if into_field {
            if lane.delay >= most {
                step(&mut lane.field, true, most, by);
            }
        } else if lane.field > 0 {
            wakes = !core::mem::replace(&mut lane.warm, true);
            if !wakes {
                step(&mut lane.field, false, most, by);
            }
        }
        if (on || alone) && !switching && !turns {
            step(&mut lane.delay, on, most, by);
        }
        let after = (own(lane), share(lane.field), share(lane.delay));
        if before.0 <= 0.0 && after.0 <= 0.0 && !wakes {
            lane.warm = false;
        }
        let from_walls = lane.walls.map(share);
        for (wall, goal) in lane.walls.iter_mut().zip(walls) {
            step(wall, goal, most, by);
        }
        let to_walls = lane.walls.map(share);
        if on && lane.delay >= most && (lane.field >= most || !into_field) {
            lane.hurry = false;
        }

        let position = place.map(|x| x * placement.distance);
        let far = |[x, y, z]: Vec3| x * x + y * y + z * z;
        let gone: Vec3 = core::array::from_fn(|i| at(&position, i) - at(&lane.imaged, i));
        let turned = lane.deep != on || first || !known;
        let anew = turned || deep && far(gone) > MOVED * MOVED * far(position);
        if anew {
            lane.deep = on;
            lane.imaged = position;
        }

        let settled = lane.delay == 0 && lane.field == 0 && lane.was == 0;
        if !settled || lane.walls != [most, 0] {
            state.busy += 1;
        }
        state.speakers = listener.speakers;
        Some(Way {
            own: [before.0, after.0],
            field: [before.1, after.1],
            gains: [from, lane.now],
            align: Align::toward(latency, self.sample_rate, [before.2, after.2]),
            wakes,
            speakers,
            head_radius_m: match &self.head {
                Some(head) if on => head.table.head_radius_m,
                _ => placement.head_radius_m,
            },
            walls: [[from_walls[0], to_walls[0]], [from_walls[1], to_walls[1]]],
            position,
            anew,
            later: if on { at(&latency, 1) } else { 0.0 },
        })
    }

    /// Adds one voice to the field of `bus`. The gains per channel run from `from` to `to`.
    /// Called by `spatial_stage.rs`.
    #[inline]
    pub fn add(&mut self, bus: usize, x: &Block, from: &Gains, to: &Gains) {
        if let Some(sums) = self.sums(bus) {
            soundfield::encode(x, from, to, sums);
        }
    }

    /// Adds the second way of a voice. `direction` is as in [`Placement::direction`]; `gain` holds
    /// its loudness at both ends.
    pub fn add_branch(
        &mut self,
        bus: usize,
        index: usize,
        x: &Block,
        direction: Vec3,
        listener: &Listener,
        gain: [f32; 2],
    ) {
        let to = listener.world(direction);
        let state = self.state.as_deref_mut();
        let Some(lane) = state.and_then(|state| state.lanes.get_mut(index)) else {
            return;
        };
        let from = if core::mem::replace(&mut lane.branched, true) {
            lane.second
        } else {
            to
        };
        lane.second = to;
        let [first, last] = gain;
        let from = harmonics(from).map(|x| x * first);
        let to = harmonics(to).map(|x| x * last);
        self.add(bus, x, &from, &to);
    }

    /// The voice in this lane has no second way.
    #[inline]
    pub fn end_branch(&mut self, index: usize) {
        let state = self.state.as_deref_mut();
        if let Some(lane) = state.and_then(|state| state.lanes.get_mut(index)) {
            lane.branched = false;
        }
    }

    /// The sums of `bus` by ACN, for a voice whose reflections come along. The bus plays from now
    /// on until its field has rung out, so this is only for those who have something to add.
    #[inline]
    pub fn sums(&mut self, bus: usize) -> Option<&mut [Samples]> {
        let channels = self.channels();
        self.state.as_deref_mut()?.sums(bus, channels)
    }

    // ---- Buses ----------------------------------------------------------------------------------

    /// The head moves on by one quantum. Called by `mixer.rs` before the first bus.
    pub fn turn(&mut self, listener: &Listener) {
        if let Some(state) = self.state.as_deref_mut() {
            let to = Rotation::new(listener.right, listener.up, listener.forward);
            let from = state.turns.map_or(to, |[_, last]| last);
            state.turns = Some([from, to]);
        }
    }

    /// Whether [`Self::settle`] has anything to do for `bus`.
    #[inline]
    pub fn sounds(&self, bus: usize) -> bool {
        let state = self.state.as_deref().and_then(|state| state.buses.get(bus));
        state.is_some_and(|bus| bus.fresh || bus.rings > 0)
    }

    /// Decides where the field of `bus` becomes sound: it goes on to `up` with a gain that runs
    /// between two values, or into `out`. What went before it into the decoder of this bus rings out
    /// here in any case. Called by `mixer.rs` in the order of the graph.
    pub fn settle(
        &mut self,
        bus: usize,
        up: Option<usize>,
        [from, to]: [f32; 2],
        out: &mut Stereo,
    ) -> Settled {
        let channels = self.channels();
        let Some(state) = self.state.as_deref_mut() else {
            return Settled::Empty;
        };
        let Some(fresh) = state.buses.get(bus).map(|bus| bus.fresh) else {
            return Settled::Empty;
        };
        let mut settled = Settled::Empty;
        if fresh {
            settled = Settled::Here;
            if let Some(up) = up {
                settled = Settled::Forwarded;
                if [from, to] != [0.0; 2] {
                    // The first write clears the sums of the parent.
                    let _ = state.sums(up, channels);
                    if let Ok([mine, theirs]) = state.sums.get_disjoint_mut([bus, up]) {
                        for (x, sum) in mine.0.iter().zip(&mut theirs.0).take(channels) {
                            soundfield::add(x, from, to, sum);
                        }
                    }
                }
            }
        }
        let rings = state.buses.get(bus).is_some_and(|bus| bus.rings > 0);
        if settled == Settled::Here || rings {
            self.decode(bus, settled == Settled::Here, channels, out);
        }
        settled
    }

    /// Plain sum of the voices of `bus` in this quantum.
    pub fn plain(&self, bus: usize) -> Option<&Samples> {
        self.state.as_deref()?.sums.get(bus)?.0.first()
    }

    /// Adds the sound of the field of `bus` for both ears.
    fn decode(&mut self, bus: usize, sounds: bool, channels: usize, out: &mut Stereo) {
        let shares = self.shares();
        let fading = self.faded < self.fade;
        let Some(Head {
            table,
            memory,
            owner,
            ..
        }) = self.head.as_deref_mut()
        else {
            return;
        };
        let old = self.old.as_deref().filter(|_| fading);
        let old = old
            .and_then(|old| old.head.as_ref())
            .map(|head| &head.table);
        let Some(state) = self.state.as_deref_mut() else {
            return;
        };
        let (Some(meadow), Some(sums)) = (state.buses.get_mut(bus), state.sums.get(bus)) else {
            return;
        };
        let depth = state.depth.max(1);
        let range = bus * depth..(bus + 1) * depth;
        let Some(past) = state.past.get_mut(range) else {
            return;
        };

        let mut frames = Frames::SILENCE;
        if sounds && let Some([from, to]) = &state.turns {
            let mut turned = [[0.0; QUANTUM]; CHANNELS];
            to.apply(
                from,
                sums.0.get(..channels).unwrap_or_default(),
                &mut turned,
            );
            frames = Frames::new(&turned);
        }
        let blocks = table.blocks().max(old.map_or(0, HrtfTable::blocks));
        if state.clock.wrapping_sub(meadow.time) != 1 {
            meadow.filled = 0;
        }
        let (newest, filled) = (usize::from(meadow.newest), usize::from(meadow.filled));

        // One bus at a time may use the memory, for as long as it comes back every quantum.
        let gap = state.clock.wrapping_sub(owner.1);
        let mine = owner.0 == bus && gap == 1 && filled > 0;
        let mut memory = memory
            .as_mut()
            .filter(|_| mine || gap > 1 || owner.0 >= BUSES);
        if let Some(memory) = &mut memory {
            if !mine {
                memory.forget();
            }
            *owner = (bus, state.clock);
        }
        let block = |back: usize| match back.checked_sub(1) {
            None => Some(&frames),
            Some(back) if back < filled => past.get((newest + depth).saturating_sub(back) % depth),
            Some(_) => None,
        };
        table.decode(old.map(|old| (old, shares)), block, memory, out);

        let newest = (newest + 1) % depth;
        if let Some(place) = past.get_mut(newest) {
            *place = frames;
        }
        meadow.newest = newest as u8;
        meadow.filled = (filled + 1).min(depth) as u8;
        meadow.time = state.clock;
        meadow.rings = if sounds {
            blocks.min(depth) as u8
        } else {
            meadow.rings.saturating_sub(1)
        };
        state.decodes += 1;
    }

    /// After the last bus of a quantum.
    pub fn end(&mut self, stats: &mut FieldStats) {
        if self.faded < self.fade {
            self.faded += 1;
        }
        let Some(state) = self.state.as_deref_mut() else {
            *stats = FieldStats::default();
            return;
        };
        let mut rings = false;
        for bus in &mut state.buses {
            bus.fresh = false;
            rings |= bus.rings > 0;
        }
        let ranked = state.lanes.iter().filter(|lane| lane.ranked);
        let spatial = ranked.filter(|lane| lane.known && self.order > 0 && !state.speakers);
        let (mut direct, mut field) = (0, 0);
        for lane in spatial {
            match u32::from(lane.mode) {
                KLANG_SPATIAL_STEREO_PAN | KLANG_SPATIAL_2D => {}
                _ if lane.direct => direct += 1,
                _ => field += 1,
            }
        }
        *stats = FieldStats {
            direct_voices: direct,
            soundfield_voices: field,
            // All quanta of a block decode the same buses, so the most of one is what a block does.
            decodes: stats.decodes.max(state.decodes),
        };
        self.rests = self.order == 0 && state.busy == 0 && !rings;
        self.shared.idle.store(self.rests, Ordering::Release);
        (state.busy, state.decodes) = (0, 0);
        state.clock = state.clock.wrapping_add(1);
    }
}

/// Most direct voices that a configuration can ask for.
const PLACES: usize = 32;

/// Decides which voices keep an HRTF of their own. Free places go to the loudest at once; a taken one
/// changes hands only after the challenger has been louder for a while.
fn choose(lanes: &mut [Lane], places: usize, clock: u32, patience: u32) {
    fn set(lanes: &mut [Lane], place: Option<(usize, f32)>, direct: bool) {
        if let Some(lane) = place.and_then(|(index, _)| lanes.get_mut(index)) {
            (lane.direct, lane.since) = (direct, NEVER);
        }
    }
    // Every round fills or clears one place or hands one over.
    for _ in 0..=2 * PLACES {
        let mut count = 0;
        let mut weakest: Option<(usize, f32)> = None;
        let mut best: Option<(usize, f32)> = None;
        for (index, lane) in lanes.iter().enumerate() {
            if !lane.may_be_direct() {
                continue;
            }
            let claim = lane.claim();
            if lane.direct {
                count += 1;
                if weakest.is_none_or(|(_, least)| claim < least) {
                    weakest = Some((index, claim));
                }
            } else if best.is_none_or(|(_, most)| claim > most) {
                best = Some((index, claim));
            }
        }
        if count > places {
            set(lanes, weakest, false);
            continue;
        }
        let Some((_, claim)) = best else {
            return;
        };
        if count < places {
            set(lanes, best, true);
            continue;
        }
        let Some((_, bar)) = weakest else {
            return;
        };
        // A wish of the host does not have to wait.
        if claim > bar + 0.5 * WISH {
            set(lanes, weakest, false);
            set(lanes, best, true);
            continue;
        }
        let mut heir: Option<(usize, f32)> = None;
        for (index, lane) in lanes.iter_mut().enumerate() {
            let claim = lane.claim();
            if !lane.may_be_direct() || lane.direct || claim <= bar + LEAD_DB {
                lane.since = NEVER;
                continue;
            }
            if lane.since == NEVER {
                lane.since = clock;
            }
            let waited = clock.wrapping_sub(lane.since) >= patience;
            if waited && heir.is_none_or(|(_, most)| claim > most) {
                heir = Some((index, claim));
            }
        }
        if heir.is_some() {
            set(lanes, weakest, false);
            set(lanes, heir, true);
        }
        return;
    }
}

/// Gives early reflections to the `most` loudest of `count` voices. One that has them already counts
/// as a little louder.
fn reflect(lanes: &mut [Lane], count: usize, most: usize) {
    if count <= most {
        for lane in lanes {
            lane.reflects = lane.ranked || lane.reflects;
        }
        return;
    }
    // Steps of 1/64 dB, and the number of the lane to tell equals apart.
    let key = |index: usize, lane: &Lane| {
        let bonus = if lane.reflects { LEAD_DB } else { 0.0 };
        let score = (lane.score + bonus).clamp(-1_000.0, 10_000.0) + 1_000.0;
        if lane.ranked {
            ((score * 64.0) as u32) << 9 | index as u32 & 511
        } else {
            0
        }
    };
    let (mut low, mut high) = (0u32, 1 << 30);
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        let above = lanes
            .iter()
            .enumerate()
            .filter(|(index, lane)| key(*index, lane) >= middle)
            .count();
        if above > most {
            low = middle;
        } else {
            high = middle;
        }
    }
    for (index, lane) in lanes.iter_mut().enumerate() {
        if lane.ranked {
            lane.reflects = key(index, lane) >= high;
        }
    }
}

/// Where the six first reflections come from: unit vectors in world axes. The walls are square to
/// the axes, and a tap knows how much longer its way is than the direct one.
pub fn images(source: Vec3, echoes: &Echoes) -> [Vec3; 6] {
    let square: f32 = source.iter().map(|x| x * x).sum();
    let near = square.sqrt();
    core::array::from_fn(|index| {
        let way = near + SOUND_SPEED_MPS * echoes.taps.get(index).map_or(0.0, |tap| tap.delay_s);
        let axis = index / 2;
        let along = at(&source, axis);
        let depth = (way * way - square + along * along).max(0.0).sqrt();
        let mut image = source;
        if let Some(x) = image.get_mut(axis) {
            *x = if index % 2 == 0 { depth } else { -depth };
        }
        let length = image.iter().map(|x| x * x).sum::<f32>().sqrt();
        if length > 1e-6 {
            image.map(|x| x / length)
        } else {
            [0.0; 3]
        }
    })
}

// ---- Control thread -----------------------------------------------------------------------------

/// What the control half knows once the soundfield has been used.
#[derive(Debug)]
struct Detail {
    shared: Arc<Shared>,
    /// As last accepted. Order 0 is off.
    config: KlangSoundfieldConfig,
    /// The head comes from the host.
    custom: bool,
    latency: u32,
    /// Head that the built-in filters were made for, and the one the listener had last.
    radius: f32,
    seen: f32,
    /// The audio half has a [`State`].
    lent: bool,
}

/// Control half.
#[derive(Debug)]
pub struct Soundfield {
    supply: Supply<Field>,
    detail: Option<Box<Detail>>,
}

/// Filters of the built-in head, which is that of v0.1 with the size of the listener's.
fn built_in(config: &KlangSoundfieldConfig, sample_rate: u32, radius_m: f32) -> Outcome<HrtfTable> {
    let head = |radius_m| {
        ParametricHead {
            sample_rate,
            radius_m,
        }
        .set()
    };
    let set = head(radius_m).or_else(|| head(Listener::default().head_radius_m));
    let set = set.ok_or(KlangStatus::UnsupportedFormat)?;
    // Counted at 48 kHz.
    let taps = u64::from(config.taps) * u64::from(sample_rate);
    let taps = taps.div_ceil(48_000).next_multiple_of(16) as usize;
    let filters = if config.decode_mode == KLANG_DECODE_DUAL_BAND {
        dual_band(&set, config.order, taps)
    } else {
        mag_ls(&set, config.order, taps)
    };
    let table = filters.and_then(|filters| filters.table());
    table.ok_or(KlangStatus::UnsupportedFormat)
}

/// Blocks of history that the longest filters need.
fn depth(sample_rate: u32) -> usize {
    let taps = u64::from(KLANG_MAX_HRTF_TAPS) * u64::from(sample_rate);
    let taps = taps.div_ceil(48_000).next_multiple_of(16) as usize;
    taps.max(KLANG_MAX_HRTF_TAPS as usize).div_ceil(QUANTUM)
}

impl Soundfield {
    pub(crate) fn new(supply: Supply<Field>) -> Self {
        Self {
            supply,
            detail: None,
        }
    }

    /// Order in use, 0 while off.
    fn order(&self) -> u32 {
        self.detail.as_ref().map_or(0, |detail| detail.config.order)
    }

    /// Sends a new configuration, with a new head if there is one. Two heads fit into the memory of a
    /// field, the one in use and the next. More have to wait until the audio thread has let go of the
    /// first, as they would if the ring was full.
    fn send(
        supply: &mut Supply<Field>,
        detail: &mut Detail,
        config: &KlangSoundfieldConfig,
        table: Option<HrtfTable>,
        brief: bool,
        desk: &mut Desk<'_>,
    ) -> Outcome {
        supply.collect();
        let rate = desk.config.sample_rate;
        let (lanes, depth) = ((desk.config.max_real_voices + TAILS) as usize, depth(rate));
        let mut field = Field::new(&detail.shared, rate, config.order, Tuning::of(config));
        field.head = table.map(|table| Head::new(&detail.shared, table, brief));
        if config.order > 0 && !detail.lent {
            field.state = Some(State::new(&detail.shared, lanes, depth));
        }
        // Filters are as long in time at every sample rate.
        let head = HEAD_BYTES * (depth * QUANTUM).div_ceil(KLANG_MAX_HRTF_TAPS as usize);
        // A field that is off is still there while two others change places.
        let most =
            State::bytes(lanes, depth) + 2 * (head + size_of::<Head>()) + 3 * size_of::<Field>();
        if field.head.is_some() && detail.shared.bytes.load(Ordering::Relaxed) > most {
            return Err(KlangStatus::CommandRingFull);
        }
        detail.shared.idle.store(false, Ordering::Release);
        desk.install(supply, Place::Field, Box::new(field), [])?;
        detail.lent |= config.order > 0;
        detail.config = *config;
        Ok(())
    }

    /// `klang_engine_set_soundfield`
    pub fn configure(&mut self, config: &KlangSoundfieldConfig, desk: &mut Desk<'_>) -> Outcome {
        valid::size_of_struct::<KlangSoundfieldConfig>(config.struct_size)?;
        check(valid::soundfield(config))?;
        let order = self.order();
        if config.order == 0 && order == 0 {
            return Ok(());
        }
        let radius = desk.listener.head_radius_m;
        let detail = self.detail.get_or_insert_with(|| {
            Box::new(Detail {
                shared: Arc::default(),
                config: KlangSoundfieldConfig::default(),
                custom: false,
                latency: 0,
                radius,
                seen: radius,
                lent: false,
            })
        });
        let was = detail.config;
        if config.order == 0 {
            Self::send(&mut self.supply, detail, config, None, false, desk)?;
            (detail.custom, detail.latency) = (false, 0);
            return Ok(());
        }
        let same = |a: &KlangSoundfieldConfig| (a.order, a.decode_mode, a.taps);
        if config.order == order && (detail.custom || same(config) == same(&was)) {
            desk.post([Extra::Field(Message::Tune(Tuning::of(config)))])?;
            detail.config = *config;
            return Ok(());
        }
        let rate = desk.config.sample_rate;
        let table = built_in(config, rate, radius)?;
        // Who has a head of their own sends it again for the other order.
        let brief = detail.custom;
        Self::send(&mut self.supply, detail, config, Some(table), brief, desk)?;
        detail.custom = false;
        detail.latency = common_delay(rate);
        (detail.radius, detail.seen) = (radius, radius);
        Ok(())
    }

    /// `klang_engine_set_hrtf_table`. `None` returns to the built-in head.
    pub fn set_table(
        &mut self,
        table: Option<(&KlangHrtfTableDesc, &[f32])>,
        desk: &mut Desk<'_>,
    ) -> Outcome {
        if let Some((desc, coefficients)) = table {
            valid::size_of_struct::<KlangHrtfTableDesc>(desc.struct_size)?;
            check(valid::hrtf_table(desc, coefficients))?;
        }
        let rate = desk.config.sample_rate;
        let detail = self
            .detail
            .as_mut()
            .filter(|detail| detail.config.order > 0);
        let Some((desc, coefficients)) = table else {
            let radius = desk.listener.head_radius_m;
            if let Some(detail) = detail.filter(|detail| detail.custom) {
                let config = detail.config;
                let table = built_in(&config, rate, radius)?;
                Self::send(&mut self.supply, detail, &config, Some(table), false, desk)?;
                (detail.custom, detail.latency) = (false, common_delay(rate));
                (detail.radius, detail.seen) = (radius, radius);
            }
            return Ok(());
        };
        let detail = detail.ok_or(KlangStatus::InvalidState)?;
        if desc.order != detail.config.order {
            return Err(KlangStatus::InvalidState);
        }
        if desc.sample_rate != rate {
            return Err(KlangStatus::UnsupportedFormat);
        }
        let table = HrtfTable::new(
            desc.order,
            desc.flags & KLANG_HRTF_FLAG_SYMMETRIC != 0,
            desc.latency_frames,
            desc.head_radius_m,
            coefficients,
        );
        let table = table.ok_or(KlangStatus::InvalidArgument)?;
        let config = detail.config;
        Self::send(&mut self.supply, detail, &config, Some(table), false, desk)?;
        detail.custom = true;
        detail.latency = desc.latency_frames.round() as u32;
        Ok(())
    }

    /// What the decoder adds to `KlangEngineInfo.latency_frames`.
    pub fn latency_frames(&self) -> u32 {
        self.detail.as_ref().map_or(0, |detail| detail.latency)
    }

    pub fn heap_bytes(&self) -> usize {
        self.detail.as_ref().map_or(0, |detail| {
            size_of::<Detail>() + size_of::<Shared>() + detail.shared.bytes.load(Ordering::Relaxed)
        })
    }

    pub(crate) fn update(&mut self, desk: &mut Desk<'_>) {
        self.supply.collect();
        let Some(detail) = &mut self.detail else {
            return;
        };
        if detail.config.order == 0 {
            if detail.lent && detail.shared.idle.load(Ordering::Acquire) {
                let release = desk.post([Extra::Field(Message::Release)]);
                detail.lent = release.is_err();
            }
            return;
        }
        // Another head: new filters, once the listener has made up their mind.
        let radius = desk.listener.head_radius_m;
        let rests = core::mem::replace(&mut detail.seen, radius) == radius;
        if !detail.custom && rests && (radius - detail.radius).abs() > 1e-3 {
            let config = detail.config;
            if let Ok(table) = built_in(&config, desk.config.sample_rate, radius) {
                let sent = Self::send(&mut self.supply, detail, &config, Some(table), false, desk);
                if sent.is_err() {
                    return;
                }
            }
            detail.radius = radius;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use klang_spatial::EarlyReflection;

    /// Lanes that play a 3D sound each.
    fn lanes<const N: usize>(scores: [f32; N]) -> [Lane; N] {
        scores.map(|score| Lane {
            voice: 1,
            mode: KLANG_SPATIAL_HRTF as u8,
            score,
            known: true,
            ranked: true,
            ..NOBODY
        })
    }

    fn direct(lanes: &[Lane]) -> Vec<usize> {
        let direct = lanes.iter().enumerate().filter(|(_, lane)| lane.direct);
        direct.map(|(index, _)| index).collect()
    }

    fn reflecting(lanes: &[Lane]) -> Vec<usize> {
        let walls = lanes.iter().enumerate().filter(|(_, lane)| lane.reflects);
        walls.map(|(index, _)| index).collect()
    }

    #[test]
    fn a_place_changes_hands_after_a_while() {
        let mut lanes = lanes([-20.0, -10.0, -30.0, -12.0]);
        choose(&mut lanes, 2, 0, 5);
        assert_eq!(direct(&lanes), [1, 3], "free places go at once");

        // Louder, but not by enough, however long that lasts.
        lanes[0].score = -12.0 + LEAD_DB;
        for clock in 1..50 {
            choose(&mut lanes, 2, clock, 5);
        }
        assert_eq!(direct(&lanes), [1, 3]);
        // Enough, but not for long enough: the time starts again after a pause.
        lanes[0].score = -5.0;
        for clock in 50..55 {
            choose(&mut lanes, 2, clock, 5);
        }
        assert_eq!(direct(&lanes), [1, 3]);
        lanes[0].score = -20.0;
        choose(&mut lanes, 2, 55, 5);
        lanes[0].score = -5.0;
        for clock in 56..61 {
            choose(&mut lanes, 2, clock, 5);
            assert_eq!(direct(&lanes), [1, 3], "{clock}");
        }
        choose(&mut lanes, 2, 61, 5);
        assert_eq!(direct(&lanes), [0, 1], "the quietest one had to go");

        // The clock may start again from 0 while somebody waits.
        lanes[3].score = 0.0;
        for clock in [u32::MAX - 3, u32::MAX - 2, u32::MAX - 1, 0] {
            choose(&mut lanes, 2, clock, 5);
            assert_eq!(direct(&lanes), [0, 1]);
        }
        choose(&mut lanes, 2, 1, 5);
        assert_eq!(direct(&lanes), [0, 3]);

        // Fewer places, none, and more than there are voices.
        choose(&mut lanes, 1, 2, 5);
        assert_eq!(direct(&lanes), [3]);
        choose(&mut lanes, 0, 3, 5);
        assert_eq!(direct(&lanes), []);
        choose(&mut lanes, PLACES, 4, 5);
        assert_eq!(direct(&lanes), [0, 1, 2, 3]);
    }

    #[test]
    fn the_wish_of_the_host_comes_first() {
        let mut lanes = lanes([-10.0, -20.0, -60.0]);
        choose(&mut lanes, 1, 0, 100);
        assert_eq!(direct(&lanes), [0]);
        lanes[2].mode = KLANG_SPATIAL_HRTF_DIRECT as u8;
        choose(&mut lanes, 1, 1, 100);
        assert_eq!(direct(&lanes), [2], "without a wait");
        // The caller has cleared the place of a voice that may not have one.
        (lanes[2].mode, lanes[2].direct) = (KLANG_SPATIAL_SOUNDFIELD as u8, false);
        choose(&mut lanes, 3, 2, 100);
        assert_eq!(direct(&lanes), [0, 1], "it wants the field");
    }

    #[test]
    fn the_loudest_voices_have_reflections() {
        let mut lanes = lanes([-20.0, -10.0, -30.0, -10.0, -15.0]);
        reflect(&mut lanes, 5, 5);
        assert_eq!(reflecting(&lanes), [0, 1, 2, 3, 4]);
        reflect(&mut lanes, 5, 2);
        assert_eq!(reflecting(&lanes), [1, 3]);
        // As above: a little louder is not enough.
        lanes[4].score = -10.0 + 0.9 * LEAD_DB;
        reflect(&mut lanes, 5, 2);
        assert_eq!(reflecting(&lanes), [1, 3]);
        lanes[4].score = -10.0 + 1.1 * LEAD_DB;
        reflect(&mut lanes, 5, 2);
        assert_eq!(
            reflecting(&lanes),
            [3, 4],
            "of equals, the later lane stays"
        );
        // Silence and nonsense keep the limit.
        lanes[0].score = f32::MIN;
        lanes[1].score = f32::NAN;
        lanes[2].score = f32::INFINITY;
        for most in 0..5 {
            reflect(&mut lanes, 5, most);
            assert_eq!(reflecting(&lanes).len(), most);
        }
        // A tail is not ranked and keeps what it had.
        lanes[3].ranked = false;
        let had = lanes[3].reflects;
        reflect(&mut lanes, 4, 0);
        assert_eq!(lanes[3].reflects, had);
    }

    #[test]
    fn images_are_the_source_behind_the_walls() {
        let source: Vec3 = [1.0, -0.5, 2.0];
        let length = |v: Vec3| v.iter().map(|x| x * x).sum::<f32>().sqrt();
        // Distance of the walls from the listener, in the order of the taps.
        let walls = [4.0f32, 3.0, 2.5, 1.5, 6.0, 5.0];
        let mirrored: [Vec3; 6] = core::array::from_fn(|index| {
            let wall = if index % 2 == 0 {
                walls[index]
            } else {
                -walls[index]
            };
            let mut image = source;
            image[index / 2] = 2.0 * wall - source[index / 2];
            image
        });
        let echoes = Echoes {
            taps: mirrored.map(|image| EarlyReflection {
                delay_s: (length(image) - length(source)) / SOUND_SPEED_MPS,
                gain: 0.5,
                pan: 0.0,
            }),
            gain: 1.0,
        };
        for (image, exact) in images(source, &echoes).into_iter().zip(mirrored) {
            for (x, y) in image.into_iter().zip(exact) {
                assert!((x - y / length(exact)).abs() < 1e-4, "{image:?} {exact:?}");
            }
        }
        // Taps of no length, and a source inside of the head.
        let nowhere = images([0.0; 3], &Echoes::default());
        assert_eq!(nowhere, [[0.0; 3]; 6]);
    }
}
