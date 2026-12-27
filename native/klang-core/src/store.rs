//! Control-built blocks the audio thread reads: clips, patches, streams, tracks and snapshots
//! (sections 2.2 and 2.5).
//!
//! A slot belongs to the control thread until its `Install` command and again after the audio thread
//! has acknowledged `Retire`. In between, both sides only read it. Memory is therefore allocated and
//! freed on the control thread alone, and the audio thread needs no reference counts.

use crate::clip::ClipData;
use crate::music_player::Track;
use crate::snapshots::Snapshot;
use crate::source::Patch;
use crate::stream::StreamSource;
use alloc::boxed::Box;
use alloc::sync::Arc;
use core::cell::UnsafeCell;

struct Shelf<T> {
    slots: Box<[UnsafeCell<Option<Box<T>>>]>,
}

// SAFETY: the module protocol gives a slot to one writer at a time, and readers only see it while
// nobody writes.
unsafe impl<T: Send + Sync> Sync for Shelf<T> {}

fn id(slot: usize, generation: u32) -> u64 {
    u64::from(generation) << 32 | (slot as u64 + 1)
}

/// Slot and generation of an id. The slot may be out of range.
fn split(id: u64) -> (usize, u32) {
    ((id as u32 as usize).wrapping_sub(1), (id >> 32) as u32)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Free,
    Live,
    Retiring,
}

/// Control side of a shelf.
pub struct ControlShelf<T> {
    shelf: Arc<Shelf<T>>,
    slots: Box<[(Stage, u32)]>,
    /// Where to look for a free slot next, which also delays the reuse of an id.
    next: usize,
}

/// Audio side of a shelf.
pub struct AudioShelf<T> {
    shelf: Arc<Shelf<T>>,
    /// Generation of the installed block, 0 for none.
    live: Box<[u32]>,
    /// Blocks on their way out. Whoever uses one has to stop.
    leaving: Box<[bool]>,
}

impl<T> core::fmt::Debug for ControlShelf<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ControlShelf")
            .field("slots", &self.slots.len())
            .finish_non_exhaustive()
    }
}

impl<T> core::fmt::Debug for AudioShelf<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AudioShelf")
            .field("slots", &self.live.len())
            .finish_non_exhaustive()
    }
}

/// Makes both sides of a shelf with `count` slots.
pub(crate) fn shelf<T: Send + Sync>(count: usize) -> (ControlShelf<T>, AudioShelf<T>) {
    let shelf = Arc::new(Shelf {
        slots: (0..count).map(|_| UnsafeCell::new(None)).collect(),
    });
    (
        ControlShelf {
            shelf: Arc::clone(&shelf),
            slots: vec![(Stage::Free, 0); count].into_boxed_slice(),
            next: 0,
        },
        AudioShelf {
            shelf,
            live: vec![0; count].into_boxed_slice(),
            leaving: vec![false; count].into_boxed_slice(),
        },
    )
}

impl<T: Send + Sync> ControlShelf<T> {
    pub fn heap_bytes(&self) -> usize {
        self.slots.len() * (8 + size_of::<usize>() + 4)
    }

    /// Stores `value` and returns its id, or gives it back if every slot is taken. The caller sends
    /// the id to the audio thread, or calls [`Self::cancel`].
    pub fn put(&mut self, value: Box<T>) -> Result<u64, Box<T>> {
        let count = self.slots.len();
        let free = (0..count)
            .map(|offset| (self.next + offset) % count)
            .find(|slot| self.slots[*slot].0 == Stage::Free);
        let Some(slot) = free else {
            return Err(value);
        };
        let generation = match self.slots[slot].1.wrapping_add(1) {
            0 => 1,
            next => next,
        };
        self.slots[slot] = (Stage::Live, generation);
        self.next = (slot + 1) % count;
        // SAFETY: a free slot is not installed, so the audio thread does not look at it.
        unsafe { *self.shelf.slots[slot].get() = Some(value) };
        Ok(id(slot, generation))
    }

    fn find(&self, id: u64) -> Option<usize> {
        let (slot, generation) = split(id);
        (self.slots.get(slot) == Some(&(Stage::Live, generation))).then_some(slot)
    }

    /// The block behind a live id.
    pub fn get(&self, id: u64) -> Option<&T> {
        let slot = self.find(id)?;
        // SAFETY: a live slot is only written by this side, which needs `&mut self`.
        unsafe { (*self.shelf.slots[slot].get()).as_deref() }
    }

    /// Every live block.
    pub fn blocks(&self) -> impl Iterator<Item = &T> {
        let live = self.slots.iter().zip(&self.shelf.slots);
        live.filter(|((stage, _), _)| *stage == Stage::Live)
            // SAFETY: as in `get`.
            .filter_map(|(_, cell)| unsafe { (*cell.get()).as_deref() })
    }

    /// Invalidates the id. The block stays until [`Self::take`].
    pub(crate) fn retire(&mut self, id: u64) -> bool {
        let slot = self.find(id);
        if let Some(slot) = slot {
            self.slots[slot].0 = Stage::Retiring;
        }
        slot.is_some()
    }

