//! Filters for all channels of a soundfield at once, in the frequency domain.
//!
//! A filter is cut into parts of one block. Each part meets the two blocks of sound that it reaches,
//! and the second half of a product modulo `z^128 + 1` is free of what wraps around. A real product
//! of that kind is one complex transform of 64 points: `z^64` stands for `i`, so that the older block
//! becomes the real and the newer one the imaginary part.
//!
//! All channels go through a transform side by side, one lane for each, and every loop runs over
//! whole lanes. That is what a compiler turns into vectors without being told.

use crate::dsp::{BLOCK, Planar, fused};
use alloc::boxed::Box;
use core::f64::consts::PI;
float_math!();

/// Lanes of order 1 and of order 2, by ACN. Vectors come in fours, so the last three of the latter
/// stay silent.
const FIRST: usize = 4;
const SECOND: usize = 12;

/// One block of a field with its channels side by side: 0 to 3, 4 to 7, and the last one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frames {
    first: [[f32; 4]; BLOCK],
    second: [[f32; 4]; BLOCK],
    last: [f32; BLOCK],
}

impl Frames {
    pub const SILENCE: Self = Self {
        first: [[0.; 4]; BLOCK],
        second: [[0.; 4]; BLOCK],
        last: [0.; BLOCK],
    };

    #[inline]
    pub fn new([a, b, c, d, e, f, g, h, last]: &[[f32; BLOCK]; 9]) -> Self {
        let mut frames = Self {
            last: *last,
            ..Self::SILENCE
        };
        let points = a.iter().zip(b).zip(c.iter().zip(d));
        for (four, ((a, b), (c, d))) in frames.first.iter_mut().zip(points) {
            *four = [*a, *b, *c, *d];
        }
        let points = e.iter().zip(f).zip(g.iter().zip(h));
        for (four, ((e, f), (g, h))) in frames.second.iter_mut().zip(points) {
            *four = [*e, *f, *g, *h];
        }
        frames
    }

    /// One sample after the other, on four or twelve lanes.
    #[inline(always)]
    fn lanes<const L: usize>(&self) -> impl Iterator<Item = [f32; L]> {
        let points = self.first.iter().zip(&self.second).zip(&self.last);
        points.map(|(([a, b, c, d], [e, f, g, h]), i)| {
            let all = [*a, *b, *c, *d, *e, *f, *g, *h, *i, 0., 0., 0.];
            core::array::from_fn(|lane| if lane < SECOND { all[lane] } else { 0. })
        })
    }
}

/// One value per point and lane.
type Half<const L: usize> = [[f32; L]; BLOCK];

/// One transform per lane.
#[derive(Clone, Copy, Debug)]
struct Spectra<const L: usize> {
    re: Half<L>,
    im: Half<L>,
}

impl<const L: usize> Spectra<L> {
    const NOTHING: Self = Self {
        re: [[0.; L]; BLOCK],
        im: [[0.; L]; BLOCK],
    };
}

/// Cosine and sine.
type Turn = [f32; 2];

/// Factors of the transforms.
#[derive(Clone, Debug)]
pub struct Turns {
    /// `e^(i pi n / 128)`, which turns `z^64 = i` into `z^64 = 1`.
    weight: [Turn; BLOCK],
    /// First, second and third power per position, for the stages of 64 and 16 points.
    wide: [[Turn; 3]; 16],
    narrow: [[Turn; 3]; 4],
}

impl Default for Turns {
    fn default() -> Self {
        let turn = |angle: f64| [angle.cos() as f32, angle.sin() as f32];
        let powers = |n: usize, points: f64| {
            core::array::from_fn(|power| turn(-2. * PI * (n * (power + 1)) as f64 / points))
        };
        Self {
            weight: core::array::from_fn(|n| turn(PI * n as f64 / 128.)),
            wide: core::array::from_fn(|n| powers(n, 64.)),
            narrow: core::array::from_fn(|n| powers(n, 16.)),
        }
    }
}

