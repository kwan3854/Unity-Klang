//! Voices.

use crate::{length, put, read, read_array, status, with};
use klang_core::abi::*;
use klang_core::defaults;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_command_default(
    out_command: *mut KlangVoiceCommand,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    status(unsafe { put(out_command, defaults::voice_command()) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_spatial_params_default(
    out_params: *mut KlangSpatialParams,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    status(unsafe { put(out_params, defaults::spatial()) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_play(
    engine: KlangEngineHandle,
    command: *const KlangVoiceCommand,
    spatial: *const KlangSpatialParams,
    out_voice: *mut KlangVoiceId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_voice, 0) };
    with(engine, |control| {
        zeroed?;
        // SAFETY: forwarded contracts.
        unsafe { put(out_voice, control.play(read(command)?, spatial.as_ref())?) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_play_modal(
    engine: KlangEngineHandle,
    command: *const KlangVoiceCommand,
    spatial: *const KlangSpatialParams,
    trigger: *const KlangModalTrigger,
    out_voice: *mut KlangVoiceId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_voice, 0) };
    with(engine, |control| {
        zeroed?;
        // SAFETY: forwarded contracts.
        unsafe {
            let (command, trigger) = (read(command)?, read(trigger)?);
            put(
                out_voice,
                control.play_modal(command, spatial.as_ref(), trigger)?,
            )
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_play_continuous(
    engine: KlangEngineHandle,
    command: *const KlangVoiceCommand,
    spatial: *const KlangSpatialParams,
    params: *const KlangContinuousSynthParams,
    out_voice: *mut KlangVoiceId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_voice, 0) };
    with(engine, |control| {
        zeroed?;
        // SAFETY: forwarded contracts.
        unsafe {
            let (command, params) = (read(command)?, read(params)?);
            put(
                out_voice,
                control.play_continuous(command, spatial.as_ref(), params)?,
            )
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_strike_modal(
    engine: KlangEngineHandle,
    voice: KlangVoiceId,
    trigger: *const KlangModalTrigger,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        control.strike(voice, unsafe { read(trigger) }?)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_set_continuous(
    engine: KlangEngineHandle,
    voice: KlangVoiceId,
    params: *const KlangContinuousSynthParams,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        control.set_continuous(voice, unsafe { read(params) }?)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_set_spatial(
    engine: KlangEngineHandle,
    voices: *const KlangVoiceId,
    params: *const KlangSpatialParams,
    count: u32,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contracts.
        let (voices, params) = unsafe {
            (
                read_array(voices, count, u32::MAX)?,
                read_array(params, count, u32::MAX)?,
            )
        };
        // One bad emitter does not hold up the others.
        let mut result = Ok(());
        for (voice, params) in voices.iter().zip(params) {
            result = result.and(control.set_spatial(*voice, params));
        }
        result
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_submit(
    engine: KlangEngineHandle,
    commands: *mut KlangVoiceCommand,
    count: u32,
    out_accepted: *mut u32,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_accepted, 0) };
    with(engine, |control| {
        zeroed?;
        if count == 0 {
            return Ok(());
        }
        if commands.is_null() {
            return Err(KlangStatus::NullPointer);
        }
        let count = length::<KlangVoiceCommand>(count)?;
        // SAFETY: checked non-null and not too long; validity is the caller's contract.
        let commands = unsafe { core::slice::from_raw_parts_mut(commands, count) };
        let (accepted, answer) = control.submit(commands);
        // SAFETY: forwarded contract.
        unsafe { put(out_accepted, accepted as u32)? };
        match answer {
            KlangStatus::Ok => Ok(()),
            refusal => Err(refusal),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_get_state(
    engine: KlangEngineHandle,
    voice: KlangVoiceId,
    out_state: *mut KlangVoiceState,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_state, KlangVoiceState::default()) };
    with(engine, |control| {
        zeroed?;
        // SAFETY: forwarded contract.
        unsafe { put(out_state, control.voice_state(voice)?) }
    })
}
