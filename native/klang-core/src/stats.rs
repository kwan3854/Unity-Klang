//! Counters behind `KlangEngineStats` (SPEC 04 sections 1.2 and 9.3). Plain numbers: one group per
//! track, and each track raises only its own.
//!
//! [`AudioStats`] lives on the audio thread and reaches the control thread with every block.
//! [`ControlStats`] lives beside the controller. [`crate::live::stats`] merges the two.

/// Soundfield (G1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FieldStats {
    pub direct_voices: u32,
    pub soundfield_voices: u32,
    /// In the block so far.
    pub decodes: u32,
}

/// HDR window (G2).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HdrStats {
    pub window_top_db: f32,
}

/// Stream rings (G3).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RingStats {
    pub underruns: u64,
    pub active: u32,
    /// Emptiest active ring, 0 to 1.
    pub fill_min: f32,
}

/// Stage times (G6).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StageStats {
    /// In the order of `KlangEngineStats.stage_us`.
    pub us: [f32; 8],
}

/// Counted on the audio thread.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AudioStats {
    pub field: FieldStats,
    pub hdr: HdrStats,
    pub rings: RingStats,
    pub stages: StageStats,
}

impl AudioStats {
    /// Starts the counters that are kept per block. The engine calls it after every report.
    pub fn next_block(&mut self) {
        self.field.decodes = 0;
    }
}

/// Event instances (G2).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InstanceStats {
    pub live: u32,
    pub started: u64,
    pub culled: u64,
    pub cooldown: u64,
    /// Polyphony, group or capacity.
    pub rejected: u64,
    pub stolen: u64,
}

/// Worker and media (G3).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MediaStats {
    pub bytes_read: u64,
    /// Clips, heads and rings.
    pub media_bytes: u64,
}

/// Rooms and portals (G4).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PathStats {
    pub portal_paths: u32,
}

/// Counted on the control thread.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ControlStats {
    pub instances: InstanceStats,
    pub media: MediaStats,
    pub paths: PathStats,
    /// Time of the last `klang_engine_update` (G6).
    pub update_us: f32,
}

/// Both halves, as of the last update.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub audio: AudioStats,
    pub control: ControlStats,
}