/// The last stage has nothing to turn.
const REST: [[Turn; 3]; 1] = [[[1., 0.]; 3]];

#[inline(always)]
fn times(turns: bool, re: f32, im: f32, [cos, sin]: Turn) -> (f32, f32) {
    if turns {
        (fused(re, cos, -(im * sin)), fused(re, sin, im * cos))
    } else {
        (re, im)
    }
}

/// One stage of radix 4 in every part of `4 Q` points, from natural order towards reversed digits.
#[inline(always)]
fn forward<const L: usize, const Q: usize>(x: &mut Spectra<L>, turns: &[[Turn; 3]; Q]) {
    let re = x.re.as_chunks_mut::<Q>().0.as_chunks_mut::<4>().0;
    let im = x.im.as_chunks_mut::<Q>().0.as_chunks_mut::<4>().0;
    for ([ar, br, cr, dr], [ai, bi, ci, di]) in re.iter_mut().zip(im) {
        for (q, [one, two, three]) in turns.iter().enumerate() {
            let (ar, br, cr, dr) = (&mut ar[q], &mut br[q], &mut cr[q], &mut dr[q]);
            let (ai, bi, ci, di) = (&mut ai[q], &mut bi[q], &mut ci[q], &mut di[q]);
            for i in 0..L {
                let (sr, si) = (ar[i] + cr[i], ai[i] + ci[i]);
                let (tr, ti) = (ar[i] - cr[i], ai[i] - ci[i]);
                let (ur, ui) = (br[i] + dr[i], bi[i] + di[i]);
                // Times -i.
                let (vr, vi) = (bi[i] - di[i], dr[i] - br[i]);
                (ar[i], ai[i]) = (sr + ur, si + ui);
                (br[i], bi[i]) = times(Q > 1, sr - ur, si - ui, *two);
                (cr[i], ci[i]) = times(Q > 1, tr + vr, ti + vi, *one);
                (dr[i], di[i]) = times(Q > 1, tr - vr, ti - vi, *three);
            }
        }
    }
}

/// Takes one stage of [`forward`] back, except for a factor of 4.
#[inline(always)]
fn backward<const L: usize, const Q: usize>(x: &mut Spectra<L>, turns: &[[Turn; 3]; Q]) {
    let re = x.re.as_chunks_mut::<Q>().0.as_chunks_mut::<4>().0;
    let im = x.im.as_chunks_mut::<Q>().0.as_chunks_mut::<4>().0;
    for ([ar, br, cr, dr], [ai, bi, ci, di]) in re.iter_mut().zip(im) {
        for (q, turns) in turns.iter().enumerate() {
            let (ar, br, cr, dr) = (&mut ar[q], &mut br[q], &mut cr[q], &mut dr[q]);
            let (ai, bi, ci, di) = (&mut ai[q], &mut bi[q], &mut ci[q], &mut di[q]);
            let [one, two, three] = turns.map(|[cos, sin]| [cos, -sin]);
            for i in 0..L {
                let (br_, bi_) = times(Q > 1, br[i], bi[i], two);
                let (cr_, ci_) = times(Q > 1, cr[i], ci[i], one);
                let (dr_, di_) = times(Q > 1, dr[i], di[i], three);
                let (sr, si) = (ar[i] + br_, ai[i] + bi_);
                let (tr, ti) = (ar[i] - br_, ai[i] - bi_);
                let (ur, ui) = (cr_ + dr_, ci_ + di_);
                // Times i.
                let (vr, vi) = (di_ - ci_, cr_ - dr_);
                (ar[i], ai[i]) = (sr + ur, si + ui);
                (br[i], bi[i]) = (tr + vr, ti + vi);
                (cr[i], ci[i]) = (sr - ur, si - ui);
                (dr[i], di[i]) = (tr - vr, ti - vi);
            }
        }
    }
}

