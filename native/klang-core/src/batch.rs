//! Groups of eight lanes (SPEC 04 section 7.1). Recursive filters cannot run along time in SIMD, so
//! they run across voices.
//!
//! **Base of v0.2: the shape is here, the feature is not.** Track G5 fills this module in.

use crate::kernels::Kernels;
use crate::rt::QUANTUM;

pub const LANES: usize = 8;

/// One sample or one coefficient of eight voices.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C, align(32))]
pub struct Lane8(pub [f32; LANES]);

/// One quantum of eight voices, frame first.
#[derive(Clone, Copy, Debug)]
#[repr(C, align(64))]
pub struct Block8 {
    pub x: [Lane8; QUANTUM],
}

impl Default for Block8 {
    fn default() -> Self {
        Self {
            x: [Lane8::default(); QUANTUM],
        }
    }
}

/// Both SVFs and the path shelf.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C, align(64))]
pub struct FilterState8 {
    pub lp: [Lane8; 2],
    pub hp: [Lane8; 2],
    pub shelf: Lane8,
    /// Low-pass and high-pass, each with its change per sample.
    pub g: [Lane8; 2],
    pub g_step: [Lane8; 2],
    pub shelf_a: Lane8,
    pub shelf_g: Lane8,
    pub shelf_r: Lane8,
}

/// Eight real voices. Unused lanes hold zeros and a zero state.
#[derive(Clone, Copy, Debug, Default)]
pub struct Group {
    pub block: Block8,
    pub filters: FilterState8,
    /// Slot of the voice in each lane.
    pub voice: [u16; LANES],
    /// Bit per lane in use.
    pub live: u8,
}

const _: () = assert!(size_of::<Block8>() == 2_048);

impl Group {
    /// Runs both filters and the shelf over the block.
    pub fn filters(&mut self, _kernels: &Kernels) {}
}
