//! Library.

use crate::slots::SLOTS;
use core::ffi::c_char;
use klang_core::abi::{ABI_STRUCTS, KLANG_ABI_VERSION};
use klang_core::engine;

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
        let remains = slot.close(&mut control);
        drop(control);
        drop(remains);
    }
}