impl Turns {
    /// The older and the newer block of a field, on their way to a product.
    #[inline]
    fn transform<const L: usize>(&self, pair: [Option<&Frames>; 2], x: &mut Spectra<L>) {
        let [older, newer] = pair.map(|frames| frames.unwrap_or(&Frames::SILENCE).lanes::<L>());
        let points = x.re.iter_mut().zip(&mut x.im).zip(&self.weight);
        for (((re, im), turn), (older, newer)) in points.zip(older.zip(newer)) {
            for i in 0..L {
                (re[i], im[i]) = times(true, older[i], newer[i], *turn);
            }
        }
        forward(x, &self.wide);
        forward(x, &self.narrow);
        forward(x, &REST);
    }

    /// Leaves the newer block of a product in the imaginary part.
    #[inline]
    fn restore<const L: usize>(&self, x: &mut Spectra<L>) {
        backward(x, &REST);
        backward(x, &self.narrow);
        backward(x, &self.wide);
        for ((re, im), [cos, sin]) in x.re.iter().zip(&mut x.im).zip(&self.weight) {
            for i in 0..L {
                im[i] = fused(im[i], *cos, -(re[i] * sin));
            }
        }
    }
}

/// Not inlined: only the signature tells the compiler that the three do not overlap, and without
/// that it takes four times as long.
#[inline(never)]
fn multiply_add<const L: usize>(sum: &mut Spectra<L>, a: &Spectra<L>, b: &Spectra<L>) {
    let sum = sum.re.iter_mut().zip(&mut sum.im);
    let factors = a.re.iter().zip(&a.im).zip(b.re.iter().zip(&b.im));
    for ((re, im), ((ar, ai), (br, bi))) in sum.zip(factors) {
        for i in 0..L {
            re[i] = fused(-ai[i], bi[i], fused(ar[i], br[i], re[i]));
            im[i] = fused(ai[i], br[i], fused(ar[i], bi[i], im[i]));
        }
    }
}

/// Transforms that a field of order 2 has been through already. They save most of the work of the
/// next block, as long as it is the next one of the same field.
#[derive(Debug)]
pub struct Memory {
    spectra: Box<[Spectra<SECOND>]>,
    newest: usize,
    count: usize,
}

impl Memory {
    /// For filters that reach over so many blocks.
    pub fn new(blocks: usize) -> Self {
        Self {
            spectra: vec![Spectra::NOTHING; blocks.max(1)].into_boxed_slice(),
            newest: 0,
            count: 0,
        }
    }

    pub fn heap_bytes(&self) -> usize {
        size_of_val(&*self.spectra)
    }

    /// Another field comes next, or time has passed.
    pub fn forget(&mut self) {
        self.count = 0;
    }
}

/// [`Memory`] for the orders that have one.
trait Remember<const L: usize> {
    /// Makes room for the present block.
    fn next(&mut self) -> Option<&mut Spectra<L>>;
    /// What was the present block `back` blocks ago.
    fn past(&self, back: usize) -> Option<&Spectra<L>>;
}

impl Remember<SECOND> for Option<&mut Memory> {
    #[inline]
    fn next(&mut self) -> Option<&mut Spectra<SECOND>> {
        let memory = self.as_deref_mut()?;
        let places = memory.spectra.len().max(1);
        memory.newest = (memory.newest + 1) % places;
        memory.count = (memory.count + 1).min(places);
        memory.spectra.get_mut(memory.newest)
    }

    #[inline]
    fn past(&self, back: usize) -> Option<&Spectra<SECOND>> {
        let memory = self.as_deref()?;
        let places = memory.spectra.len().max(1);
        let place = (memory.newest + places).checked_sub(back)? % places;
        (back < memory.count).then(|| memory.spectra.get(place))?
    }
}

/// Order 1 is cheap enough.
impl Remember<FIRST> for () {
    fn next(&mut self) -> Option<&mut Spectra<FIRST>> {
        None
    }

    fn past(&self, _back: usize) -> Option<&Spectra<FIRST>> {
        None
    }
}

