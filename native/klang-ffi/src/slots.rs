//! Where engines live. The control half sits behind a mutex; the renderer and the feeder ends of PCM
//! streams sit in [`Port`]s, which their threads enter without waiting.

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use klang_core::abi::{KLANG_MAX_ENGINES, KlangEngineHandle, KlangStatus};
use klang_core::engine::{Controller, MAX_PCM_STREAMS, Renderer};
use klang_core::stream::StreamWriter;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A value that belongs to one real-time thread, and can be taken away from it.
#[derive(Debug)]
pub struct Port<T> {
    /// Key of the value inside, 0 while there is none.
    key: AtomicU64,
    /// Exclusive ownership of `value`.
    leased: AtomicBool,
    value: UnsafeCell<Option<T>>,
}

// SAFETY: `value` is accessed only while holding `leased`, by one thread at a time.
unsafe impl<T: Send> Sync for Port<T> {}

/// Why a port did not open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closed {
    /// The key is not that of the value inside.
    Stale,
    /// Another thread is using the value.
    Busy,
}

struct Lease<'a>(&'a AtomicBool);

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        self.0.store(false, SeqCst);
    }
}

impl<T> Port<T> {
    pub const fn new() -> Self {
        Self {
            key: AtomicU64::new(0),
            leased: AtomicBool::new(false),
            value: UnsafeCell::new(None),
        }
    }

    /// One swap, no retry.
    #[inline]
    fn try_lease(&self) -> Option<Lease<'_>> {
        (!self.leased.swap(true, SeqCst)).then(|| Lease(&self.leased))
    }

    #[inline]
    pub fn holds(&self, key: u64) -> bool {
        self.key.load(SeqCst) == key
    }

    /// Runs `action` on the value that `key` stands for. Wait-free.
    #[inline]
    pub fn enter<R>(&self, key: u64, action: impl FnOnce(&mut T) -> R) -> Result<R, Closed> {
        // Checked before the lease, so a stale caller does not disturb the new owner...
        if !self.holds(key) {
            return Err(Closed::Stale);
        }
        let lease = self.try_lease();
        // ...and after it, because the value may have been replaced in between, or be on its way
        // out right now.
        if !self.holds(key) {
            return Err(Closed::Stale);
        }
        let _lease = lease.ok_or(Closed::Busy)?;
        // SAFETY: the lease gives exclusive access.
        match unsafe { &mut *self.value.get() } {
            Some(value) => Ok(action(value)),
            None => Err(Closed::Stale),
        }
    }

    /// Control thread only: waits for a call in progress, then swaps the value.
    fn swap(&self, value: Option<T>) -> Option<T> {
        let _lease = loop {
            match self.try_lease() {
                Some(lease) => break lease,
                None => std::thread::yield_now(),
            }
        };
        // SAFETY: the lease gives exclusive access.
        core::mem::replace(unsafe { &mut *self.value.get() }, value)
    }

    /// Control thread only. `key` must not be 0.
    pub fn open(&self, key: u64, value: T) {
        let old = self.close();
        self.swap(Some(value));
        self.key.store(key, SeqCst);
        drop(old);
    }

    /// Control thread only. The order matters: once the key is gone no new call can begin, then wait
    /// for the last one.
    pub fn close(&self) -> Option<T> {
        self.key.store(0, SeqCst);
        self.swap(None)
    }
}

#[derive(Debug)]
pub struct Control {
    pub generation: u32,
    pub controller: Option<Controller>,
}

#[derive(Debug)]
pub struct Slot {
    pub renderer: Port<Renderer>,
    /// One per stream slot of the engine.
    pub feeders: [Port<StreamWriter>; MAX_PCM_STREAMS as usize],
    control: Mutex<Control>,
}

/// Everything a dead engine leaves behind, to be freed after the lock is released.
#[derive(Debug)]
pub struct Remains {
    _renderer: Option<Renderer>,
    _feeders: Vec<StreamWriter>,
    _controller: Option<Controller>,
}

impl Slot {
    pub fn lock(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn close(&self, control: &mut Control) -> Remains {
        Remains {
            _renderer: self.renderer.close(),
            _feeders: self.feeders.iter().filter_map(Port::close).collect(),
            _controller: control.controller.take(),
        }
    }
}

pub static SLOTS: [Slot; KLANG_MAX_ENGINES as usize] = [const {
    Slot {
        renderer: Port::new(),
        feeders: [const { Port::new() }; MAX_PCM_STREAMS as usize],
        control: Mutex::new(Control {
            generation: 0,
            controller: None,
        }),
    }
}; KLANG_MAX_ENGINES as usize];

/// Slot and generation of any handle or id: `generation << 32 | slot + 1`.
#[inline]
pub fn split(id: u64) -> (usize, u32) {
    ((id as u32 as usize).wrapping_sub(1), (id >> 32) as u32)
}

#[inline]
pub fn resolve(engine: KlangEngineHandle) -> Option<(&'static Slot, u32)> {
    let (slot, generation) = split(engine);
    let slot = SLOTS.get(slot)?;
    (generation != 0).then_some((slot, generation))
}

/// The feeder port of a stream of a live engine, and the key that opens it.
#[inline]
pub fn feeder(
    engine: KlangEngineHandle,
    stream: u64,
) -> Result<(&'static Port<StreamWriter>, u64), KlangStatus> {
    let (slot, engine) = resolve(engine).ok_or(KlangStatus::InvalidEngine)?;
    let engine = u64::from(engine);
    if !slot.renderer.holds(engine) {
        return Err(KlangStatus::InvalidEngine);
    }
    let (index, stream) = split(stream);
    let port = slot.feeders.get(index).ok_or(KlangStatus::InvalidHandle)?;
    Ok((port, engine << 32 | u64::from(stream)))
}

/// Runs `action` with the controller of a live engine.
pub fn with_controller<R>(
    engine: KlangEngineHandle,
    action: impl FnOnce(&mut Controller) -> Result<R, KlangStatus>,
) -> Result<R, KlangStatus> {
    let (slot, generation) = resolve(engine).ok_or(KlangStatus::InvalidEngine)?;
    let mut control = slot.lock();
    match &mut *control {
        Control {
            generation: current,
            controller: Some(controller),
        } if *current == generation => action(controller),
        _ => Err(KlangStatus::InvalidEngine),
    }
}
