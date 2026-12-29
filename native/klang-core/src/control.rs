//! Control-thread half of an engine: checks requests, hands out ids, owns the memory and caches the
//! telemetry (sections 2, 3.1 and 5).

use crate::abi::*;
use crate::clip::ClipData;
use crate::dsp::gain_to_db;
use crate::engine::{ACKS, Ack, BATCH, CAPABILITIES, COMMANDS, Command, Published, Renderer, Room};
use crate::events::{Inbox, TELEMETRY, Telemetry};
use crate::graph::Graph;
use crate::music::MusicClock;
use crate::music_player::Track;
use crate::parts::{Desk, Features, Issued, Outcome, check};
use crate::snapshots::{PARAMS, Snapshot, Target};
use crate::source::{Patch, continuous_level, strike_level, valid_continuous, valid_trigger};
use crate::spatial_stage::{Curves, Listener, place};
use crate::stats::ControlStats;
use crate::store::{ControlShelf, Kind};
use crate::stream::{self, StreamSource, StreamWriter};
use crate::sync::{BankWriter, Consumer, MailboxReader, MailboxWriter, Producer};
use crate::valid;
use crate::voice::{Status, Tagged, generation_of, slot_of};
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
float_math!();

const RESERVE: usize = KLANG_COMMAND_RING_RESERVE as usize;
const SNAPSHOTS: usize = KLANG_MAX_SNAPSHOTS as usize;

const INVALID: KlangStatus = KlangStatus::InvalidArgument;

/// The command with its times inside the range the audio thread can calculate with.
fn timely(command: &KlangVoiceCommand) -> KlangVoiceCommand {
    KlangVoiceCommand {
        start_sample: command.start_sample.min(valid::LATEST),
        stop_sample: command.stop_sample.min(valid::LATEST),
        ..*command
    }
}

/// [`timely`] for a hit.
fn struck(trigger: &KlangModalTrigger) -> KlangModalTrigger {
    KlangModalTrigger {
        strike_sample: trigger.strike_sample.min(valid::LATEST),
        ..*trigger
    }
}

