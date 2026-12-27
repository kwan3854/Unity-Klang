//! PCM clips (section 4.3): storage, 2x and octave copies, loop seams and the level table.
//!
//! [`ClipData::build`] runs on a control thread and may take a while for long clips. Everything
//! else is total and safe for the audio thread.

use crate::abi::*;
use crate::dsp::{bessel_i0, hermite4, quarter_sine};
use crate::encoded::Encoded;
use crate::resample::{Feed, Window};
use crate::rt::{at, limit};
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::f64::consts::PI;
float_math!();

/// Frames covered by one entry of the level table.
const LEVEL_FRAMES: u64 = 4096;
/// Loudest sample a clip may contain (+60 dBFS). Anything above is damage, not audio.
pub(crate) const SAMPLE_LIMIT: f32 = 1000.0;
/// Fractional bits of positions inside a stored copy; octave copies need three.
const FRACTION: u32 = 8;

/// Interleaved samples, owned or borrowed from the caller until `CLIP_RELEASED`.
enum Pcm {
    F32(Box<[f32]>),
    I16(Box<[i16]>),
    BorrowedF32(*const f32, usize),
    BorrowedI16(*const i16, usize),
}

/// [`Pcm`] resolved to a slice.
#[derive(Clone, Copy)]
enum Samples<'a> {
    F32(&'a [f32]),
    I16(&'a [i16]),
}

const I16_SCALE: f32 = 1.0 / 32_768.0;

impl Samples<'_> {
    #[inline(always)]
    fn at(self, index: usize) -> f32 {
        match self {
            Self::F32(x) => at(x, index),
            Self::I16(x) => f32::from(at(x, index)) * I16_SCALE,
        }
    }
}

impl Pcm {
    #[inline(always)]
    fn samples(&self) -> Samples<'_> {
        match self {
            Self::F32(x) => Samples::F32(x),
            Self::I16(x) => Samples::I16(x),
            // SAFETY: `ClipData::build` requires the caller to keep `len` samples alive and
            // unchanged until the clip is released, and checked the alignment.
            Self::BorrowedF32(ptr, len) => unsafe {
                Samples::F32(core::slice::from_raw_parts(*ptr, *len))
            },
            // SAFETY: as above.
            Self::BorrowedI16(ptr, len) => unsafe {
                Samples::I16(core::slice::from_raw_parts(*ptr, *len))
            },
        }
    }

    fn owned_bytes(&self) -> usize {
        match self {
            Self::F32(x) => size_of_val(&**x),
            Self::I16(x) => size_of_val(&**x),
            _ => 0,
        }
    }
}

/// One stored copy. A frame of the clip sits at `(frame << up) >> down` in it.
struct Stored {
    pcm: Pcm,
    up: u32,
    down: u32,
    /// A filtered frame depends on its neighbours, and around a loop the neighbours are those across
    /// the seam. These interleaved strips replace the last frames before the loop end and the first
    /// after its start whenever playback really wraps there.
    tail: Box<[f32]>,
    head: Box<[f32]>,
}

/// What a filter reads outside the frames it is centred on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    /// The loop start follows the loop end.
    Tail,
    /// The loop end precedes the loop start.
    Head,
}

/// Loop points and how the jump between them is hidden.
#[derive(Clone, Copy, Debug, Default)]
pub struct LoopRegion {
    pub start: u32,
    pub end: u32,
    /// Frames before the loop end that are blended into the loop start, 0 for a clean seam.
    blend: u32,
    /// Without enough audio before the loop, the seam is closed by easing in this offset instead.
    seam: Option<[f32; 2]>,
}

/// An immutable clip.
pub struct ClipData {
    copies: Vec<Stored>,
    channels: usize,
    pub frames: u64,
    pub sample_rate: u32,
    pub region: LoopRegion,
    levels: Box<[f32]>,
    pub user_data: u64,
    /// Compressed audio in place of `copies`.
    encoded: Option<Box<Encoded>>,
}

// SAFETY: the data is never written after `build`, and borrowed PCM is only read.
unsafe impl Send for ClipData {}
// SAFETY: as above.
unsafe impl Sync for ClipData {}