    /// Takes back a block that the audio thread never heard of.
    pub(crate) fn cancel(&mut self, id: u64) -> Option<Box<T>> {
        if self.retire(id) { self.take(id) } else { None }
    }

    /// Removes a retired block once the audio thread has let go of it.
    pub(crate) fn take(&mut self, id: u64) -> Option<Box<T>> {
        let (slot, generation) = split(id);
        if self.slots.get(slot) != Some(&(Stage::Retiring, generation)) {
            return None;
        }
        self.slots[slot].0 = Stage::Free;
        // SAFETY: the audio thread has acknowledged the retirement, or never saw the block.
        unsafe { (*self.shelf.slots[slot].get()).take() }
    }
}

impl<T: Send + Sync> AudioShelf<T> {
    /// The block behind `id`, if it is installed.
    #[inline]
    pub fn get(&self, id: u64) -> Option<&T> {
        let (slot, generation) = split(id);
        if generation == 0 || *self.live.get(slot)? != generation {
            return None;
        }
        let cell = self.shelf.slots.get(slot)?;
        // SAFETY: installed, so the control thread leaves the slot alone until `release` has been
        // acknowledged, and that needs `&mut self`.
        unsafe { (*cell.get()).as_deref() }
    }

    pub(crate) fn install(&mut self, id: u64) {
        let (slot, generation) = split(id);
        if let (Some(live), Some(leaving)) = (self.live.get_mut(slot), self.leaving.get_mut(slot)) {
            (*live, *leaving) = (generation, false);
        }
    }

    /// Marks the block for [`Self::is_leaving`]. It stays readable until [`Self::release`].
    pub(crate) fn retire(&mut self, id: u64) {
        let (slot, generation) = split(id);
        if let (Some(live), Some(leaving)) = (self.live.get(slot), self.leaving.get_mut(slot)) {
            *leaving |= *live == generation;
        }
    }

    pub fn is_leaving(&self, id: u64) -> bool {
        let (slot, generation) = split(id);
        self.live.get(slot) == Some(&generation) && self.leaving.get(slot) == Some(&true)
    }

    /// Forgets the block. Nothing may use it after this.
    pub(crate) fn release(&mut self, id: u64) {
        let (slot, generation) = split(id);
        if let Some(live) = self.live.get_mut(slot)
            && *live == generation
        {
            *live = 0;
        }
    }
}

/// Which shelf an id belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Clip,
    Patch,
    Stream,
    Track,
    Snapshot,
}

/// Everything the audio thread can look up.
#[derive(Debug)]
pub struct Assets {
    pub clips: AudioShelf<ClipData>,
    pub patches: AudioShelf<Patch>,
    pub streams: AudioShelf<StreamSource>,
    pub tracks: AudioShelf<Track>,
    pub snapshots: AudioShelf<Snapshot>,
}

impl Assets {
    pub(crate) fn install(&mut self, kind: Kind, id: u64) {
        match kind {
            Kind::Clip => self.clips.install(id),
            Kind::Patch => self.patches.install(id),
            Kind::Stream => self.streams.install(id),
            Kind::Track => self.tracks.install(id),
            Kind::Snapshot => self.snapshots.install(id),
        }
    }

    pub(crate) fn retire(&mut self, kind: Kind, id: u64) {
        match kind {
            Kind::Clip => self.clips.retire(id),
            Kind::Patch => self.patches.retire(id),
            Kind::Stream => self.streams.retire(id),
            Kind::Track => self.tracks.retire(id),
            Kind::Snapshot => self.snapshots.retire(id),
        }
    }

    pub(crate) fn release(&mut self, kind: Kind, id: u64) {
        match kind {
            Kind::Clip => self.clips.release(id),
            Kind::Patch => self.patches.release(id),
            Kind::Stream => self.streams.release(id),
            Kind::Track => self.tracks.release(id),
            Kind::Snapshot => self.snapshots.release(id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_visible_between_install_and_release_only() {
        let (mut control, mut audio) = shelf::<u32>(2);
        let a = control.put(Box::new(10)).unwrap();
        assert_eq!(audio.get(a), None);
        audio.install(a);
        assert_eq!((audio.get(a), control.get(a)), (Some(&10), Some(&10)));
        let b = control.put(Box::new(20)).unwrap();
        assert_eq!(control.put(Box::new(30)), Err(Box::new(30)));

        assert!(control.retire(a));
        assert!(!control.retire(a), "ids die once");
        assert_eq!(control.get(a), None);
        assert!(!audio.is_leaving(a));
        audio.retire(a);
        assert!(audio.is_leaving(a) && !audio.is_leaving(b));
        assert_eq!(audio.get(a), Some(&10), "still playing");
        audio.release(a);
        assert_eq!(audio.get(a), None);
        assert_eq!(control.take(a), Some(Box::new(10)));
        assert_eq!(control.take(a), None);

        let c = control.put(Box::new(40)).unwrap();
        assert_ne!(a, c);
        audio.install(c);
        assert_eq!((audio.get(a), audio.get(c)), (None, Some(&40)));
        assert_eq!(control.cancel(b), Some(Box::new(20)));
        for forged in [0, 1, u64::MAX, a ^ 1 << 40] {
            assert_eq!((audio.get(forged), control.get(forged)), (None, None));
        }
    }
}
