//! Music.

use crate::{put, read, read_array, with};
use klang_core::abi::*;
use klang_core::music_player::MARKERS;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_music_set_clock(
    engine: KlangEngineHandle,
    desc: *const KlangMusicClockDesc,
) -> KlangStatus {
    // SAFETY: forwarded contract; null means "stop".
    let desc = unsafe { desc.as_ref() };
    with(engine, |control| match control.set_clock(desc) {
        KlangStatus::Ok => Ok(()),
        error => Err(error),
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_music_track_create(
    engine: KlangEngineHandle,
    desc: *const KlangMusicTrackDesc,
    markers: *const KlangMusicMarker,
    out_track: *mut KlangMusicTrackId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_track, 0) };
    with(engine, |control| {
        zeroed?;
        // SAFETY: forwarded contracts.
        unsafe {
            let desc = read(desc)?;
            // Before anything else in the struct is believed.
            if desc.struct_size as usize != size_of::<KlangMusicTrackDesc>() {
                return Err(KlangStatus::AbiMismatch);
            }
            let markers = read_array(markers, desc.marker_count, MARKERS)?;
            put(out_track, control.create_track(desc, markers)?)
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_music_track_destroy(
    engine: KlangEngineHandle,
    track: KlangMusicTrackId,
) -> KlangStatus {
    with(engine, |control| control.destroy_track(track))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_music_transition(
    engine: KlangEngineHandle,
    transition: *const KlangMusicTransition,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        control.transition(unsafe { read(transition) }?)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_music_set_stem_gain(
    engine: KlangEngineHandle,
    track: KlangMusicTrackId,
    stem: u32,
    gain: f32,
    ramp_ms: f32,
    quantize: u32,
) -> KlangStatus {
    with(engine, |control| {
        control.set_stem_gain(track, stem, gain, ramp_ms, quantize)
    })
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
