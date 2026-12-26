//! Soundfield bus (SPEC 04 section 2): 3D voices encode into one Ambisonic field per bus, which is
//! turned with the head and decoded for the ears as late as possible.
//!
//! **Base of v0.2: the shape is here, the feature is not.** Track G1 fills this module in.

use crate::abi::*;
use crate::graph::Route;
use crate::parts::{Desk, MISSING, Outcome, check};
use crate::rt::{Block, Stereo};
use crate::seat::{Part, Supply};
use crate::snapshots::Params;
use crate::spatial_stage::Listener;
use crate::valid;

/// `KLANG_CAP_SOUNDFIELD | KLANG_CAP_HRTF_TABLE` once it works.
pub const CAPABILITIES: u32 = 0;

pub const CHANNELS: usize = KLANG_MAX_SOUNDFIELD_CHANNELS as usize;

/// Control to audio. Whole configurations travel as a new [`Field`].
#[derive(Clone, Copy, Debug)]
pub enum Message {}

/// Turns a field from world axes into those of the head: one matrix per degree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rotation {
    pub first: [[f32; 3]; 3],
    pub second: [[f32; 5]; 5],
}

impl Rotation {
    pub fn of(_listener: &Listener) -> Self {
        Self {
            first: [[0.0; 3]; 3],
            second: [[0.0; 5]; 5],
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
    /// The bus needs the sound itself: call [`Field::decode`].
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

/// Accumulators, decoder and choice of paths on the audio thread. There is one while the soundfield
/// is on.
#[derive(Debug, Default)]
pub struct Field {}

impl Part for Field {}

impl Field {
    pub fn apply(&mut self, message: &Message, _now: u64) {
        match *message {}
    }

    /// Adds one voice to the field of `bus`. The gains per channel run from `from` to `to`.
    /// Called by `spatial_stage.rs`.
    pub fn add(&mut self, _bus: usize, _x: &Block, _from: &[f32; CHANNELS], _to: &[f32; CHANNELS]) {
    }

    /// Decides where the field of `bus` becomes sound. Called by `mixer.rs` in the order of the
    /// graph.
    pub fn settle(&mut self, _bus: usize, _route: &Route, _params: &Params) -> Settled {
        Settled::Empty
    }

    /// Adds the sound of the field of `bus` for both ears. Called by `mixer.rs`.
    pub fn decode(&mut self, _bus: usize, _rotation: &Rotation, _out: &mut Stereo) {}

    /// Sees every real voice with a place after each choice of real voices. Called by `pool.rs`.
    pub fn rank(&mut self, _voices: impl Iterator<Item = Ranked>) {}
}

/// Control half.
#[derive(Debug)]
pub struct Soundfield {
    supply: Supply<Field>,
}

impl Soundfield {
    pub(crate) fn new(supply: Supply<Field>) -> Self {
        Self { supply }
    }

    /// `klang_engine_set_soundfield`
    pub fn configure(&mut self, config: &KlangSoundfieldConfig, _desk: &mut Desk<'_>) -> Outcome {
        valid::size_of_struct::<KlangSoundfieldConfig>(config.struct_size)?;
        check(valid::soundfield(config))?;
        Err(MISSING)
    }

    /// `klang_engine_set_hrtf_table`. `None` returns to the built-in head.
    pub fn set_table(
        &mut self,
        table: Option<(&KlangHrtfTableDesc, &[f32])>,
        _desk: &mut Desk<'_>,
    ) -> Outcome {
        if let Some((desc, coefficients)) = table {
            valid::size_of_struct::<KlangHrtfTableDesc>(desc.struct_size)?;
            check(valid::hrtf_table(desc, coefficients))?;
        }
        Err(MISSING)
    }

    /// What the decoder adds to `KlangEngineInfo.latency_frames`.
    pub fn latency_frames(&self) -> u32 {
        0
    }

    pub fn heap_bytes(&self) -> usize {
        0
    }

    pub(crate) fn update(&mut self, _desk: &mut Desk<'_>) {
        self.supply.collect();
    }
}
