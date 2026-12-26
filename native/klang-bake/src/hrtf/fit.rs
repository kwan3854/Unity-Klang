//! From measurements to decoder filters: colour, timing, and the size of the head.

use super::failed;
use super::sofa::Measured;
use crate::Failure;
use klang_spatial::hrtf::{Filters, HrtfSet, fibonacci, mag_ls};
use klang_spatial::soundfield::{Vec3, channels};
use klang_spatial::{SOUND_SPEED_MPS, common_delay};
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::f64::consts::{PI, TAU};
use std::fmt;
use std::sync::Arc;

/// A response begins where it gets this close to its peak: -20 dB.
const ONSET: f64 = 0.1;
/// Steps between two samples in the search for the beginning.
const FINE: usize = 8;
/// Limit of the correction of the colour.
const MOST_DB: f64 = 12.;
/// The level of a set is that of this range.
const HEARD_HZ: [f64; 2] = [200., 16_000.];
/// Sizes of heads that a voice with an HRTF of its own can have.
const RADIUS_M: [f64; 2] = [0.06, 0.11];
/// The largest hole around the head that the field may bridge. Many sets have nothing below.
const HOLE_DEG: f64 = 75.;

/// What the import found out, for the log.
#[derive(Clone, Debug)]
pub struct Report {
    pub used: usize,
    pub measured: usize,
    /// Largest angle between any direction and the next measurement.
    pub hole_deg: f64,
    /// Smallest and largest correction of the colour.
    pub correction_db: [f64; 2],
    pub head_radius_m: f64,
    /// How far the time between the ears is from that of a sphere of this size, RMS.
    pub misfit_us: f64,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [least, most] = self.correction_db;
        write!(
            f,
            "{} of {} directions, largest hole {:.0} degrees, colour corrected by {least:.1} to \
             {most:.1} dB, head radius {:.1} mm (time between the ears within {:.0} us RMS)",
            self.used,
            self.measured,
            self.hole_deg,
            1_000. * self.head_radius_m,
            self.misfit_us,
        )
    }
}

/// A transform of one size, both ways.
struct Fourier {
    there: Arc<dyn RealToComplex<f64>>,
    back: Arc<dyn ComplexToReal<f64>>,
}

impl Fourier {
    fn new(size: usize) -> Self {
        let mut planner = RealFftPlanner::new();
        Self {
            there: planner.plan_fft_forward(size),
            back: planner.plan_fft_inverse(size),
        }
    }

    /// Bins from 0 to the middle, of a signal that may be shorter than the transform.
    fn spectrum(&self, x: &[f32]) -> Vec<Complex<f64>> {
        self.transform(x.iter().map(|x| f64::from(*x)).collect())
    }

    fn transform(&self, mut time: Vec<f64>) -> Vec<Complex<f64>> {
        time.resize(self.there.len(), 0.);
        let mut bins = self.there.make_output_vec();
        // Both have the length that the plan asks for.
        let _ = self.there.process(&mut time, &mut bins);
        bins
    }

    /// Not scaled.
    fn signal(&self, bins: &[Complex<f64>]) -> Vec<f64> {
        let mut own = self.back.make_input_vec();
        for (to, bin) in own.iter_mut().zip(bins) {
            *to = *bin;
        }
        // Neither of these has room for a phase.
        for end in [0, own.len() - 1] {
            own[end].im = 0.;
        }
        let mut time = self.back.make_output_vec();
        let _ = self.back.process(&mut own, &mut time);
        time
    }
}

