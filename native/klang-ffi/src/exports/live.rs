//! Live telemetry. Track G6.

use crate::{list, put, ready, with};
use klang_core::abi::*;

#[unsafe(no_mangle)]
pub extern "C" fn klang_engine_set_live_telemetry(
    engine: KlangEngineHandle,
    flags: u32,
) -> KlangStatus {
    with(engine, |control| {
        control.feature(|features, desk| features.live.configure(flags, desk))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_get_stats(
    engine: KlangEngineHandle,
    out_stats: *mut KlangEngineStats,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_stats, KlangEngineStats::default()) };
    with(engine, |control| {
        zeroed?;
        let stats = control.feature(|features, desk| features.live.engine_stats(desk))?;
        // SAFETY: forwarded contract.
        unsafe { put(out_stats, stats) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_read_voices(
    engine: KlangEngineHandle,
    out_records: *mut KlangVoiceRecord,
    capacity: u32,
    out_count: *mut u32,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let ready = unsafe { ready(out_records, out_count) };
    with(engine, |control| {
        ready?;
        control.feature(|features, desk| {
            let records = features.live.read_voices(desk)?;
            // SAFETY: checked non-null; validity is the caller's contract.
            unsafe { list(records.iter().copied(), out_records, capacity, out_count) }
        })
    })
}
