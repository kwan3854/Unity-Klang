//! C ABI of Unity-Klang (`include/klang.h`), built as `klang_ffi`. One module per section of the
//! header; those of v1.1 are in `exports`.
//!
//! Engines live in a fixed slot table and handles are generational tokens, so a stale handle (for
//! example after a Unity domain reload) is an error code, never a dangling pointer. The audio thread
//! takes a slot with one atomic swap and never touches the control mutex.
//!
//! A bad handle is reported before a bad pointer, a bad pointer before a bad value. Outputs are
//! zeroed first, whatever the answer.

#![allow(clippy::missing_safety_doc)] // the contract of every export is in klang.h
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod acoustics;
mod assets;
mod engine;
mod exports;
mod library;
mod mixer;
mod music;
mod slots;
mod telemetry;
#[cfg(test)]
mod tests;
mod voices;

/// The structs, constants and status codes of `klang.h`.
pub use klang_core::abi;

pub use acoustics::*;
pub use assets::*;
pub use engine::*;
pub use exports::*;
pub use library::*;
pub use mixer::*;
pub use music::*;
pub use telemetry::*;
pub use voices::*;

use klang_core::abi::{KlangEngineHandle, KlangStatus};
use klang_core::engine::Controller;

type Outcome<T = ()> = Result<T, KlangStatus>;

fn status(outcome: Outcome) -> KlangStatus {
    outcome.err().unwrap_or(KlangStatus::Ok)
}

/// [`slots::with_controller`] as a status.
fn with(engine: KlangEngineHandle, action: impl FnOnce(&mut Controller) -> Outcome) -> KlangStatus {
    status(slots::with_controller(engine, action))
}

/// Writes through an out pointer. Returns false if it is null.
///
/// # Safety
/// `out` must be null or valid for writing a `T`.
unsafe fn store<T>(out: *mut T, value: T) -> bool {
    if out.is_null() {
        return false;
    }
    // SAFETY: checked non-null; validity is the caller's contract.
    unsafe { out.write(value) };
    true
}

/// [`store`] as an outcome.
///
/// # Safety
/// Same as [`store`].
unsafe fn put<T>(out: *mut T, value: T) -> Outcome {
    // SAFETY: same contract.
    unsafe { store(out, value) }
        .then_some(())
        .ok_or(KlangStatus::NullPointer)
}

/// A required argument.
///
/// # Safety
/// `pointer` must be null or valid for reading a `T` for the duration of the call.
unsafe fn read<'a, T>(pointer: *const T) -> Outcome<&'a T> {
    // SAFETY: forwarded contract.
    unsafe { pointer.as_ref() }.ok_or(KlangStatus::NullPointer)
}

/// Length of an array argument, if it can exist in memory at all.
fn length<T>(count: u32) -> Outcome<usize> {
    let count = count as usize;
    match count.checked_mul(size_of::<T>()) {
        Some(bytes) if bytes <= isize::MAX as usize => Ok(count),
        _ => Err(KlangStatus::InvalidArgument),
    }
}

/// An array argument of at most `most` items. Null is fine if it is empty.
///
/// # Safety
/// `pointer` must be null or valid for reading `count` items for the duration of the call.
unsafe fn read_array<'a, T>(pointer: *const T, count: u32, most: u32) -> Outcome<&'a [T]> {
    if count == 0 {
        return Ok(&[]);
    }
    if pointer.is_null() {
        return Err(KlangStatus::NullPointer);
    }
    // A length nobody can mean is refused before anything is read.
    if count > most {
        return Err(KlangStatus::InvalidArgument);
    }
    let count = length::<T>(count)?;
    // SAFETY: checked non-null and not too long; validity is the caller's contract.
    Ok(unsafe { core::slice::from_raw_parts(pointer, count) })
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

/// Panics reachable from the guarded scope leave a reference to a symbol nobody defines.
#[cfg(feature = "verify-no-panic")]
struct PanicTripwire;

#[cfg(feature = "verify-no-panic")]
impl Drop for PanicTripwire {
    fn drop(&mut self) {
        unsafe extern "C" {
            fn klang_real_time_path_can_panic();
        }
        // SAFETY: never linked into a working binary.
        unsafe { klang_real_time_path_can_panic() };
    }
}

/// Marks code of a real-time thread. With `verify-no-panic` it links only if it cannot panic.
#[inline(always)]
fn real_time<R>(action: impl FnOnce() -> R) -> R {
    #[cfg(feature = "verify-no-panic")]
    let tripwire = PanicTripwire;
    let result = action();
    #[cfg(feature = "verify-no-panic")]
    core::mem::forget(tripwire);
    result
}
