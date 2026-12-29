//! Creation of an engine and its audio-thread half (sections 1 and 2).
//!
//! The renderer always works on whole quanta, whose edges are multiples of 64 on the sample clock.
//! A call of any size copies from the current quantum, so the output cannot depend on call sizes.

use crate::abi::*;
pub use crate::control::Controller;
use crate::dsp::SILENCE_DB;
use crate::events::Outbox;
use crate::graph::{Graph, Route};
use crate::kernels::Kernels;
use crate::lane::{Context, STEAL_MS, TICK};
use crate::live::Stage;
use crate::master::Master;
use crate::mixer::{Mixer, Surroundings};
use crate::music::MusicClock;
use crate::music_player::Player;
use crate::parts::{Extra, Parts, Place, parts};
use crate::pool::{Links, Pool};
use crate::rt::{FpGuard, QUANTUM, SILENCE, Stereo, at, microseconds_per_tick, sanitize, ticks};
use crate::snapshots::{Params, Target};
use crate::spatial_stage::{Curves, Listener};
use crate::stats::AudioStats;
use crate::store::{Assets, Kind, shelf};
use crate::sync::{Consumer, MailboxReader, MailboxWriter, Producer, mailbox, mailbox_bank, ring};
use crate::voice::{Status, Tagged};
use alloc::boxed::Box;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, Ordering};
float_math!();

pub(crate) const COMMANDS: usize = KLANG_COMMAND_RING_CAPACITY as usize;
/// Entries of the ring that returns retired blocks: more than all slots together.
pub(crate) const ACKS: usize = 8192;
/// Snapshots that can exist at once, counting old definitions that are on their way out.
pub(crate) const SNAPSHOT_BLOCKS: usize = 128;
const SNAPSHOTS: usize = KLANG_MAX_SNAPSHOTS as usize;
/// Retired blocks looked at per quantum.
const CHECKS: usize = 8;

/// Bits of `klang_capabilities()` that this build implements. Every feature of v1.1 raises its own.
pub const CAPABILITIES: u32 = CORE
    | KLANG_CAP_TIERS
    | KLANG_CAP_CLIP_END_FADE
    | KLANG_CAP_OUTPUT_RATE
    | crate::field::CAPABILITIES
    | crate::instances::CAPABILITIES
    | crate::hdr::CAPABILITIES
    | crate::modulation::CAPABILITIES
    | crate::encoded::CAPABILITIES
    | crate::paths::CAPABILITIES
    | crate::kernels::CAPABILITIES
    | crate::live::CAPABILITIES;

/// Those of v1.0.
const CORE: u32 = KLANG_CAP_RENDER
    | KLANG_CAP_TEST_TONE
    | KLANG_CAP_MUSIC_CLOCK
    | KLANG_CAP_MASTER_LIMITER
    | KLANG_CAP_MASTER_METER
    | KLANG_CAP_CLIP_VOICES
    | KLANG_CAP_PCM_STREAMS
    | KLANG_CAP_MODAL_SYNTH
    | KLANG_CAP_CONTINUOUS_SYNTH
    | KLANG_CAP_SPATIAL
    | KLANG_CAP_ACOUSTICS
    | KLANG_CAP_MIXER_GRAPH
    | KLANG_CAP_DSP_RACK
    | KLANG_CAP_SNAPSHOTS
    | KLANG_CAP_MUSIC_TRACKS
    | KLANG_CAP_VOICE_ENVELOPES;

/// Values one [`Command::Params`] can carry.
pub(crate) const BATCH: usize = 15;

