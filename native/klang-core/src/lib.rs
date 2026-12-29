//! Real-time core of Unity-Klang: ABI types, wait-free transport, DSP kernels and the engine.
//! `docs/SPEC_01_DSP_AND_ABI.md` is the contract; section numbers in the sources refer to it.
//!
//! Everything reachable from [`engine::Renderer::render_interleaved`] is allocation-free, lock-free,
//! syscall-free and panic-free. Constructors run on the control thread and may allocate.
//!
//! The audio reader and the installation protocol are internal.
//! ```compile_fail
//! use klang_core::stream::StreamFeed;
//! ```
//! ```compile_fail
//! use klang_core::store::shelf;
//! ```
//! ```compile_fail
//! use klang_core::seat::seat;
//! ```

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
#![no_std]

#[cfg_attr(not(test), macro_use)]
extern crate alloc;
#[cfg(test)]
#[macro_use]
extern crate std;

// Cargo may unify num-traits with a std-enabled host tool. In that case the
// inherent float methods take precedence over the no_std libm extension.
macro_rules! float_math {
    () => {
        #[allow(unused_imports)]
        use num_traits::Float as _;
    };
}

pub mod abi;
pub mod batch;
pub mod clip;
pub mod colour;
pub mod control;
pub mod defaults;
pub mod delay;
mod device;
pub mod dsp;
pub mod dynamics;
pub mod encoded;
pub mod engine;
pub mod eq;
pub mod events;
pub mod field;
pub mod graph;
pub mod hdr;
pub mod instances;
pub mod kernels;
pub mod lane;
pub mod live;
pub mod master;
pub mod mixer;
pub mod modulation;
pub mod music;
pub mod music_player;
pub mod parts;
pub mod paths;
pub mod pool;
pub mod resample;
pub mod reverb;
pub mod rt;
mod seat;
pub mod snapshots;
pub mod source;
pub mod spatial_stage;
pub mod stats;
mod store;
pub mod stream;
pub mod sync;
mod tier;
pub use abi::KlangCapabilityTier;
mod valid;
pub mod voice;
pub mod worker;

#[cfg(test)]
mod engine_tests;
#[cfg(test)]
mod music_tests;
#[cfg(test)]
mod rack_tests;
#[cfg(test)]
mod tests;
