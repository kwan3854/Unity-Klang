//! Decoder filters from head-related transfer functions (SPEC 04 section 2.4).
//!
//! Runs on the control thread or in the editor, never on the audio thread. A [`HrtfSet`] comes from
//! the parametric head of SPEC 02 or from measurements; [`mag_ls`] and [`dual_band`] turn it into
//! [`Filters`].

use crate::binaural::{Align, BinauralPanner, OutputMode, common_delay};
use crate::dsp::{BLOCK, rate};
use crate::soundfield::{
    CHANNELS, Gains, HrtfTable, MAX_ORDER, MIRROR, Vec3, channels, degree, harmonics,
};
use crate::{BinauralCues, SOUND_SPEED_MPS};
use alloc::vec::Vec;
use core::f64::consts::{PI, TAU};
float_math!();

/// Directions that the parametric head is sampled in.
const DIRECTIONS: usize = 400;
/// Where the fit goes over from phase to magnitude.
const CROSSOVER_HZ: f64 = 2_000.;
/// Smallest singular value that the fit trusts, as a share of the largest.
const TRUST: f64 = 1e-3;
/// Fade at the end of the filters, at 48 kHz.
const FADE: f64 = 16.;

/// A complex number.
type C = [f64; 2];

fn mul([a, b]: C, [c, d]: C) -> C {
    [a * c - b * d, a * d + b * c]
}

fn sum(values: impl Iterator<Item = C>) -> C {
    values.fold([0.; 2], |[a, b], [c, d]| [a + c, b + d])
}

fn power([a, b]: C) -> f64 {
    a * a + b * b
}

/// Radix-2 transform in place. The length must be a power of two. The inverse is not scaled.
fn fourier(data: &mut [C], inverse: bool) {
    let n = data.len();
    let mut target = 0;
    for index in 1..n {
        let mut bit = n >> 1;
        while target & bit != 0 {
            target ^= bit;
            bit >>= 1;
        }
        target |= bit;
        if index < target {
            data.swap(index, target);
        }
    }
    let sign = if inverse { 1. } else { -1. };
    let mut half = 1;
    while half < n {
        let turn = sign * PI / half as f64;
        for part in data.chunks_mut(2 * half) {
            let (low, high) = part.split_at_mut(half);
            for (index, (a, b)) in low.iter_mut().zip(high).enumerate() {
                let (sin, cos) = (turn * index as f64).sin_cos();
                let t = mul(*b, [cos, sin]);
                (*a, *b) = ([a[0] + t[0], a[1] + t[1]], [a[0] - t[0], a[1] - t[1]]);
            }
        }
        half *= 2;
    }
}

/// Bins 0 to the middle of the transform of `x`, padded with zeros or cut to `size`.
fn spectrum(x: &[f32], size: usize) -> Vec<C> {
    let mut data = vec![[0.; 2]; size];
    for (to, x) in data.iter_mut().zip(x) {
        to[0] = f64::from(*x);
    }
    fourier(&mut data, false);
    data.truncate(size / 2 + 1);
    data
}

/// The real signal with these bins.
fn signal(bins: &[C], size: usize) -> Vec<f64> {
    let mut data = vec![[0.; 2]; size];
    for (index, bin) in bins.iter().enumerate() {
        if let Some(to) = data.get_mut(index) {
            *to = *bin;
        }
        if index > 0
            && let Some(to) = data.get_mut(size - index)
        {
            *to = [bin[0], -bin[1]];
        }
    }
    // Neither of these has room for a phase.
    for index in [0, size / 2] {
        if let Some(bin) = data.get_mut(index) {
            bin[1] = 0.;
        }
    }
    fourier(&mut data, true);
    data.iter().map(|x| x[0] / size as f64).collect()
}

