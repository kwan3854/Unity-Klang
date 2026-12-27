//! Memory of the v1.1 features: built by the control thread, owned by the audio thread while in use.
//!
//! A [`Seat`] is empty until its feature is used for the first time, so a feature that is off costs
//! one null check and no memory. The control thread fills a [`Supply`] and sends the number of the
//! cell through the command ring, which puts the change in order with every other command. The audio
//! thread swaps the block in and leaves the old one in the same cell for the control thread to free.

use alloc::boxed::Box;
use alloc::sync::{Arc, Weak};
use core::cell::UnsafeCell;
use core::sync::atomic::AtomicU64;
use core::sync::atomic::{AtomicBool, Ordering};

/// Changes that may be on their way at once.
const CELLS: usize = 4;

/// A block that lives in a [`Seat`].
pub trait Part: Send + Sized {
    /// Takes over from `old`. Returns it if it can go at once. A part that crossfades keeps it and
    /// returns it from [`Self::spent`] later.
    fn succeed(&mut self, old: Box<Self>) -> Option<Box<Self>> {
        Some(old)
    }

    /// The predecessor, once it is no longer needed. Asked once per quantum.
    fn spent(&mut self) -> Option<Box<Self>> {
        None
    }
}

struct Cell<T> {
    /// The cell belongs to the audio thread.
    lent: AtomicBool,
    block: UnsafeCell<Option<Box<T>>>,
}

type Cells<T> = Arc<[Cell<T>; CELLS]>;

// SAFETY: `lent` says which of the two threads may touch `block`.
unsafe impl<T: Send> Sync for Cell<T> {}

/// Control end.
pub struct Supply<T> {
    // Keep the identity alive even if a client moves a feature out of its controller.
    owner: Weak<AtomicU64>,
    cells: Cells<T>,
}

/// Audio end.
pub struct Seat<T> {
    cells: Cells<T>,
    current: Option<Box<T>>,
    /// Where the predecessor goes that `current` has kept.
    owed: Option<u8>,
}

impl<T> core::fmt::Debug for Supply<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Supply").finish_non_exhaustive()
    }
}

impl<T> core::fmt::Debug for Seat<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Seat")
            .field("taken", &self.current.is_some())
            .finish_non_exhaustive()
    }
}

/// An empty seat and its supply.
pub(crate) fn seat<T: Part>(clock: &Arc<AtomicU64>) -> (Supply<T>, Seat<T>) {
    let cells = Arc::new(core::array::from_fn(|_| Cell {
        lent: AtomicBool::new(false),
        block: UnsafeCell::new(None),
    }));
    (
        Supply {
            owner: Arc::downgrade(clock),
            cells: Arc::clone(&cells),
        },
        Seat {
            cells,
            current: None,
            owed: None,
        },
    )
}

impl<T: Part> Supply<T> {
    pub(crate) fn belongs_to(&self, clock: &AtomicU64) -> bool {
        core::ptr::eq(self.owner.as_ptr(), clock)
    }

    /// Puts `block` into a cell and returns its number, or gives it back if every cell is on its
    /// way. The caller sends the number to [`Seat::install`], or calls [`Self::cancel`].
    pub fn put(&mut self, block: Box<T>) -> Result<u8, Box<T>> {
        let free = (0u8..)
            .zip(&*self.cells)
            .find(|(_, cell)| !cell.lent.load(Ordering::Acquire));
        let Some((index, cell)) = free else {
            return Err(block);
        };
        // SAFETY: the cell is not lent, so only this side uses it. What it still holds is freed.
        unsafe { *cell.block.get() = Some(block) };
        cell.lent.store(true, Ordering::Release);
        Ok(index)
    }

    /// Takes back a block whose number was never sent.
    pub(crate) fn cancel(&mut self, index: u8) -> Option<Box<T>> {
        let cell = self.cells.get(usize::from(index))?;
        cell.lent.store(false, Ordering::Relaxed);
        // SAFETY: the audio thread never heard of the cell.
        unsafe { (*cell.block.get()).take() }
    }

    /// Frees what the audio thread has given back.
    pub fn collect(&mut self) {
        for cell in &*self.cells {
            if !cell.lent.load(Ordering::Acquire) {
                // SAFETY: as in `put`.
                unsafe { *cell.block.get() = None };
            }
        }
    }
}

impl<T: Part> Seat<T> {
    #[inline(always)]
    pub fn get(&self) -> Option<&T> {
        self.current.as_deref()
    }

    #[inline(always)]
    pub fn get_mut(&mut self) -> Option<&mut T> {
        self.current.as_deref_mut()
    }

