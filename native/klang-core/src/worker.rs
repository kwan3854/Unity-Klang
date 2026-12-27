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
use klang_codec::{Format, adpcm};
use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{
    AtomicBool, AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed, Release, SeqCst},
};
use std::sync::{Arc, OnceLock, mpsc};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;
const BAD: KlangStatus = KlangStatus::UnsupportedFormat;

/// An alternate seekable backing store for archives and I/O stress tests.
pub trait Reader: Read + Seek + Send {}
impl<T: Read + Seek + Send> Reader for T {}
pub trait Provider: std::fmt::Debug + Send + Sync {
    fn open(&self) -> std::io::Result<Box<dyn Reader>>;
}
#[derive(Clone, Copy, Debug)]
pub enum Bytes<'a> {
    Memory(&'a [u8]),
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
    Provider(Arc<dyn Provider>),
    File(String, u64, u64),
}
impl Input {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::File(..) | Self::Provider(_) => &[],
            Self::Owned(data) => data,
            // SAFETY: the loan outlives the final Asset reference, see Streaming::hold.
            Self::Loan(Borrow(ptr, len)) => unsafe { std::slice::from_raw_parts(*ptr, *len) },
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
    pub heads: OnceLock<Heads>,
    pub failed: AtomicBool,
    retired: AtomicBool,
    notified: AtomicU32,
    pub waiting: AtomicBool,
}
impl Asset {
    pub fn stream(&self) -> bool {
        self.desc.storage != KLANG_STORAGE_ADPCM_RAM
    }
    pub fn bytes(&self) -> usize {
        let owned = match &self.input {
            Input::Owned(data) => data.len(),
            Input::File(p, ..) => p.capacity(),
            _ => 0,
        };
        size_of::<Self>()
            + owned
            + self
                .heads
                .get()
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
    /// Filled ahead of a transition. Nobody hears it yet, so it must not cost
    /// a ring that is heard its refill.
    pub ahead: AtomicBool,
    generation: AtomicU32,
    key: AtomicU64,
    frame: AtomicU32,
    passes: AtomicU32,
    region: AtomicU64,
}
const HISTORY: u32 = 512;
const SCRATCH_FRAMES: u32 = 4096;
/// Page headers per step of a seek ahead, some 32 KiB of file at 128 kbit/s.
const SEEK_PAGES: usize = 8;
impl Ring {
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

/// A slice of one file or borrowed asset. No decoder can read through a bank
/// boundary. File reads, including seek-index reads, are counted here.
struct Source {
    asset: Arc<Asset>,
    file: Option<Box<dyn Reader>>,
    pos: u64,
    len: u64,
    counter: Arc<AtomicU64>,
}
impl Source {
    fn open(asset: &Arc<Asset>, counter: &Arc<AtomicU64>) -> Outcome<Self> {
        let (file, len) = match &asset.input {
            Input::File(path, start, length) => {
                let mut file = std::fs::File::open(path).map_err(|_| BAD)?;
                let available = file
                    .metadata()
                    .map_err(|_| BAD)?
                    .len()
                    .checked_sub(*start)
                    .ok_or(BAD)?;
                if *length > available {
                    return Err(BAD);
                }
                file.seek(SeekFrom::Start(*start)).map_err(|_| BAD)?;
                (
                    Some(Box::new(file) as Box<dyn Reader>),
                    if *length == 0 { available } else { *length },
                )
            }
            Input::Provider(p) => {
                let mut file = p.open().map_err(|_| BAD)?;
                let len = file.seek(SeekFrom::End(0)).map_err(|_| BAD)?;
                file.rewind().map_err(|_| BAD)?;
                (Some(file), len)
            }
            data => (None, data.bytes().len() as u64),
        };
        Ok(Self {
            asset: asset.clone(),
            file,
            len,
            pos: 0,
            counter: counter.clone(),
        })
    }
}
impl Read for Source {
    fn read(&mut self, dst: &mut [u8]) -> std::io::Result<usize> {
        let n = (self.len - self.pos).min(dst.len() as u64) as usize;
        let n = if let Some(file) = &mut self.file {
            file.read(&mut dst[..n])?
        } else {
            dst[..n].copy_from_slice(&self.asset.input.bytes()[self.pos as usize..][..n]);
            n
        };
        self.pos += n as u64;
        self.counter.fetch_add(n as u64, Relaxed);
        Ok(n)
    }
}
impl Seek for Source {
    fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
        let pos = match from {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
        }
        .filter(|&p| p <= self.len)
        .ok_or(std::io::ErrorKind::InvalidInput)?;
        if let (Some(file), Input::File(_, start, _)) = (&mut self.file, &self.asset.input) {
            file.seek(SeekFrom::Start(start + pos))?;
        }
        if let (Some(file), Input::Provider(_)) = (&mut self.file, &self.asset.input) {
            file.seek(SeekFrom::Start(pos))?;
        }
        self.pos = pos;
        Ok(pos)
    }
}

type Decoder = klang_codec::Decoder<Source>;
fn open(asset: &Arc<Asset>, counter: &Arc<AtomicU64>) -> Outcome<Decoder> {
    let d = Decoder::open(Source::open(asset, counter)?).map_err(|_| BAD)?;
    let desc = &asset.desc;
    let format = if desc.storage == KLANG_STORAGE_VORBIS_STREAM {
        Format::Vorbis
    } else {
        Format::Opus
    };
    if d.format() != format
        || d.channels() != desc.channels as usize
        || d.rate() != desc.sample_rate
    {
        return Err(BAD);
    }
    Ok(d)
}

fn decode(d: &mut Decoder, frame: u32, out: &mut [f32]) -> Outcome {
    if d.position() != u64::from(frame) {
        d.seek(u64::from(frame)).map_err(|_| BAD)?;
    }
    let n = d.read(out).map_err(|_| BAD)?;
    if n * d.channels() != out.len() {
        return Err(BAD);
    }
    Ok(())
}

struct Warmup {
    asset: Arc<Asset>,
    decoder: Decoder,
    heads: Heads,
    filled: usize,
}
impl Warmup {
    fn new(
        asset: &Arc<Asset>,
        cfg: &KlangStreamingConfig,
        counter: &Arc<AtomicU64>,
    ) -> Outcome<Self> {
        let decoder = open(asset, counter)?;
        let desc = asset.desc;
        let frames = (desc.sample_rate as f32 * cfg.head_ms / 1000.) as u64;
        let start = frames.min(desc.frame_count);
        let loop_end = (desc.loop_start_frame + frames).min(u64::from(asset.end()));
        let looped = if loop_end <= start {
            0
        } else {
            loop_end - desc.loop_start_frame
        };
        let blank = |n: u64| vec![0.; (n * desc.channels as u64) as usize].into_boxed_slice();
        Ok(Self {
            asset: asset.clone(),
            decoder,
            heads: Heads {
                start: blank(start),
                looped: blank(looped),
            },
            filled: 0,
        })
    }
    fn step(&mut self, refill: usize) -> Outcome<bool> {
        let channels = self.decoder.channels();
        let start = self.heads.start.len();
        let (target, offset, base) = if self.filled < start {
            (&mut self.heads.start, self.filled, 0)
        } else {
            (
                &mut self.heads.looped,
                self.filled - start,
                self.asset.desc.loop_start_frame as usize,
            )
        };
        let n = (target.len() - offset).min(refill * channels);
        decode(
            &mut self.decoder,
            (base + offset / channels) as u32,
            &mut target[offset..offset + n],
        )?;
        self.filled += n;
        if self.filled == start + self.heads.looped.len() {
            let _ = self.asset.heads.set(std::mem::take(&mut self.heads));
            return Ok(true);
        }
        Ok(false)
    }
}

struct Playback {
    asset: Arc<Asset>,
    generation: u32,
    decoder: Option<Decoder>,
    frame: u32,
    passes: u32,
    start: u32,
    end: u32,
    written: u32,
}
impl Playback {
    fn begin(ring: &Ring, assets: &[Arc<Asset>], generation: u32) -> Option<Self> {
        let key = ring.key.load(SeqCst);
        let asset = assets
            .iter()
            .find(|a| a.key == key && !a.failed.load(Acquire) && a.heads.get().is_some())?;
        let frame = ring.frame.load(SeqCst);
        let passes = ring.passes.load(SeqCst);
        let region = ring.region.load(SeqCst);
        let (start, end) = ((region >> 32) as u32, region as u32);
        if generation & 1 != 0 || generation != ring.generation.load(SeqCst) || end <= start {
            return None;
        }
        Some(Self {
            asset: asset.clone(),
            generation,
            decoder: None,
            frame,
            passes,
            start,
            end,
            written: 0,
        })
    }
    /// Fills `buffer` and publishes it, and returns whether it got all of it. For a ring that is
    /// not heard yet, opening the file and indexing the way to a seek target are steps of their
    /// own: each may wait for the disk, and a ring that is heard may need the worker first.
    fn refill(
        &mut self,
        ring: &Ring,
        buffer: &mut [f32],
        counter: &Arc<AtomicU64>,
    ) -> Outcome<bool> {
        let ch = self.asset.desc.channels as usize;
        let mut n = buffer.len() / 2;
        let wanted = n;
        let ahead = ring.ahead.load(Relaxed);
        let heads = self.asset.heads.get().ok_or(BAD)?;
        let mut done = 0;
        while done < n {
            let looping = self.passes != 0;
            let end = if looping {
                self.end
            } else {
                self.asset.desc.frame_count as u32
            };
            if self.frame >= end {
                if looping {
                    if self.passes != u32::MAX {
                        self.passes -= 1;
                    }
                    self.frame = self.start;
                    continue;
                }
                buffer[done * ch..n * ch].fill(0.);
                break;
            }
            let mut take = (n - done).min((end - self.frame) as usize);
            let offset = (self.frame as usize).saturating_mul(ch);
            let loop_offset = self
                .frame
                .checked_sub(self.asset.desc.loop_start_frame as u32);
            let cached = heads
                .start
                .get(offset..)
                .filter(|x| !x.is_empty())
                .or_else(|| {
                    heads
                        .looped
                        .get((loop_offset? as usize).saturating_mul(ch)..)
                        .filter(|x| !x.is_empty())
                });
            if let Some(cache) = cached {
                take = take.min(cache.len() / ch);
                buffer[done * ch..(done + take) * ch].copy_from_slice(&cache[..take * ch]);
            } else {
                if self.decoder.is_none() {
                    self.decoder = Some(open(&self.asset, counter)?);
                    if ahead {
                        n = done;
                        break;
                    }
                }
                let decoder = self.decoder.as_mut().ok_or(BAD)?;
                if ahead
                    && !decoder
                        .locate(u64::from(self.frame), SEEK_PAGES)
                        .map_err(|_| BAD)?
                {
                    n = done;
                    break;
                }
                decode(
                    decoder,
                    self.frame,
                    &mut buffer[done * ch..(done + take) * ch],
                )?;
            }
            self.frame += take as u32;
            done += take;
        }
        if n == 0 {
            return Ok(false);
        }
        for x in buffer[..n * ch].chunks_exact(ch) {
            let slot = &ring.samples[self.written as usize & (ring.samples.len() - 1)];
            slot[0].store(x[0].to_bits(), Relaxed);
            slot[1].store(x[ch - 1].to_bits(), Relaxed);
            self.written = self.written.wrapping_add(1);
        }
        ring.published.store(
            (u64::from(self.generation) << 32) | u64::from(self.written),
            Release,
        );
        Ok(n == wanted)
    }
}

#[derive(Debug)]
pub struct Request(Arc<Asset>);
const QUEUE: usize = 256;
struct Job {
    cfg: KlangStreamingConfig,
    inbox: mpsc::Receiver<Request>,
    rings: Arc<[Ring]>,
    assets: Vec<Arc<Asset>>,
    active: Vec<Option<Playback>>,
    warm: Option<Warmup>,
    buffer: Vec<f32>,
    counter: Arc<AtomicU64>,
}
fn guard<T>(action: impl FnOnce() -> Outcome<T>) -> Outcome<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(action)).unwrap_or(Err(BAD))
}
impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}
impl Job {
    /// At most one refill or head chunk per turn. Rings that are heard come first,
    /// then those of a transition to come. Defer background opens to times when
    /// every playing reader has more than two refills in hand.
    fn turn(&mut self) -> bool {
        while let Ok(Request(asset)) = self.inbox.try_recv() {
            self.assets.push(asset)
        }
        self.assets.retain(|a| !a.retired.load(Acquire));
        if self
            .warm
            .as_ref()
            .is_some_and(|w| w.asset.retired.load(Acquire))
        {
            self.warm = None;
        }
        let mut first = None;
        let mut deadline = (true, f32::INFINITY);
        for (i, (ring, player)) in self.rings.iter().zip(&mut self.active).enumerate() {
            let generation = ring.generation.load(SeqCst);
            let stale = player.take_if(|p| {
                p.generation != generation
                    || p.asset.retired.load(Acquire)
                    || p.asset.failed.load(Acquire)
            });
            if player.is_none() && ring.active() {
                *player = Playback::begin(ring, &self.assets, generation);
                // A new target in the same clip keeps the open file and its page index.
                if let (Some(p), Some(old)) = (player.as_mut(), stale)
                    && Arc::ptr_eq(&p.asset, &old.asset)
                {
                    p.decoder = old.decoder;
                }
            }
            let Some(p) = player else { continue };
            let buffered = p.written.wrapping_sub(ring.read.load(Acquire)) as i32;
            if buffered > (self.cfg.ring_frames - HISTORY - self.cfg.refill_frames) as i32 {
                continue;
            }
            let due = (
                ring.ahead.load(Relaxed),
                buffered as f32 / ring.speed.load(Relaxed).max(1) as f32,
            );
            if due < deadline {
                deadline = due;
                first = Some(i);
            }
        }
        if let Some(i) = first
            && let Some(p) = &mut self.active[i]
        {
            if guard(|| {
                let mut left = self.cfg.refill_frames as usize;
                while left > 0 {
                    let n = left.min(SCRATCH_FRAMES as usize);
                    if !p.refill(&self.rings[i], &mut self.buffer[..2 * n], &self.counter)? {
                        break;
                    }
                    left -= n;
                }
                Ok(())
            })
            .is_err()
            {
                p.asset.failed.store(true, Release);
            }
            return true;
        }
        if self.warm.is_none() {
            let Some(asset) = self
                .assets
                .iter()
                .find(|a| a.heads.get().is_none() && !a.failed.load(Acquire))
            else {
                return false;
            };
            match guard(|| Warmup::new(asset, &self.cfg, &self.counter)) {
                Ok(warm) => self.warm = Some(warm),
                Err(_) => asset.failed.store(true, Release),
            }
        }
        if let Some(warm) = &mut self.warm {
            match guard(|| warm.step(self.cfg.refill_frames as usize)) {
                Ok(false) => (),
                Ok(true) => self.warm = None,
                Err(_) => {
                    warm.asset.failed.store(true, Release);
                    self.warm = None;
                }
            }
        }
        true
    }
}
#[derive(Debug)]
struct Signals {
    stop: AtomicBool,
    idle: AtomicBool,
    cpu_ns: AtomicU64,
}
#[derive(Debug)]
pub struct Worker {
    cfg: KlangStreamingConfig,
    rings: Arc<[Ring]>,
    queue: mpsc::SyncSender<Request>,
    signal: Arc<Signals>,
    counter: Arc<AtomicU64>,
    #[cfg(not(target_arch = "wasm32"))]
    thread: Option<std::thread::JoinHandle<()>>,
    #[cfg(target_arch = "wasm32")]
    job: Box<Job>,
}
#[cfg(target_os = "macos")]
fn cpu() -> u64 {
    unsafe extern "C" {
        fn clock_gettime_nsec_np(clock: u32) -> u64;
    }
    // SAFETY: Darwin CLOCK_THREAD_CPUTIME_ID, only called by the worker.
    unsafe { clock_gettime_nsec_np(16) }
}
#[cfg(not(any(target_os = "macos", target_arch = "wasm32")))]
fn cpu() -> u64 {
    0
}