/// Evenly spread directions.
pub fn fibonacci(count: usize) -> Vec<Vec3> {
    let golden = PI * (3. - 5f64.sqrt());
    (0..count)
        .map(|index| {
            let up = 1. - (2 * index + 1) as f64 / count as f64;
            let (sin, cos) = (golden * index as f64).sin_cos();
            let level = (1. - up * up).sqrt();
            [(level * sin) as f32, up as f32, (level * cos) as f32]
        })
        .collect()
}

/// Impulse responses of both ears for sources all around.
#[derive(Clone, Debug)]
pub struct HrtfSet {
    pub sample_rate: u32,
    /// Unit vectors from the head: right, up, forward.
    pub directions: Vec<Vec3>,
    /// Share of the sphere that each direction stands for. They add up to 1.
    pub weights: Vec<f64>,
    /// Left and right ear per direction. The sound of the middle of the head arrives after
    /// `latency_frames` in all of them.
    pub responses: Vec<[Vec<f32>; 2]>,
    pub latency_frames: f32,
    pub head_radius_m: f32,
    /// The right ear hears the mirror image of what the left ear hears.
    pub symmetric: bool,
}

/// The head of SPEC 02 as the voices with an HRTF of their own hear it.
#[derive(Clone, Copy, Debug)]
pub struct ParametricHead {
    pub sample_rate: u32,
    pub radius_m: f32,
}

impl ParametricHead {
    /// Length of its responses: 512 samples at 48 kHz.
    pub fn length(self) -> usize {
        (self.sample_rate as usize * 512 / 48_000).next_power_of_two()
    }

    /// Impulse responses for one direction. `None` at sample rates no engine accepts.
    pub fn response(self, direction: Vec3) -> Option<[Vec<f32>; 2]> {
        let mut panner = BinauralPanner::new(self.sample_rate)?;
        // Beyond the reach of the bass boost of close sources.
        let cues = BinauralCues::toward(direction, 2., self.radius_m);
        panner.set_cues(&cues, OutputMode::Headphones)?;
        let align = Align::full(self.sample_rate);
        let mut ears = [Vec::new(), Vec::new()];
        let mut x = [0.; BLOCK];
        x[0] = 1.;
        for _ in 0..self.length().div_ceil(BLOCK) {
            let mut out = [[0.; BLOCK]; 2];
            panner.process_aligned(&x, &align, &mut out);
            for (ear, out) in ears.iter_mut().zip(&out) {
                ear.extend_from_slice(out);
            }
            x = [0.; BLOCK];
        }
        Some(ears)
    }

    /// Its responses from all around.
    pub fn set(self) -> Option<HrtfSet> {
        let directions = fibonacci(DIRECTIONS);
        let responses = directions.iter().map(|d| self.response(*d));
        Some(HrtfSet {
            sample_rate: self.sample_rate,
            weights: vec![1. / DIRECTIONS as f64; DIRECTIONS],
            responses: responses.collect::<Option<_>>()?,
            directions,
            latency_frames: common_delay(self.sample_rate) as f32,
            head_radius_m: self.radius_m,
            symmetric: true,
        })
    }
}

/// Impulse responses of a decoder, as `klang_engine_set_hrtf_table` takes them.
#[derive(Clone, Debug)]
pub struct Filters {
    pub order: u32,
    pub taps: usize,
    pub symmetric: bool,
    pub latency_frames: f32,
    pub head_radius_m: f32,
    /// Ears, channels, taps. A symmetric head has one ear.
    pub coefficients: Vec<f32>,
}

impl Filters {
    /// Makes them ready for the audio thread.
    pub fn table(&self) -> Option<HrtfTable> {
        HrtfTable::new(
            self.order,
            self.symmetric,
            self.latency_frames,
            self.head_radius_m,
            &self.coefficients,
        )
    }

