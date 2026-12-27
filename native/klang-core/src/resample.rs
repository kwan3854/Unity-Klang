//! Variable-rate reading of a source (section 4.1).
//!
//! | Ratio | Path |
//! |---|---|
//! | up to 1 | 4-point Hermite; at ratio 1 it is bit-exact |
//! | above 1 | Hermite at twice the output rate, then a 47-tap half-band |
//! | above 2, with octave copies | the row above on the copy for `floor(log2 ratio)` |
//!
//! Both paths are aligned in time: the oversampled one reads ahead by the half-band delay, along the
//! exact future positions of the playhead. That is why a [`Cursor`] knows the pitch ramp of the next
//! quantum as well as the current one.

use crate::dsp::{HalfBand, Playhead, hermite4};
use crate::rt::{QUANTUM, Stereo};
use alloc::boxed::Box;
#[cfg(test)]
use alloc::vec::Vec;

/// Source frames one interpolation pass can see.
const WINDOW: usize = 1024;
const MASK: usize = WINDOW - 1;
/// Q32.32 step of ratio 1.
pub const UNITY: u64 = 1 << 32;

/// Contiguous source audio around the read positions of one pass.
#[derive(Debug)]
pub struct Window {
    channels: [[f32; WINDOW + 4]; 2],
}

impl Window {
    /// Both channels of frames `offset..offset + count`.
    #[inline(always)]
    pub fn run(&mut self, offset: usize, count: usize) -> [&mut [f32]; 2] {
        self.channels.each_mut().map(|x| {
            x.get_mut(offset..)
                .and_then(|tail| tail.get_mut(..count))
                .unwrap_or_default()
        })
    }
}

/// A source the resampler can read.
pub trait Feed {
    fn channels(&self) -> usize;
    /// Stored copy to use for a Q32.32 step above 1.
    fn level_for(&self, step: u64) -> usize;
    /// `(up, down)`: frame `f` of the source is frame `(f << up) >> down` of the copy.
    fn scale(&self, level: usize) -> (u32, u32);
    /// Writes `count` frames of copy `level` from frame `first` on. Frames past a loop end are the
    /// frames playback would reach there.
    fn fill(&self, level: usize, first: i64, count: usize, window: &mut Window);
}

/// Read position of a voice: where it is, how fast it moves and how that changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub head: Playhead,
    /// Change of the step per sample in this quantum.
    pub delta: i64,
    /// The same for the next quantum.
    pub next_delta: i64,
}

/// Samples of the doubled-rate signal kept between quanta.
const EVEN: usize = HalfBand::EVEN_HISTORY;
const ODD: usize = HalfBand::ODD_HISTORY;
/// Positions computed before sample 0, to prime the history of a voice that starts mid-clip.
const LEAD: usize = 12;
const POSITIONS: usize = LEAD + 11 + QUANTUM;

/// Work memory shared by all voices of an engine.
#[derive(Debug)]
pub struct Scratch {
    window: Window,
    /// Read position at each output sample from `-LEAD` on, relative to the frame of the playhead.
    whole: [i64; POSITIONS],
    /// Read position half an output sample later.
    half: [i64; POSITIONS],
    even: [[f32; EVEN + QUANTUM]; 2],
    odd: [[f32; ODD + QUANTUM]; 2],
    old: Stereo,
}

impl Scratch {
    #[cfg(test)]
    pub(crate) fn window(&mut self) -> &mut Window {
        &mut self.window
    }

