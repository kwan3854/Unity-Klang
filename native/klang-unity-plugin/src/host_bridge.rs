//! The slot that connects Unity's mixer thread to one Klang engine.
//!
//! One atomic word holds the binding generation, its phase and the number of audio threads inside:
//!
//! ```text
//! bits 63..18 generation   bits 17..16 phase   bits 15..0 readers
//!
//! EMPTY --bind--> WRITING --publish--> OPEN --unbind--> CLOSING --readers == 0--> EMPTY
//! ```
//!
//! An audio thread enters with a single `fetch_add` that both counts it in and tells it the phase,
//! so there is no window between "is it bound?" and "I am using it". It calls the engine only if it
//! saw `OPEN`. `unbind` leaves `OPEN` first and then waits for the count to reach zero, so when it
//! returns no audio thread is inside the engine or can enter it again, and the caller may free the
//! engine.
//!
//! The audio side never loops, locks or allocates. All waiting happens on the control side.

use core::ffi::c_void;
use core::mem::transmute;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Writes `frames * channels` interleaved samples to `out` and returns 0. Any other result, such as
/// a `KlangStatus` error, makes the bridge ignore the buffer.
///
/// The signature is that of `klang_engine_render_interleaved_f32`, so the engine binds without an
/// adapter: `user_data` is a `KlangEngineHandle`, or a pointer cast to `uint64_t`.
pub type KlangUnityRenderFn =
    unsafe extern "C" fn(user_data: u64, out: *mut f32, frames: u32, channels: u32) -> i32;

/// Returned by `bind` when nothing was bound.
pub const INVALID_TOKEN: u64 = 0;

#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnbindResult {
    /// The callback is detached and no longer running. The engine may be freed.
    Detached = 0,
    /// The token was already unbound or replaced. The engine may be freed.
    StaleToken = 1,
    /// The callback is detached but one call has not returned yet. The engine must NOT be freed;
    /// call again.
    StillRendering = -1,
}

const NO_CALLER: u64 = 0;

const READER: u64 = 1;
const READERS: u64 = 0xFFFF;
const PHASE_ONE: u64 = 1 << 16;
const PHASE: u64 = 0b11 << 16;
const EMPTY: u64 = 0;
const WRITING: u64 = PHASE_ONE;
const OPEN: u64 = 2 * PHASE_ONE;
const CLOSING: u64 = 3 * PHASE_ONE;
const GENERATION_SHIFT: u32 = 18;

const fn generation(control: u64) -> u64 {
    control >> GENERATION_SHIFT
}

#[derive(Debug)]
pub struct HostBridge {
    control: AtomicU64,
    // Everything below is written by `bind` only in WRITING, and used by audio threads only after
    // they entered in OPEN, so the two never overlap.
    render_fn: AtomicPtr<c_void>,
    user_data: AtomicU64,
    // An engine has exactly one audio thread and must advance once per mixer tick, however many
    // mixer groups host the effect. `rendering` makes one caller at a time the owner of the two
    // fields after it.
    rendering: AtomicBool,
    last_caller: AtomicU64,
    last_tick: AtomicU64,
    // How evenly the mixer calls: nanoseconds since `epoch`, 0 for never. `bind` sets the epoch.
    epoch: OnceLock<Instant>,
    last_start: AtomicU64,
    longest_gap: AtomicU64,
}

impl HostBridge {
    pub const fn new() -> Self {
        Self {
            control: AtomicU64::new(EMPTY),
            render_fn: AtomicPtr::new(null_mut()),
            user_data: AtomicU64::new(0),
            rendering: AtomicBool::new(false),
            last_caller: AtomicU64::new(NO_CALLER),
            last_tick: AtomicU64::new(0),
            epoch: OnceLock::new(),
            last_start: AtomicU64::new(0),
            longest_gap: AtomicU64::new(0),
        }
    }

    /// Longest time between the starts of two mixer ticks that rendered the engine, since the last
    /// call or the last `bind`. A steady mixer gives one buffer period; more than the queue of the
    /// device can bridge is a dropout. Zero before the second tick. A paused mixer counts as a gap.
    pub fn take_longest_gap(&self) -> Duration {
        Duration::from_nanos(self.longest_gap.swap(0, Ordering::Relaxed))
    }

    /// Audio thread, at the start of a tick. Reads the clock, which is no system call.
    fn note_start(&self) {
        let Some(epoch) = self.epoch.get() else {
            return;
        };
        let now = (epoch.elapsed().as_nanos() as u64).max(1);
        let last = self.last_start.swap(now, Ordering::Relaxed);
        if last != 0 {
            self.longest_gap
                .fetch_max(now.saturating_sub(last), Ordering::Relaxed);
        }
    }

