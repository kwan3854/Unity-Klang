//! C ABI of Unity-Klang (`include/klang.h`), built as `klang_ffi`.
//!
//! Engines live in a fixed slot table and handles are generational tokens, so a stale handle (for
//! example after a Unity domain reload) is an error code, never a dangling pointer. The audio thread
//! takes a slot with one atomic swap and never touches the control mutex.
//!
//! Functions behind a clear capability bit check their engine and pointers, zero their outputs and
//! return `KLANG_STATUS_NOT_IMPLEMENTED`.

#![allow(clippy::missing_safety_doc)] // the contract of every export is in klang.h
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use core::cell::UnsafeCell;
use core::ffi::{c_char, c_void};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use klang_core::engine::{self, Controller, Renderer};
use klang_core::{abi::*, defaults};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Largest `frames` one render call accepts (about 22 s at 48 kHz).
const MAX_RENDER_FRAMES: u32 = 1 << 20;

struct Slot {
    /// Generation of the live engine, 0 while the slot is vacant.
    live: AtomicU32,
    /// Exclusive ownership of `renderer`.
    rendering: AtomicBool,
    renderer: UnsafeCell<Option<Renderer>>,
    control: Mutex<Control>,
}

struct Control {
    generation: u32,
    controller: Option<Controller>,
}

// SAFETY: `renderer` is accessed only while holding `rendering`; everything else is Sync.
unsafe impl Sync for Slot {}

static SLOTS: [Slot; KLANG_MAX_ENGINES as usize] = [const {
    Slot {
        live: AtomicU32::new(0),
        rendering: AtomicBool::new(false),
        renderer: UnsafeCell::new(None),
        control: Mutex::new(Control {
            generation: 0,
            controller: None,
        }),
    }
}; KLANG_MAX_ENGINES as usize];

struct RenderLease<'a>(&'a AtomicBool);

impl Drop for RenderLease<'_> {
    fn drop(&mut self) {
        self.0.store(false, SeqCst);
    }
}

impl Slot {
    /// Wait-free: one swap, no retry.
    fn try_lease(&self) -> Option<RenderLease<'_>> {
        (!self.rendering.swap(true, SeqCst)).then(|| RenderLease(&self.rendering))
    }

    /// Control thread only: waits for a render in progress, then swaps the renderer.
    fn replace_renderer(&self, renderer: Option<Renderer>) -> Option<Renderer> {
        let _lease = loop {
            match self.try_lease() {
                Some(lease) => break lease,
                None => std::thread::yield_now(),
            }
        };
        // SAFETY: the lease gives exclusive access.
        core::mem::replace(unsafe { &mut *self.renderer.get() }, renderer)
    }

    fn lock(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close(&self, control: &mut Control) -> (Option<Renderer>, Option<Controller>) {
        // The order matters: once `live` is 0 no new render can start, then wait for the last one.
        self.live.store(0, SeqCst);
        (self.replace_renderer(None), control.controller.take())
    }
}

#[inline]
fn resolve(engine: KlangEngineHandle) -> Option<(&'static Slot, u32)> {
    let slot = SLOTS.get((engine as u32 as usize).wrapping_sub(1))?;
    let generation = (engine >> 32) as u32;
    (generation != 0).then_some((slot, generation))
}

/// Runs `action` with the controller of a live engine.
fn with(
    engine: KlangEngineHandle,
    action: impl FnOnce(&mut Controller) -> KlangStatus,
) -> KlangStatus {
    let Some((slot, generation)) = resolve(engine) else {
        return KlangStatus::InvalidEngine;
    };
    let mut control = slot.lock();
    match &mut *control {
        Control {
            generation: current,
            controller: Some(controller),
        } if *current == generation => action(controller),
        _ => KlangStatus::InvalidEngine,
    }
}

/// Writes through an out pointer. Returns false if it is null.
///
/// # Safety
/// `out` must be null or valid for writing a `T`.
unsafe fn store<T>(out: *mut T, value: T) -> bool {
    if out.is_null() {
        return false;
    }
    // SAFETY: checked non-null; validity is the caller's contract.
    unsafe { out.write(value) };
    true
}