impl core::fmt::Debug for ClipData {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ClipData")
            .field("frames", &self.frames)
            .field("channels", &self.channels)
            .field("sample_rate", &self.sample_rate)
            .finish_non_exhaustive()
    }
}

fn copied<T: Copy>(source: *const T, len: usize) -> Result<Box<[T]>, KlangStatus> {
    let mut data: Vec<T> = Vec::new();
    data.try_reserve_exact(len)
        .map_err(|_| KlangStatus::OutOfMemory)?;
    // SAFETY: `build` requires `len` readable samples at `source`, and the capacity was reserved.
    // Copying bytes has no alignment requirement.
    unsafe {
        core::ptr::copy_nonoverlapping(
            source.cast::<u8>(),
            data.as_mut_ptr().cast::<u8>(),
            len * size_of::<T>(),
        );
        data.set_len(len);
    }
    Ok(data.into_boxed_slice())
}

impl ClipData {
    pub(crate) fn compressed(desc: &KlangEncodedClipDesc, encoded: Encoded) -> Self {
        let end = encoded.asset.end();
        Self {
            copies: Vec::new(),
            channels: desc.channels as usize,
            frames: desc.frame_count,
            sample_rate: desc.sample_rate,
            region: LoopRegion {
                start: desc.loop_start_frame as u32,
                end,
                ..Default::default()
            },
            levels: Box::new([crate::dsp::db_to_gain(desc.rms_db)]),
            user_data: desc.user_data,
            encoded: Some(Box::new(encoded)),
        }
    }
    /// Validates `desc` and prepares the clip.
    ///
    /// # Safety
    /// `pcm` must point to `frame_count * channels` samples of the stated format. With
    /// `KLANG_CLIP_FLAG_BORROW_PCM` they must stay valid and unchanged for the life of the result.
    pub unsafe fn build(
        desc: &KlangClipDesc,
        pcm: *const core::ffi::c_void,
    ) -> Result<Self, KlangStatus> {
        const FLAGS: u32 =
            KLANG_CLIP_FLAG_BORROW_PCM | KLANG_CLIP_FLAG_HQ_2X | KLANG_CLIP_FLAG_PITCH_MIPS;
        if desc.struct_size as usize != size_of::<KlangClipDesc>() {
            return Err(KlangStatus::AbiMismatch);
        }
        if !matches!(desc.format, KLANG_FORMAT_F32 | KLANG_FORMAT_I16)
            || !(1..=2).contains(&desc.channels)
        {
            return Err(KlangStatus::UnsupportedFormat);
        }
        let hq = desc.flags & KLANG_CLIP_FLAG_HQ_2X != 0;
        let longest = if hq { u32::MAX / 2 } else { u32::MAX };
        let end = match desc.loop_end_frame {
            0 => desc.frame_count,
            end => end,
        };
        let valid = desc.flags & !FLAGS == 0
            && desc.reserved == 0
            && (8_000..=192_000).contains(&desc.sample_rate)
            && (1..=u64::from(longest)).contains(&desc.frame_count)
            && end <= desc.frame_count
            && desc.loop_start_frame < end;
        if !valid {
            return Err(KlangStatus::InvalidArgument);
        }
        let channels = desc.channels as usize;
        let len = usize::try_from(desc.frame_count)
            .ok()
            .and_then(|frames| frames.checked_mul(channels))
            .ok_or(KlangStatus::OutOfMemory)?;
        let width = if desc.format == KLANG_FORMAT_F32 {
            4
        } else {
            2
        };
        if pcm.is_null() || len > isize::MAX as usize / width {
            return Err(KlangStatus::InvalidArgument);
        }
        let borrow = desc.flags & KLANG_CLIP_FLAG_BORROW_PCM != 0;
        let pcm = if desc.format == KLANG_FORMAT_F32 {
            let pcm = pcm.cast::<f32>();
            if borrow {
                if !pcm.is_aligned() {
                    return Err(KlangStatus::InvalidArgument);
                }
                // SAFETY: aligned, byte length checked above, initialized by the caller.
                let samples = unsafe { core::slice::from_raw_parts(pcm, len) };
                if samples
                    .iter()
                    .any(|x| !x.is_finite() || x.is_subnormal() || x.abs() > SAMPLE_LIMIT)
                {
                    return Err(KlangStatus::InvalidArgument);
                }
                Pcm::BorrowedF32(pcm, len)
            } else {
                let mut data = copied(pcm, len)?;
                for x in &mut data {
                    // NaN becomes silence, runaway values are capped.
                    *x = if x.is_nan() {
                        0.0
                    } else {
                        limit(*x, -SAMPLE_LIMIT, SAMPLE_LIMIT)
                    };
                }
                Pcm::F32(data)
            }
        } else {
            let pcm = pcm.cast::<i16>();
            if borrow {
                if !pcm.is_aligned() {
                    return Err(KlangStatus::InvalidArgument);
                }
                Pcm::BorrowedI16(pcm, len)
            } else {
                Pcm::I16(copied(pcm, len)?)
            }
        };

        let mut clip = Self {
            copies: vec![Stored {
                pcm,
                up: 0,
                down: 0,
                tail: Box::default(),
                head: Box::default(),
            }],
            channels,
            frames: desc.frame_count,
            sample_rate: desc.sample_rate,
            region: LoopRegion::default(),
            levels: Box::default(),
            user_data: desc.user_data,
            encoded: None,
        };
        clip.levels = clip.measure();
        clip.region = clip.region_for(desc.loop_start_frame as u32, end as u32);
        if hq {
            // The doubled copy contains the original as its even frames, so it replaces it.
            let doubled = clip.doubled()?;
            clip.copies = vec![doubled];
        }
        if desc.flags & KLANG_CLIP_FLAG_PITCH_MIPS != 0 {
            for _ in 0..3 {
                let halved = clip.halved(hq)?;
                clip.copies.push(halved);
            }
        }
        Ok(clip)
    }

