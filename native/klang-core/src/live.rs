//! Live telemetry (SPEC 04 section 9.3): stage times and one record per voice, for Klang Studio.
//!
//! Nothing is here until somebody watches. Then the control thread builds a [`Recorder`] for the
//! audio thread. Both share a [`Shelf`] with one set of records. Each side tries it once and goes on
//! without it when the other one is there, so neither ever waits.

use crate::abi::*;
use crate::hdr::Window;
use crate::parts::{Desk, Outcome, Place, check};
use crate::pool::Pool;
use crate::rt::{microseconds_per_tick, ticks};
use crate::seat::{Part, Supply};
use crate::stats::{StageStats, Stats};
use crate::valid;
use crate::voice::{NO_LANE, Phase, Sound, Voice, slot_of};
use alloc::boxed::Box;
use alloc::sync::Arc;
#[cfg(test)]
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// `KLANG_CAP_LIVE_TELEMETRY` once it works.
pub const CAPABILITIES: u32 = KLANG_CAP_LIVE_TELEMETRY;

/// Records that nobody has read are renewed this often per second.
const RENEWALS: u64 = 120;
/// Gain of a voice that HDR has silenced.
const SILENCED_DB: f32 = -144.0;

/// Parts of a block in the order of `KlangEngineStats.stage_us`. The last one, control, is
/// `ControlStats.update_us`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Sources,
    Filters,
    Spatial,
    Reflections,
    Decode,
    Buses,
    Master,
}

/// Control to audio. New settings come with a new [`Recorder`], so there is nothing to say.
#[derive(Clone, Copy, Debug)]
pub enum Message {}

// ---- Between the threads ------------------------------------------------------------------------

/// The records are old or have been read.
const EMPTY: u32 = 0;
/// The records are new.
const FULL: u32 = 1;
/// One of the two threads is at it.
const BUSY: u32 = 2;

/// Records on their way to the control thread.
struct Shelf {
    state: AtomicU32,
    count: AtomicUsize,
    records: UnsafeCell<Box<[KlangVoiceRecord]>>,
}

// SAFETY: `records` is only touched between a `swap(BUSY)` that did not return `BUSY` and the store
// after it, and only one thread at a time can be in there.
unsafe impl Sync for Shelf {}

impl Shelf {
    fn new(capacity: usize) -> Self {
        Self {
            state: AtomicU32::new(EMPTY),
            count: AtomicUsize::new(0),
            records: UnsafeCell::new(vec![KlangVoiceRecord::default(); capacity].into()),
        }
    }

    /// Audio thread. `overdue` replaces records that nobody has read yet.
    fn put(&self, overdue: bool, fill: impl FnOnce(&mut [KlangVoiceRecord]) -> usize) -> bool {
        let expected = self.state.load(Ordering::Relaxed);
        if expected == BUSY || (expected == FULL && !overdue) {
            return false;
        }
        if self
            .state
            .compare_exchange(expected, BUSY, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return false;
        }
        // SAFETY: the CAS into BUSY has made this thread the only one here.
        let count = fill(unsafe { &mut *self.records.get() });
        self.count.store(count, Ordering::Relaxed);
        self.state.store(FULL, Ordering::Release);
        true
    }

    /// Control thread. Returns the number of new records.
    fn take(&self, out: &mut [KlangVoiceRecord]) -> Option<usize> {
        if self
            .state
            .compare_exchange(FULL, BUSY, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return None;
        }
        // SAFETY: the CAS from FULL into BUSY has made this thread the only one here.
        let records = unsafe { &*self.records.get() };
        let count = self.count.load(Ordering::Relaxed);
        let records = records.iter().take(count);
        let copied = out
            .iter_mut()
            .zip(records)
            .map(|(out, record)| *out = *record)
            .count();
        self.state.store(EMPTY, Ordering::Release);
        Some(copied)
    }
}