/// Control-to-audio message (section 2.2).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Command {
    Tier(KlangCapabilityTier),
    SetClock(Option<MusicClock>),
    Voice(KlangVoiceCommand),
    Strike {
        voice: u64,
        trigger: KlangModalTrigger,
    },
    Graph(Route),
    Bus {
        bus: u8,
        params: KlangBusParams,
    },
    Send {
        bus: u8,
        index: u8,
        to: u8,
        params: KlangSendParams,
    },
    Dsp {
        bus: u8,
        slot: u8,
        params: KlangDspParams,
    },
    Params {
        count: u8,
        ramp_ms: f32,
        values: [KlangParamValue; BATCH],
    },
    SnapshotApply {
        index: u8,
        change: KlangSnapshotTransition,
    },
    /// The block of a snapshot, which comes with its own `Install`.
    SnapshotDefine {
        index: u8,
        id: u64,
    },
    Transition(KlangMusicTransition),
    StemGain {
        track: u64,
        stem: u8,
        gain: f32,
        ramp_ms: f32,
        quantize: u32,
    },
    Install {
        kind: Kind,
        id: u64,
    },
    Retire {
        kind: Kind,
        id: u64,
    },
    Curve {
        index: u8,
        gains: [f32; KLANG_ROLLOFF_CURVE_POINTS as usize],
    },
    StopAll {
        fade_ms: f32,
    },
    /// Fades a voice out and reports `reason`, for features that end voices on their own.
    End {
        voice: u64,
        fade_ms: f32,
        reason: u32,
    },
    /// A block for the audio half of a feature.
    Seat {
        place: Place,
        cell: u8,
    },
    /// A message to the audio half of a feature.
    Extra(Extra),
}

// The slab size promised in section 2: a whole voice command and a tag.
const _: () = assert!(size_of::<Command>() <= size_of::<KlangVoiceCommand>() + 8);

/// The audio thread has let go of a block.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ack {
    pub kind: Kind,
    pub id: u64,
}

/// Newest state of the audio thread.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Published {
    pub snapshot: KlangTelemetrySnapshot,
    pub position: KlangMusicPosition,
    /// A track owns the musical grid, or is about to.
    pub music_busy: bool,
    /// Transitions received so far.
    pub transitions: u64,
    /// Gain from each bus to the output, without effects.
    pub chain: [f32; KLANG_MAX_BUSES as usize],
    pub stats: AudioStats,
}

/// Acoustics of the listener's room.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Room {
    pub version: u32,
    pub state: Option<KlangAcousticState>,
}

/// Most PCM streams an engine can be configured for.
pub const MAX_PCM_STREAMS: u32 = 64;

pub fn default_config() -> KlangEngineConfig {
    KlangEngineConfig {
        struct_size: size_of::<KlangEngineConfig>() as u32,
        abi_version: KLANG_ABI_VERSION,
        sample_rate: 48_000,
        max_virtual_voices: KLANG_MAX_VIRTUAL_VOICES,
        max_real_voices: KLANG_MIN_REAL_VOICES,
        max_clips: 1024,
        max_pcm_streams: 32,
        max_synth_patches: 128,
        max_music_tracks: 16,
        telemetry_rate_hz: 60,
        limiter_ceiling_db: -0.3,
        limiter_release_ms: 80.0,
        master_gain: 1.0,
        random_seed: 0x4B4C_414E_4721,
        ..Default::default()
    }
}

pub fn validate(config: &KlangEngineConfig) -> KlangStatus {
    if config.struct_size as usize != size_of::<KlangEngineConfig>()
        || config.abi_version >> 16 != KLANG_ABI_VERSION >> 16
        || config.abi_version > KLANG_ABI_VERSION
    {
        return KlangStatus::AbiMismatch;
    }
    // A host of v1.0 was promised its own limit.
    let real_voices = if config.abi_version & 0xFFFF == 0 {
        KLANG_MAX_REAL_VOICES
    } else {
        KLANG_MAX_REAL_VOICES_1_1
    };
    let valid = (22_050..=192_000).contains(&config.sample_rate)
        && config.flags & !KLANG_ENGINE_FLAG_TEST_TONE == 0
        && (KLANG_MIN_REAL_VOICES..=real_voices).contains(&config.max_real_voices)
        && (config.max_real_voices..=KLANG_MAX_VIRTUAL_VOICES).contains(&config.max_virtual_voices)
        && (1..=4096).contains(&config.max_clips)
        && config.max_pcm_streams <= MAX_PCM_STREAMS
        && config.max_synth_patches <= 1024
        && config.max_music_tracks <= 64
        && (10..=120).contains(&config.telemetry_rate_hz)
        && (-12.0..=-0.3).contains(&config.limiter_ceiling_db)
        && (10.0..=1000.0).contains(&config.limiter_release_ms)
        && (0.0..=4.0).contains(&config.master_gain)
        && (config.abi_version >= 0x0001_0002 || config.tier == KLANG_TIER_FULL)
        && KlangCapabilityTier::try_from(config.tier).is_ok()
        && config.reserved == [0; 7];
    if valid {
        KlangStatus::Ok
    } else {
        KlangStatus::InvalidArgument
    }
}