    /// Heap bytes including owned PCM.
    pub fn heap_bytes(&self) -> usize {
        self.copies
            .iter()
            .map(|copy| copy.pcm.owned_bytes() + size_of_val(&*copy.tail) * 2)
            .sum::<usize>()
            + size_of_val(&*self.levels)
            + self.encoded().map_or(0, Encoded::heap_bytes)
    }

    /// Compressed audio, for a clip that has to be read through [`crate::encoded::Media`].
    #[inline(always)]
    pub fn encoded(&self) -> Option<&Encoded> {
        self.encoded.as_deref()
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    fn base(&self) -> Samples<'_> {
        self.copies
            .first()
            .map_or(Samples::F32(&[]), |copy| copy.pcm.samples())
    }

    fn measure(&self) -> Box<[f32]> {
        let samples = self.base();
        (0..self.frames.div_ceil(LEVEL_FRAMES))
            .map(|block| {
                let first = block * LEVEL_FRAMES;
                let frames = LEVEL_FRAMES.min(self.frames - first) as usize;
                let range = first as usize * self.channels..;
                let energy: f64 = range
                    .take(frames * self.channels)
                    .map(|index| f64::from(samples.at(index)).powi(2))
                    .sum();
                (energy / (frames * self.channels) as f64).sqrt() as f32
            })
            .collect()
    }

    /// RMS around `frame`, looking one table entry ahead so a virtual voice is back in time for an
    /// onset.
    #[inline]
    pub fn rms_at(&self, frame: u32, looping: bool) -> f32 {
        if self.encoded.is_some() {
            return at(&self.levels, 0);
        }
        let next = u64::from(frame) + LEVEL_FRAMES;
        let next = if looping && next >= u64::from(self.region.end) {
            u64::from(self.region.start)
        } else {
            next
        };
        let level = |frame: u64| at(&self.levels, (frame / LEVEL_FRAMES) as usize);
        level(u64::from(frame)).max(level(next))
    }