impl core::fmt::Debug for Shelf {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Shelf")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

// ---- Audio thread -------------------------------------------------------------------------------

/// Stopwatch and records on the audio thread. There is one while somebody watches.
#[derive(Debug, Default)]
pub struct Recorder {
    /// Without `KLANG_LIVE_FLAG_STAGES` no timer is read.
    timed: bool,
    us_per_tick: f32,
    /// End of the last stage.
    mark: u64,
    /// Ticks per stage in this block.
    spent: [u64; 7],
    shelf: Option<Arc<Shelf>>,
    sample_rate: u32,
    /// When unread records are renewed.
    due: u64,
}

impl Part for Recorder {}

impl Recorder {
    pub fn apply(&mut self, message: &Message, _now: u64) {
        match *message {}
    }

    /// Starts the stopwatch. Once per quantum, before anything is rendered.
    pub fn start(&mut self) {
        if self.timed {
            self.mark = ticks();
        }
    }

    /// Everything since the last call belongs to `stage`. Reads a timer only with
    /// `KLANG_LIVE_FLAG_STAGES`.
    pub fn lap(&mut self, stage: Stage) {
        if self.timed {
            let now = ticks();
            if let Some(spent) = self.spent.get_mut(stage as usize) {
                *spent += now.wrapping_sub(self.mark);
            }
            self.mark = now;
        }
    }

    /// At the end of a block: writes the times and leaves the records for the control thread.
    pub fn record(&mut self, pool: &Pool, _hdr: &Window, now: u64, stages: &mut StageStats) {
        for (us, spent) in stages.us.iter_mut().zip(&mut self.spent) {
            *us = core::mem::take(spent) as f32 * self.us_per_tick;
        }
        if let Some(shelf) = &self.shelf {
            let rate = self.sample_rate;
            let put = shelf.put(now >= self.due, |records| voices(pool, now, rate, records));
            if put {
                self.due = now + u64::from(rate) / RENEWALS;
            }
        }
    }
}

/// Records of the voices of a pool, in no order, as far as they fit. Returns how many.
fn voices(pool: &Pool, now: u64, sample_rate: u32, out: &mut [KlangVoiceRecord]) -> usize {
    let seconds = 1.0 / sample_rate.max(1) as f32;
    out.iter_mut()
        .zip(pool.living())
        .map(|(record, voice)| *record = record_of(voice, now, seconds))
        .count()
}

/// Everything but the position, which only the control thread keeps in world space.
fn record_of(voice: &Voice, now: u64, seconds: f32) -> KlangVoiceRecord {
    let hdr_gain_db = voice.lift.max(SILENCED_DB);
    KlangVoiceRecord {
        voice: voice.id,
        user_data: voice.user_data,
        source: voice.source,
        // As in `Pool::publish`.
        state: match voice.phase {
            Phase::Free => KLANG_VOICE_STATE_ENDED,
            Phase::Waiting => KLANG_VOICE_STATE_PENDING,
            Phase::Paused => KLANG_VOICE_STATE_PAUSED,
            Phase::Playing if voice.lane != NO_LANE => KLANG_VOICE_STATE_REAL,
            Phase::Playing => KLANG_VOICE_STATE_VIRTUAL,
        },
        source_kind: match voice.sound {
            Sound::Clip => KLANG_SOURCE_CLIP,
            Sound::Modal => KLANG_SOURCE_MODAL,
            Sound::Continuous => KLANG_SOURCE_CONTINUOUS,
            Sound::Stream => KLANG_SOURCE_PCM_STREAM,
        },
        bus: u32::from(voice.bus),
        spatial: match &voice.placement {
            Some(placement) if placement.flat => KLANG_SPATIAL_2D,
            Some(placement) if placement.speakers => KLANG_SPATIAL_STEREO_PAN,
            Some(placement) => placement.mode,
            None => KLANG_SPATIAL_2D,
        },
        position: [0.0; 3],
        distance_m: voice.placement.map_or(0.0, |placement| placement.distance),
        audibility_db: voice.audibility,
        hdr_gain_db,
        // A voice that has not been ranked yet has no score.
        score: voice.score.max(-1_000.0) + hdr_gain_db,
        age_s: now.saturating_sub(voice.start) as f32 * seconds,
    }
}

// ---- Control thread -----------------------------------------------------------------------------

/// Merges the counters of all tracks into the struct of the ABI.
pub fn stats(stats: &Stats) -> KlangEngineStats {
    let Stats { audio, control } = stats;
    let mut stage_us = audio.stages.us;
    if let Some(last) = stage_us.last_mut() {
        *last = control.update_us;
    }
    KlangEngineStats {
        struct_size: size_of::<KlangEngineStats>() as u32,
        instances_live: control.instances.live,
        instances_started: control.instances.started,
        instances_culled: control.instances.culled,
        instances_cooldown: control.instances.cooldown,
        instances_rejected: control.instances.rejected,
        instances_stolen: control.instances.stolen,
        stream_underruns: audio.rings.underruns,
        stream_bytes_read: control.media.bytes_read,
        media_bytes: control.media.media_bytes,
        streams_active: audio.rings.active,
        direct_voices: audio.field.direct_voices,
        soundfield_voices: audio.field.soundfield_voices,
        soundfield_decodes: audio.field.decodes,
        stream_fill_min: audio.rings.fill_min,
        hdr_window_top_db: audio.hdr.window_top_db,
        stage_us,
        portal_paths: control.paths.portal_paths,
        reserved: 0,
    }
}

/// Control half.
#[derive(Debug)]
pub struct Live {
    supply: Supply<Recorder>,
    flags: u32,
    /// Measured when somebody first asks for stage times: that takes 2 ms.
    us_per_tick: Option<f32>,
    /// Records as of the last update, loudest first, and where they come from.
    records: Box<[KlangVoiceRecord]>,
    count: usize,
    shelf: Option<Arc<Shelf>>,
    /// A recorder has been sent.
    seated: bool,
}

impl Live {
    pub(crate) fn new(supply: Supply<Recorder>) -> Self {
        Self {
            supply,
            flags: 0,
            us_per_tick: None,
            records: Box::default(),
            count: 0,
            shelf: None,
            seated: false,
        }
    }

