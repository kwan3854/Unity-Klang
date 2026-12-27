//! Wait-free transport between the control and audio threads (section 2).

use alloc::boxed::Box;
use alloc::sync::Arc;
use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// Keeps the two ring indices off each other's cache line (128 bytes on Apple silicon).
#[repr(align(128))]
#[derive(Debug)]
struct CacheLine<T>(T);

struct Ring<T, const N: usize> {
    slots: Box<[UnsafeCell<MaybeUninit<T>>]>,
    head: CacheLine<AtomicUsize>,
    tail: CacheLine<AtomicUsize>,
}

// SAFETY: a slot is written only by the producer before it publishes `tail` and read only by
// the consumer before it publishes `head`, so no slot is ever accessed from both sides at once.
unsafe impl<T: Send, const N: usize> Sync for Ring<T, N> {}

/// Writing end. Not cloneable: the ring has exactly one producer.
pub struct Producer<T, const N: usize> {
    ring: Arc<Ring<T, N>>,
    tail: usize,
    staged: usize,
    cached_head: usize,
    high_water: usize,
}

/// Reading end. Not cloneable: the ring has exactly one consumer.
pub struct Consumer<T, const N: usize> {
    ring: Arc<Ring<T, N>>,
    head: usize,
    cached_tail: usize,
}

impl<T, const N: usize> core::fmt::Debug for Producer<T, N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Producer")
            .field("capacity", &N)
            .finish_non_exhaustive()
    }
}

impl<T, const N: usize> core::fmt::Debug for Consumer<T, N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Consumer")
            .field("capacity", &N)
            .finish_non_exhaustive()
    }
}

/// Creates a ring of exactly `N` entries, `N` a power of two.
pub fn ring<T: Copy + Send, const N: usize>() -> (Producer<T, N>, Consumer<T, N>) {
    const { assert!(N.is_power_of_two()) };
    let ring = Arc::new(Ring {
        slots: (0..N)
            .map(|_| UnsafeCell::new(MaybeUninit::uninit()))
            .collect(),
        head: CacheLine(AtomicUsize::new(0)),
        tail: CacheLine(AtomicUsize::new(0)),
    });
    (
        Producer {
            ring: Arc::clone(&ring),
            tail: 0,
            staged: 0,
            cached_head: 0,
            high_water: 0,
        },
        Consumer {
            ring,
            head: 0,
            cached_tail: 0,
        },
    )
}

impl<T: Copy + Send, const N: usize> Producer<T, N> {
    /// Pushes all of `items` or none. Refuses if fewer than `reserve` entries would stay free,
    /// which keeps headroom for traffic that must not be lost (it passes 0). The consumer sees
    /// the batch at once.
    #[inline]
    pub fn push_all(&mut self, items: &[T], reserve: usize) -> bool {
        if self.staged != 0 {
            return false;
        }
        let needed = items.len().saturating_add(reserve);
        if N - self.tail.wrapping_sub(self.cached_head) < needed {
            self.cached_head = self.ring.head.0.load(Ordering::Acquire);
            if N - self.tail.wrapping_sub(self.cached_head) < needed {
                return false;
            }
        }
        for (offset, item) in items.iter().enumerate() {
            let index = self.tail.wrapping_add(offset) & (N - 1);
            // SAFETY: `index < N == slots.len()`, and the free-space check above proves the
            // consumer has finished with this slot.
            unsafe { (*self.ring.slots.get_unchecked(index).get()).write(*item) };
        }
        self.tail = self.tail.wrapping_add(items.len());
        self.high_water = self
            .high_water
            .max(self.tail.wrapping_sub(self.cached_head));
        self.ring.tail.0.store(self.tail, Ordering::Release);
        true
    }

    #[inline]
    pub fn push(&mut self, item: T, reserve: usize) -> bool {
        self.push_all(core::slice::from_ref(&item), reserve)
    }

