//! Where the v1.1 features plug into the engine (SPEC 04).
//!
//! Each feature has two halves in a module of its own. [`Features`] holds the control halves; their
//! calls come from `klang-ffi/src/exports` and work at a [`Desk`]. [`Parts`] holds the audio halves,
//! which voices, music and mixer reach through their context. In between travel [`Extra`] messages
//! and whole blocks for a [`Seat`], both in the order of the command ring.
//!
//! | Feature | Control half | Audio half |
//! |---|---|---|
//! | Soundfield | [`field::Soundfield`] | [`field::Field`] |
//! | Admission | [`instances::Instances`] | |
//! | Modulation | [`modulation::Definitions`] | [`modulation::Modulation`] |
//! | HDR | [`hdr::Hdr`] | [`hdr::Window`] |
//! | Encoded clips | [`worker::Streaming`] | [`encoded::Media`] |
//! | Portals | [`paths::Paths`] | [`paths::PathStage`] |
//! | SIMD batches | | [`Kernels`] |
//! | Live telemetry | [`live::Live`] | [`live::Recorder`] |
//!
//! A feature that is off is an empty seat. Every hook on the audio thread then takes one branch and
//! leaves the samples of v1.0 untouched, bit for bit.

use crate::abi::*;
use crate::clip::ClipData;
use crate::engine::{COMMANDS, Command, Published};
use crate::events::{Inbox, Outbox};
use crate::graph::Graph;
use crate::kernels::Kernels;
use crate::pool::Pool;
use crate::seat::{Part, Seat, Supply, seat};
use crate::snapshots::Params;
use crate::spatial_stage::{Curves, Listener};
use crate::stats::{AudioStats, ControlStats, Stats};
use crate::store::ControlShelf;
use crate::sync::Producer;
use crate::voice::Status;
use crate::{encoded, field, hdr, instances, live, modulation, paths, worker};
use alloc::boxed::Box;
use core::sync::atomic::Ordering;

pub type Outcome<T = ()> = Result<T, KlangStatus>;

const RESERVE: usize = KLANG_COMMAND_RING_RESERVE as usize;

/// Names a [`Seat`] in a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Field,
    Modulation,
    Media,
    Paths,
    Live,
}

/// Message to the audio half of a feature. Each module defines its own; none may be larger than a
/// voice command.
#[derive(Clone, Copy, Debug)]
pub enum Extra {
    Field(field::Message),
    Modulation(modulation::Message),
    Hdr(hdr::Message),
    Media(encoded::Message),
    Paths(paths::Message),
    Live(live::Message),
}

// ---- Audio thread -------------------------------------------------------------------------------

/// What modulation and HDR make of a voice in one quantum, on top of its own values. A tail keeps the
/// last one it had as a voice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// Factor on the gain of the voice.
    pub gain: f32,
    /// Octaves.
    pub lowpass: f32,
    pub highpass: f32,
    pub pan: f32,
    pub width: f32,
    /// Factors on the sends.
    pub reverb: f32,
    pub delay: f32,
    /// [`modulation::Modulation::shape`] has work to do.
    pub audio_rate: bool,
}

impl Shape {
    pub const NEUTRAL: Self = Self {
        gain: 1.0,
        lowpass: 0.0,
        highpass: 0.0,
        pan: 0.0,
        width: 0.0,
        reverb: 1.0,
        delay: 1.0,
        audio_rate: false,
    };
}

/// Audio halves of the features.
#[derive(Debug)]
pub struct Parts {
    pub(crate) tier: crate::tier::Transition,
    pub field: Seat<field::Field>,
    pub modulation: Seat<modulation::Modulation>,
    pub media: Seat<encoded::Media>,
    pub paths: Seat<paths::PathStage>,
    pub live: Seat<live::Recorder>,
    pub hdr: hdr::Window,
    pub kernels: Kernels,
    pub stats: AudioStats,
}

impl Parts {
    /// Swaps in a block that the control thread has built.
    pub(crate) fn install(&mut self, place: Place, cell: u8) {
        match place {
            Place::Field => self.field.install(cell),
            Place::Modulation => self.modulation.install(cell),
            Place::Media => self.media.install(cell),
            Place::Paths => self.paths.install(cell),
            Place::Live => self.live.install(cell),
        }
    }

    /// Hands a message to its feature. One for an empty seat has nobody to read it.
    pub fn apply(&mut self, extra: &Extra, now: u64, params: &mut Params) {
        match extra {
            Extra::Field(message) => {
                if let Some(field) = self.field.get_mut() {
                    field.apply(message, now);
                }
            }
            Extra::Modulation(message) => {
                if let Some(modulation) = self.modulation.get_mut() {
                    modulation.apply(message, now, params);
                }
            }
            Extra::Hdr(message) => self.hdr.apply(message, now, params),
            Extra::Media(message) => {
                if let Some(media) = self.media.get_mut() {
                    media.apply(message, now);
                }
            }
            Extra::Paths(message) => {
                if let Some(paths) = self.paths.get_mut() {
                    paths.apply(message, now);
                }
            }
            Extra::Live(message) => {
                if let Some(live) = self.live.get_mut() {
                    live.apply(message, now);
                }
            }
        }
    }