/// What makes the sound of a new voice.
#[derive(Clone, Copy, Debug)]
enum Part<'a> {
    /// A clip or a stream.
    Recorded,
    Modal(&'a KlangModalTrigger),
    Continuous(&'a KlangContinuousSynthParams),
}

/// The control ends of everything the two halves share.
#[derive(Debug)]
pub(crate) struct Ends {
    pub latency_frames: u32,
    pub memory_bytes: usize,
    pub commands: Producer<Command, COMMANDS>,
    pub acks: Consumer<Ack, ACKS>,
    pub telemetry: Consumer<Telemetry, TELEMETRY>,
    pub status: MailboxReader<Published>,
    pub sample_clock: Arc<AtomicU64>,
    pub listener: MailboxWriter<Listener>,
    pub room: MailboxWriter<Room>,
    pub spatial: BankWriter<Tagged<KlangSpatialParams>>,
    pub acoustic: BankWriter<Tagged<KlangAcousticState>>,
    pub continuous: BankWriter<Tagged<KlangContinuousSynthParams>>,
    pub board: Arc<[Status]>,
    pub clips: ControlShelf<ClipData>,
    pub patches: ControlShelf<Patch>,
    pub streams: ControlShelf<StreamSource>,
    pub tracks: ControlShelf<Track>,
    pub snapshots: ControlShelf<Snapshot>,
    pub graph: Graph,
}

/// Control-thread half.
#[derive(Debug)]
pub struct Controller {
    config: KlangEngineConfig,
    ends: Ends,
    voices: Box<[Issued]>,
    /// Where to look for a free slot next, which also delays the reuse of an id.
    next_slot: usize,
    /// Copies for estimating the loudness of new voices.
    listener: Listener,
    room: Room,
    curves: Box<Curves>,
    snapshot_ids: [u64; SNAPSHOTS],
    /// Transitions sent so far, and whether the last one starts a track.
    transitions: u64,
    music_wanted: bool,

    published: Published,
    inbox: Inbox,
    commands_rejected: u64,
    meters: [Option<KlangMeterFrame>; KLANG_MAX_BUSES as usize],
    /// Newest envelope of the voice in each slot.
    envelopes: Box<[KlangVoiceEnvelope]>,
    /// Control halves of the v1.1 features, and what they count.
    features: Features,
    stats: ControlStats,
}

impl Controller {
    /// Control thread, with exclusive access after detaching the old output.
    /// The mix clock and all playing sources keep their original timebase.
    pub fn set_output_rate(&mut self, renderer: &mut Renderer, rate: u32) -> Outcome {
        renderer.set_device(&mut self.ends, rate)
    }

    pub(crate) fn new(config: &KlangEngineConfig, ends: Ends, features: Features) -> Self {
        let slots = config.max_virtual_voices as usize;
        Self {
            config: *config,
            ends,
            voices: vec![Issued::NOBODY; slots].into_boxed_slice(),
            next_slot: 0,
            listener: Listener::default(),
            room: Room::default(),
            curves: Box::new([[0.0; KLANG_ROLLOFF_CURVE_POINTS as usize]; _]),
            snapshot_ids: [0; SNAPSHOTS],
            transitions: 0,
            music_wanted: false,
            published: Published::default(),
            inbox: Inbox::default(),
            commands_rejected: 0,
            meters: [None; KLANG_MAX_BUSES as usize],
            envelopes: vec![KlangVoiceEnvelope::default(); slots].into_boxed_slice(),
            features,
            stats: ControlStats::default(),
        }
    }

    pub fn info(&self) -> KlangEngineInfo {
        let ends = &self.ends;
        let banks =
            ends.spatial.heap_bytes() + ends.acoustic.heap_bytes() + ends.continuous.heap_bytes();
        let shelves = ends.clips.heap_bytes()
            + ends.patches.heap_bytes()
            + ends.streams.heap_bytes()
            + ends.tracks.heap_bytes()
            + ends.snapshots.heap_bytes();
        let own = size_of::<Self>()
            + size_of_val(&*self.voices)
            + self.inbox.heap_bytes()
            + size_of_val(&*self.envelopes)
            + size_of::<Curves>();
        // Streams, tracks and snapshots are made later, on request.
        let blocks = ends
            .streams
            .blocks()
            .map(StreamSource::heap_bytes)
            .sum::<usize>()
            + ends.tracks.blocks().map(Track::heap_bytes).sum::<usize>()
            + ends
                .snapshots
                .blocks()
                .map(|snapshot| size_of_val(&*snapshot.entries))
                .sum::<usize>()
            + self.features.heap_bytes();
        KlangEngineInfo {
            abi_version: KLANG_ABI_VERSION,
            sample_rate: self.config.sample_rate,
            latency_frames: ends.latency_frames + self.features.field.latency_frames(),
            quantum_frames: KLANG_QUANTUM_FRAMES,
            capabilities: u64::from(CAPABILITIES),
            memory_bytes: (ends.memory_bytes + banks + shelves + own + blocks) as u64,
            max_virtual_voices: self.config.max_virtual_voices,
            max_real_voices: self.config.max_real_voices,
            max_buses: KLANG_MAX_BUSES,
            command_ring_capacity: KLANG_COMMAND_RING_CAPACITY,
            telemetry_ring_capacity: KLANG_TELEMETRY_RING_CAPACITY,
            reserved: [0; 3],
        }
    }

    /// Runs `act` on the control halves of the v1.1 features. Their functions are called through this
    /// by the exports of each feature.
    pub fn feature<T>(&mut self, act: impl FnOnce(&mut Features, &mut Desk<'_>) -> T) -> T {
        let ends = &mut self.ends;
        let mut desk = Desk {
            config: &self.config,
            now: ends.sample_clock.load(Ordering::Acquire),
            listener: &self.listener,
            room: self.room.state.as_ref(),
            curves: &self.curves,
            graph: &ends.graph,
            clips: &mut ends.clips,
            inbox: &mut self.inbox,
            stats: &mut self.stats,
            published: &self.published,
            issued: &self.voices,
            board: &ends.board,
            clock: &ends.sample_clock,
            commands: &mut ends.commands,
            rejected: &mut self.commands_rejected,
        };
        act(&mut self.features, &mut desk)
    }

    // ---- Transport --------------------------------------------------------------------------

    /// Queues a command that takes effect with [`Self::commit`]. Only traffic that must get
    /// through passes a `reserve` of 0.
    fn stage(&mut self, command: Command, reserve: usize) -> Outcome {
        if self.ends.commands.stage(command, reserve) {
            Ok(())
        } else {
            self.commands_rejected += 1;
            Err(KlangStatus::CommandRingFull)
        }
    }

    fn send(&mut self, command: Command, reserve: usize) -> Outcome {
        self.stage(command, reserve)?;
        self.ends.commands.commit();
        Ok(())
    }

    /// Queues all of `commands` or none.
    fn send_all(&mut self, commands: impl IntoIterator<Item = Command>) -> Outcome {
        for command in commands {
            if let Err(error) = self.stage(command, RESERVE) {
                self.ends.commands.rewind(0);
                return Err(error);
            }
        }
        self.ends.commands.commit();
        Ok(())
    }

    pub fn sample_clock(&self) -> u64 {
        self.ends.sample_clock.load(Ordering::Acquire)
    }

    /// Queue a live change. State only follows commands accepted by the ring.
    pub fn set_tier(&mut self, tier: KlangCapabilityTier) -> Outcome {
        if self.config.tier != tier as u32 {
            // A successful downgrade must honor both the hard budget and
            // every outstanding NEVER_VIRTUAL reservation (including pending).
            if self.pinned() > tier.voice_budget(self.config.max_real_voices as usize) {
                return Err(KlangStatus::VoiceLimit);
            }
            self.send(Command::Tier(tier), RESERVE)?;
            self.config.tier = tier as u32;
        }
        Ok(())
    }

    pub fn tier(&self) -> KlangCapabilityTier {
        KlangCapabilityTier::try_from(self.config.tier).unwrap_or_default()
    }

    pub fn stop_all(&mut self, fade_ms: f32) -> Outcome {
        check(valid::time_ms(fade_ms))?;
        self.send(Command::StopAll { fade_ms }, 0)
    }

    // ---- Assets -----------------------------------------------------------------------------

    /// Announces a block that is on its shelf already.
    fn install(&mut self, kind: Kind, id: u64) -> Outcome<u64> {
        let sent = self.send(Command::Install { kind, id }, RESERVE);
        if sent.is_err() {
            match kind {
                Kind::Clip => drop(self.ends.clips.cancel(id)),
                Kind::Patch => drop(self.ends.patches.cancel(id)),
                Kind::Stream => drop(self.ends.streams.cancel(id)),
                Kind::Track => drop(self.ends.tracks.cancel(id)),
                Kind::Snapshot => drop(self.ends.snapshots.cancel(id)),
            }
        }
        sent.map(|()| id)
    }

    fn retire(&mut self, kind: Kind, id: u64) -> Outcome {
        let ends = &mut self.ends;
        let known = match kind {
            Kind::Clip => ends.clips.get(id).is_some(),
            Kind::Patch => ends.patches.get(id).is_some(),
            Kind::Stream => ends.streams.get(id).is_some(),
            Kind::Track => ends.tracks.get(id).is_some(),
            Kind::Snapshot => ends.snapshots.get(id).is_some(),
        };
        if !known {
            return Err(KlangStatus::InvalidHandle);
        }
        self.send(Command::Retire { kind, id }, 0)?;
        let ends = &mut self.ends;
        match kind {
            Kind::Clip => ends.clips.retire(id),
            Kind::Patch => ends.patches.retire(id),
            Kind::Stream => ends.streams.retire(id),
            Kind::Track => ends.tracks.retire(id),
            Kind::Snapshot => ends.snapshots.retire(id),
        };
        Ok(())
    }

    /// Takes over a finished clip. Building one is slow, so callers do it before they lock.
    pub fn add_clip(&mut self, clip: Box<ClipData>) -> Outcome<KlangClipId> {
        self.inbox.reserve_clip()?;
        let id = self.ends.clips.put(clip);
        let id = self.install(Kind::Clip, id.map_err(|_| KlangStatus::CapacityExceeded)?)?;
        self.inbox.admitted();
        Ok(id)
    }

    pub fn destroy_clip(&mut self, id: KlangClipId) -> Outcome {
        self.retire(Kind::Clip, id)
    }

    pub fn create_patch(&mut self, desc: &KlangSynthPatchDesc) -> Outcome<KlangSynthId> {
        let patch = Box::new(Patch::from_desc(desc)?);
        let id = self.ends.patches.put(patch);
        self.install(Kind::Patch, id.map_err(|_| KlangStatus::CapacityExceeded)?)
    }

    pub fn destroy_patch(&mut self, id: KlangSynthId) -> Outcome {
        self.retire(Kind::Patch, id)
    }

    /// The writer goes to the feeder thread.
    pub fn create_stream(
        &mut self,
        desc: &KlangPcmStreamDesc,
    ) -> Outcome<(KlangPcmStreamId, StreamWriter)> {
        let (writer, source) =
            stream::create_for_host(desc, self.config.abi_version == 0x0001_0000)?;
        let id = self.ends.streams.put(Box::new(source));
        let id = self.install(Kind::Stream, id.map_err(|_| KlangStatus::CapacityExceeded)?)?;
        Ok((id, writer))
    }

    pub fn destroy_stream(&mut self, id: KlangPcmStreamId) -> Outcome {
        self.retire(Kind::Stream, id)
    }

    // ---- Voices -----------------------------------------------------------------------------

    fn ended(&self, slot: usize, issued: &Issued) -> bool {
        issued.ended(&self.ends.board[slot])
    }

    /// Slot of a voice whose id has not been given to another one since.
    fn slot(&self, id: KlangVoiceId) -> Outcome<usize> {
        let slot = slot_of(id);
        match self.voices.get(slot) {
            Some(issued) if issued.generation != 0 && issued.generation == generation_of(id) => {
                Ok(slot)
            }
            _ => Err(KlangStatus::InvalidHandle),
        }
    }

    /// Slot of a voice that is alive.
    fn live(&self, id: KlangVoiceId) -> Outcome<usize> {
        let slot = self.slot(id)?;
        if self.ended(slot, &self.voices[slot]) {
            return Err(KlangStatus::InvalidHandle);
        }
        Ok(slot)
    }

    fn score(&self, slot: usize) -> f32 {
        let (issued, status) = (&self.voices[slot], &self.ends.board[slot]);
        let measured = status.generation.load(Ordering::Acquire) == issued.generation
            && status.state.load(Ordering::Relaxed) != KLANG_VOICE_STATE_PENDING;
        if measured {
            f32::from_bits(status.score.load(Ordering::Relaxed))
        } else {
            issued.score
        }
    }

    fn pinned(&self) -> usize {
        self.voices
            .iter()
            .enumerate()
            .filter(|(slot, voice)| voice.never_virtual && !self.ended(*slot, voice))
            .count()
    }

    /// A slot for a voice of this score: a free one, or that of the least important voice below it.
    fn claim(&self, score: f32, never_virtual: bool) -> Outcome<usize> {
        let count = self.voices.len();
        let live = |slot: &usize| !self.ended(*slot, &self.voices[*slot]);
        if never_virtual
            && self.pinned()
                >= self
                    .tier()
                    .voice_budget(self.config.max_real_voices as usize)
        {
            return Err(KlangStatus::VoiceLimit);
        }
        let free = (0..count)
            .map(|offset| (self.next_slot + offset) % count)
            .find(|slot| !live(slot));
        if let Some(slot) = free {
            return Ok(slot);
        }
        (0..count)
            .filter(|slot| !self.voices[*slot].never_virtual)
            .map(|slot| (slot, self.score(slot)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|(_, lowest)| never_virtual || *lowest < score)
            .map(|(slot, _)| slot)
            .ok_or(KlangStatus::VoiceLimit)
    }

    /// Checks one PLAY and stages it. The caller commits.
    fn start(
        &mut self,
        command: &KlangVoiceCommand,
        spatial: Option<&KlangSpatialParams>,
        part: Part<'_>,
    ) -> Outcome<KlangVoiceId> {
        let mut command = *command;
        check(
            valid::play(&command)
                && self.ends.graph.is_active(command.bus)
                && spatial.is_none_or(valid::spatial),
        )?;
        let member = command.flags & KLANG_VOICE_FLAG_INSTANCE != 0;
        if member {
            self.features.instances.admit(&mut command)?;
        }
        let level = match part {
            Part::Recorded => match command.source_kind {
                KLANG_SOURCE_CLIP => {
                    let clip = self.ends.clips.get(command.source);
                    let clip = clip.ok_or(KlangStatus::InvalidHandle)?;
                    let offset = command.source_offset_frames;
                    check(offset <= clip.frames)?;
                    clip.rms_at(offset as u32, command.loop_count != 0)
                }
                KLANG_SOURCE_PCM_STREAM => {
                    if self.ends.streams.get(command.source).is_none() {
                        return Err(KlangStatus::InvalidHandle);
                    }
                    let taken = self.voices.iter().enumerate().any(|(slot, issued)| {
                        issued.source_kind == KLANG_SOURCE_PCM_STREAM
                            && issued.source == command.source
                            && !self.ended(slot, issued)
                    });
                    if taken {
                        return Err(KlangStatus::InvalidState);
                    }
                    0.1
                }
                // Synth voices need more than a command.
                _ => return Err(INVALID),
            },
            Part::Modal(trigger) => {
                check(valid_trigger(trigger))?;
                command.source_kind = KLANG_SOURCE_MODAL;
                if command.source == 0 {
                    command.source = u64::from(KLANG_SYNTH_BUILTIN_BASE + trigger.target_material);
                }
                self.patch(command.source)?;
                if command.start_sample == 0 {
                    command.start_sample = trigger.strike_sample;
                }
                strike_level(trigger)
            }
            Part::Continuous(params) => {
                check(valid_continuous(params))?;
                command.source_kind = KLANG_SOURCE_CONTINUOUS;
                continuous_level(params)
            }
        };
        let distance = spatial.map_or(1.0, |spatial| {
            let room = self.room.state.as_ref();
            place(spatial, &self.listener, room, &self.curves).audible()
        });
        let score = gain_to_db(command.gain * distance * level) + 0.5 * command.priority as f32;
        let never_virtual = command.flags & KLANG_VOICE_FLAG_NEVER_VIRTUAL != 0;
        let slot = self.claim(score, never_virtual)?;
        let generation = match self.voices[slot].generation.wrapping_add(1) {
            0 => 1,
            next => next,
        };
        let id = u64::from(generation) << 32 | (slot as u64 + 1);
        command.kind = KLANG_VOICE_CMD_PLAY;
        command.voice = id;
        if spatial.is_some() {
            command.flags |= KLANG_VOICE_FLAG_SPATIAL;
        }

        let before = self.ends.commands.staged();
        let mut staged = self.stage(Command::Voice(timely(&command)), RESERVE);
        if let (Ok(()), Part::Modal(trigger)) = (staged, part) {
            let trigger = struck(trigger);
            staged = self.stage(Command::Strike { voice: id, trigger }, RESERVE);
        }
        if let Err(error) = staged {
            self.ends.commands.rewind(before);
            return Err(error);
        }
        // Before the commit, so the voice never starts with the state of its predecessor.
        if let Some(value) = spatial.copied() {
            self.ends
                .spatial
                .publish(slot, Tagged { generation, value });
        }
        if let Part::Continuous(value) = part {
            let value = *value;
            self.ends
                .continuous
                .publish(slot, Tagged { generation, value });
        }
        self.voices[slot] = Issued {
            generation,
            source_kind: command.source_kind,
            source: command.source,
            score,
            never_virtual,
            ray: 0,
            position: spatial.map(|spatial| spatial.position),
        };
        self.next_slot = slot + 1;
        if member {
            self.features.instances.joined(command.user_data, id);
        }
        Ok(id)
    }

    fn patch(&self, id: KlangSynthId) -> Outcome {
        let base = u64::from(KLANG_SYNTH_BUILTIN_BASE);
        let builtin = (base..base + u64::from(KLANG_MATERIAL_COUNT)).contains(&id);
        if builtin || self.ends.patches.get(id).is_some() {
            Ok(())
        } else {
            Err(KlangStatus::InvalidHandle)
        }
    }

    fn play_part(
        &mut self,
        command: &KlangVoiceCommand,
        spatial: Option<&KlangSpatialParams>,
        part: Part<'_>,
    ) -> Outcome<KlangVoiceId> {
        let id = self.start(command, spatial, part)?;
        self.ends.commands.commit();
        Ok(id)
    }

    /// Plays a clip or a PCM stream.
    pub fn play(
        &mut self,
        command: &KlangVoiceCommand,
        spatial: Option<&KlangSpatialParams>,
    ) -> Outcome<KlangVoiceId> {
        self.play_part(command, spatial, Part::Recorded)
    }

    /// Strikes a new modal body. Source 0 takes the preset of the target material.
    pub fn play_modal(
        &mut self,
        command: &KlangVoiceCommand,
        spatial: Option<&KlangSpatialParams>,
        trigger: &KlangModalTrigger,
    ) -> Outcome<KlangVoiceId> {
        self.play_part(command, spatial, Part::Modal(trigger))
    }

    pub fn play_continuous(
        &mut self,
        command: &KlangVoiceCommand,
        spatial: Option<&KlangSpatialParams>,
        params: &KlangContinuousSynthParams,
    ) -> Outcome<KlangVoiceId> {
        self.play_part(command, spatial, Part::Continuous(params))
    }

    /// Hits a ringing modal voice again.
    pub fn strike(&mut self, voice: KlangVoiceId, trigger: &KlangModalTrigger) -> Outcome {
        let slot = self.live(voice)?;
        let modal = self.voices[slot].source_kind == KLANG_SOURCE_MODAL;
        check(modal && valid_trigger(trigger))?;
        let trigger = struck(trigger);
        self.send(Command::Strike { voice, trigger }, RESERVE)
    }

    pub fn set_continuous(
        &mut self,
        voice: KlangVoiceId,
        params: &KlangContinuousSynthParams,
    ) -> Outcome {
        let slot = self.live(voice)?;
        let continuous = self.voices[slot].source_kind == KLANG_SOURCE_CONTINUOUS;
        check(continuous && valid_continuous(params))?;
        let (generation, value) = (self.voices[slot].generation, *params);
        self.ends
            .continuous
            .publish(slot, Tagged { generation, value });
        Ok(())
    }

    /// Moves one emitter. A voice that is gone is not an error, because it may have ended a moment
    /// ago.
    pub fn set_spatial(&mut self, voice: KlangVoiceId, params: &KlangSpatialParams) -> Outcome {
        check(valid::spatial(params))?;
        if let Ok(slot) = self.live(voice) {
            let (generation, value) = (self.voices[slot].generation, *params);
            self.voices[slot].position = Some(params.position);
            self.ends
                .spatial
                .publish(slot, Tagged { generation, value });
        }
        Ok(())
    }

    /// Applies `commands` in order at one block boundary, up to the first refusal. Returns how many
    /// were accepted. PLAY writes the new id into its command.
    pub fn submit(&mut self, commands: &mut [KlangVoiceCommand]) -> (usize, KlangStatus) {
        let mut result = (commands.len(), KlangStatus::Ok);
        for (index, command) in commands.iter_mut().enumerate() {
            let outcome = if command.kind == KLANG_VOICE_CMD_PLAY {
                command.voice = 0;
                let id = self.start(command, None, Part::Recorded);
                id.map(|id| command.voice = id)
            } else {
                self.stage_voice(command)
            };
            if let Err(error) = outcome {
                result = (index, error);
                break;
            }
        }
        self.ends.commands.commit();
        result
    }

    /// Any voice command but PLAY. One for a voice that has just ended is accepted and does nothing.
    fn stage_voice(&mut self, c: &KlangVoiceCommand) -> Outcome {
        let fade_out = valid::time_ms(c.fade_out_ms)
            && valid::curve(c.fade_curve)
            && valid::quantize(c.quantize);
        if c.kind == KLANG_VOICE_CMD_STOP_BUS {
            check(fade_out && self.ends.graph.is_active(c.bus))?;
            return self.stage(Command::Voice(timely(c)), 0);
        }
        let slot = self.slot(c.voice)?;
        let mut reserve = RESERVE;
        match c.kind {
            KLANG_VOICE_CMD_STOP => {
                check(fade_out)?;
                reserve = 0;
            }
            KLANG_VOICE_CMD_SET_PARAMS => {
                let moves = c.param_mask & KLANG_VOICE_PARAM_BUS != 0;
                check(valid::set_params(c) && (!moves || self.ends.graph.is_active(c.bus)))?;
            }
            KLANG_VOICE_CMD_PAUSE => check(valid::time_ms(c.fade_out_ms))?,
            KLANG_VOICE_CMD_RESUME => check(valid::time_ms(c.fade_in_ms))?,
            KLANG_VOICE_CMD_SEEK => {
                let issued = &self.voices[slot];
                if issued.source_kind != KLANG_SOURCE_CLIP {
                    return Err(KlangStatus::InvalidState);
                }
                // The clip may be gone, and then so is the voice.
                let clip = self.ends.clips.get(issued.source);
                check(clip.is_none_or(|clip| c.source_offset_frames <= clip.frames))?;
            }
            _ => return Err(INVALID),
        }
        self.stage(Command::Voice(timely(c)), reserve)
    }

    pub fn voice_state(&self, voice: KlangVoiceId) -> Outcome<KlangVoiceState> {
        let slot = self.slot(voice)?;
        let status = &self.ends.board[slot];
        let ended = self.ended(slot, &self.voices[slot]);
        if status.generation.load(Ordering::Acquire) != self.voices[slot].generation {
            let state = if ended {
                KLANG_VOICE_STATE_ENDED
            } else {
                KLANG_VOICE_STATE_PENDING
            };
            return Ok(KlangVoiceState {
                state,
                audibility_db: crate::dsp::SILENCE_DB,
                ..Default::default()
            });
        }
        let float =
            |bits: &core::sync::atomic::AtomicU32| f32::from_bits(bits.load(Ordering::Relaxed));
        Ok(KlangVoiceState {
            state: if ended {
                KLANG_VOICE_STATE_ENDED
            } else {
                status.state.load(Ordering::Relaxed)
            },
            reserved: 0,
            playhead_q32: status.playhead.load(Ordering::Relaxed),
            audibility_db: float(&status.audibility),
            rms: if ended { 0.0 } else { float(&status.rms) },
        })
    }

    // ---- Listener and acoustics -------------------------------------------------------------

    pub fn set_listener(&mut self, params: &KlangListenerParams) -> Outcome {
        check(valid::listener(params))?;
        self.listener = Listener::from_abi(params).ok_or(INVALID)?;
        self.ends.listener.publish(self.listener);
        Ok(())
    }

    /// Voice 0 is the room of the listener.
    pub fn set_acoustic_state(
        &mut self,
        voice: KlangVoiceId,
        state: &KlangAcousticState,
    ) -> Outcome {
        check(valid::acoustic(state))?;
        if voice == 0 {
            self.room = Room {
                version: self.room.version.wrapping_add(1),
                state: Some(*state),
            };
            self.ends.room.publish(self.room);
            return Ok(());
        }
        let slot = self.live(voice)?;
        let occ = state.direct_occlusion.clamp(0.0, 1.0);
        self.voices[slot].ray = 1 + (occ * 65534.0).round() as u16;
        let (generation, value) = (self.voices[slot].generation, *state);
        self.ends
            .acoustic
            .publish(slot, Tagged { generation, value });
        Ok(())
    }

    pub fn set_rolloff_curve(&mut self, curve: u32, gains: &[f32]) -> Outcome {
        let gains: [f32; KLANG_ROLLOFF_CURVE_POINTS as usize] =
            gains.try_into().map_err(|_| INVALID)?;
        check(curve < KLANG_ROLLOFF_CURVES && gains.iter().all(|gain| valid::gain(*gain)))?;
        let index = curve as u8;
        self.send(Command::Curve { index, gains }, RESERVE)?;
        self.curves[curve as usize] = gains;
        Ok(())
    }

    // ---- Mixer ------------------------------------------------------------------------------

    /// Runs `edit` on the graph and sends what it asks for, or changes nothing.
    fn regraph<const N: usize>(
        &mut self,
        edit: impl FnOnce(&mut Graph) -> Outcome<[Command; N]>,
    ) -> Outcome {
        let mut graph = self.ends.graph.clone();
        let commands = edit(&mut graph)?;
        self.send_all(commands)?;
        self.ends.graph = graph;
        Ok(())
    }

    pub fn set_bus_parent(&mut self, bus: KlangBusId, parent: KlangBusId) -> Outcome {
        self.regraph(|graph| Ok([Command::Graph(graph.set_parent(bus, parent)?)]))
    }

    pub fn set_bus_params(&mut self, bus: KlangBusId, params: &KlangBusParams) -> Outcome {
        check(self.ends.graph.is_active(bus) && valid::bus(params))?;
        let (bus, params) = (bus as u8, *params);
        self.send(Command::Bus { bus, params }, RESERVE)
    }

    pub fn set_bus_send(
        &mut self,
        source: KlangBusId,
        destination: KlangBusId,
        params: &KlangSendParams,
    ) -> Outcome {
        check(valid::send(params))?;
        let now = self.sample_clock();
        // A send that fades to 0 keeps its place until that is certainly over.
        let rate = self.config.sample_rate as f32;
        let fade = ((params.ramp_ms * 0.001 + 0.1) * rate) as u64;
        let closes = (params.gain == 0.0).then_some(now + fade);
        let params = *params;
        self.regraph(|graph| {
            let (index, route) = graph.set_send(source, destination, closes, now)?;
            Ok([
                Command::Graph(route),
                Command::Send {
                    bus: source as u8,
                    index: index as u8,
                    to: destination as u8,
                    params,
                },
            ])
        })
    }

    pub fn set_bus_dsp(&mut self, bus: KlangBusId, slot: u32, params: &KlangDspParams) -> Outcome {
        check(valid::dsp(params))?;
        // Its own signal is what a module listens to anyway.
        let key = Some(params.key_bus).filter(|key| *key != KLANG_BUS_NONE && *key != bus);
        let params = KlangDspParams {
            key_bus: key.unwrap_or(KLANG_BUS_NONE),
            ..*params
        };
        self.regraph(|graph| {
            let route = graph.set_dsp(bus, slot, params.kind, key)?;
            Ok([
                Command::Graph(route),
                Command::Dsp {
                    bus: bus as u8,
                    slot: slot as u8,
                    params,
                },
            ])
        })
    }

    /// Decodes an address and checks the value against what is there now.
    fn target(&self, item: &KlangParamValue) -> Outcome<Target> {
        let target = Target::from_abi(item.param).ok_or(INVALID)?;
        let (low, high) = target.accepted(&self.ends.graph, &self.features);
        check((low..=high).contains(&item.value))?;
        Ok(target)
    }

    /// Moves a batch of parameters together.
    pub fn set_params(&mut self, values: &[KlangParamValue], ramp_ms: f32) -> Outcome {
        check(valid::time_ms(ramp_ms) && values.len() <= PARAMS)?;
        for item in values {
            let target = self.target(item)?;
            if !target.exists(&self.ends.graph, &self.features) {
                return Err(KlangStatus::InvalidState);
            }
        }
        self.send_all(values.chunks(BATCH).map(|chunk| {
            let mut values = [KlangParamValue::default(); BATCH];
            values[..chunk.len()].copy_from_slice(chunk);
            Command::Params {
                count: chunk.len() as u8,
                ramp_ms,
                values,
            }
        }))
    }

    /// Defines or redefines a snapshot. If a parameter is listed twice, the last value counts.
    pub fn define_snapshot(&mut self, index: u32, values: &[KlangParamValue]) -> Outcome {
        check(index < KLANG_MAX_SNAPSHOTS && values.len() <= KLANG_MAX_SNAPSHOT_PARAMS as usize)?;
        let mut entries = Vec::with_capacity(values.len());
        for item in values {
            let place = self.target(item)?.index() as u16;
            match entries.iter_mut().find(|(other, _)| *other == place) {
                Some((_, value)) => *value = item.value,
                None => entries.push((place, item.value)),
            }
        }
        let snapshot = Box::new(Snapshot {
            entries: entries.into_boxed_slice(),
        });
        // Old definitions wait for the audio thread, so a burst of changes can run out of blocks.
        let id = self.ends.snapshots.put(snapshot);
        let id = id.map_err(|_| KlangStatus::CapacityExceeded)?;
        let old = self.snapshot_ids[index as usize];
        let kind = Kind::Snapshot;
        let commands = [
            Some(Command::Install { kind, id }),
            Some(Command::SnapshotDefine {
                index: index as u8,
                id,
            }),
            (old != 0).then_some(Command::Retire { kind, id: old }),
        ];
        if let Err(error) = self.send_all(commands.into_iter().flatten()) {
            drop(self.ends.snapshots.cancel(id));
            return Err(error);
        }
        self.ends.snapshots.retire(old);
        self.snapshot_ids[index as usize] = id;
        Ok(())
    }

    pub fn apply_snapshot(&mut self, index: u32, change: &KlangSnapshotTransition) -> Outcome {
        check(index < KLANG_MAX_SNAPSHOTS && valid::snapshot(change))?;
        if self.snapshot_ids[index as usize] == 0 {
            return Err(KlangStatus::InvalidState);
        }
        let index = index as u8;
        let change = KlangSnapshotTransition {
            start_sample: change.start_sample.min(valid::LATEST),
            ..*change
        };
        self.send(Command::SnapshotApply { index, change }, RESERVE)
    }

    // ---- Music ------------------------------------------------------------------------------

    /// Runs or stops the free clock. A track brings its own, so this fails while one plays.
    pub fn set_clock(&mut self, desc: Option<&KlangMusicClockDesc>) -> KlangStatus {
        let clock = match desc.map(|desc| MusicClock::new(desc, self.config.sample_rate)) {
            Some(None) => return INVALID,
            Some(clock) => clock,
            None => None,
        };
        let newest = self.ends.status.read();
        let coming = newest.transitions != self.transitions && self.music_wanted;
        if newest.music_busy || coming {
            return KlangStatus::InvalidState;
        }
        self.send(Command::SetClock(clock), RESERVE)
            .err()
            .unwrap_or(KlangStatus::Ok)
    }

    pub fn create_track(
        &mut self,
        desc: &KlangMusicTrackDesc,
        markers: &[KlangMusicMarker],
    ) -> Outcome<KlangMusicTrackId> {
        if desc.struct_size as usize != size_of::<KlangMusicTrackDesc>() {
            return Err(KlangStatus::AbiMismatch);
        }
        check(self.ends.graph.is_active(desc.bus))?;
        let track = Track::build(desc, markers, self.config.sample_rate, |id| {
            self.ends.clips.get(id)
        })?;
        let id = self.ends.tracks.put(Box::new(track));
        self.install(Kind::Track, id.map_err(|_| KlangStatus::CapacityExceeded)?)
    }

    pub fn destroy_track(&mut self, id: KlangMusicTrackId) -> Outcome {
        self.retire(Kind::Track, id)
    }

    /// Starts, changes or stops the music. Replaces a transition that has not begun.
    pub fn transition(&mut self, change: &KlangMusicTransition) -> Outcome {
        check(valid::transition(change))?;
        if change.track != 0 {
            let track = self.ends.tracks.get(change.track);
            let track = track.ok_or(KlangStatus::InvalidHandle)?;
            check(change.entry_marker == 0 || track.has_marker(change.entry_marker))?;
        }
        if change.stinger != 0 && self.ends.clips.get(change.stinger).is_none() {
            return Err(KlangStatus::InvalidHandle);
        }
        let reserve = if change.track == 0 { 0 } else { RESERVE };
        self.send(Command::Transition(*change), reserve)?;
        self.transitions += 1;
        self.music_wanted = change.track != 0;
        Ok(())
    }

    pub fn set_stem_gain(
        &mut self,
        track: KlangMusicTrackId,
        stem: u32,
        gain: f32,
        ramp_ms: f32,
        quantize: u32,
    ) -> Outcome {
        let stems = self.ends.tracks.get(track);
        let stems = stems.ok_or(KlangStatus::InvalidHandle)?.stems().len();
        check(
            (stem as usize) < stems
                && valid::gain(gain)
                && valid::time_ms(ramp_ms)
                && valid::quantize(quantize),
        )?;
        self.send(
            Command::StemGain {
                track,
                stem: stem as u8,
                gain,
                ramp_ms,
                quantize,
            },
            RESERVE,
        )
    }

    /// Musical position at the start of the next block; `running == 0` without a clock.
    pub fn music_position(&self) -> KlangMusicPosition {
        self.published.position
    }

    // ---- Telemetry --------------------------------------------------------------------------

    /// Drains the telemetry ring into the control-side caches and frees what the audio thread has
    /// let go of. Call once per frame.
    pub fn update(&mut self) {
        // Bounded, so a fast renderer cannot keep this loop alive.
        for _ in 0..TELEMETRY {
            match self.ends.telemetry.pop() {
                Some(Telemetry::Event(event)) => {
                    self.features.instances.observe(&event);
                    self.inbox.event(event);
                }
                Some(Telemetry::Meter(frame)) => {
                    if let Some(entry) = self.meters.get_mut(frame.bus as usize) {
                        *entry = Some(frame);
                    }
                }
                Some(Telemetry::Envelope(envelope)) => {
                    if let Some(entry) = self.envelopes.get_mut(slot_of(envelope.voice)) {
                        *entry = envelope;
                    }
                }
                None => break,
            }
        }
        self.published = self.ends.status.read();
        for _ in 0..ACKS {
            let Some(Ack { kind, id }) = self.ends.acks.pop() else {
                break;
            };
            match kind {
                Kind::Clip => {
                    let clip = self.ends.clips.take(id);
                    // The worker may still be reading.
                    if let Some(clip) = clip.and_then(|clip| self.features.media.hold(clip)) {
                        let now = self.published.snapshot.sample_clock;
                        self.inbox.released(clip.user_data, now);
                    }
                }
                Kind::Patch => drop(self.ends.patches.take(id)),
                Kind::Stream => drop(self.ends.streams.take(id)),
                Kind::Track => drop(self.ends.tracks.take(id)),
                Kind::Snapshot => drop(self.ends.snapshots.take(id)),
            }
        }
        self.feature(Features::update);
    }

    /// Moves events into `out`, alternating telemetry and clip lifecycle events, and returns how many.
    pub fn poll_events(&mut self, out: &mut [KlangEvent]) -> usize {
        self.inbox.poll(out)
    }

    /// Newest frame of every bus that has made a sound, Master first.
    pub fn meters(&self) -> impl Iterator<Item = &KlangMeterFrame> {
        self.meters.iter().flatten()
    }

    /// Newest envelope of every live voice that asked for one.
    pub fn envelopes(&self) -> impl Iterator<Item = &KlangVoiceEnvelope> {
        self.envelopes
            .iter()
            .filter(|envelope| envelope.voice != 0 && self.live(envelope.voice).is_ok())
    }

    pub fn telemetry(&self) -> KlangTelemetrySnapshot {
        let mut snapshot = self.published.snapshot;
        snapshot.commands_rejected = self.commands_rejected;
        snapshot.telemetry_dropped += self.inbox.dropped;
        snapshot.command_ring_high_water = self.ends.commands.high_water() as u32;
        snapshot
    }
}

// Both halves move to their threads once and stay there.
const _: () = {
    const fn sendable<T: Send>() {}
    sendable::<Controller>();
    sendable::<Renderer>();
};