    pub fn new() -> Box<Self> {
        Box::new(Self {
            window: Window {
                channels: [[0.0; WINDOW + 4]; 2],
            },
            whole: [0; POSITIONS],
            half: [0; POSITIONS],
            even: [[0.0; EVEN + QUANTUM]; 2],
            odd: [[0.0; ODD + QUANTUM]; 2],
            old: [[0.0; QUANTUM]; 2],
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Path {
    Direct,
    Doubled(usize),
}

/// Per-voice resampler state.
#[derive(Clone, Copy, Debug)]
pub struct Resampler {
    path: Option<Path>,
    /// The history below continues the last quantum.
    primed: bool,
    even: [[f32; EVEN]; 2],
    odd: [[f32; ODD]; 2],
}

impl Default for Resampler {
    fn default() -> Self {
        Self {
            path: None,
            primed: false,
            even: [[0.0; EVEN]; 2],
            odd: [[0.0; ODD]; 2],
        }
    }
}

impl Resampler {
    /// Forgets the past, for a new source or after a jump.
    pub fn reset(&mut self) {
        self.path = None;
        self.primed = false;
    }

    /// Writes the samples `offset..` of one quantum. The playhead belongs to sample `offset`. Mono
    /// sources write the left channel only.
    pub fn render<F: Feed>(
        &mut self,
        feed: &F,
        cursor: &Cursor,
        half_band: &HalfBand,
        scratch: &mut Scratch,
        out: &mut Stereo,
        offset: usize,
    ) {
        let count = QUANTUM.saturating_sub(offset);
        let stereo = feed.channels() == 2;
        plan(cursor, count, scratch);
        let last = cursor
            .head
            .step
            .wrapping_add_signed(cursor.delta.wrapping_mul(count as i64));
        let fastest = cursor.head.step.max(last);
        let path = if fastest <= UNITY {
            Path::Direct
        } else {
            Path::Doubled(feed.level_for(fastest))
        };
        let frame = i64::from(cursor.head.frame());
        let previous = self.path.replace(path).unwrap_or(path);
        if previous == path {
            self.run(path, feed, frame, half_band, scratch, out, offset);
            return;
        }
        // The path changes during a pitch glide: crossfade over this quantum.
        let mut old = core::mem::replace(&mut scratch.old, [[0.0; QUANTUM]; 2]);
        self.run(previous, feed, frame, half_band, scratch, &mut old, offset);
        self.primed = false;
        self.run(path, feed, frame, half_band, scratch, out, offset);
        for (new, old) in out.iter_mut().zip(&old).take(1 + usize::from(stereo)) {
            for (index, (y, x)) in new.iter_mut().zip(old).enumerate().skip(offset) {
                let t = (index + 1) as f32 * (1.0 / QUANTUM as f32);
                *y = x + (*y - x) * t;
            }
        }
    }

    #[expect(clippy::too_many_arguments, reason = "internal, two callers")]
    #[inline]
    fn run<F: Feed>(
        &mut self,
        path: Path,
        feed: &F,
        frame: i64,
        half_band: &HalfBand,
        scratch: &mut Scratch,
        out: &mut Stereo,
        offset: usize,
    ) {
        let count = QUANTUM.saturating_sub(offset);
        let stereo = feed.channels() == 2;
        let Scratch {
            window,
            whole,
            half,
            even,
            odd,
            ..
        } = scratch;
        let Path::Doubled(level) = path else {
            let positions = part(whole, LEAD, count);
            let [left, right] = out.each_mut().map(|x| part_mut(x, offset, count));
            read(feed, 0, frame, positions, window, left, right);
            self.primed = false;
            return;
        };
        for (work, kept) in even.iter_mut().zip(&self.even) {
            work.iter_mut().zip(kept).for_each(|(y, x)| *y = *x);
        }
        for (work, kept) in odd.iter_mut().zip(&self.odd) {
            work.iter_mut().zip(kept).for_each(|(y, x)| *y = *x);
        }
        // Entry j of `odd` is the signal at sample j - 11, entry j of `even` half a sample earlier.
        let (first, extra) = if self.primed { (ODD, 0) } else { (0, ODD) };
        let positions = part(whole, LEAD - 11 + first, count + extra);
        let [left, right] = odd.each_mut().map(|x| part_mut(x, first, count + extra));
        read(feed, level, frame, positions, window, left, right);
        let (first, extra) = if self.primed { (EVEN, 0) } else { (0, EVEN) };
        let positions = part(half, LEAD - 12 + first, count + extra);
        let [left, right] = even.each_mut().map(|x| part_mut(x, first, count + extra));
        read(feed, level, frame, positions, window, left, right);

        for (channel, y) in out.iter_mut().enumerate().take(1 + usize::from(stereo)) {
            let (Some(even), Some(odd)) = (even.get(channel), odd.get(channel)) else {
                continue;
            };
            half_band.decimate(even, odd, part_mut(y, offset, count));
        }
        self.primed = true;
        for (kept, work) in self.even.iter_mut().zip(even.iter()) {
            let tail = work.iter().skip(count);
            kept.iter_mut().zip(tail).for_each(|(y, x)| *y = *x);
        }
        for (kept, work) in self.odd.iter_mut().zip(odd.iter()) {
            let tail = work.iter().skip(count);
            kept.iter_mut().zip(tail).for_each(|(y, x)| *y = *x);
        }
    }
}

#[inline(always)]
fn part<T>(x: &[T], start: usize, count: usize) -> &[T] {
    x.get(start..)
        .and_then(|tail| tail.get(..count))
        .unwrap_or_default()
}

#[inline(always)]
fn part_mut<T>(x: &mut [T], start: usize, count: usize) -> &mut [T] {
    x.get_mut(start..)
        .and_then(|tail| tail.get_mut(..count))
        .unwrap_or_default()
}

/// Exact read positions for this quantum and the look-ahead into the next.
#[inline]
fn plan(cursor: &Cursor, count: usize, scratch: &mut Scratch) {
    let start = i64::from(cursor.head.position as u32);
    let mut step = cursor.head.step as i64;
    let mut position = start.wrapping_sub(step.wrapping_mul(LEAD as i64));
    let pairs = scratch.whole.iter_mut().zip(&mut scratch.half);
    for (index, (whole, half)) in pairs.enumerate() {
        *whole = position;
        *half = position.wrapping_add(step >> 1);
        position = position.wrapping_add(step);
        if index >= LEAD {
            step = step.wrapping_add(if index < LEAD + count {
                cursor.delta
            } else {
                cursor.next_delta
            });
        }
    }
}

/// Interpolates copy `level` of the source at `positions` (Q32.32, relative to `frame`).
#[inline]
fn read<F: Feed>(
    feed: &F,
    level: usize,
    frame: i64,
    positions: &[i64],
    window: &mut Window,
    left: &mut [f32],
    right: &mut [f32],
) {
    let (up, down) = feed.scale(level);
    let (up, down) = (up & 1, down & 3);
    let origin = (frame << up) >> down;
    let rest = ((frame << up) & ((1 << down) - 1)) << (32 - down);
    let local = |position: i64| ((position << up) >> down).wrapping_add(rest);

    let mut done = 0;
    while let (Some(first), Some(last)) = (positions.get(done), positions.last()) {
        let first = (local(*first) >> 32).wrapping_sub(1);
        let span = (local(*last) >> 32).wrapping_sub(first).wrapping_add(3);
        let left_over = positions.len() - done;
        // A quantum needs more than one window only above 15 source frames per sample.
        let (count, span) = if span <= WINDOW as i64 {
            (left_over, span.max(4) as usize)
        } else {
            let share = left_over as i64 * (WINDOW as i64 / 2) / span.max(1);
            (share.max(1) as usize, WINDOW)
        };
        feed.fill(level, origin.wrapping_add(first), span, window);
        let positions = part(positions, done, count);
        let [a, b] = &window.channels;
        interpolate(a, positions, first, local, part_mut(left, done, count));
        if feed.channels() == 2 {
            interpolate(b, positions, first, local, part_mut(right, done, count));
        }
        done += count;
    }
}

#[inline(always)]
fn interpolate(
    window: &[f32; WINDOW + 4],
    positions: &[i64],
    first: i64,
    local: impl Fn(i64) -> i64,
    out: &mut [f32],
) {
    for (y, position) in out.iter_mut().zip(positions) {
        let position = local(*position);
        let index = (position >> 32).wrapping_sub(first).wrapping_sub(1) as usize & MASK;
        let t = (position as u32 >> 8) as f32 * (1.0 / 16_777_216.0);
        *y = hermite4(
            t,
            window[index],
            window[index + 1],
            window[index + 2],
            window[index + 3],
        );
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::abi::*;
    use crate::clip::{ClipData, ClipFeed};
    use crate::tests::sine;
    use core::f64::consts::TAU;

    pub fn clip(pcm: &[f32], channels: u32, flags: u32, region: Option<(u64, u64)>) -> ClipData {
        let (loop_start_frame, loop_end_frame) = region.unwrap_or((0, 0));
        let desc = KlangClipDesc {
            struct_size: size_of::<KlangClipDesc>() as u32,
            format: KLANG_FORMAT_F32,
            channels,
            flags,
            sample_rate: 48_000,
            frame_count: pcm.len() as u64 / u64::from(channels),
            loop_start_frame,
            loop_end_frame,
            ..Default::default()
        };
        // SAFETY: the slice has the stated length and is copied.
        unsafe { ClipData::build(&desc, pcm.as_ptr().cast()) }.unwrap()
    }

    /// Plays `feed` from `position` with a constant step and closed-form playhead.
    fn play(feed: &ClipFeed<'_>, position: u64, step: u64, quanta: usize) -> Vec<f32> {
        let half_band = HalfBand::new();
        let mut scratch = Scratch::new();
        let mut resampler = Resampler::default();
        let mut head = Playhead { position, step };
        let mut feed = *feed;
        let mut audio = Vec::new();
        for _ in 0..quanta {
            let mut out = [[0f32; QUANTUM]; 2];
            let cursor = Cursor {
                head,
                ..Default::default()
            };
            resampler.render(&feed, &cursor, &half_band, &mut scratch, &mut out, 0);
            audio.extend_from_slice(&out[0]);
            head.advance(QUANTUM as u64, 0);
            if feed.passes > 0 && head.wrap(feed.clip.region.start, feed.clip.region.end) > 0 {
                feed.wrapped = true;
            }
        }
        audio
    }

    fn step(ratio: f64) -> u64 {
        (ratio * UNITY as f64).round() as u64
    }

    /// Energy that is not the expected tone, in dB relative to a full-scale sine.
    fn unwanted_db(audio: &[f32], cycles_per_sample: f64) -> f64 {
        // Least-squares fit of a sine, a cosine and a constant.
        let basis = |i: usize| {
            let (s, c) = (TAU * cycles_per_sample * i as f64).sin_cos();
            [s, c, 1.0]
        };
        let mut m = [[0f64; 4]; 3];
        for (i, x) in audio.iter().enumerate() {
            let b = basis(i);
            for r in 0..3 {
                for c in 0..3 {
                    m[r][c] += b[r] * b[c];
                }
                m[r][3] += b[r] * f64::from(*x);
            }
        }
        for pivot in 0..3 {
            for row in 0..3 {
                if row != pivot {
                    let f = m[row][pivot] / m[pivot][pivot];
                    for c in 0..4 {
                        m[row][c] -= f * m[pivot][c];
                    }
                }
            }
        }
        let fit: Vec<f64> = (0..3).map(|r| m[r][3] / m[r][r]).collect();
        let energy: f64 = audio
            .iter()
            .enumerate()
            .map(|(i, x)| {
                let b = basis(i);
                (f64::from(*x) - fit[0] * b[0] - fit[1] * b[1] - fit[2]).powi(2)
            })
            .sum::<f64>()
            / audio.len() as f64;
        10.0 * (energy / 0.5).log10()
    }

    #[test]
    fn ratio_one_is_bit_exact() {
        let mut noise = crate::tests::Noise(7);
        let pcm: Vec<f32> = (0..4_096 * 2).map(|_| noise.next()).collect();
        for flags in [0, KLANG_CLIP_FLAG_HQ_2X, KLANG_CLIP_FLAG_PITCH_MIPS, 6] {
            let clip = clip(&pcm, 2, flags, None);
            let feed = ClipFeed {
                clip: &clip,
                passes: 0,
                wrapped: false,
                region: None,
            };
            let audio = play(&feed, 5 << 32, UNITY, 60);
            let left: Vec<f32> = pcm.chunks(2).skip(5).map(|f| f[0]).take(3_840).collect();
            assert!(audio == left, "flags {flags}");
        }
    }

    /// The quality table of section 4.1.
    #[test]
    fn resampler_meets_the_quality_table() {
        const RATIOS: [f64; 7] = [0.5, 0.75, 0.94, 1.06, 1.26, 1.5, 1.9];
        let table = [
            (0, [-91.7, -73.5, -55.0, -35.7, -24.0]),
            (KLANG_CLIP_FLAG_HQ_2X, [-109.8, -91.7, -73.5, -55.0, -43.8]),
        ];
        for (flags, limits) in table {
            for (khz, limit) in [1.0, 2.0, 4.0, 8.0, 12.0].into_iter().zip(limits) {
                let hz = khz * 1000.0;
                let clip = clip(&sine(hz, 1.0, 48_000), 1, flags, None);
                let feed = ClipFeed {
                    clip: &clip,
                    passes: 0,
                    wrapped: false,
                    region: None,
                };
                let worst = RATIOS
                    .into_iter()
                    .filter(|ratio| hz * ratio < 18_000.0)
                    .map(|ratio| {
                        let step = step(ratio);
                        let audio = play(&feed, 1_000 << 32, step, 300);
                        let exact = step as f64 / UNITY as f64;
                        unwanted_db(&audio[1_024..], hz * exact / 48_000.0)
                    })
                    .fold(f64::MIN, f64::max);
                println!("flags {flags} {khz} kHz: {worst:.1} dB (table {limit})");
                assert!(worst <= limit + 1.0, "{khz} kHz: {worst} vs {limit}");
            }
        }
    }

    #[test]
    fn octave_copies_keep_large_upshifts_clean() {
        let flags = KLANG_CLIP_FLAG_HQ_2X | KLANG_CLIP_FLAG_PITCH_MIPS;
        for (hz, limit) in [(4_000.0, -55.9), (8_000.0, -35.9)] {
            let clip = clip(&sine(hz, 1.0, 96_000), 1, flags, None);
            let feed = ClipFeed {
                clip: &clip,
                passes: 0,
                wrapped: false,
                region: None,
            };
            let audio = play(&feed, 1_000 << 32, step(2.6), 400);
            let cycles = hz * step(2.6) as f64 / UNITY as f64 / 48_000.0;
            let db = unwanted_db(&audio[1_024..], cycles);
            println!("ratio 2.6, {hz} Hz: {db:.1} dB");
            assert!(db <= limit + 1.0, "{hz}: {db}");
        }
    }

    /// A periodic loop must sound like an endless tone at every rate and with every stored copy.
    #[test]
    fn seamless_loops_have_no_seam() {
        // 40 periods of 1200 Hz are exactly 1600 frames.
        let pcm = sine(1_200.0, 0.5, 1_600 + 500);
        for flags in [0, KLANG_CLIP_FLAG_HQ_2X, 6] {
            for (region, start) in [((0, 1_600), 0), ((80, 1_680), 40)] {
                let clip = clip(&pcm, 1, flags, Some(region));
                for ratio in [1.0, 0.8, 1.3, 2.7] {
                    let feed = ClipFeed {
                        clip: &clip,
                        passes: u32::MAX,
                        wrapped: false,
                        region: None,
                    };
                    let step = step(ratio);
                    let audio = play(&feed, start << 32, step, 400);
                    let cycles = 1_200.0 * step as f64 / UNITY as f64 / 48_000.0;
                    let db = unwanted_db(&audio[256..], cycles);
                    let limit = if ratio == 1.0 { -120.0 } else { -80.0 };
                    assert!(db < limit, "flags {flags} {region:?} x{ratio}: {db}");
                }
            }
        }
    }

    /// A loop cut at a random point would click; the engine blends the seam.
    #[test]
    fn rough_loops_are_blended() {
        let pcm = sine(100.0, 0.5, 12_000);
        // 61 1/4 periods, with and without audio in front of the loop.
        for region in [(3_000, 3_000 + 29_400 / 4), (0, 29_400 / 4)] {
            let clip = clip(&pcm, 1, 0, Some(region));
            let feed = ClipFeed {
                clip: &clip,
                passes: u32::MAX,
                wrapped: false,
                region: None,
            };
            let audio = play(&feed, 0, UNITY, 600);
            let steepest = audio
                .windows(2)
                .fold(0f32, |peak, w| peak.max((w[1] - w[0]).abs()));
            let steady = 0.5 * TAU as f32 * 100.0 / 48_000.0;
            assert!(
                steepest < 2.0 * steady,
                "{region:?}: {steepest} vs {steady}"
            );
        }
    }

    #[test]
    fn pitch_glides_are_continuous_across_paths() {
        let clip = clip(&sine(1_000.0, 0.5, 96_000), 1, KLANG_CLIP_FLAG_HQ_2X, None);
        let feed = ClipFeed {
            clip: &clip,
            passes: 0,
            wrapped: false,
            region: None,
        };
        let half_band = HalfBand::new();
        let mut scratch = Scratch::new();
        let mut resampler = Resampler::default();
        let mut cursor = Cursor {
            head: Playhead {
                position: 100 << 32,
                step: step(0.7),
            },
            ..Default::default()
        };
        let mut audio = Vec::new();
        for i in 0..400 {
            let mut out = [[0f32; QUANTUM]; 2];
            resampler.render(&feed, &cursor, &half_band, &mut scratch, &mut out, 0);
            audio.extend_from_slice(&out[0]);
            cursor.head.advance(QUANTUM as u64, cursor.delta);
            cursor.delta = cursor.next_delta;
            // 0.7 to 1.9 and back, 20 ms each way.
            let up = i / 16 % 2 == 0;
            cursor.next_delta = (if up { 1 } else { -1 }) * (step(1.2) / 1_024) as i64;
        }
        let steepest = audio
            .windows(2)
            .fold(0f32, |peak, w| peak.max((w[1] - w[0]).abs()));
        // Steepest step of the highest pitch reached, 1.98.
        let limit = 0.5 * 2.0 * (TAU * 1_000.0 * 2.0 / 48_000.0 / 2.0).sin() as f32;
        assert!(steepest < limit, "{steepest} vs {limit}");
    }
}
