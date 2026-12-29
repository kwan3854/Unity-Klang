//! Streaming control and single-producer rings. Only the worker owns decoders and files.
//! The render thread communicates exclusively via atomics in Ring.
use crate::abi::*;
use crate::clip::ClipData;
use crate::encoded::{Encoded, Media};
use crate::engine::Command;
use crate::parts::{Desk, Outcome, Place, check};
use crate::seat::Supply;
use crate::store::Kind;
use crate::valid;
#[cfg(feature = "desktop")]
use alloc::{borrow::ToOwned, string::String};
use alloc::{boxed::Box, sync::Arc, vec::Vec};
use core::sync::atomic::{
    AtomicBool, AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed, Release, SeqCst},
};
use klang_codec::adpcm;
#[cfg(feature = "desktop")]
mod decoder;
#[cfg(feature = "desktop")]
pub use decoder::{Request, Worker};
#[cfg(feature = "desktop")]
pub use klang_desktop::{Provider, Reader};
const BAD: KlangStatus = KlangStatus::UnsupportedFormat;

#[derive(Clone, Copy, Debug)]
pub enum Bytes<'a> {
    Memory(&'a [u8]),
    #[cfg(feature = "desktop")]
    Provider(&'a Arc<dyn Provider>),
    Borrowed(Borrow),
    File {
        path: &'a str,
        offset: u64,
        length: u64,
    },
}
#[derive(Debug, Clone, Copy)]
pub struct Borrow(*const u8, usize);
// SAFETY: only constructed under the ABI's immutable loan until CLIP_RELEASED.
unsafe impl Send for Borrow {}
// SAFETY: concurrent access is read-only under the same loan.
unsafe impl Sync for Borrow {}
impl Borrow {
    /// # Safety
    /// The caller must keep this storage readable and unchanged until CLIP_RELEASED
    /// or engine destruction, including while the worker drains a retired clip.
    pub unsafe fn new(x: &[u8]) -> Self {
        Self(x.as_ptr(), x.len())
    }
}

#[derive(Debug)]
pub(crate) enum Input {
    Owned(Box<[u8]>),
    Loan(Borrow),
    #[cfg(feature = "desktop")]
    Provider(Arc<dyn Provider>),
    #[cfg(feature = "desktop")]
    File(String, u64, u64),
}
impl Input {
    pub fn bytes(&self) -> &[u8] {
        match self {
            #[cfg(feature = "desktop")]
            Self::File(..) => &[],
            #[cfg(feature = "desktop")]
            Self::Provider(_) => &[],
            Self::Owned(data) => data,
            // SAFETY: the loan outlives the final Asset reference, see Streaming::hold.
            Self::Loan(Borrow(ptr, len)) => unsafe { core::slice::from_raw_parts(*ptr, *len) },
        }
    }
}
#[derive(Debug, Default)]
pub(crate) struct Heads {
    pub start: Box<[f32]>,
    pub looped: Box<[f32]>,
}
#[derive(Debug)]
pub(crate) struct Asset {
    pub key: u64,
    pub desc: KlangEncodedClipDesc,
    pub input: Input,
    #[cfg(feature = "desktop")]
    pub heads: klang_desktop::OnceLock<Heads>,
    pub failed: AtomicBool,
    retired: AtomicBool,
    notified: AtomicU32,
    pub waiting: AtomicBool,
}
impl Asset {
    pub fn heads(&self) -> Option<&Heads> {
        #[cfg(feature = "desktop")]
        {
            self.heads.get()
        }
        #[cfg(not(feature = "desktop"))]
        {
            None
        }
    }
    pub fn stream(&self) -> bool {
        self.desc.storage != KLANG_STORAGE_ADPCM_RAM
    }
    pub fn bytes(&self) -> usize {
        let owned = match &self.input {
            Input::Owned(data) => data.len(),
            #[cfg(feature = "desktop")]
            Input::File(p, ..) => p.capacity(),
            _ => 0,
        };
        size_of::<Self>()
            + owned
            + self
                .heads()
                .map_or(0, |h| (h.start.len() + h.looped.len()) * 4)
    }
    pub fn end(&self) -> u32 {
        if self.desc.loop_end_frame == 0 {
            self.desc.frame_count as u32
        } else {
            self.desc.loop_end_frame as u32
        }
    }
}

/// Each activation gets a new generation. A stale refill cannot publish data for
/// another reader. The upper word of published is the generation, the lower
/// word the exclusive unrolled write position. The ring keeps a resampler halo.
#[derive(Debug)]
pub(crate) struct Ring {
    pub samples: Box<[[AtomicU32; 2]]>,
    pub read: AtomicU32,
    pub published: AtomicU64,
    pub speed: AtomicU32,
    /// Not audible yet. Refill playing rings first.
    pub ahead: AtomicBool,
    generation: AtomicU32,
    key: AtomicU64,
    frame: AtomicU32,
    passes: AtomicU32,
    region: AtomicU64,
}
impl Ring {
    #[cfg(feature = "desktop")]
    fn new(frames: u32) -> Self {
        Self {
            samples: (0..frames).map(|_| Default::default()).collect(),
            read: 0.into(),
            published: 0.into(),
            speed: 1.into(),
            ahead: false.into(),
            generation: 0.into(),
            key: 0.into(),
            frame: 0.into(),
            passes: 0.into(),
            region: 0.into(),
        }
    }
    pub fn activate(&self, key: u64, frame: u32, passes: u32, region: (u32, u32)) -> u32 {
        let next = self.generation.load(Relaxed).wrapping_add(2).max(2);
        self.generation.store(next - 1, SeqCst);
        self.key.store(key, SeqCst);
        self.frame.store(frame, SeqCst);
        self.passes.store(passes, SeqCst);
        self.region
            .store((u64::from(region.0) << 32) | u64::from(region.1), SeqCst);
        self.read.store(0, SeqCst);
        self.generation.store(next, SeqCst);
        next
    }
    #[cfg(feature = "desktop")]
    pub fn active(&self) -> bool {
        self.key.load(Acquire) != 0
    }
    pub fn available(&self, generation: u32, read: u32) -> u32 {
        let tag = self.published.load(Acquire);
        if tag >> 32 != u64::from(generation) {
            return 0;
        }
        let n = (tag as u32).wrapping_sub(read);
        if n <= self.samples.len() as u32 { n } else { 0 }
    }
}

#[derive(Debug, Default)]
struct State {
    #[cfg(feature = "desktop")]
    worker: Option<Worker>,
    next: u64,
    held: Vec<Arc<Asset>>,
}
#[derive(Debug)]
pub struct Streaming {
    supply: Supply<Media>,
    state: Option<Box<State>>,
}
impl Streaming {
    pub(crate) fn new(supply: Supply<Media>) -> Self {
        Self {
            supply,
            state: None,
        }
    }
    #[cfg(not(feature = "desktop"))]
    pub fn configure(&mut self, cfg: &KlangStreamingConfig, _: &mut Desk<'_>) -> Outcome {
        valid::size_of_struct::<KlangStreamingConfig>(cfg.struct_size)?;
        check(valid::streaming(cfg))?;
        Err(BAD)
    }
    #[cfg(feature = "desktop")]
    pub fn configure(&mut self, cfg: &KlangStreamingConfig, desk: &mut Desk<'_>) -> Outcome {
        valid::size_of_struct::<KlangStreamingConfig>(cfg.struct_size)?;
        check(valid::streaming(cfg))?;
        if self
            .state
            .as_ref()
            .and_then(|s| s.worker.as_ref())
            .is_some_and(|w| w.rings.iter().any(Ring::active))
            || desk.living().any(|v| {
                v.source_kind == KLANG_SOURCE_CLIP
                    && desk
                        .clips
                        .get(v.source)
                        .and_then(ClipData::encoded)
                        .is_some_and(|e| e.asset.stream())
            })
        {
            return Err(KlangStatus::InvalidState);
        }
        let worker = Worker::spawn(cfg)?;
        for clip in desk
            .clips
            .blocks()
            .filter_map(ClipData::encoded)
            .filter(|c| c.asset.stream())
        {
            worker.request(Request(clip.asset.clone()))?;
        }
        let block = Media::new(worker.rings.clone(), desk.config.sample_rate);
        desk.install(&mut self.supply, Place::Media, block, [])?;
        self.state.get_or_insert_with(Default::default).worker = Some(worker);
        Ok(())
    }
    pub fn create(
        &mut self,
        desc: &KlangEncodedClipDesc,
        bytes: Bytes<'_>,
        desk: &mut Desk<'_>,
    ) -> Outcome<KlangClipId> {
        valid::size_of_struct::<KlangEncodedClipDesc>(desc.struct_size)?;
        check(valid::encoded_clip(desc))?;
        let stream = desc.storage != KLANG_STORAGE_ADPCM_RAM;
        if (desc.storage == KLANG_STORAGE_VORBIS_STREAM && !klang_codec::VORBIS)
            || (desc.storage == KLANG_STORAGE_OPUS_STREAM && !klang_codec::OPUS)
        {
            return Err(BAD);
        }
        #[cfg(not(feature = "desktop"))]
        if stream {
            return Err(BAD);
        }
        #[cfg(feature = "desktop")]
        if stream
            && self
                .state
                .as_ref()
                .and_then(|s| s.worker.as_ref())
                .is_none_or(|w| w.rings.is_empty())
        {
            return Err(KlangStatus::InvalidState);
        }
        desk.inbox.reserve_clip()?;
        let input = match bytes {
            Bytes::Memory(data) => Input::Owned(data.into()),
            #[cfg(feature = "desktop")]
            Bytes::Provider(p) if stream => Input::Provider(p.clone()),
            Bytes::Borrowed(loan) => Input::Loan(loan),
            #[cfg(feature = "desktop")]
            Bytes::File {
                path,
                offset,
                length,
            } if stream
                && !path.is_empty()
                && desc.flags == 0
                && offset.checked_add(length).is_some() =>
            {
                Input::File(path.to_owned(), offset, length)
            }
            _ => return Err(KlangStatus::InvalidArgument),
        };
        if matches!(input, Input::Owned(_) | Input::Loan(_)) && input.bytes().is_empty() {
            return Err(KlangStatus::InvalidArgument);
        }
        if !stream && !adpcm::validate(input.bytes(), desc.frame_count, desc.channels as usize) {
            return Err(BAD);
        }
        if self.state.is_none() {
            desk.install(
                &mut self.supply,
                Place::Media,
                Media::new(Arc::from([]), desk.config.sample_rate),
                [],
            )?;
        }
        let state = self.state.get_or_insert_with(Default::default);
        state.next = state.next.wrapping_add(1).max(1);
        let asset = Arc::new(Asset {
            desc: *desc,
            key: state.next,
            input,
            #[cfg(feature = "desktop")]
            heads: klang_desktop::OnceLock::new(),
            failed: false.into(),
            retired: false.into(),
            notified: 0.into(),
            waiting: false.into(),
        });
        let clip = ClipData::compressed(
            desc,
            Encoded {
                asset: asset.clone(),
            },
        );
        let id = desk
            .clips
            .put(Box::new(clip))
            .map_err(|_| KlangStatus::CapacityExceeded)?;
        if !desk.commands.stage(
            Command::Install {
                kind: Kind::Clip,
                id,
            },
            KLANG_COMMAND_RING_RESERVE as usize,
        ) {
            desk.clips.cancel(id);
            return Err(KlangStatus::CommandRingFull);
        }
        #[cfg(feature = "desktop")]
        if stream
            && let Some(worker) = &state.worker
            && let Err(status) = worker.request(Request(asset))
        {
            desk.commands.rewind(0);
            desk.clips.cancel(id);
            return Err(status);
        }
        desk.commands.commit();
        desk.inbox.admitted();
        Ok(id)
    }
    pub(crate) fn hold(&mut self, clip: Box<ClipData>) -> Option<Box<ClipData>> {
        if let Some(encoded) = clip.encoded()
            && encoded.asset.stream()
            && let Some(state) = self.state.as_mut()
        {
            encoded.asset.retired.store(true, Release);
            state.held.push(encoded.asset.clone());
            #[cfg(feature = "desktop")]
            if let Some(worker) = &state.worker {
                worker.runner.wake();
            }
            return None;
        }
        Some(clip)
    }
    /// Media assets and their decoder state are accounted separately from engine infrastructure.
    pub fn heap_bytes(&self) -> usize {
        self.state.as_ref().map_or(0, |_state| {
            #[cfg(not(feature = "desktop"))]
            {
                size_of::<State>() + Media::bytes(0)
            }
            #[cfg(feature = "desktop")]
            {
                let s = _state;
                size_of::<State>()
                    + Media::bytes(s.worker.as_ref().map_or(0, |w| w.rings.len()))
                    + s.worker
                        .as_ref()
                        .map_or(0, |w| w.ring_bytes() + w.overhead())
            }
        })
    }
    pub fn worker_cpu_ns(&self) -> u64 {
        #[cfg(not(feature = "desktop"))]
        {
            0
        }
        #[cfg(feature = "desktop")]
        self.state
            .as_ref()
            .and_then(|s| s.worker.as_ref())
            .map_or(0, |w| w.runner.cpu_ns())
    }
    pub(crate) fn update(&mut self, desk: &mut Desk<'_>) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        self.supply.collect();
        let mut bytes = 0;
        #[cfg(feature = "desktop")]
        if let Some(w) = &mut state.worker {
            w.update();
            desk.stats.media.bytes_read = w.counter.load(Relaxed);
            bytes = w.ring_bytes();
        }
        state.held.retain(|a| {
            if Arc::strong_count(a) == 1 {
                desk.inbox.released(a.desc.user_data, desk.now);
                false
            } else {
                bytes += a.bytes();
                true
            }
        });
        let mut failed = false;
        for encoded in desk.clips.blocks().filter_map(ClipData::encoded) {
            let a = &encoded.asset;
            bytes += encoded.heap_bytes();
            if !a.stream() {
                continue;
            }
            let status = if a.failed.load(Acquire) {
                failed = true;
                2
            } else if a.heads().is_some() {
                1
            } else {
                0
            };
            if status != 0 && a.notified.load(Relaxed) != status {
                desk.inbox.lifecycle(KlangEvent {
                    kind: KLANG_EVENT_CLIP_READY,
                    sample_time: desk.now,
                    user_data: a.desc.user_data,
                    detail: if status == 2 {
                        (-(BAD as i32)) as u32
                    } else {
                        0
                    },
                    ..Default::default()
                });
                a.notified.store(status, Relaxed);
            }
        }
        if failed {
            // A damaged looping clip must not keep a silent voice forever.
            // Retry on the next control update if the command ring is full.
            let mut victims = [0; KLANG_MAX_VIRTUAL_VOICES as usize];
            let mut count = 0;
            for living in desk.living() {
                if living.source_kind == KLANG_SOURCE_CLIP
                    && desk
                        .clips
                        .get(living.source)
                        .and_then(ClipData::encoded)
                        .is_some_and(|e| e.asset.failed.load(Acquire))
                {
                    victims[count] = living.voice;
                    count += 1;
                }
            }
            for &id in &victims[..count] {
                if desk.end_voice(id, 0., KLANG_END_SOURCE_DESTROYED).is_err() {
                    break;
                }
            }
        }
        desk.stats.media.media_bytes = bytes as u64;
    }
}