    /// `klang_engine_set_live_telemetry`. 0 switches everything off and gives the records back.
    pub fn configure(&mut self, flags: u32, desk: &mut Desk<'_>) -> Outcome {
        check(valid::live_flags(flags))?;
        if flags == self.flags {
            return Ok(());
        }
        let timed = flags & KLANG_LIVE_FLAG_STAGES != 0;
        let us_per_tick = if timed {
            *self
                .us_per_tick
                .get_or_insert_with(|| microseconds_per_tick() as f32)
        } else {
            0.0
        };
        let capacity = desk.config.max_virtual_voices as usize;
        let watched = flags & KLANG_LIVE_FLAG_VOICES != 0;
        let shelf = watched.then(|| {
            // The audio thread may go on filling the one it has.
            let old = self.shelf.clone();
            old.unwrap_or_else(|| Arc::new(Shelf::new(capacity)))
        });
        let recorder = Recorder {
            timed,
            us_per_tick,
            shelf: shelf.clone(),
            sample_rate: desk.config.sample_rate,
            ..Recorder::default()
        };
        desk.install(&mut self.supply, Place::Live, Box::new(recorder), None)?;
        self.seated = true;
        self.flags = flags;
        self.shelf = shelf;
        self.count = 0;
        let wanted = if watched { capacity } else { 0 };
        if self.records.len() != wanted {
            self.records = vec![KlangVoiceRecord::default(); wanted].into();
        }
        Ok(())
    }

    /// `klang_engine_get_stats`
    pub fn engine_stats(&self, desk: &Desk<'_>) -> Outcome<KlangEngineStats> {
        Ok(stats(&desk.all_stats()))
    }

