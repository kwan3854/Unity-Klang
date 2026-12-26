//! Listener and acoustics.

use crate::{read, read_array, with};
use klang_core::abi::*;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_set_listener(
    engine: KlangEngineHandle,
    listener: *const KlangListenerParams,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        control.set_listener(unsafe { read(listener) }?)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_set_acoustic_state(
    engine: KlangEngineHandle,
    voice: KlangVoiceId,
    state: *const KlangAcousticState,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        control.set_acoustic_state(voice, unsafe { read(state) }?)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_set_rolloff_curve(
    engine: KlangEngineHandle,
    curve: u32,
    gains: *const f32,
    count: u32,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        control.set_rolloff_curve(curve, unsafe {
            read_array(gains, count, KLANG_ROLLOFF_CURVE_POINTS)
        }?)
    })
}