    /// Before anything of a quantum is rendered: parameters have their new values.
    pub fn begin(&mut self, now: u64, params: &Params) {
        self.tier.advance();
        self.field.tidy();
        self.modulation.tidy();
        self.media.tidy();
        self.paths.tidy();
        self.live.tidy();
        if let Some(live) = self.live.get_mut() {
            live.start();
        }
        if let Some(modulation) = self.modulation.get_mut() {
            modulation.interval = self.tier.target.modulation_interval();
            modulation.tick(now, params);
        }
        self.hdr.follow(params);
        if let Some(media) = self.media.get_mut() {
            media.begin(now);
        }
    }

    /// After voices and music, before the buses.
    pub fn finish(&mut self, now: u64, outbox: &mut Outbox) {
        if let Some(media) = self.media.get_mut() {
            media.finish(now, outbox);
            self.stats.rings = media.ring_stats();
        }
    }

    /// At the end of a block.
    pub fn record(&mut self, pool: &Pool, now: u64) {
        self.stats.hdr.window_top_db = self.hdr.top_db();
        if let Some(live) = self.live.get_mut() {
            live.record(pool, &self.hdr, now, &mut self.stats.stages);
        }
    }

    /// Ends the stage that has been running since the last call. Free unless somebody watches.
    #[inline(always)]
    pub fn lap(&mut self, stage: live::Stage) {
        if let Some(live) = self.live.get_mut() {
            live.lap(stage);
        }
    }
}

// ---- Control thread -----------------------------------------------------------------------------

/// Control halves of the features.
#[derive(Debug)]
pub struct Features {
    pub field: field::Soundfield,
    pub instances: instances::Instances,
    pub modulation: modulation::Definitions,
    pub hdr: hdr::Hdr,
    pub media: worker::Streaming,
    pub paths: paths::Paths,
    pub live: live::Live,
}

impl Features {
    /// What they have allocated so far, counting blocks that are on the audio thread.
    pub fn heap_bytes(&self) -> usize {
        self.field.heap_bytes()
            + self.instances.heap_bytes()
            + self.modulation.heap_bytes()
            + self.media.heap_bytes()
            + self.paths.heap_bytes()
            + self.live.heap_bytes()
    }

    /// Once per `klang_engine_update`, after the telemetry has been read. Voices and instances come
    /// first, because portals and records are about them.
    pub fn update(&mut self, desk: &mut Desk<'_>) {
        self.field.update(desk);
        self.instances.update(desk);
        self.modulation.update(desk);
        self.media.update(desk);
        self.paths.update(desk);
        self.live.update(desk);
    }
}

/// Both halves of every feature, all off.
pub(crate) fn parts(
    kernels: Kernels,
    tier: KlangCapabilityTier,
    clock: &alloc::sync::Arc<core::sync::atomic::AtomicU64>,
) -> (Features, Parts) {
    let (field_supply, field) = seat(clock);
    let (modulation_supply, modulation) = seat(clock);
    let (media_supply, media) = seat(clock);
    let (paths_supply, paths) = seat(clock);
    let (live_supply, live) = seat(clock);
    (
        Features {
            field: field::Soundfield::new(field_supply),
            instances: instances::Instances::default(),
            modulation: modulation::Definitions::new(modulation_supply),
            hdr: hdr::Hdr::default(),
            media: worker::Streaming::new(media_supply),
            paths: paths::Paths::new(paths_supply),
            live: live::Live::new(live_supply),
        },
        Parts {
            tier: crate::tier::Transition::new(tier),
            field,
            modulation,
            media,
            paths,
            live,
            hdr: hdr::Window::default(),
            kernels,
            stats: AudioStats::default(),
        },
    )
}

/// The voice a slot was last given to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Issued {
    /// 0 before the first voice.
    pub generation: u32,
    pub source_kind: u32,
    pub source: u64,
    /// Expected score, until the audio thread has measured one.
    pub score: f32,
    pub never_virtual: bool,
    /// Latest per-voice acoustic ray direct occlusion (0 = absent, 1..=65535 = 1 + round(occ * 65534)).
    pub ray: u16,
    /// Where the emitter was last seen. `None` for a voice without a place.
    pub position: Option<[f32; 3]>,
}

impl Issued {
    pub const NOBODY: Self = Self {
        generation: 0,
        source_kind: 0,
        source: 0,
        score: f32::MIN,
        never_virtual: false,
        ray: 0,
        position: None,
    };

    pub fn ended(&self, status: &Status) -> bool {
        self.generation == 0 || status.ended.load(Ordering::Acquire) == self.generation
    }
}