    /// `klang_engine_read_voices`: the newest records, loudest first. Without
    /// `KLANG_LIVE_FLAG_VOICES` there are none.
    pub fn read_voices(&mut self, desk: &mut Desk<'_>) -> Outcome<&[KlangVoiceRecord]> {
        self.refresh(desk);
        Ok(self.records.get(..self.count).unwrap_or_default())
    }

    /// Takes over new records and adds what the audio thread does not know.
    fn refresh(&mut self, desk: &Desk<'_>) {
        let Some(count) = self
            .shelf
            .as_ref()
            .and_then(|shelf| shelf.take(&mut self.records))
        else {
            return;
        };
        self.count = count;
        let records = self.records.get_mut(..count).unwrap_or_default();
        for record in records.iter_mut() {
            if desk.slot(record.voice).is_ok() {
                let issued = desk.issued.get(slot_of(record.voice));
                record.position = issued.and_then(|voice| voice.position).unwrap_or_default();
            } else {
                // Ended since. It goes to the end, where it is cut off.
                record.state = KLANG_VOICE_STATE_ENDED;
            }
        }
        let loudness = |record: &KlangVoiceRecord| record.audibility_db + record.hdr_gain_db;
        records.sort_unstable_by(|a, b| {
            let ended = |record: &KlangVoiceRecord| record.state == KLANG_VOICE_STATE_ENDED;
            let order = ended(a).cmp(&ended(b));
            order.then(loudness(b).total_cmp(&loudness(a)))
        });
        let ended = |record: &KlangVoiceRecord| record.state == KLANG_VOICE_STATE_ENDED;
        self.count = records.partition_point(|record| !ended(record));
    }

    pub fn heap_bytes(&self) -> usize {
        let shelf = self
            .shelf
            .as_ref()
            .map_or(0, |_| size_of::<Shelf>() + size_of_val(&*self.records));
        let recorder = if self.seated {
            size_of::<Recorder>()
        } else {
            0
        };
        recorder + shelf + size_of_val(&*self.records)
    }

