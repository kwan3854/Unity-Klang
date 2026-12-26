//! Rooms and portals. Track G4.

use crate::{list, read_array, ready, with};
use klang_core::abi::*;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_portal_update(
    engine: KlangEngineHandle,
    portals: *const KlangPortalDesc,
    count: u32,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        let portals = unsafe { read_array(portals, count, KLANG_MAX_PORTALS) }?;
        control.feature(|features, desk| features.paths.update_portals(portals, desk))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_portal_set_openness(
    engine: KlangEngineHandle,
    portals: *const u32,
    openness: *const f32,
    count: u32,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        let portals = unsafe { read_array(portals, count, KLANG_MAX_PORTALS) }?;
        // SAFETY: forwarded contract.
        let openness = unsafe { read_array(openness, count, KLANG_MAX_PORTALS) }?;
        control.feature(|features, desk| features.paths.set_openness(portals, openness, desk))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_set_room(
    engine: KlangEngineHandle,
    voices: *const KlangVoiceId,
    rooms: *const u32,
    count: u32,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        let voices = unsafe { read_array(voices, count, KLANG_MAX_VIRTUAL_VOICES) }?;
        // SAFETY: forwarded contract.
        let rooms = unsafe { read_array(rooms, count, KLANG_MAX_VIRTUAL_VOICES) }?;
        control.feature(|features, desk| features.paths.set_voice_rooms(voices, rooms, desk))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_listener_set_room(engine: KlangEngineHandle, room: u32) -> KlangStatus {
    with(engine, |control| {
        control.feature(|features, desk| features.paths.set_listener_room(room, desk))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_voice_get_paths(
    engine: KlangEngineHandle,
    voice: KlangVoiceId,
    out_paths: *mut KlangPathInfo,
    capacity: u32,
    out_count: *mut u32,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let ready = unsafe { ready(out_paths, out_count) };
    with(engine, |control| {
        ready?;
        control.feature(|features, desk| {
            let paths = features.paths.paths_of(voice, desk)?;
            // SAFETY: checked non-null; validity is the caller's contract.
            unsafe { list(paths.iter().copied(), out_paths, capacity, out_count) }
        })
    })
}