/// A voice that is alive, as the control thread knows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Living {
    pub voice: KlangVoiceId,
    pub slot: usize,
    pub source_kind: u32,
    pub source: u64,
    pub position: Option<[f32; 3]>,
    /// As of the last block; silence before the first one.
    pub audibility_db: f32,
}

/// What the control half of a feature sees of its engine during a call.
#[derive(Debug)]
pub struct Desk<'a> {
    pub config: &'a KlangEngineConfig,
    /// Next frame to be rendered.
    pub now: u64,
    pub listener: &'a Listener,
    /// Acoustics of the listener's room.
    pub room: Option<&'a KlangAcousticState>,
    pub curves: &'a Curves,
    pub graph: &'a Graph,
    pub(crate) clips: &'a mut ControlShelf<ClipData>,
    /// Events for the application.
    pub(crate) inbox: &'a mut Inbox,
    pub stats: &'a mut ControlStats,
    pub(crate) published: &'a Published,
    pub(crate) issued: &'a [Issued],
    pub(crate) board: &'a [Status],
    pub(crate) clock: &'a core::sync::atomic::AtomicU64,
    pub(crate) commands: &'a mut Producer<Command, COMMANDS>,
    pub(crate) rejected: &'a mut u64,
}

impl Desk<'_> {
    /// Sends all of `commands` or none, for one block boundary.
    fn send(&mut self, commands: impl IntoIterator<Item = Command>, reserve: usize) -> Outcome {
        for command in commands {
            if !self.commands.stage(command, reserve) {
                self.commands.rewind(0);
                *self.rejected += 1;
                return Err(KlangStatus::CommandRingFull);
            }
        }
        self.commands.commit();
        Ok(())
    }

    /// Sends messages to audio halves. All of them take effect at one block boundary, or none does.
    pub(crate) fn post(&mut self, messages: impl IntoIterator<Item = Extra>) -> Outcome {
        self.send(messages.into_iter().map(Command::Extra), RESERVE)
    }

    /// Sends a block to its seat, and after it the messages that need it there.
    pub(crate) fn install<T: Part>(
        &mut self,
        supply: &mut Supply<T>,
        place: Place,
        block: Box<T>,
        messages: impl IntoIterator<Item = Extra>,
    ) -> Outcome {
        // A feature can be passed a different controller's Desk through Controller::feature.
        // Never publish a cell index to a renderer other than its owner.
        if !supply.belongs_to(self.clock) {
            return Err(KlangStatus::InvalidState);
        }
        supply.collect();
        let full = |_| KlangStatus::CommandRingFull;
        let cell = supply.put(block).map_err(full)?;
        let install = core::iter::once(Command::Seat { place, cell });
        let messages = messages.into_iter().map(Command::Extra);
        let sent = self.send(install.chain(messages), RESERVE);
        if sent.is_err() {
            drop(supply.cancel(cell));
        }
        sent
    }

    /// Fades a voice out and ends it with `reason`, one of `KLANG_END_*`. A voice that is gone is
    /// not an error.
    pub fn end_voice(&mut self, voice: KlangVoiceId, fade_ms: f32, reason: u32) -> Outcome {
        let command = Command::End {
            voice,
            fade_ms,
            reason,
        };
        self.send([command], 0)
    }

    /// Voices that have not ended.
    pub fn living(&self) -> impl Iterator<Item = Living> + '_ {
        let slots = self.issued.iter().zip(self.board).enumerate();
        slots
            .filter(|(_, (issued, status))| !issued.ended(status))
            .map(|(slot, (issued, status))| Living {
                voice: u64::from(issued.generation) << 32 | (slot as u64 + 1),
                slot,
                source_kind: issued.source_kind,
                source: issued.source,
                position: issued.position,
                audibility_db: if status.generation.load(Ordering::Acquire) == issued.generation {
                    f32::from_bits(status.audibility.load(Ordering::Relaxed))
                } else {
                    crate::dsp::SILENCE_DB
                },
            })
    }

    /// Slot of a voice that has not ended.
    pub fn slot(&self, voice: KlangVoiceId) -> Outcome<usize> {
        let slot = crate::voice::slot_of(voice);
        let (Some(issued), Some(status)) = (self.issued.get(slot), self.board.get(slot)) else {
            return Err(KlangStatus::InvalidHandle);
        };
        let known = issued.generation == crate::voice::generation_of(voice);
        if known && !issued.ended(status) {
            Ok(slot)
        } else {
            Err(KlangStatus::InvalidHandle)
        }
    }

    /// Gain from the input of a bus to the output, without effects, as of the last block.
    pub fn bus_chain(&self, bus: KlangBusId) -> f32 {
        crate::rt::at(&self.published.chain, bus as usize)
    }

    /// Counters of both threads.
    pub fn all_stats(&self) -> Stats {
        Stats {
            audio: self.published.stats,
            control: *self.stats,
        }
    }
}

/// A documented range that a value missed.
pub(crate) fn check(valid: bool) -> Outcome {
    if valid {
        Ok(())
    } else {
        Err(KlangStatus::InvalidArgument)
    }
}
