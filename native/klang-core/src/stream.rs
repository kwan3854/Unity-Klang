//! PCM streams (section 3.6): a wait-free ring from the feeder thread and the jitter buffer that
//! plays it.
//!
//! Positions are frame numbers modulo 2^32, like the whole part of a playhead. The ring capacity is
//! a power of two, so nothing special happens when they wrap after a day.

use crate::abi::*;
use crate::dsp::{Playhead, gain_to_db, t90_coefficient};
use crate::resample::{Feed, Window};
use crate::rt::{QUANTUM, limit};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

const MAX_CAPACITY: u32 = 1 << 18;
/// Fade around an underrun or a jump.
pub const EDGE_MS: f32 = 5.0;
/// Voice chat drops buffered audio beyond its target plus this.
const MAX_EXCESS_MS: f32 = 50.0;
/// Voice gate, SPEC 02 section 4: levels in dBFS, times in ms.
const GATE_OPEN_DB: f32 = -42.0;
const GATE_CLOSE_DB: f32 = -50.0;
const GATE_HOLD_MS: f32 = 120.0;

/// Own cache line per counter (128 bytes on Apple silicon).
#[repr(align(128))]
#[derive(Debug, Default)]
struct Counter(AtomicU32);

struct Ring {
    /// Interleaved, `capacity * channels` samples.
    data: Box<[UnsafeCell<f32>]>,
    mask: u32,
    channels: u32,
    written: Counter,
    released: Counter,
    ended: AtomicBool,
}

// SAFETY: the feeder writes only frames in `written..released + capacity`, the audio thread reads
// only frames in `released..written`, and each publishes its counter after touching the data.
unsafe impl Sync for Ring {}
// SAFETY: plain data.
unsafe impl Send for Ring {}

impl Ring {
    /// Samples of frame `position`.
    #[inline(always)]
    fn slot(&self, position: u32) -> usize {
        (position & self.mask) as usize * self.channels as usize
    }
}

/// Feeder end of a stream. Every call is wait-free.
pub struct StreamWriter {
    ring: Arc<Ring>,
}

impl core::fmt::Debug for StreamWriter {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("StreamWriter").finish_non_exhaustive()
    }
}

impl StreamWriter {
    pub fn channels(&self) -> usize {
        self.ring.channels as usize
    }

    /// Writes the whole frames of `pcm` that fit and returns their number. NaN becomes silence.
    pub fn write(&mut self, pcm: &[f32]) -> usize {
        let ring = &*self.ring;
        let channels = ring.channels.max(1) as usize;
        let written = ring.written.0.load(Ordering::Relaxed);
        let used = written.wrapping_sub(ring.released.0.load(Ordering::Acquire));
        let free = (ring.mask + 1).saturating_sub(used) as usize;
        let count = free.min(pcm.len() / channels);
        for (offset, frame) in pcm.chunks_exact(channels).take(count).enumerate() {
            let slot = ring.slot(written.wrapping_add(offset as u32));
            for (channel, x) in frame.iter().enumerate() {
                if let Some(cell) = ring.data.get(slot + channel) {
                    let x = if x.is_nan() {
                        0.0
                    } else {
                        limit(*x, -8.0, 8.0)
                    };
                    // SAFETY: the frame is free, so the audio thread does not read it until
                    // `written` is published below.
                    unsafe { *cell.get() = x };
                }
            }
        }
        ring.written
            .0
            .store(written.wrapping_add(count as u32), Ordering::Release);
        count
    }

    /// No more data follows.
    pub fn end(&self) {
        self.ring.ended.store(true, Ordering::Release);
    }
}

/// The consumer's view of a stream, kept in the asset store.
pub struct StreamSource {
    ring: Arc<Ring>,
    pub sample_rate: u32,
    pub voice_chat: bool,
    /// Frames to buffer before playback starts.
    pub target: u32,
    pub user_data: u64,
}