    /// Finds out whether the jump from the loop end to its start would click, and if so how to hide
    /// it. A seamless loop is left bit-exact.
    /// `start < end <= frames`, and the first stored copy is the original.
    fn region_for(&self, start: u32, end: u32) -> LoopRegion {
        let mut region = LoopRegion {
            start,
            end,
            ..Default::default()
        };
        if self.encoded.is_some() {
            return region;
        }
        // In an `HQ_2X` clip the original frames are the even ones of the first copy.
        let up = self.copies.first().map_or(0, |copy| copy.up);
        let samples = self.base();
        let (start, end) = (start as usize, end as usize);
        let length = end - start;
        if length < 256 {
            return region;
        }
        let mut offset = [0f32; 2];
        let mut click = false;
        for (channel, offset) in offset.iter_mut().enumerate().take(self.channels) {
            let x = |frame: usize| samples.at((frame << up) * self.channels + channel);
            let steepest = (0..64).fold(0f32, |peak, i| {
                let tail = x(end - 2 - i) - x(end - 1 - i);
                peak.max(tail.abs())
                    .max((x(start + i + 1) - x(start + i)).abs())
            });
            let (last, first) = (x(end - 1), x(start));
            click |= (first - last).abs() > 2.0 * steepest + 1e-4;
            // What the first frame of the next pass misses to continue the line of the last two.
            *offset = first - (2.0 * last - x(end - 2));
        }
        if !click {
            return region;
        }
        let wanted = (self.sample_rate / 100) as usize;
        let blend = wanted.min(length / 2);
        if start >= blend {
            region.blend = blend as u32;
        } else {
            region.blend = (blend / 2) as u32;
            region.seam = Some(offset);
        }
        region
    }

    /// Loop points other than the clip's own, for a music track. `None` if they are out of range.
    pub fn loop_region(&self, start: u64, end: u64) -> Option<LoopRegion> {
        (start < end && end <= self.frames).then(|| self.region_for(start as u32, end as u32))
    }

    fn stored_frames(&self, copy: &Stored) -> usize {
        ((self.frames as usize) << copy.up).div_ceil(1 << copy.down)
    }

    /// Loop points in `copy`, rounded to whole frames.
    fn stored_loop(&self, copy: &Stored) -> (i64, i64) {
        let scale = |frame: u32| (i64::from(frame) << copy.up) >> copy.down;
        let start = scale(self.region.start);
        (start, scale(self.region.end).max(start + 1))
    }

    /// Stored frame `frame` as playback around the loop sees it.
    fn around_loop(&self, copy: &Stored, frame: i64, channel: usize, side: Side) -> f32 {
        let (start, end) = self.stored_loop(copy);
        let length = end - start;
        let frame = match side {
            Side::Tail if frame >= end => start + (frame - end) % length,
            Side::Head if frame < start => end - 1 - (start - 1 - frame) % length,
            _ => frame,
        };
        let strip = |strip: &[f32], index: i64| {
            usize::try_from(index)
                .ok()
                .and_then(|index| strip.get(index * self.channels + channel).copied())
        };
        let held = (copy.tail.len() / self.channels) as i64;
        strip(&copy.tail, frame - (end - held))
            .filter(|_| frame < end)
            .or_else(|| strip(&copy.head, frame - start))
            .or_else(|| {
                let index = usize::try_from(frame).ok()? * self.channels + channel;
                Some(copy.pcm.samples().at(index))
            })
            .unwrap_or_default()
    }

