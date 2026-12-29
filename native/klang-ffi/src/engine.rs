//! Engine.

use crate::slots::{Closed, SLOTS, resolve};
use crate::{put, read, real_time, status, store, with};
use klang_core::abi::*;
use klang_core::engine;

/// Largest `frames` one render call accepts (about 22 s at 48 kHz).
const MAX_RENDER_FRAMES: u32 = 1 << 20;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_config_default(
    out_config: *mut KlangEngineConfig,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    status(unsafe { put(out_config, engine::default_config()) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_create(
    config: *const KlangEngineConfig,
    out_engine: *mut KlangEngineHandle,
) -> KlangStatus {
    // SAFETY: forwarded contracts.
    let (Ok(()), Ok(config)) = (unsafe { put(out_engine, 0) }, unsafe { read(config) }) else {
        return KlangStatus::NullPointer;
    };
    let (controller, renderer) = match engine::create(config) {
        Ok(halves) => halves,
        Err(status) => return status,
    };
    for (index, slot) in (1u64..).zip(&SLOTS) {
        let mut control = slot.lock();
        if control.controller.is_some() {
            continue;
        }
        control.generation = control.generation.wrapping_add(1).max(1);
        control.controller = Some(controller);
        let generation = u64::from(control.generation);
        slot.renderer.open(generation, renderer);
        // SAFETY: checked non-null above.
        unsafe { store(out_engine, generation << 32 | index) };
        return KlangStatus::Ok;
    }
    KlangStatus::CapacityExceeded
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_engine_destroy(engine: KlangEngineHandle) -> KlangStatus {
    let Some((slot, generation)) = resolve(engine) else {
        return KlangStatus::InvalidEngine;
    };
    let mut control = slot.lock();
    if control.generation != generation || control.controller.is_none() {
        return KlangStatus::InvalidEngine;
    }
    let remains = slot.close(&mut control);
    drop(control);
    drop(remains);
    KlangStatus::Ok
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_get_info(
    engine: KlangEngineHandle,
    out_info: *mut KlangEngineInfo,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        unsafe { put(out_info, control.info()) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_render_interleaved_f32(
    engine: KlangEngineHandle,
    out: *mut f32,
    frames: u32,
    channels: u32,
) -> KlangStatus {
    if out.is_null() {
        return KlangStatus::NullPointer;
    }
    if !out.is_aligned()
        || frames > MAX_RENDER_FRAMES
        || !(1..=KLANG_MAX_OUTPUT_CHANNELS).contains(&channels)
    {
        return KlangStatus::InvalidArgument;
    }
    // SAFETY: the caller provides frames * channels samples; the limits above rule out overflow.
    let buffer =
        unsafe { core::slice::from_raw_parts_mut(out, frames as usize * channels as usize) };
    real_time(|| render(engine, buffer, channels as usize))
}

/// [`klang_engine_render_interleaved_f32`] for Rust callers such as the Unity audio plugin, with the
/// same guarantees. Fills the first `frames * channels` samples of `out`. If it cannot, it fills all
/// of `out` with silence and returns false.
pub fn render_by_handle(handle: u64, out: &mut [f32], frames: usize, channels: usize) -> bool {
    real_time(|| {
        let valid = frames <= MAX_RENDER_FRAMES as usize
            && (1..=KLANG_MAX_OUTPUT_CHANNELS as usize).contains(&channels);
        let samples = if valid { frames * channels } else { usize::MAX };
        match out.get_mut(..samples) {
            Some(buffer) => render(handle, buffer, channels) == KlangStatus::Ok,
            None => {
                out.fill(0.0);
                false
            }
        }
    })
}

/// Fills `buffer` with audio, or with silence if it returns an error.
#[inline]
fn render(engine: KlangEngineHandle, buffer: &mut [f32], channels: usize) -> KlangStatus {
    let error = match resolve(engine) {
        Some((slot, generation)) => {
            let done = slot.renderer.enter(u64::from(generation), |renderer| {
                renderer.render_interleaved(buffer, channels);
            });
            match done {
                Ok(()) => return KlangStatus::Ok,
                Err(Closed::Busy) => KlangStatus::RenderBusy,
                Err(Closed::Stale) => KlangStatus::InvalidEngine,
            }
        }
        None => KlangStatus::InvalidEngine,
    };
    buffer.fill(0.0);
    error
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_engine_update(engine: KlangEngineHandle) -> KlangStatus {
    with(engine, |control| {
        control.update();
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_get_sample_clock(
    engine: KlangEngineHandle,
    out_sample: *mut u64,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        unsafe { put(out_sample, control.sample_clock()) }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_engine_set_output_rate(
    engine: KlangEngineHandle,
    sample_rate: u32,
) -> KlangStatus {
    with(engine, |control| {
        let (slot, generation) = resolve(engine).ok_or(KlangStatus::InvalidEngine)?;
        match slot.renderer.enter(u64::from(generation), |renderer| {
            control.set_output_rate(renderer, sample_rate)
        }) {
            Ok(result) => result,
            Err(Closed::Busy) => Err(KlangStatus::RenderBusy),
            Err(Closed::Stale) => Err(KlangStatus::InvalidEngine),
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_engine_set_tier(engine: KlangEngineHandle, tier: u32) -> KlangStatus {
    with(engine, |control| {
        control.set_tier(KlangCapabilityTier::try_from(tier)?)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_engine_stop_all(engine: KlangEngineHandle, fade_ms: f32) -> KlangStatus {
    with(engine, |control| control.stop_all(fade_ms))
}