impl core::fmt::Debug for StreamSource {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("StreamSource")
            .field("sample_rate", &self.sample_rate)
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

/// Creates both ends. Control thread only.
pub fn create(desc: &KlangPcmStreamDesc) -> Result<(StreamWriter, StreamSource), KlangStatus> {
    if desc.struct_size as usize != size_of::<KlangPcmStreamDesc>() {
        return Err(KlangStatus::AbiMismatch);
    }
    if !(1..=2).contains(&desc.channels) {
        return Err(KlangStatus::UnsupportedFormat);
    }
    let latency = desc.target_latency_ms;
    let valid = (8_000..=192_000).contains(&desc.sample_rate)
        && desc.flags & !KLANG_PCM_FLAG_VOICE_CHAT == 0
        && (1..=MAX_CAPACITY).contains(&desc.capacity_frames)
        && (0.0..=10_000.0).contains(&latency);
    if !valid {
        return Err(KlangStatus::InvalidArgument);
    }
    let capacity = desc.capacity_frames.next_power_of_two().max(256);
    let target = (f64::from(latency) * 0.001 * f64::from(desc.sample_rate)).round() as u32;
    // The reader keeps a few frames of history, and a full ring must still reach the target.
    if target > capacity - capacity / 8 {
        return Err(KlangStatus::InvalidArgument);
    }
    let samples = capacity as usize * desc.channels as usize;
    let mut data = Vec::new();
    data.try_reserve_exact(samples)
        .map_err(|_| KlangStatus::OutOfMemory)?;
    data.resize_with(samples, || UnsafeCell::new(0.0));
    let ring = Arc::new(Ring {
        data: data.into_boxed_slice(),
        mask: capacity - 1,
        channels: desc.channels,
        written: Counter::default(),
        released: Counter::default(),
        ended: AtomicBool::new(false),
    });
    Ok((
        StreamWriter {
            ring: Arc::clone(&ring),
        },
        StreamSource {
            ring,
            sample_rate: desc.sample_rate,
            voice_chat: desc.flags & KLANG_PCM_FLAG_VOICE_CHAT != 0,
            target: target.max(1),
            user_data: desc.user_data,
        },
    ))
}

impl StreamSource {
    pub fn channels(&self) -> usize {
        self.ring.channels as usize
    }

    pub fn heap_bytes(&self) -> usize {
        size_of_val(&*self.ring.data)
    }

    /// Oldest frame that may still be read.
    pub fn released(&self) -> u32 {
        self.ring.released.0.load(Ordering::Relaxed)
    }

    /// Gives frames before `position` back to the feeder. Never moves backwards. Audio thread only.
    pub fn release(&self, position: u32) {
        let released = self.released();
        if position.wrapping_sub(released) as i32 > 0 {
            self.ring.released.0.store(position, Ordering::Release);
        }
    }

    fn written(&self) -> u32 {
        self.ring.written.0.load(Ordering::Acquire)
    }

    #[inline(always)]
    fn sample(&self, position: u32, channel: usize) -> f32 {
        self.ring
            .data
            .get(self.ring.slot(position) + channel)
            // SAFETY: callers pass frames in `released..written` only, which the feeder no longer
            // touches.
            .map_or(0.0, |cell| unsafe { *cell.get() })
    }

    /// RMS of `count` frames from `position` on, up to `end`.
    fn level(&self, position: u32, count: u32, end: u32) -> f32 {
        let count = count.min(end.wrapping_sub(position)).min(4096);
        let mut energy = 0f32;
        for offset in 0..count {
            for channel in 0..self.channels() {
                let x = self.sample(position.wrapping_add(offset), channel);
                energy += x * x;
            }
        }
        let samples = (count * self.ring.channels).max(1);
        (energy / samples as f32).sqrt()
    }
}

/// A stream as one voice reads it. Frames from `end` on repeat the last one before it.
#[derive(Clone, Copy, Debug)]
pub struct StreamFeed<'a> {
    pub source: &'a StreamSource,
    pub end: u32,
}

