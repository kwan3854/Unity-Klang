//! Render-side encoded media. Rings and caches are installed by the controller.
//! A reader never owns a reference count or a decoder that could free memory.
use crate::abi::*;
use crate::clip::ClipData;
use crate::events::Outbox;
use crate::resample::{Cursor, Feed, Window};
use crate::rt::{QUANTUM, at};
use crate::seat::Part;
use crate::stats::RingStats;
use crate::worker::{Asset, Heads, Ring};
use alloc::boxed::Box;
use alloc::sync::Arc;
use core::cell::RefCell;
use core::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use klang_codec::adpcm;
pub const CODECS: u32 = (klang_codec::VORBIS as u32 * KLANG_CAP_CODEC_VORBIS)
    | (klang_codec::OPUS as u32 * KLANG_CAP_CODEC_OPUS);
pub const CAPABILITIES: u32 = KLANG_CAP_ENCODED_CLIPS | CODECS;

#[derive(Debug)]
pub struct Encoded {
    pub(crate) asset: Arc<Asset>,
}
impl Encoded {
    pub fn heap_bytes(&self) -> usize {
        size_of::<Self>() + self.asset.bytes()
    }
    pub fn pending(&self) -> bool {
        self.asset.stream() && self.asset.heads().is_none() && !self.asset.failed.load(Acquire)
    }
}
/// Control to audio.
#[derive(Clone, Copy, Debug)]
pub enum Message {}

/// Who reads a clip. Every reader keeps its own decoder state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    /// A voice, or the tail that fades out in the lane it has left. Both have the same `voice`, and
    /// both read near the same position, so they can share a ring.
    Lane {
        lane: usize,
        voice: KlangVoiceId,
    },
    Stem {
        deck: usize,
        stem: usize,
    },
    Stinger {
        index: usize,
    },
}

/// Where a reader is in the clip.
#[derive(Clone, Copy, Debug)]
pub struct Place<'a> {
    pub cursor: &'a Cursor,
    /// Loop passes left, `u32::MAX` for ever.
    pub passes: u32,
    /// It has gone round at least once.
    pub wrapped: bool,
    pub offset: usize,
}

#[derive(Clone, Copy, Debug)]
struct Loop {
    start: u32,
    end: u32,
    passes: u32,
    wrapped: bool,
}
impl Loop {
    fn forward(self, frame: u64) -> (u32, u32) {
        if frame < u64::from(self.end) || self.passes == 0 {
            return (frame.min(u64::from(u32::MAX)) as u32, self.passes);
        }
        let length = u64::from(self.end.saturating_sub(self.start)).max(1);
        let count = (frame - u64::from(self.start)) / length;
        let (taken, passes) = if self.passes == u32::MAX {
            (count, u32::MAX)
        } else {
            let taken = count.min(u64::from(self.passes));
            (taken, self.passes - taken as u32)
        };
        ((frame - taken * length) as u32, passes)
    }
    fn map(self, frame: i64) -> Option<u32> {
        if self.wrapped && frame < i64::from(self.start) {
            let span = i64::from(self.end.saturating_sub(self.start)).max(1);
            return Some(
                (i64::from(self.start) + (frame - i64::from(self.start)).rem_euclid(span)) as u32,
            );
        }
        (frame >= 0).then(|| self.forward(frame as u64).0)
    }
}
/// Direct-mapped cache. A collision costs a bounded block decode, never
/// additional storage, even with every lane and both music decks in use.
const CACHES: usize = 24;
#[derive(Debug)]
struct Block {
    key: u64,
    block: usize,
    tail: [[i16; 3]; 2],
    tail_valid: bool,
    data: [[i16; adpcm::FRAMES]; 2],
}
impl Block {
    fn sample(&mut self, asset: &Asset, frame: usize) -> [f32; 2] {
        let block = frame / adpcm::FRAMES;
        let offset = frame % adpcm::FRAMES;
        let channels = asset.desc.channels as usize;
        if self.tail_valid
            && self.key == asset.key
            && block + 1 == self.block
            && offset >= adpcm::FRAMES - 3
        {
            return self
                .tail
                .map(|x| f32::from(at(&x, offset + 3 - adpcm::FRAMES)) / 32768.);
        }
        if self.key != asset.key || self.block != block {
            self.tail_valid = self.key == asset.key && self.block + 1 == block;
            for (ch, (pcm, tail)) in self
                .data
                .iter_mut()
                .zip(&mut self.tail)
                .take(channels)
                .enumerate()
            {
                if self.key == asset.key && self.block + 1 == block {
                    for (y, x) in tail.iter_mut().zip(pcm.iter().skip(adpcm::FRAMES - 3)) {
                        *y = *x;
                    }
                } else {
                    tail.fill(0);
                }
                let index = (block * channels + ch) * adpcm::BYTES;
                let bytes = asset
                    .input
                    .bytes()
                    .get(index..)
                    .and_then(|x| x.get(..adpcm::BYTES))
                    .unwrap_or_default();
                if !adpcm::decode(bytes, pcm) {
                    return [0.; 2];
                }
            }
            self.key = asset.key;
            self.block = block;
        }
        [
            f32::from(at(&self.data[0], offset)) / 32768.,
            f32::from(at(&self.data[1], offset)) / 32768.,
        ]
    }
}