/// Filters for one or two sums over all channels.
#[derive(Clone, Debug)]
struct Filters<const L: usize> {
    /// One transform per part of the filters, for the first and then for the second sum.
    spectra: Box<[Spectra<L>]>,
    sums: usize,
}

impl<const L: usize> Filters<L> {
    fn new(taps: &[f32], sums: usize, channels: usize, count: usize, turns: &Turns) -> Self {
        let parts = count.div_ceil(BLOCK);
        let mut spectra = vec![Spectra::NOTHING; sums * parts];
        for (index, spectra) in spectra.iter_mut().enumerate() {
            let (sum, part) = (index / parts, index % parts);
            let mut blocks = [[0f32; BLOCK]; 9];
            for (channel, block) in blocks.iter_mut().enumerate().take(channels) {
                let first = (sum * channels + channel) * count;
                let filter = taps.get(first..first + count).unwrap_or_default();
                // The transforms there and back are 64 times too loud.
                for (to, x) in block.iter_mut().zip(filter.iter().skip(part * BLOCK)) {
                    *to = x / BLOCK as f32;
                }
            }
            turns.transform([Some(&Frames::new(&blocks)), None], spectra);
        }
        Self {
            spectra: spectra.into_boxed_slice(),
            sums,
        }
    }

    fn sum(&self, index: usize) -> &[Spectra<L>] {
        let parts = self.spectra.len() / self.sums.max(1);
        let first = index * parts;
        self.spectra.get(first..first + parts).unwrap_or_default()
    }

    fn blend(&mut self, other: &Self, share: f32) {
        for (to, other) in self.spectra.iter_mut().zip(&other.spectra) {
            let halves = [(&mut to.re, &other.re), (&mut to.im, &other.im)];
            for (to, other) in halves {
                for (to, x) in to.as_flattened_mut().iter_mut().zip(other.as_flattened()) {
                    *to += share * (x - *to);
                }
            }
        }
    }
}

/// Runs a field through `S` filters. The results are in the imaginary part, still by channel.
#[inline]
fn products<'a, const L: usize, const S: usize>(
    turns: &Turns,
    filters: [&[Spectra<L>]; S],
    blocks: &impl Fn(usize) -> Option<&'a Frames>,
    memory: &mut impl Remember<L>,
) -> [Spectra<L>; S] {
    let mut sums = [Spectra::NOTHING; S];
    let mut spare = None;
    let parts = filters
        .iter()
        .map(|filter| filter.len())
        .fold(0, usize::max);
    for part in 0..parts {
        let pair = || [blocks(part + 1), blocks(part)];
        let kept = if part == 0 {
            memory.next().map(|x| {
                turns.transform(pair(), x);
                &*x
            })
        } else {
            memory.past(part)
        };
        let x = if let Some(x) = kept {
            x
        } else {
            let pair = pair();
            if pair.iter().all(Option::is_none) {
                continue;
            }
            let x = spare.insert(Spectra::NOTHING);
            turns.transform(pair, x);
            &*x
        };
        for (sum, filter) in sums.iter_mut().zip(&filters) {
            if let Some(filter) = filter.get(part) {
                multiply_add(sum, x, filter);
            }
        }
    }
    for (sum, filter) in sums.iter_mut().zip(&filters) {
        if !filter.is_empty() {
            turns.restore(sum);
        }
    }
    sums
}

/// Both ears from one sum, which the right ear hears mirrored, or from two.
#[inline(always)]
fn ears<const L: usize>(sums: &[Spectra<L>], [left, right]: &mut Planar) {
    match sums {
        [both] => {
            for ((left, right), lanes) in left.iter_mut().zip(right).zip(&both.im) {
                let (mut middle, mut side) = (0., 0.);
                for (lane, x) in lanes.iter().enumerate() {
                    if matches!(lane, 1 | 4 | 5) {
                        side += x;
                    } else {
                        middle += x;
                    }
                }
                (*left, *right) = (middle + side, middle - side);
            }
        }
        [one, other] => {
            for (ear, sum) in [(left, one), (right, other)] {
                for (x, lanes) in ear.iter_mut().zip(&sum.im) {
                    *x = lanes.iter().sum();
                }
            }
        }
        _ => {}
    }
}

