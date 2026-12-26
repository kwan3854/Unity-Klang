//! Engine shell: both ends of the transport, the sample clock and the master stage.

use crate::abi::*;
use crate::dsp::{Limiter, LoudnessMeter, SILENCE_DB, TruePeakDetector, gain_to_db};
use crate::music::MusicClock;
use crate::rt::{FpGuard, microseconds_per_tick, sanitize, ticks};
use crate::sync::{Consumer, MailboxReader, MailboxWriter, Producer, mailbox, ring};
use core::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const COMMANDS: usize = KLANG_COMMAND_RING_CAPACITY as usize;
const TELEMETRY: usize = KLANG_TELEMETRY_RING_CAPACITY as usize;
const QUANTUM: usize = KLANG_QUANTUM_FRAMES as usize;

/// Bits of `klang_capabilities()` that this build implements.
pub const CAPABILITIES: u32 = KLANG_CAP_RENDER
    | KLANG_CAP_TEST_TONE
    | KLANG_CAP_MUSIC_CLOCK
    | KLANG_CAP_MASTER_LIMITER
    | KLANG_CAP_MASTER_METER;

/// Control-to-audio message. Phase 2 adds the variants listed in section 2.2.
#[derive(Clone, Copy, Debug)]
pub enum Command {
    SetClock(Option<MusicClock>),
}

/// Audio-to-control message.
#[derive(Clone, Copy, Debug)]
pub enum Telemetry {
    Event(KlangEvent),
    Meter(KlangMeterFrame),
    Envelope(KlangVoiceEnvelope),
}

// The slab sizes promised in section 2: a whole voice command, or 64 bytes of telemetry, + tag.
const _: () = assert!(size_of::<Command>() <= size_of::<KlangVoiceCommand>() + 8);
const _: () = assert!(size_of::<Telemetry>() == 72);

#[derive(Clone, Copy, Debug, Default)]
struct Published {
    snapshot: KlangTelemetrySnapshot,
    clock: Option<MusicClock>,
}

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
    {
        return KlangStatus::AbiMismatch;
    }
    let valid = (22_050..=192_000).contains(&config.sample_rate)
        && config.flags & !KLANG_ENGINE_FLAG_TEST_TONE == 0
        && (KLANG_MIN_REAL_VOICES..=KLANG_MAX_REAL_VOICES).contains(&config.max_real_voices)
        && (config.max_real_voices..=KLANG_MAX_VIRTUAL_VOICES).contains(&config.max_virtual_voices)
        && (1..=4096).contains(&config.max_clips)
        && config.max_pcm_streams <= 64
        && config.max_synth_patches <= 1024
        && config.max_music_tracks <= 64
        && (10..=120).contains(&config.telemetry_rate_hz)
        && (-12.0..=-0.3).contains(&config.limiter_ceiling_db)
        && (10.0..=1000.0).contains(&config.limiter_release_ms)
        && (0.0..=4.0).contains(&config.master_gain)
        && config.reserved == [0; 8];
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
    let (command_tx, command_rx) = ring();
    let (telemetry_tx, telemetry_rx) = ring();
    let (status_tx, status_rx) = mailbox(Published::default());
    let clock = Arc::new(AtomicU64::new(0));
    let limiter = Limiter::new(
        config.limiter_ceiling_db,
        config.limiter_release_ms,
        sample_rate,
    );
    let controller = Controller {
        config: *config,
        latency_frames: limiter.latency() as u32,
        commands: command_tx,
        telemetry: telemetry_rx,
        status: status_rx,
        sample_clock: Arc::clone(&clock),
        published: Published::default(),
        events: vec![KlangEvent::default(); TELEMETRY].into_boxed_slice(),
        event_head: 0,
        event_count: 0,
        events_dropped: 0,
        commands_rejected: 0,
        master_meter: None,
    };
    let renderer = Renderer {
        sample_rate: config.sample_rate,
        master_gain: config.master_gain,
        test_tone: config.flags & KLANG_ENGINE_FLAG_TEST_TONE != 0,
        us_per_tick: microseconds_per_tick() as f32,
        meter_interval: u64::from((config.sample_rate / config.telemetry_rate_hz).max(1)),
        commands: command_rx,
        telemetry: telemetry_tx,
        status: status_tx,
        sample_clock: clock,
        now: 0,
        music: None,
        next_tick: 0,
        next_meter: 0,
        limiter,
        loudness: LoudnessMeter::new(sample_rate),
        true_peak: Default::default(),
        meter: MeterWindow::default(),
        snapshot: KlangTelemetrySnapshot {
            true_peak_db: SILENCE_DB,
            ..Default::default()
        },
    };
    Ok((controller, renderer))
}