    /// Makes `render_fn` the callback and returns its token, replacing any earlier binding.
    ///
    /// Replacing lets a C# domain reload that lost its token recover. The old callback has returned
    /// for the last time before the new one is published; if it does not return within `timeout`,
    /// nothing is bound and the result is [`INVALID_TOKEN`].
    ///
    /// # Safety
    /// `render_fn` must stay callable with `user_data` on any thread until [`unbind`](Self::unbind)
    /// for the returned token, or a later `bind`, has returned. Neither may be called from inside
    /// `render_fn`.
    pub unsafe fn bind(
        &self,
        render_fn: KlangUnityRenderFn,
        user_data: u64,
        timeout: Duration,
    ) -> u64 {
        let mut wait = Wait::new(timeout);
        loop {
            let control = self.control.load(Ordering::Acquire);
            match control & PHASE {
                EMPTY => {
                    let token = generation(control) + 1;
                    let claimed = (token << GENERATION_SHIFT) | WRITING | (control & READERS);
                    if self.swap(control, claimed) {
                        self.render_fn
                            .store(render_fn as *mut c_void, Ordering::Relaxed);
                        self.user_data.store(user_data, Ordering::Relaxed);
                        self.last_caller.store(NO_CALLER, Ordering::Relaxed);
                        self.epoch.get_or_init(Instant::now);
                        self.last_start.store(0, Ordering::Relaxed);
                        self.longest_gap.store(0, Ordering::Relaxed);
                        self.control.fetch_add(OPEN - WRITING, Ordering::Release);
                        return token;
                    }
                }
                OPEN => {
                    self.swap(control, control + (CLOSING - OPEN));
                }
                _ => {
                    if !self.try_finish_closing(control) && !wait.pause() {
                        return INVALID_TOKEN;
                    }
                }
            }
        }
    }

    /// Detaches the binding and waits up to `timeout` for a running callback to return.
    pub fn unbind(&self, token: u64, timeout: Duration) -> UnbindResult {
        let mut wait = Wait::new(timeout);
        let mut found = false;
        loop {
            let control = self.control.load(Ordering::Acquire);
            // The generation only moves on after the old binding has drained, so a mismatch is safe
            // to report.
            if generation(control) != token || control & PHASE == EMPTY {
                return if found {
                    UnbindResult::Detached
                } else {
                    UnbindResult::StaleToken
                };
            }
            if control & PHASE == OPEN {
                found |= self.swap(control, control + (CLOSING - OPEN));
            } else {
                found = true;
                if !self.try_finish_closing(control) && !wait.pause() {
                    return UnbindResult::StillRendering;
                }
            }
        }
    }

    /// Audio thread. Fills `out` with interleaved Klang samples, or returns `false` when Klang has
    /// nothing for this caller: unbound, already rendered by another caller in this `tick`, or the
    /// engine failed.
    ///
    /// `caller` is a non-zero id of the effect instance. It may render several spans in one tick.
    pub fn render(&self, caller: u64, tick: u64, out: &mut [f32], channels: u32) -> bool {
        let control = self.control.fetch_add(READER, Ordering::Acquire);
        let _reader = OnDrop(|| {
            self.control.fetch_sub(READER, Ordering::Release);
        });
        if control & PHASE != OPEN || self.rendering.swap(true, Ordering::Acquire) {
            return false;
        }
        let _rendering = OnDrop(|| self.rendering.store(false, Ordering::Release));

        let last_caller = self.last_caller.load(Ordering::Relaxed);
        let taken = last_caller != NO_CALLER
            && last_caller != caller
            && self.last_tick.load(Ordering::Relaxed) == tick;
        let render_fn = self.render_fn.load(Ordering::Relaxed);
        if taken || render_fn.is_null() || channels == 0 {
            return false;
        }
        // A block may be rendered in several spans of one tick.
        let same_tick = self.last_tick.swap(tick, Ordering::Relaxed) == tick;
        if last_caller == NO_CALLER || !same_tick {
            self.note_start();
        }
        self.last_caller.store(caller, Ordering::Relaxed);

        let frames = out.len() as u32 / channels;
        // SAFETY: the pointer was stored by `bind` from a `KlangUnityRenderFn`. This thread was
        // counted in while the slot was OPEN, so `bind`'s contract keeps the callback and its user
        // data alive until it leaves.
        unsafe {
            let render_fn = transmute::<*mut c_void, KlangUnityRenderFn>(render_fn);
            render_fn(
                self.user_data.load(Ordering::Relaxed),
                out.as_mut_ptr(),
                frames,
                channels,
            ) == 0
        }
    }

    fn swap(&self, from: u64, to: u64) -> bool {
        self.control
            .compare_exchange(from, to, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    }

    fn try_finish_closing(&self, control: u64) -> bool {
        control & PHASE == CLOSING
            && control & READERS == 0
            && self.swap(control, control - CLOSING)
    }
}

impl Default for HostBridge {
    fn default() -> Self {
        Self::new()
    }
}

struct OnDrop<F: Fn()>(F);

impl<F: Fn()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// Control-thread back-off: spin through a short render, then sleep, then give up.
struct Wait {
    started: Instant,
    timeout: Duration,
    spins: u32,
}

impl Wait {
    fn new(timeout: Duration) -> Self {
        Self {
            started: Instant::now(),
            timeout,
            spins: 0,
        }
    }

    /// Returns `false` once the timeout has passed.
    fn pause(&mut self) -> bool {
        self.spins += 1;
        if self.spins < 128 {
            core::hint::spin_loop();
        } else {
            std::thread::sleep(Duration::from_micros(50));
        }
        self.started.elapsed() < self.timeout
    }
}
