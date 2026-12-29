//! Non-real-time decoding. The host owns scheduling and all file handles.
use super::*;
use klang_codec::Format;
use klang_desktop::{Backing, Bank, Runner, Source, Task, mpsc};

impl Backing for Asset {
    fn bank(&self) -> Bank<'_> {
        match &self.input {
            Input::File(path, start, length) => Bank::File(path, *start, *length),
            Input::Provider(provider) => Bank::Provider(provider.as_ref()),
            input => Bank::Memory(input.bytes()),
        }
    }
}
const HISTORY: u32 = 512;
const SCRATCH_FRAMES: u32 = 4096;
const SEEK_PAGES: usize = 8;
type Decoder = klang_codec::Decoder<Source<Asset>>;
fn open(asset: &Arc<Asset>, counter: &Arc<AtomicU64>) -> Outcome<Decoder> {
    let d = Decoder::open(Source::open(asset, counter).map_err(|_| BAD)?).map_err(|_| BAD)?;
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
            let _ = self.asset.heads.set(core::mem::take(&mut self.heads));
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
pub struct Request(pub(super) Arc<Asset>);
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
    klang_desktop::guard(action).unwrap_or(Err(BAD))
}
impl core::fmt::Debug for Job {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Job")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}
impl Task for Job {
    fn active(&self) -> bool {
        self.rings.iter().any(Ring::active)
    }
    fn idle_poll_ms(&self) -> Option<f32> {
        (!self.assets.is_empty()).then_some(self.cfg.head_ms * 0.25)
    }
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
pub struct Worker {
    cfg: KlangStreamingConfig,
    pub(super) rings: Arc<[Ring]>,
    queue: mpsc::SyncSender<Request>,
    pub(super) runner: Runner,
    pub(super) counter: Arc<AtomicU64>,
}
impl Worker {
    pub fn spawn(cfg: &KlangStreamingConfig) -> Outcome<Self> {
        check(valid::streaming(cfg))?;
        let rings: Arc<[Ring]> = (0..cfg.max_streams)
            .map(|_| Ring::new(cfg.ring_frames))
            .collect();
        let (queue, inbox) = mpsc::sync_channel(QUEUE);
        let counter = Arc::new(AtomicU64::new(0));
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
        let runner = Runner::spawn(job).map_err(|_| KlangStatus::OutOfMemory)?;
        Ok(Self {
            cfg: *cfg,
            rings,
            queue,
            runner,
            counter,
        })
    }
    pub fn request(&self, request: Request) -> Outcome {
        self.queue
            .try_send(request)
            .map_err(|_| KlangStatus::CommandRingFull)?;
        self.runner.wake();
        Ok(())
    }
    pub fn stop(self) {
        drop(self)
    }
    pub(super) fn update(&mut self) {
        self.runner.update(|| self.rings.iter().any(Ring::active));
    }
    pub(super) fn ring_bytes(&self) -> usize {
        self.rings.len() * self.cfg.ring_frames as usize * 8
    }
    pub(super) fn overhead(&self) -> usize {
        size_of::<Job>()
            + Runner::OVERHEAD
            + QUEUE * (size_of::<Request>() + size_of::<usize>())
            + self.rings.len() * (size_of::<Ring>() + size_of::<Option<Playback>>())
            + self.cfg.refill_frames.min(SCRATCH_FRAMES) as usize * 8
    }
}