    /// Impulse responses of both ears for a source with these gains per channel.
    pub fn response(&self, gains: &Gains) -> [Vec<f32>; 2] {
        core::array::from_fn(|ear| {
            let count = channels(self.order);
            let first = if self.symmetric { 0 } else { ear * count };
            let filters = self.coefficients.chunks(self.taps).skip(first);
            let mut out = vec![0.; self.taps];
            for ((filter, gain), mirror) in filters.zip(gains).zip(MIRROR).take(count) {
                let sign = if self.symmetric && ear == 1 {
                    mirror
                } else {
                    1.
                };
                for (out, tap) in out.iter_mut().zip(filter) {
                    *out += gain * sign * tap;
                }
            }
            out
        })
    }
}

type Matrix = [[f64; CHANNELS]; CHANNELS];

/// Solves `a x = b` for a positive definite matrix of `n` rows, for every column of `b`.
fn solve(a: &Matrix, n: usize, b: &mut [[f64; CHANNELS]]) {
    // Cholesky.
    let mut l = [[0.; CHANNELS]; CHANNELS];
    for i in 0..n {
        for j in 0..=i {
            let rest = a[i][j] - (0..j).map(|k| l[i][k] * l[j][k]).sum::<f64>();
            l[i][j] = if i == j {
                rest.max(1e-30).sqrt()
            } else {
                rest / l[j][j]
            };
        }
    }
    for column in b {
        for i in 0..n {
            let known: f64 = (0..i).map(|k| l[i][k] * column[k]).sum();
            column[i] = (column[i] - known) / l[i][i];
        }
        for i in (0..n).rev() {
            let known: f64 = (i + 1..n).map(|k| l[k][i] * column[k]).sum();
            column[i] = (column[i] - known) / l[i][i];
        }
    }
}

/// Largest eigenvalue of a positive definite matrix.
fn largest(a: &Matrix, n: usize) -> f64 {
    let mut v = [1.; CHANNELS];
    let mut value = 0.;
    for _ in 0..100 {
        let next: [f64; CHANNELS] =
            core::array::from_fn(|i| (0..n).map(|j| a[i][j] * v[j]).sum::<f64>());
        value = next.iter().take(n).map(|x| x * x).sum::<f64>().sqrt();
        if value <= 0. {
            break;
        }
        v = next.map(|x| x / value);
    }
    value
}

/// Harmonics of the directions, and the matrix that fits channels to values in these directions:
/// `Y+ = (Y' W Y + (TRUST s)^2)^-1 Y' W` with the largest singular value `s`.
fn fit(set: &HrtfSet, count: usize) -> (Vec<[f64; CHANNELS]>, Vec<[f64; CHANNELS]>) {
    let y: Vec<[f64; CHANNELS]> = set
        .directions
        .iter()
        .map(|d| harmonics(*d).map(f64::from))
        .collect();
    let mut normal = [[0.; CHANNELS]; CHANNELS];
    for (y, w) in y.iter().zip(&set.weights) {
        for i in 0..count {
            for j in 0..count {
                normal[i][j] += w * y[i] * y[j];
            }
        }
    }
    let floor = TRUST * TRUST * largest(&normal, count);
    for (i, row) in normal.iter_mut().enumerate().take(count) {
        row[i] += floor;
    }
    let mut inverse: Vec<[f64; CHANNELS]> = y
        .iter()
        .zip(&set.weights)
        .map(|(y, w)| y.map(|y| w * y))
        .collect();
    solve(&normal, count, &mut inverse);
    (y, inverse)
}

/// One value per channel.
type Column = [C; CHANNELS];

fn project(inverse: &[[f64; CHANNELS]], values: &[C], count: usize) -> Column {
    core::array::from_fn(|channel| {
        if channel >= count {
            return [0.; 2];
        }
        let weighted = inverse.iter().zip(values);
        sum(weighted.map(|(row, [a, b])| [row[channel] * a, row[channel] * b]))
    })
}

fn evaluate(y: &[f64; CHANNELS], column: &Column, count: usize) -> C {
    let terms = y.iter().zip(column).take(count);
    sum(terms.map(|(y, [a, b])| [y * a, y * b]))
}

