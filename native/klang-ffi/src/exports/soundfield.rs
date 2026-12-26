//! Soundfield and custom heads. Track G1.

use crate::{put, read, read_array, status, with};
use klang_core::abi::*;

/// Ears, channels and taps of the largest table.
const COEFFICIENTS: u32 = 2 * KLANG_MAX_SOUNDFIELD_CHANNELS * KLANG_MAX_HRTF_TAPS;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_soundfield_config_default(
    out_config: *mut KlangSoundfieldConfig,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_config, KlangSoundfieldConfig::default()) };
    status(zeroed.and(Err(KlangStatus::NotImplemented)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_set_soundfield(
    engine: KlangEngineHandle,
    config: *const KlangSoundfieldConfig,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        let config = unsafe { read(config) }?;
        control.feature(|features, desk| features.field.configure(config, desk))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_set_hrtf_table(
    engine: KlangEngineHandle,
    desc: *const KlangHrtfTableDesc,
    coefficients: *const f32,
    count: u32,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract; null means the built-in head.
        let table = match unsafe { desc.as_ref() } {
            // SAFETY: forwarded contract.
            Some(desc) => Some((desc, unsafe {
                read_array(coefficients, count, COEFFICIENTS)
            }?)),
            None => None,
        };
        control.feature(|features, desk| features.field.set_table(table, desk))
    })
}