    /// Builds a new copy with twice (`up`) or half the rate of `source`. `filter(strip, centre)`
    /// computes the frame at `strip[centre]`, reading up to `reach` frames around it.
    fn derive(
        &self,
        source: &Stored,
        reach: usize,
        up: bool,
        filter: impl Fn(&[f32], usize) -> f32,
    ) -> Result<Stored, KlangStatus> {
        let source_frames = self.stored_frames(source);
        let frames = if up {
            source_frames * 2
        } else {
            source_frames.div_ceil(2)
        };
        let mut data: Vec<f32> = Vec::new();
        let total = frames
            .checked_mul(self.channels)
            .ok_or(KlangStatus::OutOfMemory)?;
        data.try_reserve_exact(total)
            .map_err(|_| KlangStatus::OutOfMemory)?;
        data.resize(total, 0.0);
        // New frame `index` from a strip whose entry `centre` is source frame 0.
        let compute = |strip: &[f32], index: i64, centre: i64| {
            let frame = if up { index >> 1 } else { index << 1 };
            let position = usize::try_from(frame + centre).unwrap_or(usize::MAX);
            if up && index & 1 == 0 {
                at(strip, position) // the original
            } else {
                filter(strip, position)
            }
        };
        let samples = source.pcm.samples();
        for channel in 0..self.channels {
            let mut strip = vec![0f32; source_frames + 2 * reach];
            for (frame, y) in strip.iter_mut().skip(reach).take(source_frames).enumerate() {
                *y = samples.at(frame * self.channels + channel);
            }
            let out = data.iter_mut().skip(channel).step_by(self.channels);
            for (index, y) in out.enumerate() {
                *y = compute(&strip, index as i64, reach as i64);
            }
        }
        let mut copy = Stored {
            pcm: match samples {
                Samples::F32(_) => Pcm::F32(data.into_boxed_slice()),
                Samples::I16(_) => Pcm::I16(
                    data.iter()
                        .map(|x| limit((x * 32_768.0).round(), -32_768.0, 32_767.0) as i16)
                        .collect(),
                ),
            },
            up: source.up + u32::from(up),
            down: source.down + u32::from(!up),
            tail: Box::default(),
            head: Box::default(),
        };
        let (start, end) = self.stored_loop(source);
        let (new_start, new_end) = self.stored_loop(&copy);
        let touched = if up { 2 * reach } else { reach / 2 };
        let held = touched.min((new_end - new_start) as usize / 2);
        if self.region.blend != 0 && self.region.seam.is_none() {
            return Ok(copy); // the blend already ends in the audio that leads into the loop
        }
        let reach = reach as i64;
        let mut strips = [Side::Tail, Side::Head].map(|side| {
            let mut strip = vec![0f32; held * self.channels];
            // Source frames around the seam, with enough margin for `held` new frames.
            let origin = match side {
                Side::Tail => end - 3 * reach,
                Side::Head => start - 2 * reach,
            };
            for channel in 0..self.channels {
                let context: Vec<f32> = (0..5 * reach)
                    .map(|i| self.around_loop(source, origin + i, channel, side))
                    .collect();
                let first = match side {
                    Side::Tail => new_end - held as i64,
                    Side::Head => new_start,
                };
                let out = strip.iter_mut().skip(channel).step_by(self.channels);
                for (index, y) in out.enumerate() {
                    *y = compute(&context, first + index as i64, -origin);
                }
            }
            strip.into_boxed_slice()
        });
        [copy.tail, copy.head] = strips.each_mut().map(core::mem::take);
        Ok(copy)
    }

    /// Doubled rate, for the `HQ_2X` flag: images move one octave up. Stopband above 90 dB.
    fn doubled(&self) -> Result<Stored, KlangStatus> {
        const PAIRS: usize = 48;
        let half = (2 * PAIRS) as f64;
        let mut taps: Vec<f64> = (0..PAIRS)
            .map(|pair| {
                let t = (2 * pair + 1) as f64;
                (PI * t / 2.0).sin() / (PI * t / 2.0)
                    * bessel_i0(9.0 * (1.0 - (t / half).powi(2)).sqrt())
            })
            .collect();
        let sum: f64 = taps.iter().sum();
        taps.iter_mut().for_each(|tap| *tap /= 2.0 * sum);
        let taps: Vec<f32> = taps.iter().map(|tap| *tap as f32).collect();
        let source = self.copies.first().ok_or(KlangStatus::InvalidState)?;
        self.derive(source, PAIRS + 1, true, |strip, frame| {
            let after = strip.get(frame + 1..).unwrap_or_default();
            let before = strip.get(..=frame).unwrap_or_default().iter().rev();
            taps.iter()
                .zip(after)
                .zip(before)
                .map(|((tap, a), b)| tap * (a + b))
                .sum()
        })
    }