    /// Swaps in the block of a cell that [`Supply::put`] has filled. Frees nothing.
    pub(crate) fn install(&mut self, index: u8) {
        let Some(cell) = self.cells.get(usize::from(index)) else {
            return;
        };
        // SAFETY: the number arrived, so the cell is lent to this side.
        let Some(mut new) = (unsafe { (*cell.block.get()).take() }) else {
            return;
        };
        // A fade that is still running ends here. Its block is inside the one that goes now.
        if let Some(owed) = self.owed.take() {
            self.hand_back(owed, None);
        }
        match self.current.take() {
            Some(old) => match new.succeed(old) {
                Some(old) => self.hand_back(index, Some(old)),
                None => self.owed = Some(index),
            },
            None => self.hand_back(index, None),
        }
        // Empty since `take`. Saying so keeps a call to the allocator out of the audio thread.
        core::mem::forget(self.current.replace(new));
    }

    /// Returns a predecessor that has faded out. Once per quantum.
    #[inline]
    pub fn tidy(&mut self) {
        if let Some(index) = self.owed
            && let Some(old) = self.current.as_deref_mut().and_then(T::spent)
        {
            self.owed = None;
            self.hand_back(index, Some(old));
        }
    }

    fn hand_back(&self, index: u8, block: Option<Box<T>>) {
        match self.cells.get(usize::from(index)) {
            Some(cell) => {
                // SAFETY: the cell is lent to this side until the store below. It is empty since
                // `install`, so nothing is overwritten.
                unsafe { cell.block.get().write(block) };
                cell.lent.store(false, Ordering::Release);
            }
            None => core::mem::forget(block),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::AtomicUsize;

    /// Counts how many of its kind are alive.
    struct Block {
        name: u32,
        alive: Arc<AtomicUsize>,
        /// Quanta it fades for, and what it fades from.
        fade: u32,
        old: Option<Box<Block>>,
    }

    impl Block {
        fn new(name: u32, fade: u32, alive: &Arc<AtomicUsize>) -> Box<Self> {
            alive.fetch_add(1, Ordering::Relaxed);
            Box::new(Self {
                name,
                alive: Arc::clone(alive),
                fade,
                old: None,
            })
        }
    }

    impl Drop for Block {
        fn drop(&mut self) {
            self.alive.fetch_sub(1, Ordering::Relaxed);
        }
    }

    impl Part for Block {
        fn succeed(&mut self, old: Box<Self>) -> Option<Box<Self>> {
            if self.fade == 0 {
                return Some(old);
            }
            self.old = Some(old);
            None
        }

        fn spent(&mut self) -> Option<Box<Self>> {
            self.fade = self.fade.saturating_sub(1);
            if self.fade == 0 {
                self.old.take()
            } else {
                None
            }
        }
    }

    #[test]
    fn blocks_change_hands_and_are_freed_by_the_control_side() {
        let alive = Arc::new(AtomicUsize::new(0));
        let count = || alive.load(Ordering::Relaxed);
        let (mut supply, mut seat) = seat::<Block>(&Arc::new(AtomicU64::new(0)));
        assert!(seat.get().is_none());

        let first = supply.put(Block::new(1, 0, &alive)).unwrap_or(9);
        assert!(seat.get().is_none(), "not before its command");
        seat.install(first);
        assert_eq!(seat.get().map(|block| block.name), Some(1));

        let second = supply.put(Block::new(2, 0, &alive)).unwrap_or(9);
        seat.install(second);
        assert_eq!(
            (seat.get_mut().map(|block| block.name), count()),
            (Some(2), 2)
        );
        supply.collect();
        assert_eq!(count(), 1, "the old one is gone");

        // A block that fades keeps its predecessor for a while.
        let third = supply.put(Block::new(3, 2, &alive)).unwrap_or(9);
        seat.install(third);
        seat.tidy();
        supply.collect();
        assert_eq!(count(), 2);
        seat.tidy();
        supply.collect();
        assert_eq!(count(), 1);

        // Replaced in the middle of a fade: both older ones go together.
        for name in 4..6 {
            let next = supply.put(Block::new(name, 5, &alive)).unwrap_or(9);
            seat.install(next);
        }
        let last = supply.put(Block::new(6, 0, &alive)).unwrap_or(9);
        seat.install(last);
        supply.collect();
        assert_eq!((seat.get().map(|block| block.name), count()), (Some(6), 1));

        // Without a render, changes run out of cells instead of blocking.
        for name in 0..CELLS as u32 {
            assert!(supply.put(Block::new(name, 0, &alive)).is_ok());
        }
        assert!(supply.put(Block::new(7, 0, &alive)).is_err());
        assert!(supply.cancel(3).is_some() && supply.cancel(3).is_none());
        for forged in [CELLS as u8, u8::MAX] {
            seat.install(forged);
        }
        // Whatever is still on its way goes with the ends.
        drop((supply, seat));
        assert_eq!(count(), 0);
    }
}
