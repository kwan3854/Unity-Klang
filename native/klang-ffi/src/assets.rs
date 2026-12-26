//! Assets and streams.

use crate::slots::{Closed, feeder, with_controller};
use crate::{length, put, read, real_time, status, store, with};
use core::ffi::c_void;
use klang_core::abi::*;
use klang_core::clip::ClipData;
use klang_core::stream::StreamWriter;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_clip_create(
    engine: KlangEngineHandle,
    desc: *const KlangClipDesc,
    pcm: *const c_void,
    out_clip: *mut KlangClipId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_clip, 0) };
    // Copying and resampling a long clip takes a while, so only the hand-over happens under the
    // lock.
    let checked = with(engine, |_| zeroed);
    if checked != KlangStatus::Ok {
        return checked;
    }
    if pcm.is_null() {
        return KlangStatus::NullPointer;
    }
    // SAFETY: forwarded contracts.
    let clip = unsafe { read(desc).and_then(|desc| ClipData::build(desc, pcm)) };
    let clip = match clip {
        Ok(clip) => Box::new(clip),
        Err(status) => return status,
    };
    with(engine, |control| {
        let id = control.add_clip(clip)?;
        // SAFETY: forwarded contract.
        unsafe { put(out_clip, id) }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_clip_destroy(engine: KlangEngineHandle, clip: KlangClipId) -> KlangStatus {
    with(engine, |control| control.destroy_clip(clip))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_synth_patch_create(
    engine: KlangEngineHandle,
    desc: *const KlangSynthPatchDesc,
    out_patch: *mut KlangSynthId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_patch, 0) };
    with(engine, |control| {
        zeroed?;
        // SAFETY: forwarded contracts.
        unsafe { put(out_patch, control.create_patch(read(desc)?)?) }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_synth_patch_destroy(
    engine: KlangEngineHandle,
    patch: KlangSynthId,
) -> KlangStatus {
    with(engine, |control| control.destroy_patch(patch))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_pcm_stream_create(
    engine: KlangEngineHandle,
    desc: *const KlangPcmStreamDesc,
    out_stream: *mut KlangPcmStreamId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_stream, 0) };
    status(with_controller(engine, |control| {
        zeroed?;
        // SAFETY: forwarded contract.
        let (id, writer) = control.create_stream(unsafe { read(desc) }?)?;
        // The table has a port for every stream an engine can be configured for.
        let (port, key) = feeder(engine, id)?;
        port.open(key, writer);
        // SAFETY: forwarded contract.
        unsafe { put(out_stream, id) }
    }))
}

/// Runs `action` with the feeder end of a stream. Wait-free.
#[inline]
fn feed<R>(
    engine: KlangEngineHandle,
    stream: KlangPcmStreamId,
    action: impl FnOnce(&mut StreamWriter) -> R,
) -> Result<R, KlangStatus> {
    let (port, key) = feeder(engine, stream)?;
    port.enter(key, action).map_err(|closed| match closed {
        // The whole engine may have gone in the meantime.
        Closed::Stale => feeder(engine, stream)
            .err()
            .unwrap_or(KlangStatus::InvalidHandle),
        // A stream has one feeder.
        Closed::Busy => KlangStatus::InvalidState,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_pcm_stream_write_f32(
    engine: KlangEngineHandle,
    stream: KlangPcmStreamId,
    pcm: *const f32,
    frames: u32,
    out_written: *mut u32,
) -> KlangStatus {
    real_time(|| {
        // SAFETY: forwarded contract.
        let zeroed = unsafe { store(out_written, 0) };
        let written = feed(engine, stream, |writer| {
            if !zeroed || (pcm.is_null() && frames > 0) {
                return Err(KlangStatus::NullPointer);
            }
            if frames == 0 {
                return Ok(0);
            }
            // At most two channels, so twice the sample size bounds the length.
            let samples = length::<[f32; 2]>(frames)? * writer.channels().min(2);
            // SAFETY: the caller provides `frames` frames of the stream's channel count.
            Ok(writer.write(unsafe { core::slice::from_raw_parts(pcm, samples) }))
        });
        status(written.flatten().map(|written| {
            // SAFETY: forwarded contract; null has been refused above.
            unsafe { store(out_written, written as u32) };
        }))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_pcm_stream_end(
    engine: KlangEngineHandle,
    stream: KlangPcmStreamId,
) -> KlangStatus {
    real_time(|| status(feed(engine, stream, |writer| writer.end())))
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_pcm_stream_destroy(
    engine: KlangEngineHandle,
    stream: KlangPcmStreamId,
) -> KlangStatus {
    let writer = with_controller(engine, |control| {
        control.destroy_stream(stream)?;
        Ok(feeder(engine, stream)?.0.close())
    });
    status(writer.map(drop))
}