/// Control-thread half.
#[derive(Debug)]
pub struct Controller {
    config: KlangEngineConfig,
    latency_frames: u32,
    commands: Producer<Command, COMMANDS>,
    telemetry: Consumer<Telemetry, TELEMETRY>,
    status: MailboxReader<Published>,
    sample_clock: Arc<AtomicU64>,
    published: Published,
    events: Box<[KlangEvent]>,
    event_head: usize,
    event_count: usize,
    events_dropped: u64,
    commands_rejected: u64,
    master_meter: Option<KlangMeterFrame>,
}

impl Controller {
    pub fn info(&self) -> KlangEngineInfo {
        let master = Limiter::HEAP_BYTES + LoudnessMeter::HEAP_BYTES;
        let rings = COMMANDS * size_of::<Command>()
            + TELEMETRY * (size_of::<Telemetry>() + size_of::<KlangEvent>());
        KlangEngineInfo {
            abi_version: KLANG_ABI_VERSION,
            sample_rate: self.config.sample_rate,
            latency_frames: self.latency_frames,
            quantum_frames: KLANG_QUANTUM_FRAMES,
            capabilities: u64::from(CAPABILITIES),
            memory_bytes: (rings + master + size_of::<Self>() + size_of::<Renderer>()) as u64,
            max_virtual_voices: self.config.max_virtual_voices,
            max_real_voices: self.config.max_real_voices,
            max_buses: KLANG_MAX_BUSES,
            command_ring_capacity: KLANG_COMMAND_RING_CAPACITY,
            telemetry_ring_capacity: KLANG_TELEMETRY_RING_CAPACITY,
            reserved: [0; 3],
        }
    }

    fn send(&mut self, command: Command) -> KlangStatus {
        if self
            .commands
            .push(command, KLANG_COMMAND_RING_RESERVE as usize)
        {
            KlangStatus::Ok
        } else {
            self.commands_rejected += 1;
            KlangStatus::CommandRingFull
        }
    }

    pub fn set_clock(&mut self, desc: Option<&KlangMusicClockDesc>) -> KlangStatus {
        let clock = match desc.map(|desc| MusicClock::new(desc, self.config.sample_rate)) {
            Some(None) => return KlangStatus::InvalidArgument,
            Some(clock) => clock,
            None => None,
        };
        self.send(Command::SetClock(clock))
    }

    /// Drains the telemetry ring into the control-side caches. Call once per frame.
    pub fn update(&mut self) {
        // Bounded, so a fast renderer cannot keep this loop alive.
        for _ in 0..TELEMETRY {
            match self.telemetry.pop() {
                Some(Telemetry::Event(event)) => self.store_event(event),
                Some(Telemetry::Meter(frame)) => self.master_meter = Some(frame),
                Some(Telemetry::Envelope(_)) => {}
                None => break,
            }
        }
        self.published = self.status.read();
    }

    fn store_event(&mut self, event: KlangEvent) {
        if self.event_count == TELEMETRY {
            self.events_dropped += 1; // the application stopped polling: keep the oldest
            return;
        }
        let index = (self.event_head + self.event_count) % TELEMETRY;
        self.events[index] = event;
        self.event_count += 1;
    }

    /// Moves queued events into `out`, oldest first, and returns how many.
    pub fn poll_events(&mut self, out: &mut [KlangEvent]) -> usize {
        let count = self.event_count.min(out.len());
        for slot in out.iter_mut().take(count) {
            *slot = self.events[self.event_head];
            self.event_head = (self.event_head + 1) % TELEMETRY;
        }
        self.event_count -= count;
        count
    }

    pub fn master_meter(&self) -> Option<KlangMeterFrame> {
        self.master_meter
    }

