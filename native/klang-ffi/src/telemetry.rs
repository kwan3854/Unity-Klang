//! Telemetry.

use crate::{Outcome, put, with};
use klang_core::abi::*;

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

/// Copies up to `capacity` items out and reports how many.
///
/// # Safety
/// `out` must be valid for writing `capacity` items, and `out_count` for writing one number.
unsafe fn list<T>(
    items: impl Iterator<Item = T>,
    out: *mut T,
    capacity: u32,
    out_count: *mut u32,
) -> Outcome {
    let mut count = 0;
    for item in items.take(capacity as usize) {
        // SAFETY: `count < capacity`.
        unsafe { out.add(count as usize).write(item) };
        count += 1;
    }
    // SAFETY: forwarded contract.
    unsafe { put(out_count, count) }
}

/// The two outputs of a list, the count zeroed.
///
/// # Safety
/// `out_count` must be null or valid for writing.
unsafe fn ready<T>(out: *mut T, out_count: *mut u32) -> Outcome {
    // SAFETY: forwarded contract.
    unsafe { put(out_count, 0) }?;
    if out.is_null() {
        return Err(KlangStatus::NullPointer);
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_poll_events(
    engine: KlangEngineHandle,
    out_events: *mut KlangEvent,
    capacity: u32,
    out_count: *mut u32,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let ready = unsafe { ready(out_events, out_count) };
    with(engine, |control| {
        ready?;
        let events = core::iter::from_fn(|| {
            let mut event = [KlangEvent::default()];
            (control.poll_events(&mut event) == 1).then_some(event[0])
        });
        // SAFETY: checked non-null; validity is the caller's contract.
        unsafe { list(events, out_events, capacity, out_count) }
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
    let ready = unsafe { ready(out_frames, out_count) };
    with(engine, |control| {
        ready?;
        // SAFETY: checked non-null; validity is the caller's contract.
        unsafe { list(control.meters().copied(), out_frames, capacity, out_count) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_read_voice_envelopes(
    engine: KlangEngineHandle,
    out_envelopes: *mut KlangVoiceEnvelope,
    capacity: u32,
    out_count: *mut u32,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let ready = unsafe { ready(out_envelopes, out_count) };
    with(engine, |control| {
        ready?;
        let envelopes = control.envelopes().copied();
        // SAFETY: checked non-null; validity is the caller's contract.
        unsafe { list(envelopes, out_envelopes, capacity, out_count) }
    })
}