    /// The next octave copy: half the rate and half the bandwidth of the last one.
    fn halved(&self, hq: bool) -> Result<Stored, KlangStatus> {
        let source = self.copies.last().ok_or(KlangStatus::InvalidState)?;
        // Content of the last copy ends at a quarter (HQ) or half of its rate. The stopband starts
        // at half of that.
        let (reach, edge) = if hq { (256, 0.125) } else { (128, 0.25) };
        let cutoff = edge * 0.915;
        let mut taps: Vec<f64> = (0..reach)
            .map(|k| {
                let t = k as f64;
                let ideal = if k == 0 {
                    2.0 * cutoff
                } else {
                    (2.0 * PI * cutoff * t).sin() / (PI * t)
                };
                ideal * bessel_i0(8.5 * (1.0 - (t / reach as f64).powi(2)).sqrt())
            })
            .collect();
        let sum = 2.0 * taps.iter().sum::<f64>() - taps.first().copied().unwrap_or_default();
        taps.iter_mut().for_each(|tap| *tap /= sum);
        let taps: Vec<f32> = taps.iter().map(|tap| *tap as f32).collect();
        let (centre, sides) = taps.split_first().ok_or(KlangStatus::InvalidState)?;
        self.derive(source, reach, false, |strip, frame| {
            let after = strip.get(frame + 1..).unwrap_or_default();
            let before = strip.get(..frame).unwrap_or_default().iter().rev();
            at(strip, frame) * centre
                + sides
                    .iter()
                    .zip(after)
                    .zip(before)
                    .map(|((tap, a), b)| tap * (a + b))
                    .sum::<f32>()
        })
    }

    /// Copies stored frames `first..` into both windows from `offset`, with silence outside.
    #[inline]
    fn copy_run(
        &self,
        copy: &Stored,
        first: i64,
        offset: usize,
        count: usize,
        window: &mut Window,
    ) {
        let [left, right] = window.run(offset, count);
        let lead = (first.wrapping_neg()).max(0).min(count as i64) as usize;
        left.fill(0.0);
        let start = first.max(0) as usize;
        let left = left.get_mut(lead..).unwrap_or_default();
        if self.channels == 1 {
            match copy.pcm.samples() {
                Samples::F32(x) => {
                    for (y, x) in left.iter_mut().zip(x.get(start..).unwrap_or_default()) {
                        *y = *x;
                    }
                }
                Samples::I16(x) => {
                    for (y, x) in left.iter_mut().zip(x.get(start..).unwrap_or_default()) {
                        *y = f32::from(*x) * I16_SCALE;
                    }
                }
            }
            return;
        }
        right.fill(0.0);
        let right = right.get_mut(lead..).unwrap_or_default();
        let start = start.wrapping_mul(2);
        match copy.pcm.samples() {
            Samples::F32(x) => {
                let (frames, _) = x.get(start..).unwrap_or_default().as_chunks::<2>();
                for ((l, r), x) in left.iter_mut().zip(right).zip(frames) {
                    [*l, *r] = *x;
                }
            }
            Samples::I16(x) => {
                let (frames, _) = x.get(start..).unwrap_or_default().as_chunks::<2>();
                for ((l, r), x) in left.iter_mut().zip(right).zip(frames) {
                    [*l, *r] = x.map(|v| f32::from(v) * I16_SCALE);
                }
            }
        }
    }

    /// Replaces the part of a run that `strip` covers. The strip starts `from` frames into the run.
    #[inline]
    fn overlay(&self, strip: &[f32], from: i64, offset: usize, count: usize, window: &mut Window) {
        let held = (strip.len() / self.channels.max(1)) as i64;
        if from >= count as i64 || from + held <= 0 {
            return;
        }
        let skip = from.wrapping_neg().max(0) as usize;
        let lead = from.max(0) as usize;
        for (channel, out) in window.run(offset, count).into_iter().enumerate() {
            if channel >= self.channels {
                break;
            }
            let frames = strip.chunks_exact(self.channels.max(1)).skip(skip);
            for (y, frame) in out.iter_mut().skip(lead).zip(frames) {
                *y = at(frame, channel);
            }
        }
    }

    /// One stored frame at a fixed-point position with [`FRACTION`] fractional bits.
    #[inline]
    fn sample_at(&self, copy: &Stored, position: i64, channel: usize) -> f32 {
        let samples = copy.pcm.samples();
        let frame = position >> FRACTION;
        let t = (position & ((1 << FRACTION) - 1)) as f32 * (1.0 / (1 << FRACTION) as f32);
        let x = |frame: i64| {
            if frame < 0 {
                0.0
            } else {
                samples.at((frame as usize).wrapping_mul(self.channels) + channel)
            }
        };
        if t == 0.0 {
            x(frame)
        } else {
            hermite4(t, x(frame - 1), x(frame), x(frame + 1), x(frame + 2))
        }
    }
}