/// Builds both halves of an engine. Allocates; control thread only.
pub fn create(config: &KlangEngineConfig) -> Result<(Controller, Renderer), KlangStatus> {
    match validate(config) {
        KlangStatus::Ok => {}
        error => return Err(error),
    }
    let sample_rate = config.sample_rate as f32;
    let slots = config.max_virtual_voices as usize;
    let seed = (config.random_seed ^ config.random_seed >> 32) as u32;

    let (clips, audio_clips) = shelf(config.max_clips as usize);
    let (patches, audio_patches) = shelf(config.max_synth_patches as usize);
    let (streams, audio_streams) = shelf(config.max_pcm_streams as usize);
    let (tracks, audio_tracks) = shelf(config.max_music_tracks as usize);
    let (snapshots, audio_snapshots) = shelf(SNAPSHOT_BLOCKS);
    let retirable = (config.max_clips
        + config.max_synth_patches
        + config.max_pcm_streams
        + config.max_music_tracks) as usize
        + SNAPSHOT_BLOCKS;
    debug_assert!(retirable <= ACKS);

    let (command_tx, command_rx) = ring();
    let (telemetry_tx, telemetry_rx) = ring();
    let (ack_tx, ack_rx) = ring();
    let (status_tx, status_rx) = mailbox(Published::default());
    let (listener_tx, listener_rx) = mailbox(Listener::default());
    let (room_tx, room_rx) = mailbox(Room::default());
    let (spatial_tx, spatial) = mailbox_bank(slots, Tagged::default());
    let (acoustic_tx, acoustic) = mailbox_bank(slots, Tagged::default());
    let (continuous_tx, continuous) = mailbox_bank(slots, Tagged::default());
    let board: Arc<[Status]> = (0..slots).map(|_| Status::default()).collect();
    let clock = Arc::new(AtomicU64::new(0));

    let graph = Graph::default();
    let route = graph.route().ok_or(KlangStatus::InvalidState)?;
    let mut params = Params::new(sample_rate);
    let engine_params = [
        (KLANG_ENGINE_P_MASTER_GAIN, config.master_gain),
        (KLANG_ENGINE_P_LIMITER_CEILING_DB, config.limiter_ceiling_db),
        (KLANG_ENGINE_P_LIMITER_RELEASE_MS, config.limiter_release_ms),
    ];
    for (field, value) in engine_params {
        params.jump(Target::Engine { field }, value);
    }
    let links = Links {
        spatial,
        acoustic,
        continuous,
        board: Arc::clone(&board),
    };
    let tier = KlangCapabilityTier::try_from(config.tier)?;
    let (features, parts) = parts(Kernels::detect(), tier, &clock);
    let renderer = Renderer {
        device: None,
        reconnect: 0,
        sample_rate: config.sample_rate,
        test_tone: config.flags & KLANG_ENGINE_FLAG_TEST_TONE != 0,
        us_per_tick: microseconds_per_tick() as f32,
        meter_interval: u64::from((config.sample_rate / config.telemetry_rate_hz).max(1)),
        commands: command_rx,
        acks: ack_tx,
        status: status_tx,
        sample_clock: Arc::clone(&clock),
        listener: listener_rx,
        room: room_rx,
        world: World {
            assets: Assets {
                clips: audio_clips,
                patches: audio_patches,
                streams: audio_streams,
                tracks: audio_tracks,
                snapshots: audio_snapshots,
            },
            mixer: Mixer::new(sample_rate, seed, route),
            outbox: Outbox::new(telemetry_tx),
            curves: Box::new([[0.0; KLANG_ROLLOFF_CURVE_POINTS as usize]; _]),
            listener: Listener::default(),
            room: Room::default(),
            chain: [1.0; KLANG_MAX_BUSES as usize],
            parts,
        },
        pool: Pool::new(
            config.sample_rate,
            slots,
            config.max_real_voices as usize,
            seed.rotate_left(16),
            links,
        )
        .with_tier(tier),
        player: Player::with_tracks(config.sample_rate, config.max_music_tracks as usize),
        master: Master::new(&params, sample_rate),
        params,
        snapshot_ids: [0; SNAPSHOTS],
        retired: Retired {
            entries: vec![
                Leaving {
                    ack: Ack {
                        kind: Kind::Clip,
                        id: 0,
                    },
                    due: 0,
                };
                retirable
            ]
            .into_boxed_slice(),
            head: 0,
            count: 0,
        },
        room_changed: false,
        now: 0,
        next_meter: 0,
        block: SILENCE,
        left: 0,
        snapshot: KlangTelemetrySnapshot {
            true_peak_db: SILENCE_DB,
            ..Default::default()
        },
    };
    let rings = COMMANDS * size_of::<Command>()
        + ACKS * size_of::<Ack>()
        + KLANG_TELEMETRY_RING_CAPACITY as usize * size_of::<crate::events::Telemetry>();
    let controller = Controller::new(
        config,
        crate::control::Ends {
            latency_frames: renderer.master.latency() as u32,
            memory_bytes: rings + renderer.heap_bytes() + size_of::<Renderer>(),
            commands: command_tx,
            acks: ack_rx,
            telemetry: telemetry_rx,
            status: status_rx,
            sample_clock: clock,
            listener: listener_tx,
            room: room_tx,
            spatial: spatial_tx,
            acoustic: acoustic_tx,
            continuous: continuous_tx,
            board,
            clips,
            patches,
            streams,
            tracks,
            snapshots,
            graph,
        },
        features,
    );
    Ok((controller, renderer))
}

