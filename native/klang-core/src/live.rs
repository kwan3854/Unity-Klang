//! Live telemetry (SPEC 04 section 9.3): stage times and one record per voice, for Klang Studio.
//!
//! **Base of v0.2: the shape is here, the feature is not.** Track G6 fills this module in.

use crate::abi::*;
use crate::hdr::Window;
use crate::parts::{Desk, MISSING, Outcome, check};
use crate::pool::Pool;
use crate::seat::{Part, Supply};
use crate::stats::{StageStats, Stats};
use crate::valid;

/// `KLANG_CAP_LIVE_TELEMETRY` once it works.
pub const CAPABILITIES: u32 = 0;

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

/// Control to audio.
#[derive(Clone, Copy, Debug)]
pub enum Message {}

/// Stopwatch and records on the audio thread. There is one while somebody watches.
#[derive(Debug, Default)]
pub struct Recorder {}

impl Part for Recorder {}

impl Recorder {
    pub fn apply(&mut self, message: &Message, _now: u64) {
        match *message {}
    }

    /// Starts the stopwatch. Once per quantum, before anything is rendered.
    pub fn start(&mut self) {}

    /// Everything since the last call belongs to `stage`. Reads a timer only with
    /// `KLANG_LIVE_FLAG_STAGES`.
    pub fn lap(&mut self, _stage: Stage) {}

    /// At the end of a block: writes the times and leaves the records for the control thread.
    pub fn record(&mut self, _pool: &Pool, _hdr: &Window, _now: u64, _stages: &mut StageStats) {}
}

/// Records of the voices of a pool, loudest first, as far as they fit. Returns how many.
pub fn voices(_pool: &Pool, _out: &mut [KlangVoiceRecord]) -> usize {
    0
}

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
}

impl Live {
    pub(crate) fn new(supply: Supply<Recorder>) -> Self {
        Self { supply }
    }

    /// `klang_engine_set_live_telemetry`. 0 switches everything off.
    pub fn configure(&mut self, flags: u32, _desk: &mut Desk<'_>) -> Outcome {
        check(valid::live_flags(flags))?;
        Err(MISSING)
    }

    /// `klang_engine_get_stats`
    pub fn engine_stats(&self, desk: &Desk<'_>) -> Outcome<KlangEngineStats> {
        if CAPABILITIES == 0 {
            return Err(MISSING);
        }
        Ok(stats(&desk.all_stats()))
    }

    /// `klang_engine_read_voices`: the newest records, loudest first.
    pub fn read_voices(&mut self, _desk: &mut Desk<'_>) -> Outcome<&[KlangVoiceRecord]> {
        Err(MISSING)
    }

    pub fn heap_bytes(&self) -> usize {
        0
    }

    pub(crate) fn update(&mut self, _desk: &mut Desk<'_>) {
        self.supply.collect();
    }
}
