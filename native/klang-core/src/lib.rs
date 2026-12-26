//! Real-time core of Unity-Klang: ABI types, wait-free transport, DSP kernels and the engine.
//! `docs/SPEC_01_DSP_AND_ABI.md` is the contract; section numbers in the sources refer to it.
//!
//! Everything reachable from [`engine::Renderer::render_interleaved`] is allocation-free, lock-free,
//! syscall-free and panic-free. Constructors run on the control thread and may allocate.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod abi;
pub mod clip;
pub mod colour;
pub mod control;
pub mod defaults;
pub mod delay;
pub mod dsp;
pub mod dynamics;
pub mod engine;
pub mod eq;
pub mod events;
pub mod graph;
pub mod lane;
pub mod master;
pub mod mixer;
pub mod music;
pub mod music_player;
pub mod pool;
pub mod resample;
pub mod reverb;
pub mod rt;
pub mod snapshots;
pub mod source;
pub mod spatial_stage;
pub mod store;
pub mod stream;
pub mod sync;
mod valid;
pub mod voice;

#[cfg(test)]
mod engine_tests;
#[cfg(test)]
mod music_tests;
#[cfg(test)]
mod rack_tests;
#[cfg(test)]
mod tests;