/// [`store`] as a status.
///
/// # Safety
/// Same as [`store`].
unsafe fn put<T>(out: *mut T, value: T) -> KlangStatus {
    // SAFETY: same contract.
    if unsafe { store(out, value) } {
        KlangStatus::Ok
    } else {
        KlangStatus::NullPointer
    }
}

/// Answer of a function whose capability bit is clear.
fn unavailable(engine: KlangEngineHandle, pointers_ok: bool) -> KlangStatus {
    with(engine, |_| {
        if pointers_ok {
            KlangStatus::NotImplemented
        } else {
            KlangStatus::NullPointer
        }
    })
}

/// Panics reachable from the guarded scope leave a reference to a symbol nobody defines.
#[cfg(feature = "verify-no-panic")]
struct PanicTripwire;

#[cfg(feature = "verify-no-panic")]
impl Drop for PanicTripwire {
    fn drop(&mut self) {
        unsafe extern "C" {
            fn klang_render_path_can_panic();
        }
        // SAFETY: never linked into a working binary.
        unsafe { klang_render_path_can_panic() };
    }
}

// ---- Library -----------------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn klang_abi_version() -> u32 {
    KLANG_ABI_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_capabilities() -> u64 {
    u64::from(engine::CAPABILITIES)
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_status_message(status: i32) -> *const c_char {
    match status {
        0 => c"ok",
        -1 => c"engine handle is invalid or the engine was destroyed",
        -2 => c"argument out of range",
        -3 => c"required pointer is null",
        -4 => c"voice, clip, patch, stream or track handle is stale",
        -5 => c"command ring is full",
        -6 => c"no voice slot available",
        -7 => c"capacity from the engine config is exhausted",
        -8 => c"unsupported format",
        -9 => c"struct size or ABI version does not match this library",
        -10 => c"another thread is rendering this engine",
        -11 => c"out of memory",
        -12 => c"operation is not valid in the current state",
        -13 => c"not implemented in this build, see klang_capabilities",
        _ => c"unknown status",
    }
    .as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_struct_size(index: u32) -> u32 {
    ABI_STRUCTS
        .get(index as usize)
        .map_or(0, |item| item.size as u32)
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_shutdown() {
    for slot in &SLOTS {
        let mut control = slot.lock();
        let retired = slot.close(&mut control);
        drop(control);
        drop(retired);
    }
}

// ---- Engine ------------------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_config_default(
    out_config: *mut KlangEngineConfig,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unsafe { put(out_config, engine::default_config()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_create(
    config: *const KlangEngineConfig,
    out_engine: *mut KlangEngineHandle,
) -> KlangStatus {
    // SAFETY: forwarded contracts.
    let (true, Some(config)) = (unsafe { store(out_engine, 0) }, unsafe { config.as_ref() }) else {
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
        slot.replace_renderer(Some(renderer));
        slot.live.store(control.generation, SeqCst);
        // SAFETY: checked non-null above.
        unsafe { store(out_engine, u64::from(control.generation) << 32 | index) };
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
    let retired = slot.close(&mut control);
    drop(control);
    drop(retired);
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
    #[cfg(feature = "verify-no-panic")]
    let tripwire = PanicTripwire;

    let status = if out.is_null() {
        KlangStatus::NullPointer
    } else if frames > MAX_RENDER_FRAMES || !(1..=KLANG_MAX_OUTPUT_CHANNELS).contains(&channels) {
        KlangStatus::InvalidArgument
    } else {
        // SAFETY: the caller provides frames * channels samples; the limits above rule out overflow.
        let buffer =
            unsafe { core::slice::from_raw_parts_mut(out, frames as usize * channels as usize) };
        let status = render(engine, buffer, channels as usize);
        if status != KlangStatus::Ok {
            buffer.fill(0.0);
        }
        status
    };

    #[cfg(feature = "verify-no-panic")]
    core::mem::forget(tripwire);
    status
}

#[inline]
fn render(engine: KlangEngineHandle, buffer: &mut [f32], channels: usize) -> KlangStatus {
    let Some((slot, generation)) = resolve(engine) else {
        return KlangStatus::InvalidEngine;
    };
    // Checked before the lease, so a stale caller does not disturb a new engine in the same slot...
    if slot.live.load(SeqCst) != generation {
        return KlangStatus::InvalidEngine;
    }
    let Some(_lease) = slot.try_lease() else {
        return KlangStatus::RenderBusy;
    };
    // ...and after it, because the engine may have been destroyed in between.
    if slot.live.load(SeqCst) != generation {
        return KlangStatus::InvalidEngine;
    }
    // SAFETY: the lease gives exclusive access.
    match unsafe { &mut *slot.renderer.get() } {
        Some(renderer) => {
            renderer.render_interleaved(buffer, channels);
            KlangStatus::Ok
        }
        None => KlangStatus::InvalidEngine,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_engine_update(engine: KlangEngineHandle) -> KlangStatus {
    with(engine, |control| {
        control.update();
        KlangStatus::Ok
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
pub extern "C" fn klang_engine_stop_all(engine: KlangEngineHandle, _fade_ms: f32) -> KlangStatus {
    unavailable(engine, true)
}

// ---- Assets and streams ------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_clip_create(
    engine: KlangEngineHandle,
    desc: *const KlangClipDesc,
    pcm: *const c_void,
    out_clip: *mut KlangClipId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unavailable(
        engine,
        unsafe { store(out_clip, 0) } && !desc.is_null() && !pcm.is_null(),
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_clip_destroy(engine: KlangEngineHandle, _clip: KlangClipId) -> KlangStatus {
    unavailable(engine, true)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_synth_patch_create(
    engine: KlangEngineHandle,
    desc: *const KlangSynthPatchDesc,
    out_patch: *mut KlangSynthId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unavailable(engine, unsafe { store(out_patch, 0) } && !desc.is_null())
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_synth_patch_destroy(
    engine: KlangEngineHandle,
    _patch: KlangSynthId,
) -> KlangStatus {
    unavailable(engine, true)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_pcm_stream_create(
    engine: KlangEngineHandle,
    desc: *const KlangPcmStreamDesc,
    out_stream: *mut KlangPcmStreamId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unavailable(engine, unsafe { store(out_stream, 0) } && !desc.is_null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_pcm_stream_write_f32(
    engine: KlangEngineHandle,
    _stream: KlangPcmStreamId,
    pcm: *const f32,
    _frames: u32,
    out_written: *mut u32,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unavailable(engine, unsafe { store(out_written, 0) } && !pcm.is_null())
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_pcm_stream_end(
    engine: KlangEngineHandle,
    _stream: KlangPcmStreamId,
) -> KlangStatus {
    unavailable(engine, true)
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_pcm_stream_destroy(
    engine: KlangEngineHandle,
    _stream: KlangPcmStreamId,
) -> KlangStatus {
    unavailable(engine, true)
}

// ---- Voices ------------------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_command_default(
    out_command: *mut KlangVoiceCommand,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unsafe { put(out_command, defaults::voice_command()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_spatial_params_default(
    out_params: *mut KlangSpatialParams,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unsafe { put(out_params, defaults::spatial()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_play(
    engine: KlangEngineHandle,
    command: *const KlangVoiceCommand,
    _spatial: *const KlangSpatialParams,
    out_voice: *mut KlangVoiceId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unavailable(engine, unsafe { store(out_voice, 0) } && !command.is_null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_play_modal(
    engine: KlangEngineHandle,
    command: *const KlangVoiceCommand,
    _spatial: *const KlangSpatialParams,
    trigger: *const KlangModalTrigger,
    out_voice: *mut KlangVoiceId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unavailable(
        engine,
        unsafe { store(out_voice, 0) } && !command.is_null() && !trigger.is_null(),
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_play_continuous(
    engine: KlangEngineHandle,
    command: *const KlangVoiceCommand,
    _spatial: *const KlangSpatialParams,
    params: *const KlangContinuousSynthParams,
    out_voice: *mut KlangVoiceId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unavailable(
        engine,
        unsafe { store(out_voice, 0) } && !command.is_null() && !params.is_null(),
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_strike_modal(
    engine: KlangEngineHandle,
    _voice: KlangVoiceId,
    trigger: *const KlangModalTrigger,
) -> KlangStatus {
    unavailable(engine, !trigger.is_null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_set_continuous(
    engine: KlangEngineHandle,
    _voice: KlangVoiceId,
    params: *const KlangContinuousSynthParams,
) -> KlangStatus {
    unavailable(engine, !params.is_null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_set_spatial(
    engine: KlangEngineHandle,
    voices: *const KlangVoiceId,
    params: *const KlangSpatialParams,
    count: u32,
) -> KlangStatus {
    unavailable(
        engine,
        count == 0 || (!voices.is_null() && !params.is_null()),
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_submit(
    engine: KlangEngineHandle,
    commands: *mut KlangVoiceCommand,
    count: u32,
    out_accepted: *mut u32,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unavailable(
        engine,
        unsafe { store(out_accepted, 0) } && (count == 0 || !commands.is_null()),
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_get_state(
    engine: KlangEngineHandle,
    _voice: KlangVoiceId,
    out_state: *mut KlangVoiceState,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unavailable(engine, unsafe {
        store(out_state, KlangVoiceState::default())
    })
}

// ---- Listener and acoustics --------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_set_listener(
    engine: KlangEngineHandle,
    listener: *const KlangListenerParams,
) -> KlangStatus {
    unavailable(engine, !listener.is_null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_set_acoustic_state(
    engine: KlangEngineHandle,
    _voice: KlangVoiceId,
    state: *const KlangAcousticState,
) -> KlangStatus {
    unavailable(engine, !state.is_null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_set_rolloff_curve(
    engine: KlangEngineHandle,
    _curve: u32,
    gains: *const f32,
    _count: u32,
) -> KlangStatus {
    unavailable(engine, !gains.is_null())
}

// ---- Mixer -------------------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn klang_bus_set_parent(
    engine: KlangEngineHandle,
    _bus: KlangBusId,
    _parent: KlangBusId,
) -> KlangStatus {
    unavailable(engine, true)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_bus_set_params(
    engine: KlangEngineHandle,
    _bus: KlangBusId,
    params: *const KlangBusParams,
) -> KlangStatus {
    unavailable(engine, !params.is_null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_bus_set_send(
    engine: KlangEngineHandle,
    _source: KlangBusId,
    _destination: KlangBusId,
    params: *const KlangSendParams,
) -> KlangStatus {
    unavailable(engine, !params.is_null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_dsp_params_default(
    kind: u32,
    out_params: *mut KlangDspParams,
) -> KlangStatus {
    let Some(params) = defaults::dsp(kind) else {
        return KlangStatus::InvalidArgument;
    };
    // SAFETY: forwarded contract.
    unsafe { put(out_params, params) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_bus_set_dsp(
    engine: KlangEngineHandle,
    _bus: KlangBusId,
    _slot: u32,
    params: *const KlangDspParams,
) -> KlangStatus {
    unavailable(engine, !params.is_null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_set_params(
    engine: KlangEngineHandle,
    values: *const KlangParamValue,
    count: u32,
    _ramp_ms: f32,
) -> KlangStatus {
    unavailable(engine, count == 0 || !values.is_null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_snapshot_define(
    engine: KlangEngineHandle,
    _snapshot: u32,
    values: *const KlangParamValue,
    count: u32,
) -> KlangStatus {
    unavailable(engine, count == 0 || !values.is_null())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_snapshot_apply(
    engine: KlangEngineHandle,
    _snapshot: u32,
    transition: *const KlangSnapshotTransition,
) -> KlangStatus {
    unavailable(engine, !transition.is_null())
}

// ---- Music -------------------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_music_set_clock(
    engine: KlangEngineHandle,
    desc: *const KlangMusicClockDesc,
) -> KlangStatus {
    // SAFETY: forwarded contract; null means "stop".
    let desc = unsafe { desc.as_ref() };
    with(engine, |control| control.set_clock(desc))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_music_track_create(
    engine: KlangEngineHandle,
    desc: *const KlangMusicTrackDesc,
    _markers: *const KlangMusicMarker,
    out_track: *mut KlangMusicTrackId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unavailable(engine, unsafe { store(out_track, 0) } && !desc.is_null())
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_music_track_destroy(
    engine: KlangEngineHandle,
    _track: KlangMusicTrackId,
) -> KlangStatus {
    unavailable(engine, true)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_music_transition(
    engine: KlangEngineHandle,
    transition: *const KlangMusicTransition,
) -> KlangStatus {
    unavailable(engine, !transition.is_null())
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_music_set_stem_gain(
    engine: KlangEngineHandle,
    _track: KlangMusicTrackId,
    _stem: u32,
    _gain: f32,
    _ramp_ms: f32,
    _quantize: u32,
) -> KlangStatus {
    unavailable(engine, true)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_music_get_position(
    engine: KlangEngineHandle,
    out_position: *mut KlangMusicPosition,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        unsafe { put(out_position, control.music_position()) }
    })
}

// ---- Telemetry ---------------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_get_telemetry(
    engine: KlangEngineHandle,
    out_snapshot: *mut KlangTelemetrySnapshot,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        unsafe { put(out_snapshot, control.telemetry()) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_poll_events(
    engine: KlangEngineHandle,
    out_events: *mut KlangEvent,
    capacity: u32,
    out_count: *mut u32,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    if !unsafe { store(out_count, 0) } || out_events.is_null() {
        return KlangStatus::NullPointer;
    }
    with(engine, |control| {
        // No more than the queue can hold, so the length is always in range for a slice.
        let capacity = capacity.min(KLANG_TELEMETRY_RING_CAPACITY) as usize;
        for index in 0..capacity {
            let mut event = [KlangEvent::default()];
            if control.poll_events(&mut event) == 0 {
                break;
            }
            // SAFETY: `index < capacity`, and the caller provides `capacity` entries.
            unsafe {
                out_events.add(index).write(event[0]);
                out_count.write(index as u32 + 1);
            }
        }
        KlangStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_read_meters(
    engine: KlangEngineHandle,
    out_frames: *mut KlangMeterFrame,
    capacity: u32,
    out_count: *mut u32,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    if !unsafe { store(out_count, 0) } || out_frames.is_null() {
        return KlangStatus::NullPointer;
    }
    with(engine, |control| {
        if let (Some(frame), 1..) = (control.master_meter(), capacity) {
            // SAFETY: the caller provides at least one entry.
            unsafe {
                out_frames.write(frame);
                out_count.write(1);
            }
        }
        KlangStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_read_voice_envelopes(
    engine: KlangEngineHandle,
    out_envelopes: *mut KlangVoiceEnvelope,
    _capacity: u32,
    out_count: *mut u32,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    unavailable(
        engine,
        unsafe { store(out_count, 0) } && !out_envelopes.is_null(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::fmt::Write;
    use std::process::Command;

    const HEADER: &str = include_str!("../include/klang.h");

    fn header_without_comments() -> String {
        let mut text = String::new();
        let mut rest = HEADER;
        while let Some((before, after)) = rest.split_once("/*") {
            text.push_str(before);
            rest = after.split_once("*/").unwrap().1;
        }
        text + rest
    }

    /// Compiles klang.h with the system C compiler and compares every constant, offset and size.
    #[test]
    fn header_and_rust_agree_on_layout_and_constants() {
        let mut program = String::from(
            "#include <stddef.h>\n#include <stdio.h>\n#include \"klang.h\"\nint main(void) {\n",
        );
        let mut expected = String::new();
        for (name, value) in ABI_CONSTANTS {
            writeln!(program, "printf(\"{name} %lld\\n\", (long long){name});").unwrap();
            writeln!(expected, "{name} {value}").unwrap();
        }
        for item in ABI_STRUCTS {
            let name = item.name;
            writeln!(program, "printf(\"{name} %zu\\n\", sizeof({name}));").unwrap();
            writeln!(expected, "{name} {}", item.size).unwrap();
            for field in item.fields {
                let f = field.name;
                writeln!(
                    program,
                    "printf(\"{name}.{f} %zu %zu\\n\", offsetof({name}, {f}), sizeof((({name}*)0)->{f}));"
                )
                .unwrap();
                writeln!(expected, "{name}.{f} {} {}", field.offset, field.size).unwrap();
            }
        }
        program.push_str("return 0; }\n");

        let dir = std::env::temp_dir().join(format!("klang-abi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (source, binary) = (dir.join("abi.c"), dir.join("abi"));
        std::fs::write(&source, program).unwrap();
        let include = concat!(env!("CARGO_MANIFEST_DIR"), "/include");
        let built = Command::new("cc")
            .args([
                "-std=c11", "-Wall", "-Wextra", "-Werror", "-I", include, "-o",
            ])
            .args([&binary, &source])
            .status();
        let Ok(built) = built else {
            eprintln!("skipped: no C compiler named cc");
            return;
        };
        assert!(built.success());
        let output = Command::new(&binary).output().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    }

    #[test]
    fn header_has_nothing_rust_lacks() {
        let header = header_without_comments();
        let known: Vec<&str> = ABI_CONSTANTS.iter().map(|(name, _)| *name).collect();
        for line in header.split([',', '{', '\n']) {
            if let Some((name, _)) = line.trim().split_once(" = ")
                && name.starts_with("KLANG_")
                && !name.starts_with("KLANG_STATUS_")
            {
                assert!(known.contains(&name), "{name} is missing in Rust");
            }
        }
        assert_eq!(
            header.matches("typedef struct Klang").count(),
            ABI_STRUCTS.len()
        );
        let statuses: Vec<i32> = header
            .lines()
            .filter_map(|line| line.trim().strip_prefix("KLANG_STATUS_")?.split_once(" = "))
            .filter_map(|(_, value)| value.trim_end_matches(',').parse().ok())
            .collect();
        assert_eq!(statuses, (0..14).map(|code| -code).collect::<Vec<i32>>());
        assert_eq!(KlangStatus::NotImplemented as i32, -13);
    }

    fn c_signatures() -> BTreeMap<String, String> {
        let c_type = |text: &str| {
            let base = text
                .replace("const ", "")
                .replace('*', "")
                .trim()
                .to_owned();
            let base = match base.as_str() {
                "uint32_t" => "u32",
                "uint64_t" => "u64",
                "int32_t" => "i32",
                "float" => "f32",
                "void" => "c_void",
                "char" => "c_char",
                other => other,
            }
            .to_owned();
            match (text.contains('*'), text.contains("const ")) {
                (true, true) => format!("*const {base}"),
                (true, false) => format!("*mut {base}"),
                _ => base,
            }
        };
        header_without_comments()
            .lines()
            .filter_map(|line| line.strip_prefix("KLANG_API "))
            .map(|line| {
                let (left, args) = line.trim_end_matches(");").split_once('(').unwrap();
                let (result, name) = left.rsplit_once(' ').unwrap();
                let args: Vec<String> = args
                    .split(", ")
                    .filter(|arg| *arg != "void")
                    .map(|arg| {
                        let (kind, name) = arg.rsplit_once(' ').unwrap();
                        format!("{name}: {}", c_type(kind))
                    })
                    .collect();
                let result = if result == "void" {
                    String::new()
                } else {
                    c_type(result)
                };
                (
                    name.to_owned(),
                    format!("({}) {result}", args.join(", ")).trim().to_owned(),
                )
            })
            .collect()
    }

    fn rust_signatures() -> BTreeMap<String, String> {
        // Independent of line breaks, so rustfmt may wrap signatures as it likes.
        let source = include_str!("lib.rs")
            .split("#[cfg(test)]\nmod tests")
            .next()
            .unwrap();
        let source = source.split_whitespace().collect::<Vec<_>>().join(" ");
        source
            .split("extern \"C\" fn ")
            .skip(1)
            .filter(|text| text.starts_with("klang_"))
            .map(|text| {
                let (name, rest) = text.split_once('{').unwrap().0.split_once('(').unwrap();
                let (args, result) = rest.rsplit_once(')').unwrap();
                let args: Vec<&str> = args
                    .split(',')
                    .map(|arg| arg.trim().trim_start_matches('_'))
                    .filter(|arg| !arg.is_empty())
                    .collect();
                let result = result.trim().trim_start_matches("-> ");
                (
                    name.to_owned(),
                    format!("({}) {result}", args.join(", ")).trim().to_owned(),
                )
            })
            .collect()
    }

    #[test]
    fn header_and_rust_agree_on_every_signature() {
        let (c, rust) = (c_signatures(), rust_signatures());
        assert_eq!(c, rust);
        assert_eq!(c.len(), 52);
    }

    fn new_engine() -> KlangEngineHandle {
        let mut handle = 0;
        // SAFETY: valid locals.
        let status = unsafe { klang_engine_create(&engine::default_config(), &mut handle) };
        assert_eq!(status, KlangStatus::Ok);
        handle
    }

    fn render_block(handle: KlangEngineHandle) -> (KlangStatus, [f32; 128]) {
        let mut out = [f32::NAN; 128];
        // SAFETY: 64 stereo frames.
        let status =
            unsafe { klang_engine_render_interleaved_f32(handle, out.as_mut_ptr(), 64, 2) };
        (status, out)
    }

    /// One test, because the slot table is shared by the whole process.
    #[test]
    fn handles_survive_misuse() {
        // Stale and made-up handles give silence and an error.
        let first = new_engine();
        assert_eq!(render_block(first), (KlangStatus::Ok, [0.0; 128]));
        assert_eq!(klang_engine_destroy(first), KlangStatus::Ok);
        assert_eq!(klang_engine_destroy(first), KlangStatus::InvalidEngine);
        for stale in [first, 0, 1, u64::MAX, 9 << 32 | 99] {
            assert_eq!(
                render_block(stale),
                (KlangStatus::InvalidEngine, [0.0; 128])
            );
            assert_eq!(klang_engine_update(stale), KlangStatus::InvalidEngine);
        }

        // Slot reuse does not revive the old handle.
        let second = new_engine();
        assert_ne!(first, second);
        assert_eq!(render_block(first).0, KlangStatus::InvalidEngine);

        // Null and out-of-range arguments.
        // SAFETY: null pointers are part of the contract under test.
        unsafe {
            let render = klang_engine_render_interleaved_f32;
            assert_eq!(
                render(second, core::ptr::null_mut(), 64, 2),
                KlangStatus::NullPointer
            );
            let mut sample = 0.0;
            assert_eq!(
                render(second, &mut sample, 1, 0),
                KlangStatus::InvalidArgument
            );
            assert_eq!(
                render(second, &mut sample, 1, 9),
                KlangStatus::InvalidArgument
            );
            let mut voice = 7;
            let command = defaults::voice_command();
            let none = core::ptr::null();
            assert_eq!(
                klang_voice_play(second, &command, none, &mut voice),
                KlangStatus::NotImplemented
            );
            assert_eq!(voice, 0);
            assert_eq!(
                klang_voice_play(second, core::ptr::null(), none, &mut voice),
                KlangStatus::NullPointer
            );
        }

        // The table is finite, and shutdown empties it.
        let more: Vec<_> = (1..KLANG_MAX_ENGINES).map(|_| new_engine()).collect();
        let mut extra = 7;
        // SAFETY: valid locals.
        let status = unsafe { klang_engine_create(&engine::default_config(), &mut extra) };
        assert_eq!((status, extra), (KlangStatus::CapacityExceeded, 0));
        klang_shutdown();
        assert!(
            more.iter()
                .all(|handle| render_block(*handle).0 == KlangStatus::InvalidEngine)
        );

        // Destroying while another thread renders is safe and ends in a clean error.
        for _ in 0..50 {
            let handle = new_engine();
            let audio = std::thread::spawn(move || {
                let mut blocks = 0;
                while render_block(handle).0 == KlangStatus::Ok {
                    blocks += 1;
                }
                blocks
            });
            std::thread::sleep(std::time::Duration::from_micros(200));
            assert_eq!(klang_engine_destroy(handle), KlangStatus::Ok);
            audio.join().unwrap();
        }
    }
}