    /// Writes one entry that the consumer cannot see until [`Self::commit`]. This is how a batch
    /// whose length is only known at the end still takes effect at one block boundary.
    #[inline]
    pub fn stage(&mut self, item: T, reserve: usize) -> bool {
        let used = |tail: usize, head: usize| tail.wrapping_sub(head);
        let needed = reserve.saturating_add(1);
        let next = self.tail.wrapping_add(self.staged);
        if N - used(next, self.cached_head).min(N) < needed {
            self.cached_head = self.ring.head.0.load(Ordering::Acquire);
            if N - used(next, self.cached_head).min(N) < needed {
                return false;
            }
        }
        // SAFETY: masked into `slots`, and the free-space check proves the consumer is done with it.
        unsafe { (*self.ring.slots.get_unchecked(next & (N - 1)).get()).write(item) };
        self.staged += 1;
        true
    }

    /// Entries staged so far. Pass it to [`Self::rewind`] to drop what was staged after it.
    #[inline]
    pub fn staged(&self) -> usize {
        self.staged
    }

    /// Forgets staged entries beyond the first `count`.
    #[inline]
    pub fn rewind(&mut self, count: usize) {
        self.staged = self.staged.min(count);
    }

    /// Publishes every staged entry with one store.
    #[inline]
    pub fn commit(&mut self) {
        self.tail = self.tail.wrapping_add(self.staged);
        self.staged = 0;
        self.high_water = self
            .high_water
            .max(self.tail.wrapping_sub(self.cached_head));
        self.ring.tail.0.store(self.tail, Ordering::Release);
    }

    /// Largest fill level seen, an upper bound because the head is cached.
    pub fn high_water(&self) -> usize {
        self.high_water
    }
}

impl<T: Copy + Send, const N: usize> Consumer<T, N> {
    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        if self.head == self.cached_tail {
            self.cached_tail = self.ring.tail.0.load(Ordering::Acquire);
            if self.head == self.cached_tail {
                return None;
            }
        }
        let index = self.head & (N - 1);
        // SAFETY: `index < N == slots.len()`, and `head != tail` proves the producer has
        // initialised and published this slot.
        let item = unsafe { (*self.ring.slots.get_unchecked(index).get()).assume_init_read() };
        self.head = self.head.wrapping_add(1);
        self.ring.head.0.store(self.head, Ordering::Release);
        Some(item)
    }

    /// Entries published so far and not yet read.
    #[inline]
    pub fn len(&mut self) -> usize {
        self.cached_tail = self.ring.tail.0.load(Ordering::Acquire);
        self.cached_tail.wrapping_sub(self.head)
    }

    pub fn is_empty(&mut self) -> bool {
        self.len() == 0
    }
}

/// Bit of `Triple::middle` that marks an unread value.
const FRESH: u32 = 4;

struct Triple<T> {
    slots: [UnsafeCell<T>; 3],
    /// Index of the middle slot, plus `FRESH` when the writer has published since the last read.
    middle: CacheLine<AtomicU32>,
}

// SAFETY: writer, reader and `middle` always hold three different slot indices, and slots
// change hands only through the atomic swap on `middle`.
unsafe impl<T: Send> Sync for Triple<T> {}

/// Writing end of a latest-value mailbox. Never waits and never fails.
pub struct MailboxWriter<T> {
    shared: Arc<Triple<T>>,
    back: u32,
}

/// Reading end of a latest-value mailbox. Never waits and never sees a torn value.
pub struct MailboxReader<T> {
    shared: Arc<Triple<T>>,
    front: u32,
}

impl<T> core::fmt::Debug for MailboxWriter<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MailboxWriter").finish_non_exhaustive()
    }
}

impl<T> core::fmt::Debug for MailboxReader<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MailboxReader").finish_non_exhaustive()
    }
}

/// Mailbox for continuous state, where only the newest value matters.
pub fn mailbox<T: Copy + Send>(initial: T) -> (MailboxWriter<T>, MailboxReader<T>) {
    let shared = Arc::new(Triple {
        slots: [
            UnsafeCell::new(initial),
            UnsafeCell::new(initial),
            UnsafeCell::new(initial),
        ],
        middle: CacheLine(AtomicU32::new(1)),
    });
    (
        MailboxWriter {
            shared: Arc::clone(&shared),
            back: 0,
        },
        MailboxReader { shared, front: 2 },
    )
}