    pub fn telemetry(&self) -> KlangTelemetrySnapshot {
        let mut snapshot = self.published.snapshot;
        snapshot.commands_rejected = self.commands_rejected;
        snapshot.telemetry_dropped += self.events_dropped;
        snapshot.command_ring_high_water = self.commands.high_water() as u32;
        snapshot
    }

    pub fn sample_clock(&self) -> u64 {
        self.sample_clock.load(Ordering::Acquire)
    }

    /// Musical position at the start of the next block; `running == 0` without a clock.
    pub fn music_position(&self) -> KlangMusicPosition {
        let sample = self.published.snapshot.sample_clock;
        match self.published.clock {
            Some(clock) => clock.position(sample),
            None => KlangMusicPosition {
                sample_time: sample,
                ..Default::default()
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct MeterWindow {
    energy: [f64; 2],
    peak: [f32; 2],
    true_peak: [f32; 2],
    frames: u32,
    reduction_db: f32,
}

/// Audio-thread half.
#[derive(Debug)]
pub struct Renderer {
    sample_rate: u32,
    master_gain: f32,
    test_tone: bool,
    us_per_tick: f32,
    meter_interval: u64,
    commands: Consumer<Command, COMMANDS>,
    telemetry: Producer<Telemetry, TELEMETRY>,
    status: MailboxWriter<Published>,
    sample_clock: Arc<AtomicU64>,
    now: u64,
    music: Option<MusicClock>,
    next_tick: u64,
    next_meter: u64,
    limiter: Limiter,
    loudness: LoudnessMeter,
    true_peak: [TruePeakDetector; 2],
    meter: MeterWindow,
    snapshot: KlangTelemetrySnapshot,
}

impl Renderer {
    /// Overwrites `out` with interleaved audio. One channel gets the mid signal; channels past
    /// the second are silent. A trailing partial frame is silent.
    pub fn render_interleaved(&mut self, out: &mut [f32], channels: usize) {
        let started = ticks();
        let _fp = FpGuard::enter();
        let channels = channels.max(1);
        let frames = out.len() / channels;
        self.apply_commands();

        let mut rest = out;
        while rest.len() >= channels {
            // Quanta are anchored to the sample clock, so results do not depend on call sizes.
            let until_edge = QUANTUM - (self.now % QUANTUM as u64) as usize;
            let count = until_edge.min(rest.len() / channels);
            let Some((block, tail)) =
                core::mem::take(&mut rest).split_at_mut_checked(count * channels)
            else {
                break;
            };
            self.render_quantum(block, channels, count);
            rest = tail;
        }
        rest.fill(0.0);
        self.publish(frames, started);
    }

    fn apply_commands(&mut self) {
        // Read the length once, so a busy producer cannot extend this block's work.
        for _ in 0..self.commands.len() {
            match self.commands.pop() {
                Some(Command::SetClock(clock)) => {
                    self.music = clock.map(|mut clock| {
                        if clock.origin == 0 {
                            clock.origin = self.now;
                        }
                        clock
                    });
                    self.next_tick = self.music.map_or(0, |clock| clock.next_tick(self.now, 1));
                }
                None => break,
            }
            self.snapshot.commands_processed += 1;
        }
    }

    fn render_quantum(&mut self, block: &mut [f32], channels: usize, count: usize) {
        let mut mix = [[0f32; 2]; QUANTUM];
        if self.test_tone {
            for (offset, frame) in mix.iter_mut().take(count).enumerate() {
                // Integer phase: the tone is exact at any clock value.
                let phase = (self.now + offset as u64) * 1000 % u64::from(self.sample_rate.max(1));
                let turns = phase as f64 / f64::from(self.sample_rate);
                *frame = [(0.1 * (turns * core::f64::consts::TAU).sin()) as f32; 2];
            }
        }
        let bad = sanitize(mix.as_flattened_mut());
        self.snapshot.sanitized_samples += u64::from(bad);

        for (input, frame) in mix.iter().take(count).zip(block.chunks_exact_mut(channels)) {
            let output = self.limiter.process(input.map(|x| x * self.master_gain));
            self.measure(output);
            frame.fill(0.0);
            match frame {
                [mono] => *mono = 0.5 * (output[0] + output[1]),
                [left, right, ..] => [*left, *right] = output,
                [] => {}
            }
        }
        let end = self.now + count as u64;
        self.emit_ticks(end);
        self.now = end;
        if self.now >= self.next_meter {
            self.emit_meter();
        }
    }

    #[inline]
    fn measure(&mut self, frame: [f32; 2]) {
        self.loudness.push(frame);
        let meter = &mut self.meter;
        for (channel, x) in frame.into_iter().enumerate() {
            meter.energy[channel] += f64::from(x) * f64::from(x);
            meter.peak[channel] = meter.peak[channel].max(x.abs());
            meter.true_peak[channel] =
                meter.true_peak[channel].max(self.true_peak[channel].push(x));
        }
        meter.frames += 1;
        meter.reduction_db = meter.reduction_db.max(self.limiter.reduction_db());
    }

    fn emit(&mut self, record: Telemetry, reserve: usize) {
        if !self.telemetry.push(record, reserve) {
            self.snapshot.telemetry_dropped += 1;
        }
    }

    /// Reports every musical tick in `now..end` with its exact sample time.
    fn emit_ticks(&mut self, end: u64) {
        let Some(clock) = self.music else { return };
        // At most one tick per sample, whatever the tempo.
        for _ in 0..QUANTUM {
            let sample_time = clock.sample_of(self.next_tick);
            if sample_time >= end {
                return;
            }
            let (bar, beat, subdivision) = clock.split(self.next_tick);
            let kind = match (beat, subdivision) {
                (0, 0) => KLANG_EVENT_MUSIC_BAR,
                (_, 0) => KLANG_EVENT_MUSIC_BEAT,
                _ => KLANG_EVENT_MUSIC_SUBDIVISION,
            };
            let event = KlangEvent {
                kind,
                sample_time,
                bar,
                beat,
                subdivision,
                ..Default::default()
            };
            self.emit(Telemetry::Event(event), 0);
            self.next_tick += 1;
        }
    }

    fn emit_meter(&mut self) {
        let meter = core::mem::take(&mut self.meter);
        let rms = meter
            .energy
            .map(|sum| (sum / f64::from(meter.frames.max(1))).sqrt() as f32);
        let highest = gain_to_db(meter.true_peak[0].max(meter.true_peak[1]));
        self.snapshot.true_peak_db = self.snapshot.true_peak_db.max(highest);
        self.snapshot.limiter_reduction_db = meter.reduction_db;
        let frame = KlangMeterFrame {
            sample_time: self.now,
            bus: KLANG_BUS_MASTER,
            rms_l: rms[0],
            rms_r: rms[1],
            peak_l: meter.peak[0],
            peak_r: meter.peak[1],
            true_peak_l: meter.true_peak[0],
            true_peak_r: meter.true_peak[1],
            lufs_momentary: self.loudness.momentary(),
            lufs_short_term: self.loudness.short_term(),
            lufs_integrated: self.loudness.integrated(),
            gain_reduction_db: meter.reduction_db,
            ..Default::default()
        };
        self.emit(
            Telemetry::Meter(frame),
            KLANG_TELEMETRY_RING_RESERVE as usize,
        );
        self.next_meter = self.now + self.meter_interval;
    }

    fn publish(&mut self, frames: usize, started: u64) {
        let us = ticks().wrapping_sub(started) as f32 * self.us_per_tick;
        let block_us = frames as f32 * 1e6 / self.sample_rate as f32;
        let snapshot = &mut self.snapshot;
        snapshot.sample_clock = self.now;
        snapshot.render_calls += 1;
        snapshot.active_buses = 1;
        snapshot.telemetry_ring_high_water = self.telemetry.high_water() as u32;
        snapshot.last_render_frames = frames as u32;
        snapshot.cpu_us_last = us;
        snapshot.cpu_us_average += (us - snapshot.cpu_us_average) * 0.05;
        snapshot.cpu_us_peak = snapshot.cpu_us_peak.max(us);
        snapshot.cpu_load = if frames == 0 { 0.0 } else { us / block_us };
        snapshot.lufs_momentary = self.loudness.momentary();
        snapshot.lufs_short_term = self.loudness.short_term();
        snapshot.lufs_integrated = self.loudness.integrated();
        self.status.publish(Published {
            snapshot: *snapshot,
            clock: self.music,
        });
        self.sample_clock.store(self.now, Ordering::Release);
    }
}
