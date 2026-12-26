//! Encoded clips and streaming. Track G3.

use crate::{Outcome, put, read, status, with};
use core::ffi::{CStr, c_char, c_void};
use klang_core::abi::*;
use klang_core::worker::Bytes;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_streaming_config_default(
    out_config: *mut KlangStreamingConfig,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    status(unsafe {
        put(
            out_config,
            KlangStreamingConfig {
                ring_frames: 1 << 14,
                ..klang_core::defaults::streaming()
            },
        )
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_set_streaming(
    engine: KlangEngineHandle,
    config: *const KlangStreamingConfig,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        let config = unsafe { read(config) }?;
        control.feature(|features, desk| features.media.configure(config, desk))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_clip_create_encoded(
    engine: KlangEngineHandle,
    desc: *const KlangEncodedClipDesc,
    data: *const c_void,
    bytes: u64,
    out_clip: *mut KlangClipId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_clip, 0) };
    with(engine, |control| {
        zeroed?;
        // SAFETY: forwarded contract.
        let desc = unsafe { read(desc) }?;
        // SAFETY: forwarded contract.
        let data = unsafe { memory(data, bytes) }?;
        let bytes = if desc.flags & KLANG_ENCODED_FLAG_BORROW != 0 {
            // SAFETY: with BORROW the ABI keeps the loan until CLIP_RELEASED.
            Bytes::Borrowed(unsafe { klang_core::worker::Borrow::new(data) })
        } else {
            Bytes::Memory(data)
        };
        let id = control.feature(|features, desk| features.media.create(desc, bytes, desk))?;
        // SAFETY: forwarded contract.
        unsafe { put(out_clip, id) }
    })
}

/// # Safety
/// `data` must be null or valid for reading `bytes` bytes for the duration of the call.
unsafe fn memory<'a>(data: *const c_void, bytes: u64) -> Outcome<&'a [u8]> {
    if data.is_null() {
        return Err(KlangStatus::NullPointer);
    }
    let length = usize::try_from(bytes).unwrap_or(usize::MAX);
    if length == 0 || length > isize::MAX as usize {
        return Err(KlangStatus::InvalidArgument);
    }
    // SAFETY: checked non-null and not too long; validity is the caller's contract.
    Ok(unsafe { core::slice::from_raw_parts(data.cast(), length) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_clip_create_file(
    engine: KlangEngineHandle,
    desc: *const KlangEncodedClipDesc,
    path: *const c_char,
    offset: u64,
    bytes: u64,
    out_clip: *mut KlangClipId,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_clip, 0) };
    with(engine, |control| {
        zeroed?;
        // SAFETY: forwarded contract.
        let desc = unsafe { read(desc) }?;
        if path.is_null() {
            return Err(KlangStatus::NullPointer);
        }
        // SAFETY: checked non-null; the caller promises a terminated string.
        let path = unsafe { CStr::from_ptr(path) }.to_str();
        let path = path.map_err(|_| KlangStatus::InvalidArgument)?;
        if path.is_empty() {
            return Err(KlangStatus::InvalidArgument);
        }
        let file = Bytes::File {
            path,
            offset,
            length: bytes,
        };
        let id = control.feature(|features, desk| features.media.create(desc, file, desk))?;
        // SAFETY: forwarded contract.
        unsafe { put(out_clip, id) }
    })
}