/// Runs a field through up to two sets of filters, one for each half of `out`.
#[inline]
fn pairs<'a, const L: usize>(
    turns: &Turns,
    filters: [Option<&Filters<L>>; 2],
    blocks: &impl Fn(usize) -> Option<&'a Frames>,
    memory: &mut impl Remember<L>,
    out: &mut [Planar; 2],
) {
    match filters {
        [None, None] => {}
        [Some(one), None] if one.sums == 1 => {
            let [out, _] = out;
            ears(&products(turns, [one.sum(0)], blocks, memory), out);
        }
        _ => {
            let of = |place: usize, sum: usize| {
                let filters = filters.get(place).copied().flatten();
                filters.map_or(&[][..], |filters| filters.sum(sum))
            };
            let all = [of(0, 0), of(0, 1), of(1, 0), of(1, 1)];
            let sums = products(turns, all, blocks, memory);
            let places = sums.as_chunks::<2>().0.iter().zip(out);
            for (filters, (sums, out)) in filters.iter().zip(places) {
                let count = filters.map_or(0, |filters| filters.sums);
                ears(sums.get(..count).unwrap_or_default(), out);
            }
        }
    }
}

/// Filters of a decoder for any order.
#[derive(Clone, Debug)]
pub struct Bank(Orders);

#[derive(Clone, Debug)]
enum Orders {
    First(Filters<FIRST>),
    Second(Filters<SECOND>),
}

impl Bank {
    /// `taps` holds `sums` times `channels` filters of `count` taps each, by ACN. There is one sum
    /// for a symmetric head and one per ear for any other.
    pub fn new(taps: &[f32], sums: usize, channels: usize, count: usize, turns: &Turns) -> Self {
        Self(if channels <= FIRST {
            Orders::First(Filters::new(taps, sums, channels, count, turns))
        } else {
            Orders::Second(Filters::new(taps, sums, channels, count, turns))
        })
    }

    pub fn heap_bytes(&self) -> usize {
        match &self.0 {
            Orders::First(filters) => size_of_val(&*filters.spectra),
            Orders::Second(filters) => size_of_val(&*filters.spectra),
        }
    }

    /// Goes a share of the way to `other`. `false` if the two have different shapes, which leaves
    /// this one as it is.
    pub fn blend(&mut self, other: &Self, share: f32) -> bool {
        fn alike<const L: usize>(a: &Filters<L>, b: &Filters<L>) -> bool {
            a.sums == b.sums && a.spectra.len() == b.spectra.len()
        }
        match (&mut self.0, &other.0) {
            (Orders::First(to), Orders::First(other)) if alike(to, other) => to.blend(other, share),
            (Orders::Second(to), Orders::Second(other)) if alike(to, other) => {
                to.blend(other, share);
            }
            _ => return false,
        }
        true
    }
}

/// Runs a field through one or two banks and writes left and right for each.
///
/// `blocks` gives the sound, the newest block for 0 and older ones after that. `memory` is that of
/// the same field one block ago.
#[inline]
pub fn run<'a>(
    turns: &Turns,
    banks: [Option<&Bank>; 2],
    blocks: impl Fn(usize) -> Option<&'a Frames>,
    mut memory: Option<&mut Memory>,
    out: &mut [Planar; 2],
) {
    let first = banks.map(|bank| match bank {
        Some(Bank(Orders::First(filters))) => Some(filters),
        _ => None,
    });
    let second = banks.map(|bank| match bank {
        Some(Bank(Orders::Second(filters))) => Some(filters),
        _ => None,
    });
    if second.iter().all(Option::is_none)
        && let Some(memory) = &mut memory
    {
        memory.forget();
    }
    pairs(turns, first, &blocks, &mut (), out);
    pairs(turns, second, &blocks, &mut memory, out);
}