    pub(crate) fn update(&mut self, desk: &mut Desk<'_>) {
        self.supply.collect();
        self.refresh(desk);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defaults;
    use crate::engine_tests::{Rig, command, noise, order, sine};

    const ALL: u32 = KLANG_LIVE_FLAG_VOICES | KLANG_LIVE_FLAG_STAGES | KLANG_LIVE_FLAG_PATHS;

    fn watch(rig: &mut Rig, flags: u32) -> Outcome {
        rig.control
            .feature(|features, desk| features.live.configure(flags, desk))
    }

    fn records(rig: &mut Rig) -> Vec<KlangVoiceRecord> {
        rig.control.feature(|features, desk| {
            let records = features.live.read_voices(desk);
            records.unwrap().to_vec()
        })
    }

    fn engine_stats(rig: &mut Rig) -> KlangEngineStats {
        rig.control
            .feature(|features, desk| features.live.engine_stats(desk))
            .unwrap()
    }

    fn heap(rig: &mut Rig) -> usize {
        rig.control
            .feature(|features, _| features.live.heap_bytes())
    }

    fn spatial(x: f32) -> KlangSpatialParams {
        KlangSpatialParams {
            position: [x, 0.0, 0.0],
            ..defaults::spatial()
        }
    }

    #[test]
    fn records_name_every_voice_loudest_first() {
        let mut rig = Rig::new();
        assert_eq!(watch(&mut rig, KLANG_LIVE_FLAG_VOICES), Ok(()));
        let clip = rig.clip(&sine(440.0, 0.5, 48_000));
        let mut voices = Vec::new();
        for (index, gain) in [1.0, 0.1, 0.3, 1e-6].into_iter().enumerate() {
            let command = KlangVoiceCommand {
                gain,
                user_data: 70 + index as u64,
                bus: KLANG_BUS_MUSIC,
                ..command(clip)
            };
            voices.push(rig.control.play(&command, None).unwrap());
        }
        let far = rig.control.play(&command(clip), Some(&spatial(30.0)));
        voices.push(far.unwrap());
        rig.render(4_800);

        let seen = records(&mut rig);
        assert_eq!(seen.len(), 5);
        let loudness: Vec<f32> = seen.iter().map(|record| record.audibility_db).collect();
        assert!(loudness.is_sorted_by(|a, b| a >= b), "{loudness:?}");
        assert_eq!(seen[0].voice, voices[0]);
        assert_eq!(seen[0].user_data, 70);
        assert_eq!(seen[0].source, clip);
        assert_eq!(seen[0].bus, KLANG_BUS_MUSIC);
        assert_eq!(seen[0].source_kind, KLANG_SOURCE_CLIP);
        assert_eq!(seen[0].spatial, KLANG_SPATIAL_2D);
        assert_eq!(seen[0].hdr_gain_db, 0.0);
        assert!((seen[0].age_s - 0.1).abs() < 0.01, "{}", seen[0].age_s);
        for record in &seen {
            assert_eq!(record.state, rig.state(record.voice));
        }
        assert_eq!(seen[4].voice, voices[3]);
        assert_eq!(seen[4].state, KLANG_VOICE_STATE_VIRTUAL);

        let placed = seen.iter().find(|record| record.voice == voices[4]);
        let placed = placed.unwrap();
        assert_eq!(placed.position, [30.0, 0.0, 0.0]);
        assert!((placed.distance_m - 30.0).abs() < 1e-3);
        assert_eq!(placed.spatial, defaults::spatial().mode);

        // A paused voice stays in the list, one that has ended does not.
        let mut orders = [
            order(KLANG_VOICE_CMD_PAUSE, voices[1]),
            order(KLANG_VOICE_CMD_STOP, voices[2]),
        ];
        assert_eq!(rig.control.submit(&mut orders), (2, KlangStatus::Ok));
        rig.render(9_600);
        let seen = records(&mut rig);
        assert_eq!(seen.len(), 4);
        let paused = seen.iter().find(|record| record.voice == voices[1]);
        assert_eq!(paused.unwrap().state, KLANG_VOICE_STATE_PAUSED);
    }

    #[test]
    fn records_follow_the_audio_thread_even_if_nobody_reads() {
        let mut rig = Rig::new();
        watch(&mut rig, KLANG_LIVE_FLAG_VOICES).unwrap();
        let clip = rig.clip(&sine(440.0, 0.5, 48_000));
        rig.control.play(&command(clip), None).unwrap();
        let mut block = [0.0; 512];
        for _ in 0..40 {
            rig.renderer.render_interleaved(&mut block, 2);
        }
        rig.control.update();
        // 40 blocks of 256 frames, of which the last 8 ms may be missing.
        let age = records(&mut rig)[0].age_s;
        assert!((0.2..0.2134).contains(&age), "{age}");
    }

    #[test]
    fn stage_times_add_up_to_the_block() {
        let mut rig = Rig::new();
        let clip = rig.clip(&noise(1, 0.2, 96_000));
        for index in 0..48 {
            let place = spatial(index as f32 * 0.5 - 12.0);
            rig.control.play(&command(clip), Some(&place)).unwrap();
        }
        rig.render(4_800);
        assert_eq!(engine_stats(&mut rig).stage_us, [0.0; 8], "nobody watches");

        watch(&mut rig, KLANG_LIVE_FLAG_STAGES).unwrap();
        // The scheduler may take the thread away between the last lap and the end of a block, so
        // the best of many blocks counts.
        if crate::rt::microseconds_per_tick() == 0.0 {
            rig.render(256);
            assert_eq!(engine_stats(&mut rig).stage_us, [0.0; 8]);
            assert_eq!(rig.control.telemetry().cpu_us_last, 0.0);
            return;
        }
        let mut best = f32::INFINITY;
        for _ in 0..200 {
            rig.render(256);
            let stages = engine_stats(&mut rig).stage_us;
            let whole = rig.control.telemetry().cpu_us_last;
            let sum: f32 = stages[..7].iter().sum();
            assert!(stages.iter().all(|us| us.is_finite() && *us >= 0.0));
            // Two clocks were measured, each within a few per mille of the truth.
            assert!(sum <= whole * 1.02 + 0.2, "{sum} of {whole}");
            best = best.min((whole - sum) / whole);
        }
        assert!(best < 0.1, "{best}");
        let stages = engine_stats(&mut rig).stage_us;
        for stage in [Stage::Sources, Stage::Spatial, Stage::Buses, Stage::Master] {
            assert!(stages[stage as usize] > 0.0, "{stage:?}: {stages:?}");
        }

        watch(&mut rig, 0).unwrap();
        rig.render(256);
        assert_eq!(engine_stats(&mut rig).stage_us, [0.0; 8]);
    }

    #[test]
    fn watching_changes_no_sample() {
        let play = |flags: u32| {
            let mut rig = Rig::new();
            watch(&mut rig, flags).unwrap();
            let clip = rig.clip(&noise(3, 0.2, 9_600));
            for index in 0..12 {
                let place = spatial(index as f32 - 6.0);
                rig.control.play(&command(clip), Some(&place)).unwrap();
            }
            rig.render(9_600);
            (rig.left, rig.right)
        };
        assert!(play(0) == play(ALL));
    }

    #[test]
    fn memory_comes_with_the_first_watcher_and_goes_with_the_last() {
        let mut rig = Rig::with(|config| config.max_virtual_voices = KLANG_MAX_VIRTUAL_VOICES);
        assert_eq!(heap(&mut rig), 0);
        assert_eq!(watch(&mut rig, 0), Ok(()));
        assert_eq!(heap(&mut rig), 0);
        assert_eq!(watch(&mut rig, 1 << 9), Err(KlangStatus::InvalidArgument));

        watch(&mut rig, ALL).unwrap();
        rig.render(256);
        let used = heap(&mut rig);
        assert!((2 * 512 * 72..=131_072).contains(&used), "{used}");

        // Every combination may follow every other, in any order.
        for flags in [
            KLANG_LIVE_FLAG_STAGES,
            KLANG_LIVE_FLAG_VOICES,
            ALL,
            0,
            ALL,
            0,
        ] {
            assert_eq!(watch(&mut rig, flags), Ok(()));
            rig.render(256);
            assert_eq!(records(&mut rig).len(), 0);
        }
        assert_eq!(heap(&mut rig), size_of::<Recorder>());
    }

    #[test]
    fn both_threads_may_use_the_shelf_at_once() {
        const ROUNDS: u64 = 20_000;
        let shelf = Shelf::new(64);
        let done = AtomicU32::new(0);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for round in 1..=ROUNDS {
                    shelf.put(round % 3 == 0, |records| {
                        let count = 1 + round as usize % records.len();
                        for record in &mut records[..count] {
                            (record.voice, record.source) = (round, count as u64);
                        }
                        count
                    });
                }
                done.store(1, Ordering::Release);
            });
            let (mut out, mut last, mut taken) = ([KlangVoiceRecord::default(); 64], 0, 0);
            loop {
                let over = done.load(Ordering::Acquire) == 1;
                if let Some(count) = shelf.take(&mut out) {
                    let first = out[0];
                    assert!(first.voice > last && first.source == count as u64);
                    assert!(out[..count].iter().all(|record| *record == first));
                    last = first.voice;
                    taken += 1;
                } else if over {
                    break;
                } else {
                    core::hint::spin_loop();
                }
            }
            assert!(taken > 0);
        });
    }
}