/// Magnitude least squares: below 2 kHz the phase is right, which carries the time between the ears,
/// and above it the magnitude, which carries the level between them and the colour.
///
/// `None` for an order or a set that makes no sense.
pub fn mag_ls(set: &HrtfSet, order: u32, taps: usize) -> Option<Filters> {
    let (count, size, spectra) = prepare(set, order, taps)?;
    let (y, inverse) = fit(set, count);
    let advance = -TAU * f64::from(set.latency_frames) / size as f64;
    let step = [advance.cos(), advance.sin()];
    let bins = size / 2 + 1;
    let mut filters = vec![[[[0.; 2]; CHANNELS]; 2]; bins];
    let mut previous: [Column; 2] = [[[0.; 2]; CHANNELS]; 2];
    let mut target = vec![[0.; 2]; y.len()];
    for (bin, filters) in filters.iter_mut().enumerate() {
        let hz = bin as f64 * f64::from(set.sample_rate) / size as f64;
        let share = ((hz.max(1e-3) / CROSSOVER_HZ).log2() + 0.5).clamp(0., 1.);
        let (mut wanted, mut reached) = (0., 0.);
        for (ear, filter) in filters.iter_mut().enumerate() {
            for (target, spectra) in target.iter_mut().zip(&spectra) {
                *target = spectra[ear][bin];
            }
            let phased = project(&inverse, &target, count);
            *filter = phased;
            if share > 0. {
                for (target, y) in target.iter_mut().zip(&y) {
                    // Carry the phase of the last bin on.
                    let guide = mul(evaluate(y, &previous[ear], count), step);
                    let scale = (power(*target) / power(guide).max(1e-300)).sqrt();
                    *target = guide.map(|x| x * scale);
                }
                let magnitudes = project(&inverse, &target, count);
                for (to, by) in filter.iter_mut().zip(magnitudes) {
                    *to = [
                        to[0] + share * (by[0] - to[0]),
                        to[1] + share * (by[1] - to[1]),
                    ];
                }
            }
            for ((y, spectra), w) in y.iter().zip(&spectra).zip(&set.weights) {
                wanted += w * power(spectra[ear][bin]);
                reached += w * power(evaluate(y, filter, count));
            }
        }
        let scale = (wanted / reached.max(1e-300)).sqrt().min(100.);
        for value in filters.as_flattened_mut() {
            *value = value.map(|x| x * scale);
        }
        previous = *filters;
    }
    assemble(set, order, taps, size, &filters)
}

/// Virtual loudspeakers with a filter for each degree: amplitudes that add up at low frequencies,
/// and the best energy vector at high ones. For comparison with [`mag_ls`].
pub fn dual_band(set: &HrtfSet, order: u32, taps: usize) -> Option<Filters> {
    let (count, size, spectra) = prepare(set, order, taps)?;
    let golden = 0.5 * (1. + 5f64.sqrt());
    let speakers: Vec<Vec3> = if order == 1 {
        crate::AXES.to_vec()
    } else {
        let scale = 1. / (1. + golden * golden).sqrt();
        let (a, b) = (scale as f32, (golden * scale) as f32);
        let corners = [[a, b], [a, -b], [-a, b], [-a, -b]];
        corners
            .into_iter()
            .flat_map(|[a, b]| [[0., a, b], [a, b, 0.], [b, 0., a]])
            .collect()
    };
    // The measurement closest to each loudspeaker.
    let nearest = speakers.iter().map(|speaker| {
        let near = |d: &Vec3| crate::dot(*d, *speaker);
        let closest = set.directions.iter().enumerate();
        closest
            .max_by(|(_, a), (_, b)| near(a).total_cmp(&near(b)))
            .map_or(0, |(index, _)| index)
    });
    let nearest: Vec<usize> = nearest.collect();
    let (ratios, corner): (&[f64], f64) = if order == 1 {
        (&[1., 0.577_35], corner(1.))
    } else {
        (&[1., 0.774_597, 0.4], corner(2.))
    };
    let total: f64 = ratios
        .iter()
        .enumerate()
        .map(|(n, r)| (2 * n + 1) as f64 * r * r)
        .sum();
    let level = (count as f64 / total).sqrt();
    let filters: Vec<[Column; 2]> = (0..size / 2 + 1)
        .map(|bin| {
            let hz = bin as f64 * f64::from(set.sample_rate) / size as f64;
            let low = 1. / (1. + (hz / corner).powi(4));
            core::array::from_fn(|ear| {
                core::array::from_fn(|channel| {
                    let n = degree(channel);
                    let Some(ratio) = ratios.get(n) else {
                        return [0.; 2];
                    };
                    let weight = (2 * n + 1) as f64 / speakers.len() as f64
                        * (low + (1. - low) * ratio * level);
                    sum(speakers.iter().zip(&nearest).map(|(speaker, index)| {
                        let gain = weight * f64::from(harmonics(*speaker)[channel]);
                        spectra[*index][ear][bin].map(|x| gain * x)
                    }))
                })
            })
        })
        .collect();
    assemble(set, order, taps, size, &filters)
}