/// Where the response with this spectrum begins, in samples. `None` if it is silent. `back` is
/// [`FINE`] times longer than the response, of which the first `length` samples count.
fn onset(back: &Fourier, bins: &[Complex<f64>], length: usize) -> Option<f64> {
    let mut bins = bins.to_vec();
    if let Some(last) = bins.last_mut() {
        // It is about to have a mirror image.
        *last *= 0.5;
    }
    let mut fine = back.signal(&bins);
    fine.truncate(FINE * length);
    let peak = fine.iter().fold(0f64, |peak, x| peak.max(x.abs()));
    if peak <= 0. {
        return None;
    }
    let bar = ONSET * peak;
    let first = fine.iter().position(|x| x.abs() >= bar)?;
    let level = |index: usize| fine.get(index).map_or(0., |x| x.abs());
    let place = if first == 0 {
        0.
    } else {
        let (low, high) = (level(first - 1), level(first));
        (first - 1) as f64 + (bar - low) / (high - low).max(1e-300)
    };
    Some(place / FINE as f64)
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Share of the sphere that is closest to each direction, and the largest angle to the next one.
fn areas(directions: &[Vec3]) -> (Vec<f64>, f64) {
    let points = fibonacci((40 * directions.len()).clamp(20_000, 100_000));
    let mut areas = vec![0.; directions.len()];
    let mut least = 1f32;
    for point in &points {
        let mut nearest = (0, f32::MIN);
        for (index, direction) in directions.iter().enumerate() {
            let near = dot(*point, *direction);
            if near > nearest.1 {
                nearest = (index, near);
            }
        }
        if let Some(area) = areas.get_mut(nearest.0) {
            *area += 1. / points.len() as f64;
        }
        least = least.min(nearest.1);
    }
    (areas, f64::from(least.clamp(-1., 1.)).acos().to_degrees())
}

/// The measurements that count: all from about the same distance, the largest one, because a
/// soundfield knows directions only.
fn far(places: &[Vec3]) -> Option<(Vec<usize>, Vec<Vec3>)> {
    let distance = |place: &Vec3| dot(*place, *place).sqrt();
    let most = places.iter().map(distance).fold(0f32, f32::max);
    if most <= 0. || places.iter().any(|place| distance(place) <= 0.) {
        return None;
    }
    let far = places.iter().enumerate();
    let far = far.filter(|(_, place)| distance(place) >= 0.9 * most);
    Some(
        far.map(|(index, place)| (index, place.map(|x| x / distance(place))))
            .unzip(),
    )
}

/// Filter that makes the mean of all directions flat, and the range of its gain in dB without the
/// level. It has the least phase that goes with its gain, and so have microphones and loudspeakers,
/// so that what they did to the phase goes away too.
fn flatten(
    diffuse: &[f64],
    fourier: &Fourier,
    hz: impl Fn(usize) -> f64,
) -> (Vec<Complex<f64>>, [f64; 2]) {
    let decibels: Vec<f64> = diffuse.iter().map(|x| 10. * x.max(1e-30).log10()).collect();
    let heard = |bin: usize| (HEARD_HZ[0]..=HEARD_HZ[1]).contains(&hz(bin));
    // Every octave counts the same.
    let (mut level, mut count) = (0., 0.);
    for (bin, value) in decibels.iter().enumerate().skip(1) {
        if heard(bin) {
            level += value / bin as f64;
            count += 1. / bin as f64;
        }
    }
    let level = level / f64::max(count, 1e-300);
    let mut range = [f64::MAX, f64::MIN];
    let nepers: Vec<Complex<f64>> = (decibels.iter().enumerate())
        .map(|(bin, value)| {
            let gain = (level - value).clamp(-MOST_DB, MOST_DB);
            if heard(bin) {
                range = [range[0].min(gain), range[1].max(gain)];
            }
            Complex::new((gain - level) * std::f64::consts::LN_10 / 20., 0.)
        })
        .collect();
    // The logarithm of a filter with the least phase has nothing before time 0.
    let mut cepstrum = fourier.signal(&nepers);
    let size = cepstrum.len();
    for (index, x) in cepstrum.iter_mut().enumerate() {
        let once = index == 0 || 2 * index == size;
        let share = if once {
            1.
        } else if 2 * index < size {
            2.
        } else {
            0.
        };
        *x *= share / size as f64;
    }
    let bins = fourier.transform(cepstrum);
    (bins.iter().map(|bin| bin.exp()).collect(), range)
}

/// Fits a decoder to a head.
pub fn filters(measured: &Measured, order: u32, taps: usize) -> Result<(Filters, Report), Failure> {
    let rate = f64::from(measured.sample_rate);
    let latency = common_delay(measured.sample_rate) as f32;
    if latency >= taps as f32 {
        return Err(failed(format!(
            "at {rate} Hz the sound takes {latency} frames, so {taps} taps are not enough"
        )));
    }
    let far = far(&measured.places);
    let (chosen, directions) = far.ok_or_else(|| failed("a source sits inside of the head"))?;
    let least = 2 * channels(order);
    if chosen.len() < least {
        return Err(failed(format!(
            "{} directions are not enough for order {order}, which needs at least {least}",
            chosen.len()
        )));
    }
    let (weights, hole_deg) = areas(&directions);
    if hole_deg > HOLE_DEG {
        return Err(failed(format!(
            "the measurements leave a hole of {hole_deg:.0} degrees around the head"
        )));
    }

    let chosen: Vec<_> = (chosen.iter())
        .filter_map(|index| {
            let ears = measured.responses.get(*index)?;
            Some((*index, ears, measured.delays.get(*index)?))
        })
        .collect();
    let longest = measured.responses.iter().flatten().map(Vec::len).max();
    let longest = longest.unwrap_or_default();
    // As long as what the built-in head is sampled with.
    let kept = (measured.sample_rate as usize * 512 / 48_000).next_power_of_two();
    let size = (2 * longest).max(4 * kept).next_power_of_two();
    let (fourier, fine) = (Fourier::new(size), Fourier::new(FINE * size));

    // Colour: the mean of the power over all directions and both ears.
    let mut diffuse = vec![0.; size / 2 + 1];
    for ((_, ears, _), weight) in chosen.iter().zip(&weights) {
        for ear in *ears {
            for (sum, bin) in diffuse.iter_mut().zip(fourier.spectrum(ear)) {
                *sum += 0.5 * weight * bin.norm_sqr();
            }
        }
    }
    let hz = |bin: usize| bin as f64 * rate / size as f64;
    let (colour, correction_db) = flatten(&diffuse, &fourier, hz);

    // Timing: both ears move together, so that the middle between them gets the common delay.
    let fade = kept / 16;
    let mut onsets = Vec::with_capacity(chosen.len());
    let mut moved = Vec::with_capacity(chosen.len());
    for (index, ears, delays) in &chosen {
        let spectra = ears.each_ref().map(|ear| {
            let mut bins = fourier.spectrum(ear);
            for (bin, by) in bins.iter_mut().zip(&colour) {
                *bin *= by;
            }
            bins
        });
        let mut begin = [0.; 2];
        for (((begin, bins), ear), delay) in begin.iter_mut().zip(&spectra).zip(*ears).zip(*delays)
        {
            let silent = ear.iter().all(|x| *x == 0.);
            let place = onset(&fine, bins, ear.len()).filter(|_| !silent);
            let place = place.ok_or_else(|| failed(format!("response {index} is silent")))?;
            *begin = place + f64::from(*delay);
        }
        let mut out = [Vec::new(), Vec::new()];
        for ((out, mut bins), delay) in out.iter_mut().zip(spectra).zip(*delays) {
            let late = f64::from(latency) - 0.5 * (begin[0] + begin[1]) + f64::from(*delay);
            for (index, bin) in bins.iter_mut().enumerate() {
                *bin *= Complex::from_polar(1., -TAU * late * index as f64 / size as f64);
            }
            let mut time = fourier.signal(&bins);
            time.truncate(kept);
            for (index, x) in time.iter_mut().rev().take(fade).enumerate() {
                *x *= 0.5 - 0.5 * (PI * (index + 1) as f64 / (fade + 1) as f64).cos();
            }
            *out = time.iter().map(|x| (x / size as f64) as f32).collect();
        }
        onsets.push(begin);
        moved.push(out);
    }

    // The head whose ITD `r / c (asin(x) + x)` is closest to the measured one.
    let (mut product, mut square) = (0., 0.);
    let lateral = |direction: &Vec3| {
        let x = f64::from(direction[0]).clamp(-1., 1.);
        (x.asin() + x) / f64::from(SOUND_SPEED_MPS)
    };
    let itd = |[left, right]: &[f64; 2]| (left - right) / rate;
    let rows = || directions.iter().zip(&onsets).zip(&weights);
    for ((direction, onsets), weight) in rows() {
        product += weight * itd(onsets) * lateral(direction);
        square += weight * lateral(direction).powi(2);
    }
    let radius = product / f64::max(square, 1e-300);
    if radius < 0.5 * RADIUS_M[0] {
        return Err(failed(
            "sound from the right does not reach the right ear first, so the ears are swapped or \
             this is not a head",
        ));
    }
    let radius = radius.clamp(RADIUS_M[0], RADIUS_M[1]);
    let misfit = rows().map(|((direction, onsets), weight)| {
        weight * (itd(onsets) - radius * lateral(direction)).powi(2)
    });
    let misfit_us = 1e6 * misfit.sum::<f64>().sqrt();

    let used = directions.len();
    let set = HrtfSet {
        sample_rate: measured.sample_rate,
        directions,
        weights,
        responses: moved,
        latency_frames: latency,
        head_radius_m: radius as f32,
        symmetric: false,
    };
    let filters = mag_ls(&set, order, taps)
        .filter(|filters| filters.coefficients.iter().all(|x| x.is_finite()))
        .ok_or_else(|| failed("no decoder fits these measurements"))?;
    let report = Report {
        used,
        measured: measured.places.len(),
        hole_deg,
        correction_db,
        head_radius_m: radius,
        misfit_us,
    };
    Ok((filters, report))
}