/// What voices and music play into and look at.
#[derive(Debug)]
struct World {
    assets: Assets,
    mixer: Mixer,
    outbox: Outbox,
    curves: Box<Curves>,
    listener: Listener,
    room: Room,
    chain: [f32; KLANG_MAX_BUSES as usize],
    parts: Parts,
}

impl World {
    #[inline]
    fn context(&mut self, now: u64) -> Context<'_> {
        Context {
            now,
            assets: &self.assets,
            mixer: &mut self.mixer,
            outbox: &mut self.outbox,
            curves: &self.curves,
            listener: &self.listener,
            room: self.room.state.as_ref(),
            chain: &self.chain,
            parts: &mut self.parts,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Leaving {
    ack: Ack,
    /// When its users have faded out.
    due: u64,
}

/// Queue of retired blocks that may still sound.
#[derive(Debug)]
struct Retired {
    entries: Box<[Leaving]>,
    head: usize,
    count: usize,
}

impl Retired {
    fn push(&mut self, entry: Leaving) {
        let length = self.entries.len().max(1);
        if let Some(place) = self.entries.get_mut((self.head + self.count) % length) {
            *place = entry;
            self.count += 1;
        }
    }

    fn pop_due(&mut self, now: u64) -> Option<Leaving> {
        let entry = self.entries.get(self.head).copied();
        let entry = entry.filter(|entry| self.count > 0 && entry.due <= now)?;
        self.head = (self.head + 1) % self.entries.len().max(1);
        self.count -= 1;
        Some(entry)
    }
}

/// Audio-thread half.
#[derive(Debug)]
pub struct Renderer {
    device: Option<Box<crate::device::Device>>,
    reconnect: u32,
    sample_rate: u32,
    test_tone: bool,
    us_per_tick: f32,
    meter_interval: u64,
    commands: Consumer<Command, COMMANDS>,
    acks: Producer<Ack, ACKS>,
    status: MailboxWriter<Published>,
    sample_clock: Arc<AtomicU64>,
    listener: MailboxReader<Listener>,
    room: MailboxReader<Room>,
    world: World,
    pool: Pool,
    player: Player,
    master: Master,
    params: Params,
    /// Installed definition of each snapshot.
    snapshot_ids: [u64; SNAPSHOTS],
    retired: Retired,
    room_changed: bool,
    /// Edge up to which everything has been rendered: the next frame to be computed.
    now: u64,
    next_meter: u64,
    /// Newest quantum and how many of its frames have not been delivered yet.
    block: Stereo,
    left: usize,
    snapshot: KlangTelemetrySnapshot,
}

impl Renderer {
    fn heap_bytes(&self) -> usize {
        self.pool.heap_bytes()
            + self.player.heap_bytes()
            + self.world.mixer.heap_bytes()
            + size_of::<Curves>()
            + Params::HEAP_BYTES
            + Master::HEAP_BYTES
            + size_of_val(&*self.retired.entries)
    }

    pub(crate) fn set_device(
        &mut self,
        ends: &mut crate::control::Ends,
        rate: u32,
    ) -> Result<(), KlangStatus> {
        if !Arc::ptr_eq(&self.sample_clock, &ends.sample_clock) {
            return Err(KlangStatus::InvalidEngine);
        }
        if !(8_000..=192_000).contains(&rate) {
            return Err(KlangStatus::InvalidArgument);
        }
        if self.output_rate() == rate {
            return Ok(());
        }
        // A newly connected device starts from silence even in the middle of a loud sample.
        self.reconnect = rate / 200;
        if let Some(old) = self.device.take() {
            ends.memory_bytes -= old.bytes();
            ends.latency_frames -= old.latency();
        }
        if rate != self.sample_rate {
            let bridge = Box::new(crate::device::Device::new(
                self.sample_rate,
                rate,
                &self.params,
            ));
            self.reconnect += bridge.priming_frames();
            ends.memory_bytes += bridge.bytes();
            ends.latency_frames += bridge.latency();
            self.device = Some(bridge);
        }
        Ok(())
    }

    fn output_rate(&self) -> u32 {
        self.device.as_ref().map_or(self.sample_rate, |d| d.rate())
    }

    // Same command boundary as an ordinary render call. The integer phase needs
    // at most 24 input frames for one device frame, including the widest supported ratio.
    fn converted_frame(&mut self, fresh: &mut bool) -> [f32; 2] {
        while self.device.as_ref().is_some_and(|d| d.needs_frame()) {
            if self.left == 0 {
                if !*fresh {
                    self.receive();
                    *fresh = true;
                }
                self.render_quantum();
                self.left = QUANTUM;
            }
            let index = QUANTUM.saturating_sub(self.left);
            self.left -= 1;
            if let Some(device) = &mut self.device {
                device.push([at(&self.block[0], index), at(&self.block[1], index)]);
            }
        }
        self.device.as_mut().map_or([0.0; 2], |d| d.pull())
    }

    /// Overwrites `out` with interleaved audio. One channel gets the mid signal; channels past
    /// the second are silent. A trailing partial frame is silent.
    pub fn render_interleaved(&mut self, out: &mut [f32], channels: usize) {
        let started = ticks();
        let _fp = FpGuard::enter();
        let channels = channels.max(1);
        let mut fresh = false;
        let mut frames = out.chunks_exact_mut(channels);
        let count = frames.len();
        if self.device.is_some() {
            for frame in frames.by_ref() {
                let [l, r] = self.converted_frame(&mut fresh);
                match frame {
                    [mono] => *mono = 0.5 * (l + r),
                    [a, b, tail @ ..] => {
                        *a = l;
                        *b = r;
                        tail.fill(0.0);
                    }
                    [] => {}
                }
            }
        }
        let mut rest = frames.len();
        while rest > 0 {
            if self.left == 0 {
                if !fresh {
                    fresh = true;
                    self.receive();
                }
                self.render_quantum();
                self.left = QUANTUM;
            }
            let take = self.left.min(rest);
            let from = QUANTUM.saturating_sub(self.left);
            let [left, right] = &self.block;
            let samples = left.iter().zip(right).skip(from).take(take);
            for ((l, r), frame) in samples.zip(&mut frames) {
                match frame {
                    [mono] => *mono = 0.5 * (*l + *r),
                    [out_l, out_r] => (*out_l, *out_r) = (*l, *r),
                    [out_l, out_r, others @ ..] => {
                        (*out_l, *out_r) = (*l, *r);
                        others.fill(0.0);
                    }
                    [] => {}
                }
            }
            self.left -= take;
            rest -= take;
        }
        frames.into_remainder().fill(0.0);
        if self.reconnect > 0 {
            let scale = 1.0 / (self.output_rate() / 200) as f32;
            for frame in out.chunks_exact_mut(channels).take(self.reconnect as usize) {
                let gain = (1.0 - self.reconnect as f32 * scale).max(0.0);
                frame.iter_mut().for_each(|sample| *sample *= gain);
                self.reconnect -= 1;
            }
        }
        if fresh {
            self.pool.publish();
        }
        self.publish(count, started);
    }

    /// Takes over everything the control thread has sent. Once per call, so that a batch lands on
    /// one edge.
    fn receive(&mut self) {
        self.world.listener = self.listener.read();
        let room = self.room.read();
        self.room_changed |= room.version != self.world.room.version;
        self.world.room = room;
        let mut leaving = false;
        // Read the length once, so a busy producer cannot extend this block's work.
        for _ in 0..self.commands.len() {
            let Some(command) = self.commands.pop() else {
                break;
            };
            leaving |= matches!(command, Command::Retire { .. });
            self.apply(&command);
            self.snapshot.commands_processed += 1;
        }
        if leaving {
            self.pool.retire(&mut self.world.context(self.now));
        }
    }

    /// Resolves a requested time. 0 with a quantisation means the next boundary from now.
    fn time(&self, sample: u64, quantize: u32) -> u64 {
        if quantize == KLANG_QUANTIZE_IMMEDIATE {
            return sample;
        }
        let from = sample.max(self.now);
        self.player.quantize(from, quantize, 0, &self.world.assets)
    }

    fn apply(&mut self, command: &Command) {
        let now = self.now;
        let world = &mut self.world;
        match command {
            Command::Tier(tier) => {
                world.parts.tier.set(*tier, self.sample_rate);
                self.pool.set_tier(*tier);
            }
            Command::SetClock(clock) => self.player.set_clock(*clock, now),
            Command::Voice(command) => self.apply_voice(command),
            Command::Strike { voice, trigger } => self.pool.strike(*voice, trigger, now),
            Command::Graph(route) => world.mixer.set_route(*route),
            Command::Bus { bus, params } => {
                let bus = usize::from(*bus);
                let fields = [
                    (KLANG_BUS_P_GAIN, params.gain),
                    (KLANG_BUS_P_WIDTH, params.width),
                    (KLANG_BUS_P_BALANCE, params.balance),
                ];
                for (field, value) in fields {
                    self.params
                        .set(Target::Bus { bus, field }, value, params.ramp_ms);
                }
                world.mixer.set_flags(bus, params.flags);
            }
            Command::Send {
                bus,
                index,
                to,
                params,
            } => {
                let bus = usize::from(*bus);
                let pre = params.flags & KLANG_SEND_FLAG_PRE_FADER != 0;
                world.mixer.set_send(bus, usize::from(*index), *to, pre);
                let to = usize::from(*to);
                self.params
                    .set(Target::Send { bus, to }, params.gain, params.ramp_ms);
            }
            Command::Dsp { bus, slot, params } => {
                self.apply_dsp(usize::from(*bus), usize::from(*slot), params);
            }
            Command::Params {
                count,
                ramp_ms,
                values,
            } => {
                for item in values.iter().take(usize::from(*count)) {
                    if let Some(target) = Target::from_abi(item.param) {
                        self.params.set(target, item.value, *ramp_ms);
                    }
                }
            }
            Command::SnapshotApply { index, change } => {
                let start = self.time(change.start_sample, change.quantize);
                self.params.apply(usize::from(*index), now, start, change);
            }
            Command::SnapshotDefine { index, id } => {
                if let Some(entry) = self.snapshot_ids.get_mut(usize::from(*index)) {
                    *entry = *id;
                }
                self.params.refresh();
            }
            Command::Transition(change) => {
                self.player.transition(change, now, &world.assets);
            }
            Command::StemGain {
                track,
                stem,
                gain,
                ramp_ms,
                quantize,
            } => {
                let start = self.time(now, *quantize);
                self.player
                    .set_stem_gain(*track, usize::from(*stem), *gain, *ramp_ms, start);
            }
            Command::Install { kind, id } => world.assets.install(*kind, *id),
            Command::Retire { kind, id } => {
                world.assets.retire(*kind, *id);
                self.player.retire(*kind, *id, now, &world.assets);
                let fade = (STEAL_MS * 0.001 * self.sample_rate as f32) as u64;
                self.retired.push(Leaving {
                    ack: Ack {
                        kind: *kind,
                        id: *id,
                    },
                    due: now + fade + QUANTUM as u64,
                });
            }
            Command::Curve { index, gains } => {
                if let Some(curve) = world.curves.get_mut(usize::from(*index)) {
                    *curve = *gains;
                }
            }
            Command::StopAll { fade_ms } => {
                self.pool.stop_all(*fade_ms, &mut world.context(now));
            }
            Command::End {
                voice,
                fade_ms,
                reason,
            } => {
                let mut context = world.context(now);
                self.pool.end(*voice, *fade_ms, *reason, &mut context);
            }
            Command::Seat { place, cell } => world.parts.install(*place, *cell),
            Command::Extra(extra) => world.parts.apply(extra, now, &mut self.params),
        }
    }

    fn apply_voice(&mut self, command: &KlangVoiceCommand) {
        let now = self.now;
        match command.kind {
            KLANG_VOICE_CMD_PLAY => {
                let start = self.time(command.start_sample, command.quantize);
                self.pool.play(command, start, &mut self.world.context(now));
            }
            KLANG_VOICE_CMD_STOP_BUS => {
                let at = self.time(command.stop_sample, command.quantize);
                let route = *self.world.mixer.route();
                self.pool.stop_bus(
                    command.bus as usize,
                    at,
                    command.fade_out_ms,
                    crate::dsp::Fade::from_abi(command.fade_curve),
                    &route,
                    &mut self.world.context(now),
                );
            }
            _ => {
                let at = self.time(command.stop_sample, command.quantize);
                self.pool.command(command, at, &mut self.world.context(now));
            }
        }
    }

    fn apply_dsp(&mut self, bus: usize, slot: usize, params: &KlangDspParams) {
        let replaced = self.world.mixer.set_dsp(bus, slot, params);
        if replaced {
            self.params.set_kind(bus, slot, params.kind);
        }
        for (field, value) in (0u32..).zip(params.p.iter().chain([&params.wet])) {
            let target = Target::Dsp { bus, slot, field };
            if replaced {
                self.params.jump(target, *value);
            } else {
                self.params.set(target, *value, params.ramp_ms);
            }
        }
    }

    /// Returns blocks nobody reads any more to the control thread.
    fn hand_back(&mut self) {
        for _ in 0..CHECKS {
            let Some(entry) = self.retired.pop_due(self.now) else {
                return;
            };
            let Ack { kind, id } = entry.ack;
            let used = self.pool.uses(kind, id)
                || self.player.uses(kind, id, self.now, &self.world.assets);
            if used {
                self.retired.push(entry);
                continue;
            }
            self.world.assets.release(kind, id);
            // The ring has room for every block there is.
            self.acks.push(entry.ack, 0);
        }
    }

    fn render_quantum(&mut self) {
        let (now, end) = (self.now, self.now + QUANTUM as u64);
        self.hand_back();
        let (ids, snapshots) = (&self.snapshot_ids, &self.world.assets.snapshots);
        self.params
            .advance(end, |index| snapshots.get(at(ids, index)));
        if now.is_multiple_of(TICK) {
            self.world.chain = self.world.mixer.chain_gains(&self.params);
        }
        self.world.parts.begin(now, &self.params);

        self.world.mixer.begin();
        let mut context = self.world.context(now);
        self.player.render(&mut context);
        self.pool.render(&mut context);
        self.world.parts.finish(now, &mut self.world.outbox);
        if self.test_tone {
            self.add_test_tone();
        }

        let changes = self.params.take_changes();
        let around = Surroundings {
            beat: self.player.beat(),
            room: self.world.room.state.as_ref(),
            room_changed: core::mem::take(&mut self.room_changed),
            listener: &self.world.listener,
        };
        let (mixer, parts) = (&mut self.world.mixer, &mut self.world.parts);
        mixer.process(&self.params, &changes.dsp, &around, parts);
        if changes.engine {
            self.master.configure(&self.params);
        }
        self.block = mixer
            .input(KLANG_BUS_MASTER as usize)
            .copied()
            .unwrap_or(SILENCE);
        // Every bus is clean already. This is the last line of defence for the speakers.
        let bad = sanitize(self.block.as_flattened_mut());
        self.snapshot.sanitized_samples += u64::from(bad);
        self.master.process(&self.params, &mut self.block);
        self.world.parts.lap(Stage::Master);
        self.now = end;
        if self.now >= self.next_meter {
            self.report();
        }
    }

    fn add_test_tone(&mut self) {
        let rate = u64::from(self.sample_rate.max(1));
        let Some(input) = self.world.mixer.input(KLANG_BUS_MASTER as usize) else {
            return;
        };
        let [left, right] = input;
        for (offset, (l, r)) in (self.now..).zip(left.iter_mut().zip(right)) {
            // Integer phase: the tone is exact at any clock value.
            let turns = (offset * 1000 % rate) as f64 / rate as f64;
            let x = (0.1 * (turns * core::f64::consts::TAU).sin()) as f32;
            *l += x;
            *r += x;
        }
    }

    /// Meters of all buses and the envelopes of the voices that want one.
    fn report(&mut self) {
        let World { mixer, outbox, .. } = &mut self.world;
        for bus in 1..KLANG_MAX_BUSES as usize {
            if let Some(frame) = mixer.take_meter(bus) {
                outbox.meter(KlangMeterFrame {
                    sample_time: self.now,
                    ..frame
                });
            }
        }
        let (frame, true_peak_db) = self.master.take_meter(self.now);
        self.snapshot.true_peak_db = self.snapshot.true_peak_db.max(true_peak_db);
        self.snapshot.limiter_reduction_db = frame.gain_reduction_db;
        outbox.meter(frame);
        self.pool.report_envelopes(self.now, outbox);
        self.next_meter = self.now + self.meter_interval;
    }

    fn publish(&mut self, frames: usize, started: u64) {
        let us = ticks().wrapping_sub(started) as f32 * self.us_per_tick;
        let block_us = frames as f32 * 1e6 / self.output_rate().max(1) as f32;
        let (real, silent) = self.pool.counts();
        let [momentary, short_term, integrated] = self.master.loudness();
        self.world.parts.record(&self.pool, self.now);
        let snapshot = &mut self.snapshot;
        snapshot.sample_clock = self.now;
        snapshot.render_calls += 1;
        snapshot.voices_stolen = self.pool.stolen;
        snapshot.pcm_underruns = self.pool.underruns;
        snapshot.telemetry_dropped = self.world.outbox.dropped;
        snapshot.real_voices = real as u32;
        snapshot.virtual_voices = silent as u32;
        snapshot.active_pcm_streams = self.pool.streaming() as u32;
        snapshot.active_buses = self.world.mixer.awake();
        snapshot.telemetry_ring_high_water = self.world.outbox.high_water() as u32;
        snapshot.last_render_frames = frames as u32;
        snapshot.cpu_us_last = us;
        snapshot.cpu_us_average += (us - snapshot.cpu_us_average) * 0.05;
        snapshot.cpu_us_peak = snapshot.cpu_us_peak.max(us);
        snapshot.cpu_load = if frames == 0 { 0.0 } else { us / block_us };
        snapshot.lufs_momentary = momentary;
        snapshot.lufs_short_term = short_term;
        snapshot.lufs_integrated = integrated;
        self.status.publish(Published {
            snapshot: KlangTelemetrySnapshot {
                sanitized_samples: snapshot.sanitized_samples + self.world.mixer.sanitized,
                ..*snapshot
            },
            position: self.player.position(self.now, &self.world.assets),
            music_busy: self.player.busy(),
            transitions: self.player.transitions,
            chain: self.world.chain,
            stats: self.world.parts.stats,
        });
        self.world.parts.stats.next_block();
        self.sample_clock.store(self.now, Ordering::Release);
    }
}