/// A clip as one voice sees it: how often it still loops and whether it already has.
#[derive(Clone, Copy, Debug)]
pub struct ClipFeed<'a> {
    pub clip: &'a ClipData,
    /// Passes that still follow the current one; `u32::MAX` means forever.
    pub passes: u32,
    pub wrapped: bool,
    /// Loop points to use instead of the clip's own.
    pub region: Option<&'a LoopRegion>,
}

impl Feed for ClipFeed<'_> {
    #[inline]
    fn channels(&self) -> usize {
        self.clip.channels
    }

    #[inline]
    fn level_for(&self, step: u64) -> usize {
        let octave = (step >> 32).checked_ilog2().unwrap_or(0) as usize;
        octave.min(self.clip.copies.len().saturating_sub(1))
    }

    #[inline]
    fn scale(&self, level: usize) -> (u32, u32) {
        self.clip
            .copies
            .get(level)
            .map_or((0, 0), |copy| (copy.up & 1, copy.down & 3))
    }

    #[inline]
    fn fill(&self, level: usize, first: i64, count: usize, window: &mut Window) {
        let clip = self.clip;
        let Some(copy) = clip.copies.get(level) else {
            return;
        };
        if self.passes == 0 && !self.wrapped {
            clip.copy_run(copy, first, 0, count, window);
            return;
        }
        // Loop points in this copy, with fractional bits because an octave copy may put them
        // between two frames.
        let scale = |frame: u32| (i64::from(frame) << (FRACTION + copy.up)) >> (copy.down & 3);
        let region = self.region.unwrap_or(&clip.region);
        let (start, end) = (scale(region.start), scale(region.end));
        let length = (end - start).max(1);
        let passes = i64::from(self.passes);
        let mut filled = 0;
        while filled < count {
            let position = (first + filled as i64) << FRACTION;
            let mut pass = (position - start).div_euclid(length);
            if !self.wrapped || position >= start {
                pass = pass.max(0);
            }
            let pass = pass.min(passes);
            let shift = pass * length;
            let source = position - shift;
            let run = if pass < passes || self.passes == u32::MAX {
                let left = end - source;
                ((left + (1 << FRACTION) - 1) >> FRACTION).max(1) as usize
            } else {
                count
            }
            .min(count - filled);
            let wraps = pass < passes || self.passes == u32::MAX;
            if source & ((1 << FRACTION) - 1) == 0 {
                let first = source >> FRACTION;
                clip.copy_run(copy, first, filled, run, window);
                if !copy.tail.is_empty() && self.region.is_none() {
                    let held = (copy.tail.len() / clip.channels.max(1)) as i64;
                    if wraps {
                        let from = (end >> FRACTION) - held;
                        clip.overlay(&copy.tail, from - first, filled, run, window);
                    }
                    if self.wrapped || pass > 0 {
                        let from = start >> FRACTION;
                        clip.overlay(&copy.head, from - first, filled, run, window);
                    }
                }
            } else {
                for (channel, out) in window.run(filled, run).into_iter().enumerate() {
                    for (index, y) in out.iter_mut().enumerate().take(run) {
                        let position = source + ((index as i64) << FRACTION);
                        *y = clip.sample_at(copy, position, channel.min(clip.channels - 1));
                    }
                }
            }
            if region.blend != 0 && wraps {
                let blend = (i64::from(region.blend) << (FRACTION + copy.up)) >> (copy.down & 3);
                let from = end - blend;
                if source + ((run as i64) << FRACTION) > from {
                    for (channel, out) in window.run(filled, run).into_iter().enumerate() {
                        for (index, y) in out.iter_mut().enumerate() {
                            let position = source + ((index as i64) << FRACTION);
                            if position < from {
                                continue;
                            }
                            let t = (position - from) as f32 / blend.max(1) as f32;
                            *y = match region.seam {
                                Some(offset) => {
                                    *y + at(&offset, channel) * (t * t * (3.0 - 2.0 * t))
                                }
                                None => {
                                    let lead_in = clip.sample_at(
                                        copy,
                                        position - length,
                                        channel.min(clip.channels.saturating_sub(1)),
                                    );
                                    *y * quarter_sine(1.0 - t) + lead_in * quarter_sine(t)
                                }
                            };
                        }
                    }
                }
            }
            filled += run;
        }
    }
}