impl Feed for StreamFeed<'_> {
    fn channels(&self) -> usize {
        self.source.channels()
    }

    fn level_for(&self, _: u64) -> usize {
        0
    }

    fn scale(&self, _: usize) -> (u32, u32) {
        (0, 0)
    }

    fn fill(&self, _: usize, first: i64, count: usize, window: &mut Window) {
        let source = self.source;
        let oldest = source.released();
        let held = self.end.wrapping_sub(oldest);
        for (channel, out) in window.run(0, count).into_iter().enumerate() {
            if channel >= source.channels() {
                break;
            }
            for (offset, y) in out.iter_mut().enumerate() {
                let position = (first + offset as i64) as u32;
                let index = position.wrapping_sub(oldest) as i32;
                *y = if index < 0 || held == 0 {
                    0.0
                } else {
                    // In `released..written`, because `end` never exceeds `written`.
                    let index = (index as u32).min(held - 1);
                    source.sample(oldest.wrapping_add(index), channel)
                };
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Waiting for `target` frames.
    Filling,
    Playing,
    /// Out of data since the sample `since`; the last value is held and faded.
    Dry {
        since: u64,
    },
    Finished,
}

/// Playback state of a stream on the audio thread.
#[derive(Clone, Copy, Debug)]
pub struct StreamState {
    phase: Phase,
    /// Sample at which the current fade-in began.
    since: u64,
    /// End of the data the voice may read in this quantum.
    pub end: u32,
    /// Smoothed deviation from the target fill, relative to it.
    drift: f32,
    gate: f32,
    open: bool,
    hold: u32,
    power: f32,
    /// Peak-holding level for the voice score.
    pub level: f32,
}

impl StreamState {
    pub const NEW: Self = Self {
        phase: Phase::Filling,
        since: 0,
        end: 0,
        drift: 0.0,
        gate: 0.0,
        open: false,
        hold: 0,
        power: 0.0,
        level: 0.0,
    };
}

/// What a stream voice does in one quantum.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StreamPlan {
    /// Playback runs; otherwise the voice is silent and its playhead rests.
    pub running: bool,
    /// Playback just started, so no history of the resampler is valid.
    pub restart: bool,
    pub underrun: bool,
    pub finished: bool,
    /// Sound to drop: the playhead continues at this frame.
    pub jump: Option<u32>,
    /// The jump cuts sound that is playing.
    pub cut: bool,
    /// Correction of the speed for the next quantum.
    pub ratio: f32,
    /// Voice gate at the end of the quantum.
    pub gate: f32,
    /// Fade over an edge: gain at the first sample and its change per sample.
    pub fade: Option<(f32, f32)>,
}

impl StreamState {
    pub fn speaking(&self) -> bool {
        self.open && self.phase == Phase::Playing
    }

    /// Decides the next quantum from `now` on. `head` is where the voice reads.
    pub fn plan(
        &mut self,
        source: &StreamSource,
        head: &Playhead,
        now: u64,
        sample_rate: f32,
    ) -> StreamPlan {
        // Read the end mark first: once it is set, every write before it is visible.
        let ended = source.ring.ended.load(Ordering::Acquire);
        let written = source.written();
        let frame = head.frame();
        let fill = written.wrapping_sub(frame);
        let edge = (EDGE_MS * 0.001 * sample_rate).max(1.0);
        let mut plan = StreamPlan {
            ratio: 1.0,
            gate: 1.0,
            ..Default::default()
        };
        if self.phase == Phase::Filling {
            if fill < source.target && !ended {
                self.settle(source, 0.0, sample_rate);
                plan.gate = self.gate;
                return plan;
            }
            if fill == 0 {
                self.phase = Phase::Finished;
            } else {
                self.phase = Phase::Playing;
                self.since = now;
                self.drift = 0.0;
                plan.restart = true;
                if source.voice_chat && !ended && fill > source.target {
                    plan.jump = Some(written.wrapping_sub(source.target));
                }
            }
        }
        if self.phase == Phase::Finished {
            plan.finished = true;
            return plan;
        }
        plan.running = true;
        let frame = plan.jump.unwrap_or(frame);
        let fill = written.wrapping_sub(frame);
        let step = head.step.max(1);
        if self.phase == Phase::Playing {
            self.end = written;
            // Output samples until the playhead has passed the last frame.
            let left = (u64::from(fill) << 32).saturating_sub(u64::from(head.position as u32));
            let samples = left / step;
            if samples <= QUANTUM as u64 {
                self.phase = Phase::Dry {
                    since: now + samples,
                };
                plan.underrun = !ended;
            } else if source.voice_chat {
                let target = source.target as f32;
                let error = (fill as f32 - target) / target;
                self.drift +=
                    (error - self.drift) * t90_coefficient(1000.0, sample_rate / QUANTUM as f32);
                plan.ratio = 1.0 + limit(0.002 * self.drift, -0.005, 0.005);
                let excess = MAX_EXCESS_MS * 0.001 * source.sample_rate as f32;
                if fill as f32 > target + excess && plan.jump.is_none() {
                    plan.jump = Some(written.wrapping_sub(source.target));
                    (plan.restart, plan.cut) = (true, true);
                    self.since = now;
                    self.drift = 0.0;
                }
            }
            let age = now.saturating_sub(self.since) as f32;
            if age < edge {
                plan.fade = Some(((age + 1.0) / edge, 1.0 / edge));
            }
        }
        let consumed = ((step.saturating_mul(QUANTUM as u64)) >> 32) as u32;
        let mut rms = source.level(frame, consumed.max(1), self.end);
        if let Phase::Dry { since } = self.phase {
            let gone = now as f32 - since as f32;
            plan.fade = Some((1.0 - (gone + 1.0) / edge, -1.0 / edge));
            if gone > 0.0 {
                rms = 0.0;
            }
            if now + QUANTUM as u64 >= since + edge as u64 {
                // Silent from here. Continue behind the gap, or stop for good.
                self.phase = if ended && written == self.end {
                    Phase::Finished
                } else {
                    Phase::Filling
                };
                plan.finished = self.phase == Phase::Finished;
                plan.jump = None;
            }
        }
        self.settle(source, rms, sample_rate);
        plan.gate = self.gate;
        plan
    }

    /// Whether the last plan ran dry, so the playhead belongs at the end of what was heard.
    pub fn resting(&self) -> bool {
        self.phase == Phase::Filling
    }

    /// Follows the level with the voice gate.
    fn settle(&mut self, source: &StreamSource, rms: f32, sample_rate: f32) {
        let rate = sample_rate / QUANTUM as f32;
        let time = |ms: f32| t90_coefficient(ms, rate);
        self.power += (rms * rms - self.power) * time(10.0);
        let level = 10.0 * self.power.max(1e-15).log10();
        if level > GATE_OPEN_DB {
            self.open = true;
            self.hold = (GATE_HOLD_MS * 0.001 * rate) as u32;
        } else if level < GATE_CLOSE_DB && self.open {
            if self.hold > 0 {
                self.hold -= 1;
            } else {
                self.open = false;
            }
        }
        let release = time(200.0);
        // What was written last is heard one buffer later, so a voice is awake before its onset.
        let written = source.written();
        let recent = written.wrapping_sub(source.released()).min(256);
        let ahead = source.level(written.wrapping_sub(recent), recent, written);
        let ahead = if source.voice_chat && !self.open && gain_to_db(ahead) < GATE_OPEN_DB {
            0.0
        } else {
            ahead
        };
        self.level = rms.max(ahead).max(self.level * (1.0 - release));
        if !source.voice_chat {
            self.gate = 1.0;
            return;
        }
        let (target, ms) = if self.open { (1.0, 5.0) } else { (0.0, 60.0) };
        self.gate += (target - self.gate) * time(ms);
    }
}

/// Multiplies one quantum by a gain that starts at `fade.0` and changes by `fade.1` per sample.
pub fn apply_fade(audio: &mut [[f32; QUANTUM]], (start, step): (f32, f32)) {
    for channel in audio {
        for (index, x) in channel.iter_mut().enumerate() {
            *x *= limit(start + step * index as f32, 0.0, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(flags: u32, capacity: u32, latency_ms: f32) -> (StreamWriter, StreamSource) {
        create(&KlangPcmStreamDesc {
            struct_size: 32,
            sample_rate: 48_000,
            channels: 1,
            flags,
            capacity_frames: capacity,
            target_latency_ms: latency_ms,
            user_data: 0,
        })
        .unwrap()
    }

    #[test]
    fn ring_writes_what_fits_and_frees_what_is_released() {
        let (mut writer, source) = stream(0, 300, 1.0);
        assert_eq!(
            writer.write(&[0.5; 1000]),
            512,
            "rounded up to a power of two"
        );
        assert_eq!(writer.write(&[0.5; 10]), 0);
        source.release(100);
        source.release(50);
        assert_eq!(writer.write(&[f32::NAN; 1000]), 100);
        let feed = StreamFeed {
            source: &source,
            end: 612,
        };
        let mut window = *crate::resample::Scratch::new();
        let window = window.window();
        feed.fill(0, 98, 520, window);
        let [left, _] = window.run(0, 520);
        assert_eq!(left[0], 0.0, "released frames are never read");
        assert_eq!((left[2], left[413]), (0.5, 0.5));
        assert!(left[414..].iter().all(|x| *x == 0.0), "NaN became silence");
    }

    #[test]
    fn playback_fills_runs_dry_and_recovers() {
        let (mut writer, source) = stream(0, 4_096, 10.0); // 480 frames
        let mut state = StreamState::NEW;
        let mut head = Playhead {
            position: 0,
            step: 1 << 32,
        };
        let mut now = 0;
        let mut next = |state: &mut StreamState, head: &mut Playhead| {
            let plan = state.plan(&source, head, now, 48_000.0);
            now += 64;
            if plan.running {
                head.advance(64, 0);
            }
            if state.resting() {
                head.position = u64::from(state.end) << 32;
            }
            plan
        };
        writer.write(&[0.5; 479]);
        assert!(!next(&mut state, &mut head).running);
        writer.write(&[0.5; 1]);
        let plan = next(&mut state, &mut head);
        assert!(plan.running && plan.restart && plan.fade.is_some());
        // 480 frames last 7.5 quanta, then a 240-frame fade follows.
        let plans: Vec<StreamPlan> = (0..12).map(|_| next(&mut state, &mut head)).collect();
        assert_eq!(plans.iter().filter(|plan| plan.underrun).count(), 1);
        assert!(plans[6].underrun);
        assert_eq!(plans[6].fade.map(|fade| fade.0), Some(1.0 + 31.0 / 240.0));
        let ran = plans.iter().take_while(|plan| plan.running).count();
        assert_eq!(
            ran, 11,
            "7.5 quanta of sound and 3.75 of fade, less the first"
        );
        writer.write(&[0.5; 480]);
        assert!(next(&mut state, &mut head).restart);
        writer.end();
        let rest: Vec<StreamPlan> = (0..12).map(|_| next(&mut state, &mut head)).collect();
        assert!(rest.iter().all(|plan| !plan.underrun));
        assert!(rest.iter().any(|plan| plan.finished));
    }

    #[test]
    fn voice_chat_absorbs_clock_drift() {
        // The sender runs 0.3 % fast; 30 ms are buffered.
        let (mut writer, source) = stream(KLANG_PCM_FLAG_VOICE_CHAT, 8_192, 30.0);
        let mut state = StreamState::NEW;
        let nominal = 1u64 << 32;
        let mut head = Playhead {
            position: 0,
            step: nominal,
        };
        writer.write(&[0.1; 1_440]);
        let (mut owed, mut jumps, mut underruns) = (0.0f64, 0, 0);
        for quantum in 0..(48_000 * 120 / 64) {
            owed += 64.0 * 1.003;
            let count = owed as usize;
            owed -= count as f64;
            writer.write(&vec![0.1; count]);
            let plan = state.plan(&source, &head, quantum * 64, 48_000.0);
            jumps += u32::from(plan.jump.is_some());
            underruns += u32::from(plan.underrun);
            if let Some(frame) = plan.jump {
                head.position = u64::from(frame) << 32;
            }
            head.advance(64, 0);
            head.step = (nominal as f64 * f64::from(plan.ratio)) as u64;
            source.release(head.frame().saturating_sub(16));
        }
        // e settles where 0.002 e = 0.003.
        let fill = writer.ring.written.0.load(Ordering::Relaxed) - head.frame();
        println!("fill after 2 min at +0.3 %: {fill} frames, {jumps} jumps");
        assert_eq!(underruns, 0);
        assert!(jumps <= 1, "one jump at the start at most");
        assert!((2_800..4_400).contains(&fill), "{fill}");
    }

    #[test]
    fn descriptions_are_validated() {
        let bad = |edit: fn(&mut KlangPcmStreamDesc)| {
            let mut desc = KlangPcmStreamDesc {
                struct_size: 32,
                sample_rate: 48_000,
                channels: 1,
                flags: 0,
                capacity_frames: 4_096,
                target_latency_ms: 20.0,
                user_data: 0,
            };
            edit(&mut desc);
            create(&desc).err()
        };
        assert_eq!(bad(|_| ()), None);
        let invalid = Some(KlangStatus::InvalidArgument);
        assert_eq!(bad(|d| d.target_latency_ms = f32::NAN), invalid);
        assert_eq!(bad(|d| d.target_latency_ms = 85.0), invalid);
        assert_eq!(bad(|d| d.capacity_frames = 0), invalid);
        assert_eq!(bad(|d| d.capacity_frames = 1 << 19), invalid);
        assert_eq!(
            bad(|d| d.channels = 3),
            Some(KlangStatus::UnsupportedFormat)
        );
        assert_eq!(bad(|d| d.struct_size = 0), Some(KlangStatus::AbiMismatch));
    }
}
