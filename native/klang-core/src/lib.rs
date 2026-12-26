//! Real-time core of Unity-Klang: ABI types, wait-free transport, DSP kernels and the engine.
//! `docs/SPEC_01_DSP_AND_ABI.md` is the contract; section numbers in the sources refer to it.
//!
//! Everything reachable from [`engine::Renderer::render_interleaved`] is allocation-free, lock-free,
//! syscall-free and panic-free. Constructors run on the control thread and may allocate.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod abi;
pub mod defaults;
pub mod dsp;
pub mod engine;
pub mod music;
pub mod rt;
pub mod sync;

#[cfg(test)]
mod tests;