impl<T: Copy + Send> MailboxWriter<T> {
    #[inline]
    pub fn publish(&mut self, value: T) {
        // SAFETY: `back` is 0..=2 and owned by the writer until the swap below.
        unsafe { *self.shared.slots.get_unchecked(self.back as usize).get() = value };
        self.back = self
            .shared
            .middle
            .0
            .swap(self.back | FRESH, Ordering::AcqRel)
            & 3;
    }
}

impl<T: Copy + Send> MailboxReader<T> {
    /// Newest published value, or the previous one if nothing new arrived.
    #[inline]
    pub fn read(&mut self) -> T {
        if self.shared.middle.0.load(Ordering::Relaxed) & FRESH != 0 {
            self.front = self.shared.middle.0.swap(self.front, Ordering::AcqRel) & 3;
        }
        // SAFETY: `front` is 0..=2 and owned by the reader until its next swap.
        unsafe { *self.shared.slots.get_unchecked(self.front as usize).get() }
    }
}

/// Writing ends of `n` mailboxes that share one allocation: one per voice slot.
pub struct BankWriter<T> {
    shared: Arc<[Triple<T>]>,
    back: Box<[u32]>,
}

/// Reading ends of the mailboxes of a [`BankWriter`].
pub struct BankReader<T> {
    shared: Arc<[Triple<T>]>,
    front: Box<[u32]>,
}

impl<T> core::fmt::Debug for BankWriter<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BankWriter").finish_non_exhaustive()
    }
}

impl<T> core::fmt::Debug for BankReader<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BankReader").finish_non_exhaustive()
    }
}

/// `count` independent newest-value mailboxes.
pub fn mailbox_bank<T: Copy + Send>(count: usize, initial: T) -> (BankWriter<T>, BankReader<T>) {
    let shared: Arc<[Triple<T>]> = (0..count)
        .map(|_| Triple {
            slots: [
                UnsafeCell::new(initial),
                UnsafeCell::new(initial),
                UnsafeCell::new(initial),
            ],
            middle: CacheLine(AtomicU32::new(1)),
        })
        .collect();
    (
        BankWriter {
            shared: Arc::clone(&shared),
            back: vec![0; count].into_boxed_slice(),
        },
        BankReader {
            shared,
            front: vec![2; count].into_boxed_slice(),
        },
    )
}

impl<T: Copy + Send> BankWriter<T> {
    /// Bytes shared by both ends.
    pub fn heap_bytes(&self) -> usize {
        size_of_val(&*self.shared)
    }

    /// Publishes to mailbox `index`; an index out of range is ignored.
    #[inline]
    pub fn publish(&mut self, index: usize, value: T) {
        let (Some(shared), Some(back)) = (self.shared.get(index), self.back.get_mut(index)) else {
            return;
        };
        // SAFETY: `back` is 0..=2 and owned by the writer until the swap below.
        unsafe { *shared.slots.get_unchecked(*back as usize).get() = value };
        *back = shared.middle.0.swap(*back | FRESH, Ordering::AcqRel) & 3;
    }
}

impl<T: Copy + Send> BankReader<T> {
    /// Newest value of mailbox `index`.
    #[inline]
    pub fn read(&mut self, index: usize) -> Option<&T> {
        let (shared, front) = (self.shared.get(index)?, self.front.get_mut(index)?);
        if shared.middle.0.load(Ordering::Relaxed) & FRESH != 0 {
            *front = shared.middle.0.swap(*front, Ordering::AcqRel) & 3;
        }
        // SAFETY: `front` is 0..=2 and owned by the reader until its next swap, which needs
        // `&mut self` and therefore outlives the returned borrow.
        Some(unsafe { &*shared.slots.get_unchecked(*front as usize).get() })
    }
}