impl Worker {
    pub fn spawn(cfg: &KlangStreamingConfig) -> Outcome<Self> {
        check(valid::streaming(cfg))?;
        let rings: Arc<[Ring]> = (0..cfg.max_streams)
            .map(|_| Ring::new(cfg.ring_frames))
            .collect();
        let (queue, inbox) = mpsc::sync_channel(QUEUE);
        let counter = Arc::new(AtomicU64::new(0));
        let signal = Arc::new(Signals {
            stop: false.into(),
            idle: false.into(),
            cpu_ns: 0.into(),
        });
        let job = Job {
            cfg: *cfg,
            inbox,
            rings: rings.clone(),
            assets: Vec::new(),
            active: (0..cfg.max_streams).map(|_| None).collect(),
            warm: None,
            buffer: vec![0.; cfg.refill_frames.min(SCRATCH_FRAMES) as usize * 2],
            counter: counter.clone(),
        };
        #[cfg(not(target_arch = "wasm32"))]
        let thread = {
            let signal = signal.clone();
            Some(
                std::thread::Builder::new()
                    .name("Klang decoder".into())
                    .spawn(move || {
                        let mut job = job;
                        let start = cpu();
                        while !signal.stop.load(Acquire) {
                            let again = job.turn();
                            signal.cpu_ns.store(cpu().saturating_sub(start), Relaxed);
                            if !again {
                                signal.idle.store(true, Release);
                                if job.rings.iter().any(Ring::active) {
                                    std::thread::park_timeout(Duration::from_millis(4));
                                } else if job.assets.is_empty() {
                                    std::thread::park();
                                } else {
                                    // The audio thread cannot wake anyone, and the control thread
                                    // may be busy loading a scene. Look in well before a head ends.
                                    std::thread::park_timeout(Duration::from_secs_f32(
                                        job.cfg.head_ms / 4000.,
                                    ));
                                }
                                signal.idle.store(false, Release);
                            }
                        }
                    })
                    .map_err(|_| KlangStatus::OutOfMemory)?,
            )
        };
        Ok(Self {
            cfg: *cfg,
            rings,
            queue,
            signal,
            counter,
            #[cfg(not(target_arch = "wasm32"))]
            thread,
            #[cfg(target_arch = "wasm32")]
            job: Box::new(job),
        })
    }
    fn wake(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(t) = &self.thread {
            t.thread().unpark();
        }
    }
    pub fn request(&self, request: Request) -> Outcome {
        self.queue
            .try_send(request)
            .map_err(|_| KlangStatus::CommandRingFull)?;
        self.wake();
        Ok(())
    }
    pub fn stop(self) {
        drop(self)
    }
    fn update(&mut self) {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe extern "C" {
                fn emscripten_get_now() -> f64;
            }
            // SAFETY: Unity Web uses Emscripten. This monotonic millisecond clock
            // is read only in the main-thread update, never by the render callback.
            let now = || unsafe { emscripten_get_now() };
            let until = now() + 2.;
            while now() < until && self.job.turn() {}
        }
        if self.signal.idle.load(Acquire) && self.rings.iter().any(Ring::active) {
            self.wake();
        }
    }
    fn ring_bytes(&self) -> usize {
        self.rings.len() * self.cfg.ring_frames as usize * 8
    }
    fn overhead(&self) -> usize {
        size_of::<Job>()
            + size_of::<Signals>()
            + QUEUE * (size_of::<Request>() + size_of::<usize>())
            + self.rings.len() * (size_of::<Ring>() + size_of::<Option<Playback>>())
            + self.cfg.refill_frames.min(SCRATCH_FRAMES) as usize * 8
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.signal.stop.store(true, Release);
        self.wake();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[derive(Debug, Default)]
struct State {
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
            Bytes::Provider(p) if stream => Input::Provider(p.clone()),
            Bytes::Borrowed(loan) => Input::Loan(loan),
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
        if input.bytes().is_empty() && !matches!(input, Input::File(..) | Input::Provider(_)) {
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
            heads: OnceLock::new(),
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
            if let Some(worker) = &state.worker {
                worker.wake();
            }
            return None;
        }
        Some(clip)
    }
    /// Media assets and their decoder state are accounted separately from engine infrastructure.
    pub fn heap_bytes(&self) -> usize {
        self.state.as_ref().map_or(0, |s| {
            size_of::<State>()
                + Media::bytes(s.worker.as_ref().map_or(0, |w| w.rings.len()))
                + s.worker
                    .as_ref()
                    .map_or(0, |w| w.ring_bytes() + w.overhead())
        })
    }
    pub fn worker_cpu_ns(&self) -> u64 {
        self.state
            .as_ref()
            .and_then(|s| s.worker.as_ref())
            .map_or(0, |w| w.signal.cpu_ns.load(Relaxed))
    }
    pub(crate) fn update(&mut self, desk: &mut Desk<'_>) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        self.supply.collect();
        let mut bytes = 0;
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
            } else if a.heads.get().is_some() {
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