#[derive(Debug)]
enum Source<'a> {
    Adpcm(&'a RefCell<Block>),
    Stream {
        ring: &'a Ring,
        heads: &'a Heads,
        read: u32,
        frame: u32,
        available: u32,
        started: u64,
    },
}
#[derive(Debug)]
pub struct EncodedFeed<'a> {
    asset: &'a Asset,
    region: Loop,
    source: Source<'a>,
    pub fade: Option<(f32, f32)>,
}
impl Feed for EncodedFeed<'_> {
    fn channels(&self) -> usize {
        self.asset.desc.channels as usize
    }
    fn level_for(&self, _: u64) -> usize {
        0
    }
    fn scale(&self, _: usize) -> (u32, u32) {
        (0, 0)
    }
    fn fill(&self, _: usize, first: i64, count: usize, window: &mut Window) {
        let [l, r] = window.run(0, count);
        let mut cache = match self.source {
            Source::Adpcm(c) => c.try_borrow_mut().ok(),
            _ => None,
        };
        for (i, (left, right)) in l.iter_mut().zip(r).enumerate() {
            let raw = first.wrapping_add(i as i64);
            let mapped = self
                .region
                .map(raw)
                .filter(|&frame| u64::from(frame) < self.asset.desc.frame_count);
            let pair = match (&self.source, mapped) {
                (Source::Adpcm(_), Some(f)) => cache
                    .as_mut()
                    .map_or([0.; 2], |b| b.sample(self.asset, f as usize)),
                (
                    Source::Stream {
                        ring,
                        heads,
                        read,
                        frame,
                        available,
                        started,
                    },
                    Some(f),
                ) => {
                    let offset = raw.wrapping_sub(i64::from(*frame));
                    let ch = self.channels();
                    let start = (f as usize).saturating_mul(ch);
                    if let Some(x) = heads.start.get(start..).filter(|x| x.len() >= ch) {
                        [at(x, 0), at(x, ch.saturating_sub(1))]
                    } else if offset < i64::from(*available)
                        && offset >= -512
                        && (*started as i64).saturating_add(offset) >= 0
                    {
                        let pos = read.wrapping_add(offset as u32) as usize;
                        ring.samples
                            .get(pos & ring.samples.len().wrapping_sub(1))
                            .map_or([0.; 2], |v| {
                                v.each_ref().map(|s| f32::from_bits(s.load(Relaxed)))
                            })
                    } else {
                        [0.; 2]
                    }
                }
                _ => [0.; 2],
            };
            *left = pair[0];
            *right = pair[1];
        }
    }
}

