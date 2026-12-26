//! HDR window (SPEC 04 section 3.4): loud sounds push quiet ones out of the way instead of clipping.
//!
//! **Base of v0.2: the shape is here, the feature is not.** Track G2 fills this module in.

use crate::abi::*;
use crate::parts::{Desk, MISSING, Outcome, check};
use crate::snapshots::Params;
use crate::valid;

/// `KLANG_CAP_HDR` once it works.
pub const CAPABILITIES: u32 = 0;

/// Control to audio.
#[derive(Clone, Copy, Debug)]
pub enum Message {}

/// The window on the audio thread. Small enough to be there all the time.
#[derive(Clone, Copy, Debug, Default)]
pub struct Window {
    /// Off until configured, and again once the window has been released.
    on: bool,
}

impl Window {
    pub fn apply(&mut self, message: &Message, _now: u64, _params: &mut Params) {
        match *message {}
    }

    /// Takes over top, size and strength from the parameter table. Once per quantum.
    pub fn follow(&mut self, _params: &Params) {}

    #[inline(always)]
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Whether voices on this bus take part.
    pub fn covers(&self, _bus: usize) -> bool {
        self.on
    }

    /// One voice of this quantum: its audibility plus its HDR level.
    pub fn observe(&mut self, _level_db: f32) {}

    /// Moves the window after all voices have been observed. Once per quantum.
    pub fn step(&mut self) {}

    /// Gain in dB for a voice of this HDR level and loudness, and the linear gain of the knee. A
    /// knee of 0 makes the voice virtual.
    pub fn gain(&self, _hdr_db: f32, _level_db: f32) -> (f32, f32) {
        (0.0, 1.0)
    }
}

/// Control half.
#[derive(Debug, Default)]
pub struct Hdr {}

impl Hdr {
    /// `klang_engine_set_hdr`
    pub fn configure(&mut self, config: &KlangHdrConfig, _desk: &mut Desk<'_>) -> Outcome {
        valid::size_of_struct::<KlangHdrConfig>(config.struct_size)?;
        check(valid::hdr(config))?;
        Err(MISSING)
    }
}