/// Up to here a field of this order carries the phase around the head.
fn corner(order: f64) -> f64 {
    let side = (PI / (2. * order + 2.)).sin();
    f64::from(SOUND_SPEED_MPS) * order / (4. * 0.0875 * (order + 1.) * side)
}

type Spectra = Vec<[Vec<C>; 2]>;

/// Channels, size of the transform, and the set in the frequency domain.
fn prepare(set: &HrtfSet, order: u32, taps: usize) -> Option<(usize, usize, Spectra)> {
    rate(set.sample_rate)?;
    let longest = set.responses.iter().flatten().map(Vec::len).max()?;
    if !(1..=MAX_ORDER).contains(&order)
        || taps == 0
        || set.directions.len() != set.responses.len()
        || set.directions.len() != set.weights.len()
    {
        return None;
    }
    let size = longest.max(taps).max(64).next_power_of_two();
    let spectra = set.responses.iter();
    let spectra = spectra.map(|ears| ears.each_ref().map(|ear| spectrum(ear, size)));
    Some((channels(order), size, spectra.collect()))
}

/// Back to filters: `taps` long, with a soft end.
fn assemble(
    set: &HrtfSet,
    order: u32,
    taps: usize,
    size: usize,
    filters: &[[Column; 2]],
) -> Option<Filters> {
    let fade = (FADE * f64::from(set.sample_rate) / 48_000.).round() as usize;
    let filter = |ear: usize, channel: usize| -> Vec<f64> {
        let bins: Vec<C> = filters.iter().map(|ears| ears[ear][channel]).collect();
        let mut out = signal(&bins, size);
        out.truncate(taps);
        let count = fade.min(taps);
        for (index, x) in out.iter_mut().rev().take(count).enumerate() {
            let t = (index + 1) as f64 / (count + 1) as f64;
            *x *= 0.5 - 0.5 * (PI * t).cos();
        }
        out
    };
    let mut coefficients = Vec::with_capacity(2 * channels(order) * taps);
    if set.symmetric {
        for (channel, mirror) in MIRROR.iter().enumerate().take(channels(order)) {
            // What is left of a preference for one side goes away with the mean of both ears.
            let (left, right) = (filter(0, channel), filter(1, channel));
            let both = left.iter().zip(&right);
            let mean = both.map(|(l, r)| (0.5 * (l + f64::from(*mirror) * r)) as f32);
            coefficients.extend(mean);
        }
    } else {
        for ear in 0..2 {
            for channel in 0..channels(order) {
                coefficients.extend(filter(ear, channel).iter().map(|x| *x as f32));
            }
        }
    }
    Some(Filters {
        order,
        taps,
        symmetric: set.symmetric,
        latency_frames: set.latency_frames,
        head_radius_m: set.head_radius_m,
        coefficients,
    })
}