#[derive(Debug, Default)]
struct Slot {
    owner: Option<Reader>,
    key: u64,
    generation: u32,
    seen: bool,
    /// Next expected source frame and unrolled ring index. A change is a seek.
    expected: u32,
    passes: u32,
    region: (u32, u32),
    played: u64,
    delay: u32,
    gain: f32,
    resting: bool,
    event: Option<KlangEvent>,
}
impl Slot {
    fn matches(&self, reader: Reader, key: u64, frame: u32, region: Loop) -> bool {
        self.owner == Some(reader)
            && self.key == key
            && self.expected == frame
            && self.region == (region.start, region.end)
            && self.passes == region.passes
    }
}
#[derive(Debug)]
pub struct Media {
    rings: Arc<[Ring]>,
    slots: Box<[Slot]>,
    rate: u32,
    blocks: Box<[RefCell<Block>]>,
    stats: RingStats,
}
impl Part for Media {}
impl Media {
    pub(crate) fn new(rings: Arc<[Ring]>, rate: u32) -> Box<Self> {
        let slots = (0..rings.len()).map(|_| Slot::default()).collect();
        let blocks = (0..CACHES)
            .map(|_| {
                RefCell::new(Block {
                    key: 0,
                    block: 0,
                    data: [[0; adpcm::FRAMES]; 2],
                    tail: [[0; 3]; 2],
                    tail_valid: false,
                })
            })
            .collect();
        Box::new(Self {
            rings,
            slots,
            blocks,
            rate,
            stats: RingStats::default(),
        })
    }
    pub(crate) fn bytes(count: usize) -> usize {
        size_of::<Self>() + count * size_of::<Slot>() + CACHES * size_of::<RefCell<Block>>()
    }
    pub fn apply(&mut self, msg: &Message, _: u64) {
        match *msg {}
    }
    pub fn begin(&mut self, _: u64) {
        self.stats.active = 0;
        self.stats.fill_min = 1.;
        for slot in &mut self.slots {
            slot.seen = false;
        }
    }
    pub fn ring_stats(&self) -> RingStats {
        self.stats
    }
    fn slot_index(&self, reader: Reader) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| s.owner == Some(reader))
            .or_else(|| self.slots.iter().position(|s| s.owner.is_none()))
    }

    /// Reserve the incoming deck's real reader. Leave it stationary until
    /// feed_region takes over, including when waiting across multiple quanta.
    /// Returns whether the deck may start, or `None` without a ring to reserve.
    pub(crate) fn prepare_stem(
        &mut self,
        reader: Reader,
        encoded: &Encoded,
        frame: u32,
        passes: u32,
        bounds: (u32, u32),
    ) -> Option<bool> {
        let asset = &encoded.asset;
        let Some(heads) = asset.heads() else {
            return Some(false);
        };
        let i = self.slot_index(reader)?;
        let (slot, ring) = (self.slots.get_mut(i)?, self.rings.get(i)?);
        let rate = asset.desc.sample_rate;
        let region = Loop {
            start: bounds.0,
            end: bounds.1,
            passes,
            wrapped: false,
        };
        if !slot.matches(reader, asset.key, frame, region) || slot.played != 0 || slot.delay != 0 {
            *slot = Slot {
                owner: Some(reader),
                key: asset.key,
                generation: ring.activate(asset.key, frame, passes, bounds),
                expected: frame,
                region: bounds,
                passes,
                gain: 1.,
                ..Default::default()
            };
            ring.speed.store(rate, Relaxed);
            ring.ahead.store(true, Relaxed);
        }
        slot.seen = true;
        let head = heads.start.len() / (asset.desc.channels as usize).max(1);
        let cached = (head as u32).saturating_sub(frame);
        let buffered = ring.available(slot.generation, 0).max(cached);
        Some(
            buffered >= (rate / 20).min(ring.samples.len() as u32 / 2)
                || (passes == 0
                    && u64::from(frame) + u64::from(buffered) >= asset.desc.frame_count),
        )
    }
    pub fn feed<'a>(
        &'a mut self,
        reader: Reader,
        clip: &'a ClipData,
        encoded: &'a Encoded,
        place: &Place<'_>,
    ) -> Option<EncodedFeed<'a>> {
        self.feed_region(
            reader,
            clip,
            encoded,
            place,
            (clip.region.start, clip.region.end),
        )
    }
    pub fn feed_region<'a>(
        &'a mut self,
        reader: Reader,
        clip: &'a ClipData,
        encoded: &'a Encoded,
        place: &Place<'_>,
        bounds: (u32, u32),
    ) -> Option<EncodedFeed<'a>> {
        let asset = &encoded.asset;
        let frame = place.cursor.head.frame();
        let region = Loop {
            start: bounds.0,
            end: bounds.1,
            passes: place.passes,
            wrapped: place.wrapped,
        };
        if !asset.stream() {
            let i = match reader {
                Reader::Lane { lane, .. } => lane,
                Reader::Stem { deck, stem } => deck.wrapping_mul(8).wrapping_add(stem),
                Reader::Stinger { index } => index,
            };
            let source = Source::Adpcm(self.blocks.get(i % CACHES)?);
            return Some(EncodedFeed {
                asset,
                region,
                source,
                fade: None,
            });
        }
        if asset.failed.load(Acquire) {
            return None;
        }
        let Some(heads) = asset.heads() else {
            asset.waiting.store(true, Release);
            return None;
        };
        let i = self.slot_index(reader)?;
        let slot = self.slots.get_mut(i)?;
        let ring = self.rings.get(i)?;
        let channels = clip.channels().max(1);
        let head_frames = (heads.start.len() / channels) as u32;
        let speed = place.cursor.head.step as f32 / 4294967296.;
        let advance = (self.rate as f32 * speed) as u32;
        if !slot.matches(reader, asset.key, frame, region) {
            let cached = frame < head_frames;
            let delay = if cached { 0 } else { advance / 10 };
            let (start, passes) = region.forward(u64::from(frame) + u64::from(delay));
            let generation = ring.activate(asset.key, start, passes, bounds);
            *slot = Slot {
                owner: Some(reader),
                key: asset.key,
                generation,
                region: bounds,
                delay,
                gain: if cached && !asset.waiting.swap(false, Relaxed) {
                    1.
                } else {
                    0.
                },
                resting: !cached,
                ..Default::default()
            };
        }
        slot.seen = true;
        ring.speed.store(advance, Relaxed);
        ring.ahead.store(false, Relaxed);
        let mut end = place.cursor.head;
        end.advance(
            QUANTUM.saturating_sub(place.offset) as u64,
            place.cursor.delta,
        );
        let delta = end.frame().wrapping_sub(frame);
        (slot.expected, slot.passes) = region.forward(u64::from(frame) + u64::from(delta));
        let started = slot.played;
        let read = started as u32;
        let lead = slot.delay;
        slot.delay = lead.saturating_sub(delta);
        slot.played = started.wrapping_add(u64::from(delta.saturating_sub(lead)));
        if lead > 0 {
            return None;
        }
        ring.read.store(read, Release);
        let available = ring.available(slot.generation, read);
        let buffered = available.max(head_frames.saturating_sub(frame));
        self.stats.fill_min = self
            .stats
            .fill_min
            .min(buffered as f32 / ring.samples.len().max(1) as f32);
        let fade_frames = (self.rate / 200).max(1);
        let threshold = (advance / 200)
            .saturating_add(delta.saturating_mul(2))
            .max(4);
        if slot.resting && buffered >= (advance / 20).min(ring.samples.len() as u32 / 2) {
            slot.resting = false;
        } else if !slot.resting
            && buffered < threshold
            && !(place.passes == 0 && u64::from(frame) + u64::from(buffered) >= clip.frames)
        {
            slot.resting = true;
            self.stats.underruns = self.stats.underruns.saturating_add(1);
            slot.event = Some(KlangEvent {
                kind: KLANG_EVENT_STREAM_UNDERRUN,
                voice: if let Reader::Lane { voice, .. } = reader {
                    voice
                } else {
                    0
                },
                user_data: clip.user_data,
                value: threshold.saturating_sub(buffered) as f32,
                ..Default::default()
            });
        }
        if slot.resting && slot.gain <= 0. {
            return None;
        }
        let step = if slot.resting { -1. } else { 1. } / fade_frames as f32;
        let fade = if !slot.resting && slot.gain >= 1. {
            None
        } else {
            Some((slot.gain, step))
        };
        slot.gain = (slot.gain + step * QUANTUM as f32).clamp(0., 1.);
        let source = Source::Stream {
            ring,
            heads,
            read,
            frame,
            available,
            started,
        };
        Some(EncodedFeed {
            asset,
            region,
            source,
            fade,
        })
    }
    pub fn finish(&mut self, now: u64, outbox: &mut Outbox) {
        for (slot, ring) in self.slots.iter_mut().zip(self.rings.iter()) {
            if let Some(mut e) = slot.event.take() {
                e.sample_time = now;
                outbox.event(e);
            }
            if slot.seen {
                self.stats.active = self.stats.active.saturating_add(1);
            } else if slot.owner.take().is_some() {
                ring.activate(0, 0, 0, (0, 0));
            }
        }
        if self.stats.active == 0 {
            self.stats.fill_min = 0.;
        }
    }
}
