//! Reference kernels: the normative form of the formulas in sections 4 to 6.

use crate::rt::{Block, QUANTUM, Stereo, limit};
use alloc::boxed::Box;
use core::f32::consts::{FRAC_PI_2, SQRT_2};
use core::f64::consts::PI;
float_math!();

/// Level reported for silence.
pub const SILENCE_DB: f32 = -144.0;

#[inline]
pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db * 0.05)
}

#[inline]
pub fn gain_to_db(gain: f32) -> f32 {
    if gain > 6.31e-8 {
        20.0 * gain.log10()
    } else {
        SILENCE_DB
    }
}

/// One-pole coefficient that closes 90 % of the distance to its target in `ms`.
pub fn t90_coefficient(ms: f32, sample_rate: f32) -> f32 {
    1.0 - (-core::f32::consts::LN_10 / (ms.max(0.01) * 0.001 * sample_rate)).exp()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fade {
    EqualPower,
    SCurve,
    Linear,
}

impl Fade {
    /// The curve for a fade of `frames` where `edge` frames are 1 ms. The other curves are up to
    /// pi / 2 times as steep as a line in one place, which can be heard in the shortest fades.
    pub fn gentle(self, frames: f32, edge: f32) -> Self {
        if frames < 1.3 * edge {
            Self::Linear
        } else {
            self
        }
    }

    pub fn from_abi(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::EqualPower),
            1 => Some(Self::SCurve),
            2 => Some(Self::Linear),
            _ => None,
        }
    }

    /// Fade-in gain at `t` in 0..=1. The matching fade-out is `gain(1.0 - t)`.
    #[inline]
    pub fn gain(self, t: f32) -> f32 {
        let t = limit(t, 0.0, 1.0);
        match self {
            Self::EqualPower => (t * FRAC_PI_2).sin(),
            Self::SCurve => t * t * (3.0 - 2.0 * t),
            Self::Linear => t,
        }
    }

    /// Multiplies `samples` by the fade-in gain at `t`, `t + step`, `t + 2 step`, ... A negative
    /// step gives the matching fade-out. Vectorises, unlike [`Self::gain`], and agrees within 4e-6.
    #[inline]
    pub fn apply(self, t: f32, step: f32, samples: &mut [f32]) {
        let ramp = |index: usize| limit(t + index as f32 * step, 0.0, 1.0);
        match self {
            Self::EqualPower => {
                for (index, sample) in samples.iter_mut().enumerate() {
                    *sample *= quarter_sine(ramp(index));
                }
            }
            Self::SCurve => {
                for (index, sample) in samples.iter_mut().enumerate() {
                    let t = ramp(index);
                    *sample *= t * t * (3.0 - 2.0 * t);
                }
            }
            Self::Linear => {
                for (index, sample) in samples.iter_mut().enumerate() {
                    *sample *= ramp(index);
                }
            }
        }
    }
}

/// `sin(t * pi / 2)` for `t` in 0..=1, within 4e-6.
#[inline(always)]
pub fn quarter_sine(t: f32) -> f32 {
    let x = t * t;
    let series = FRAC_PI_2
        + x * (-0.645_964_1 + x * (0.079_692_63 + x * (-0.004_681_754 + x * 0.000_160_441_2)));
    (t * series).min(1.0)
}

/// `x (27 + x^2) / (27 + 9 x^2)`, +/-1 beyond 3: unity slope at zero, never above 1.
#[inline(always)]
pub fn soft_clip(x: f32) -> f32 {
    let x = limit(x, -3.0, 3.0);
    let x2 = x * x;
    x * (27.0 + x2) / (27.0 + 9.0 * x2)
}

/// Source position in unsigned Q32.32 frames. All arithmetic is integer, so a virtual voice
/// advanced in closed form lands on exactly the position a real voice would have reached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Playhead {
    pub position: u64,
    pub step: u64,
}

impl Playhead {
    /// Q32.32 step for a pitch ratio, including sample-rate conversion.
    pub fn step_for(pitch: f32, source_rate: u32, engine_rate: u32) -> u64 {
        let ratio = f64::from(pitch) * f64::from(source_rate) / f64::from(engine_rate.max(1));
        (ratio * 4_294_967_296.0).round() as u64
    }

    /// Advances `frames` samples while the step changes by `delta` after every sample.
    #[inline]
    pub fn advance(&mut self, frames: u64, delta: i64) {
        let pairs = (frames.wrapping_mul(frames.wrapping_sub(1)) / 2) as i64;
        self.position = self
            .position
            .wrapping_add(self.step.wrapping_mul(frames))
            .wrapping_add_signed(delta.wrapping_mul(pairs));
        self.step = self
            .step
            .wrapping_add_signed(delta.wrapping_mul(frames as i64));
    }

    /// Wraps into the loop `start..end` (whole frames) and returns the number of wraps.
    #[inline]
    pub fn wrap(&mut self, start: u32, end: u32) -> u64 {
        let (start, end) = (u64::from(start) << 32, u64::from(end) << 32);
        if self.position < end || end <= start {
            return 0;
        }
        let length = end - start;
        let past = self.position - start;
        self.position = start + past % length;
        past / length
    }

    #[inline]
    pub fn frame(self) -> u32 {
        (self.position >> 32) as u32
    }

    #[inline]
    pub fn fraction(self) -> f32 {
        (self.position as u32 >> 8) as f32 * (1.0 / 16_777_216.0)
    }
}

/// 4-point cubic Hermite (Catmull-Rom) between `x0` and `x1`; returns `x0` exactly at `t == 0`.
#[inline(always)]
pub fn hermite4(t: f32, xm1: f32, x0: f32, x1: f32, x2: f32) -> f32 {
    let c1 = 0.5 * (x1 - xm1);
    let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
    let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
    ((c3 * t + c2) * t + c1) * t + x0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SvfKind {
    LowPass,
    HighPass,
    BandPass,
    Peak,
    LowShelf,
    HighShelf,
}

/// Target of the trapezoidal (zero-delay-feedback) state-variable filter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SvfCoefficients {
    pub g: f32,
    pub k: f32,
    pub m0: f32,
    pub m1: f32,
    pub m2: f32,
}

impl SvfCoefficients {
    /// Passes the input through while the filter state keeps tracking it.
    pub const THROUGH: Self = Self {
        g: 1.0,
        k: SQRT_2,
        m0: 1.0,
        m1: 0.0,
        m2: 0.0,
    };

    /// Same poles as `self`, but the output is the unfiltered input. Gliding to or from this turns
    /// a filter on or off without a click.
    pub fn through(self) -> Self {
        Self {
            m0: 1.0,
            m1: 0.0,
            m2: 0.0,
            ..self
        }
    }

    pub fn new(kind: SvfKind, hz: f32, gain_db: f32, q: f32, sample_rate: f32) -> Self {
        let hz = limit(hz, 10.0, sample_rate * 0.49);
        let g = (core::f32::consts::PI * hz / sample_rate).tan();
        let k = 1.0 / limit(q, 0.1, 40.0);
        let a = 10f32.powf(limit(gain_db, -48.0, 48.0) / 40.0);
        let (g, k, m0, m1, m2) = match kind {
            SvfKind::LowPass => (g, k, 0.0, 0.0, 1.0),
            SvfKind::HighPass => (g, k, 1.0, -k, -1.0),
            SvfKind::BandPass => (g, k, 0.0, k, 0.0),
            SvfKind::Peak => (g, k / a, 1.0, k / a * (a * a - 1.0), 0.0),
            SvfKind::LowShelf => (g / a.sqrt(), k, 1.0, k * (a - 1.0), a * a - 1.0),
            SvfKind::HighShelf => (g * a.sqrt(), k, a * a, k * (1.0 - a) * a, 1.0 - a * a),
        };
        Self { g, k, m0, m1, m2 }
    }

    /// `[a1, a2, a3]` of the update equations.
    #[inline(always)]
    pub fn feedback(self) -> [f32; 3] {
        let a1 = 1.0 / (1.0 + self.g * (self.g + self.k));
        let a2 = self.g * a1;
        [a1, a2, self.g * a2]
    }

    #[inline(always)]
    pub fn lerp(self, to: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            g: mix(self.g, to.g),
            k: mix(self.k, to.k),
            m0: mix(self.m0, to.m0),
            m1: mix(self.m1, to.m1),
            m2: mix(self.m2, to.m2),
        }
    }
}

/// One filter channel. Coefficients glide per sample, so modulation neither zips nor blows up.
#[derive(Clone, Copy, Debug)]
pub struct Svf {
    current: SvfCoefficients,
    s1: f32,
    s2: f32,
}

impl Svf {
    pub fn new(initial: SvfCoefficients) -> Self {
        Self {
            current: initial,
            s1: 0.0,
            s2: 0.0,
        }
    }

    /// Filters `buffer` in place while gliding linearly to `target`.
    #[inline]
    pub fn process(&mut self, target: SvfCoefficients, buffer: &mut [f32]) {
        let from = self.current;
        let scale = 1.0 / buffer.len().max(1) as f32;
        for (index, sample) in buffer.iter_mut().enumerate() {
            let c = from.lerp(target, (index + 1) as f32 * scale);
            let [a1, a2, a3] = c.feedback();
            let v3 = *sample - self.s2;
            let v1 = a1 * self.s1 + a2 * v3;
            let v2 = self.s2 + a2 * self.s1 + a3 * v3;
            self.s1 = 2.0 * v1 - self.s1;
            self.s2 = 2.0 * v2 - self.s2;
            *sample = c.m0 * *sample + c.m1 * v1 + c.m2 * v2;
        }
        self.current = target;
    }
}

/// Two channels of one filter. Runs a constant-coefficient loop while nothing moves.
#[derive(Clone, Copy, Debug)]
pub struct StereoSvf {
    current: SvfCoefficients,
    s1: [f32; 2],
    s2: [f32; 2],
}

impl Default for StereoSvf {
    fn default() -> Self {
        Self::new(SvfCoefficients::THROUGH)
    }
}

impl StereoSvf {
    pub fn new(initial: SvfCoefficients) -> Self {
        Self {
            current: initial,
            s1: [0.0; 2],
            s2: [0.0; 2],
        }
    }

    /// Clears the memory and starts from `initial`.
    pub fn reset(&mut self, initial: SvfCoefficients) {
        *self = Self::new(initial);
    }

    pub fn current(&self) -> SvfCoefficients {
        self.current
    }

    /// Filters one frame at position `t` of a glide to `target`. This is for filters inside a
    /// feedback loop; call [`Self::settle`] when the glide is over.
    #[inline(always)]
    pub fn tick(&mut self, target: SvfCoefficients, t: f32, x: &mut [f32; 2]) {
        let c = self.current.lerp(target, t);
        *x = self.advance(&c, &c.feedback(), *x);
    }

    pub fn settle(&mut self, target: SvfCoefficients) {
        self.current = target;
    }

    /// One frame of the first `C` channels.
    #[inline(always)]
    fn advance<const C: usize>(
        &mut self,
        c: &SvfCoefficients,
        a: &[f32; 3],
        x: [f32; C],
    ) -> [f32; C] {
        let mut y = [0f32; C];
        for (((y, x), s1), s2) in y.iter_mut().zip(x).zip(&mut self.s1).zip(&mut self.s2) {
            let v3 = x - *s2;
            let v1 = a[0] * *s1 + a[1] * v3;
            let v2 = *s2 + a[1] * *s1 + a[2] * v3;
            *s1 = 2.0 * v1 - *s1;
            *s2 = 2.0 * v2 - *s2;
            *y = c.m0 * x + c.m1 * v1 + c.m2 * v2;
        }
        y
    }

    /// Filters both channels in place while gliding to `target`.
    #[inline]
    pub fn process(&mut self, target: SvfCoefficients, audio: &mut Stereo) {
        Self::chain([(self, target)], audio);
    }

    /// Runs `N` filters one after the other on `C` channels. The result is the same as running
    /// them block by block, but the processor can work on all of them at once: a filter spends
    /// most of its time waiting for its own previous sample.
    #[inline]
    pub fn chain<const N: usize, const C: usize>(
        filters: [(&mut Self, SvfCoefficients); N],
        audio: &mut [Block; C],
    ) {
        let mut lanes = filters.each_ref().map(|(filter, _)| **filter);
        let targets = filters.each_ref().map(|(_, target)| *target);
        let still = lanes
            .iter()
            .zip(&targets)
            .all(|(lane, to)| lane.current == *to);
        let fixed = targets.map(|to| to.feedback());
        for index in 0..QUANTUM {
            let mut x = [0f32; C];
            for (x, channel) in x.iter_mut().zip(&*audio) {
                *x = channel[index];
            }
            if still {
                for ((lane, c), a) in lanes.iter_mut().zip(&targets).zip(&fixed) {
                    x = lane.advance(c, a, x);
                }
            } else {
                let t = (index + 1) as f32 * (1.0 / QUANTUM as f32);
                for (lane, to) in lanes.iter_mut().zip(&targets) {
                    let c = lane.current.lerp(*to, t);
                    x = lane.advance(&c, &c.feedback(), x);
                }
            }
            for (x, channel) in x.iter().zip(&mut *audio) {
                channel[index] = *x;
            }
        }
        for ((filter, to), lane) in filters.into_iter().zip(lanes) {
            *filter = Self {
                current: to,
                ..lane
            };
        }
    }
}

/// Half-band low-pass of 47 taps (Kaiser, beta 8) at twice the engine rate. Every second tap is
/// zero, so only the 12 symmetric pairs around the centre tap of 0.5 are stored.
#[derive(Clone, Copy, Debug)]
pub struct HalfBand {
    side: [f32; Self::PAIRS],
}

impl HalfBand {
    pub const PAIRS: usize = 12;
    /// Delay in samples at the doubled rate.
    pub const DELAY: usize = 23;
    /// Samples between the centre tap that a block needs beyond its own length.
    pub const ODD_HISTORY: usize = 22;
    pub const EVEN_HISTORY: usize = 23;

    pub fn new() -> Self {
        let half = Self::DELAY as f64 + 1.0;
        let weight = |pair: usize| {
            let t = (2 * pair + 1) as f64;
            (PI * t / 2.0).sin() / (PI * t) * bessel_i0(8.0 * (1.0 - (t / half).powi(2)).sqrt())
        };
        let sum: f64 = (0..Self::PAIRS).map(weight).sum();
        Self {
            // Both sides together carry the other half of the DC gain.
            side: core::array::from_fn(|pair| (weight(pair) / sum * 0.25) as f32),
        }
    }

    /// Low-passes and halves the rate. The centre tap for `out[n]` is `odd[n + 11]`; `even[n + 12]`
    /// is the sample after it.
    #[inline]
    pub fn decimate<const E: usize, const O: usize>(
        &self,
        even: &[f32; E],
        odd: &[f32; O],
        out: &mut [f32],
    ) {
        for (y, x) in out.iter_mut().zip(odd.iter().skip(11)) {
            *y = 0.5 * x;
        }
        for (pair, tap) in self.side.iter().enumerate() {
            let after = even.iter().skip(12 + pair);
            let before = even.iter().skip(11 - pair);
            for ((y, a), b) in out.iter_mut().zip(after).zip(before) {
                *y += tap * (a + b);
            }
        }
    }

    /// The new sample halfway between `x[n + 11]` and `x[n + 12]` of a doubled-rate signal.
    #[inline]
    pub fn between<const N: usize>(&self, x: &[f32; N], out: &mut [f32]) {
        out.fill(0.0);
        for (pair, tap) in self.side.iter().enumerate() {
            let after = x.iter().skip(12 + pair);
            let before = x.iter().skip(11 - pair);
            for ((y, a), b) in out.iter_mut().zip(after).zip(before) {
                *y += 2.0 * tap * (a + b);
            }
        }
    }
}

impl Default for HalfBand {
    fn default() -> Self {
        Self::new()
    }
}

/// Extra samples after a [`DelayLine`]'s ring that mirror its start, so a block read never wraps.
const MIRROR: usize = QUANTUM;

/// Power-of-two delay line. Indices are masked, so no delay can read outside the buffer; a delay
/// beyond the capacity wraps around.
#[derive(Clone, Debug)]
pub struct DelayLine {
    data: Box<[f32]>,
    mask: usize,
    write: usize,
}

impl DelayLine {
    /// Holds at least `frames` samples of delay plus one quantum.
    pub fn new(frames: usize) -> Self {
        let length = (frames + 2 * QUANTUM).next_power_of_two();
        Self {
            data: vec![0.0; length + MIRROR].into_boxed_slice(),
            mask: length - 1,
            write: 0,
        }
    }

    pub fn heap_bytes(&self) -> usize {
        size_of_val(&*self.data)
    }

    pub fn clear(&mut self) {
        self.data.fill(0.0);
    }

    #[inline(always)]
    fn put(&mut self, index: usize, value: f32) {
        let index = index & self.mask;
        // SAFETY: `data` has `mask + 1 + MIRROR` entries; `index <= mask`, and the mirrored index
        // is below `mask + 1 + MIRROR`.
        unsafe {
            *self.data.get_unchecked_mut(index) = value;
            if index < MIRROR {
                *self.data.get_unchecked_mut(index + self.mask + 1) = value;
            }
        }
    }

    #[inline(always)]
    pub fn push(&mut self, value: f32) {
        self.put(self.write, value);
        self.write = self.write.wrapping_add(1);
    }

    /// Sample pushed `delay` pushes before the last one.
    #[inline(always)]
    pub fn tap(&self, delay: usize) -> f32 {
        let index = self.write.wrapping_sub(1).wrapping_sub(delay) & self.mask;
        // SAFETY: `index <= mask < data.len()`.
        unsafe { *self.data.get_unchecked(index) }
    }

    /// Fractional [`Self::tap`] by cubic Hermite. `delay` is at least 1.
    #[inline(always)]
    pub fn hermite(&self, delay: f32) -> f32 {
        let delay = delay.max(1.0);
        let whole = delay as usize;
        let t = delay - whole as f32;
        hermite4(
            t,
            self.tap(whole.wrapping_sub(1)),
            self.tap(whole),
            self.tap(whole.wrapping_add(1)),
            self.tap(whole.wrapping_add(2)),
        )
    }

    #[inline]
    pub fn push_block(&mut self, block: &Block) {
        for (offset, value) in block.iter().enumerate() {
            self.put(self.write.wrapping_add(offset), *value);
        }
        self.write = self.write.wrapping_add(QUANTUM);
    }

    /// The quantum that lies `delay` samples before the next one to be pushed. `delay` is at least
    /// one quantum.
    #[inline(always)]
    pub fn block(&self, delay: usize) -> &Block {
        const SILENT: &Block = &[0.0; QUANTUM];
        let start = self.write.wrapping_sub(delay) & self.mask;
        self.data
            .get(start..)
            .and_then(|tail| tail.first_chunk())
            .unwrap_or(SILENT)
    }

    /// Adds [`Self::block`] times `gain` to `out`.
    #[inline(always)]
    pub fn mix_block(&self, delay: usize, gain: f32, out: &mut Block) {
        for (y, x) in out.iter_mut().zip(self.block(delay)) {
            *y += x * gain;
        }
    }

    /// Sample at the fractional position `delay` before entry `index` of the next block, by 6-point
    /// Lagrange. Its loss at 5 kHz is below 0.002 dB, so a modulated reverb line keeps its decay.
    #[inline(always)]
    pub fn lagrange(&self, index: usize, delay: f32) -> f32 {
        let whole = delay as usize;
        let t = delay - whole as f32;
        let base = self.write.wrapping_add(index).wrapping_sub(whole);
        let x = |back: usize| {
            // SAFETY: masked.
            unsafe {
                *self
                    .data
                    .get_unchecked(base.wrapping_add(2).wrapping_sub(back) & self.mask)
            }
        };
        // Nodes at -2, -1, 0, 1, 2, 3 samples of delay relative to `whole`.
        let [p2, p1, m1, m2, m3] = [t + 2.0, t + 1.0, t - 1.0, t - 2.0, t - 3.0];
        let (a, b, c) = (p2 * p1, m1 * m2, t * m3);
        x(0) * (p1 * b * c * (-1.0 / 120.0))
            + x(1) * (p2 * b * c * (1.0 / 24.0))
            + x(2) * (a * b * m3 * (-1.0 / 12.0))
            + x(3) * (a * m2 * c * (1.0 / 12.0))
            + x(4) * (a * m1 * c * (-1.0 / 24.0))
            + x(5) * (a * b * t * (1.0 / 120.0))
    }
}

/// FDN-8 line lengths in samples at 48 kHz and room size 1. All prime.
pub const FDN_DELAYS_48K: [u32; 8] = [1187, 1433, 1657, 1913, 2203, 2539, 2903, 3331];
/// Frequency at which the reverb's `HF_RATIO` holds.
pub const FDN_HF_REFERENCE_HZ: f32 = 5_000.0;

/// Orthonormal 8-point fast Hadamard transform, the FDN feedback matrix.
#[inline(always)]
pub fn hadamard8(x: [f32; 8]) -> [f32; 8] {
    let [a, b, c, d, e, f, g, h] = x;
    let [a, b, c, d, e, f, g, h] = [a + e, b + f, c + g, d + h, a - e, b - f, c - g, d - h];
    let [a, b, c, d, e, f, g, h] = [a + c, b + d, a - c, b - d, e + g, f + h, e - g, f - h];
    [a + b, a - b, c + d, c - d, e + f, e - f, g + h, g - h].map(|v| v * 0.353_553_4)
}

/// Per-line decay filter `y = gain * (1 - pole) * x + pole * y1` for a line of `delay` samples.
/// Decays 60 dB in `rt60` at DC and in `rt60 * hf_ratio` at [`FDN_HF_REFERENCE_HZ`].
pub fn fdn_damping(delay: f32, rt60: f32, hf_ratio: f32, sample_rate: f32) -> (f32, f32) {
    let gain =
        |seconds: f32| 10f64.powf(-3.0 * f64::from(delay) / f64::from(seconds * sample_rate));
    let rt60 = limit(rt60, 0.2, 12.0);
    let dc = gain(rt60);
    let r2 = (gain(rt60 * limit(hf_ratio, 0.1, 1.0)) / dc).powi(2);
    if r2 > 0.999_999 {
        return (dc as f32, 0.0);
    }
    let cos = (2.0 * PI * f64::from(FDN_HF_REFERENCE_HZ) / f64::from(sample_rate)).cos();
    let b = 1.0 - r2 * cos;
    let pole = (b - (b * b - (1.0 - r2).powi(2)).sqrt()) / (1.0 - r2);
    (dc as f32, pole as f32)
}

/// Taps per phase of the 8x true-peak interpolator.
pub const TRUE_PEAK_TAPS: usize = 32;
const TRUE_PEAK_PHASES: usize = 8;
/// Delay from a sample entering the detector to the peak interval that starts at it.
pub const TRUE_PEAK_DELAY: usize = TRUE_PEAK_TAPS / 2;

/// Modified Bessel function of order zero, for Kaiser windows.
pub fn bessel_i0(x: f64) -> f64 {
    let mut term = 1.0;
    (1..32).fold(1.0, |sum, k| {
        term *= (x / (2.0 * f64::from(k))).powi(2);
        sum + term
    })
}

/// 8x oversampling peak detector (Kaiser-windowed sinc, BS.1770 Annex 2 method). A 4x, 16-tap
/// version let full-band noise pass 1.2 dB over the ceiling.
#[derive(Clone, Debug)]
pub struct TruePeakDetector {
    /// Oldest sample first; lane `p` holds the phase at `p / 8` sample.
    taps: [[f32; TRUE_PEAK_PHASES]; TRUE_PEAK_TAPS],
    history: [f32; TRUE_PEAK_TAPS * 2],
    write: usize,
}

impl Default for TruePeakDetector {
    fn default() -> Self {
        let mut taps = [[0f32; TRUE_PEAK_PHASES]; TRUE_PEAK_TAPS];
        const BETA: f64 = 3.0;
        let half = TRUE_PEAK_DELAY as f64;
        for phase in 0..TRUE_PEAK_PHASES {
            let weight = |tap: usize| {
                let t = tap as f64 - (half - 1.0) - phase as f64 / TRUE_PEAK_PHASES as f64;
                let sinc = if t == 0.0 {
                    1.0
                } else {
                    (PI * t).sin() / (PI * t)
                };
                sinc * bessel_i0(BETA * (1.0 - (t / half).powi(2)).max(0.0).sqrt())
            };
            let sum: f64 = (0..TRUE_PEAK_TAPS).map(weight).sum();
            for (tap, lanes) in taps.iter_mut().enumerate() {
                lanes[phase] = (weight(tap) / sum) as f32;
            }
        }
        Self {
            taps,
            history: [0.0; TRUE_PEAK_TAPS * 2],
            write: 0,
        }
    }
}

impl TruePeakDetector {
    /// Pushes one sample; returns the absolute peak of the interval [`TRUE_PEAK_DELAY`] back.
    #[inline]
    pub fn push(&mut self, sample: f32) -> f32 {
        // Every sample is stored twice so the last TAPS samples are always contiguous.
        self.write = (self.write + 1) % TRUE_PEAK_TAPS;
        self.history[self.write] = sample;
        self.history[self.write + TRUE_PEAK_TAPS] = sample;
        // Four independent partial sums, so the additions do not wait for each other.
        let mut sums = [[0f32; TRUE_PEAK_PHASES]; 4];
        let window = self.history.get(self.write + 1..).unwrap_or_default();
        for (xs, taps) in window
            .as_chunks::<4>()
            .0
            .iter()
            .zip(self.taps.as_chunks::<4>().0)
        {
            for ((sum, x), lanes) in sums.iter_mut().zip(xs).zip(taps) {
                for (total, tap) in sum.iter_mut().zip(lanes) {
                    *total += x * tap;
                }
            }
        }
        let [a, b, c, d] = sums;
        let mut peak = 0f32;
        for phase in 0..TRUE_PEAK_PHASES {
            peak = peak.max((a[phase] + b[phase] + c[phase] + d[phase]).abs());
        }
        peak
    }
}

const LIMITER_RING: usize = 1024;
const GAIN_ONE: f32 = 1_073_741_824.0;

/// Stereo-linked lookahead true-peak limiter (section 5.9).
///
/// Required gain, sliding minimum, release, then two box averages. Every averaged value is at
/// most the gain the peak needs, so the ceiling holds by construction, not by tuning. The box
/// sums are integers and cannot drift.
#[derive(Clone, Debug)]
pub struct Limiter {
    detectors: [TruePeakDetector; 2],
    audio: Box<[[f32; 2]; LIMITER_RING]>,
    /// Monotonic wedge of (time, gain) for the sliding minimum.
    wedge: Box<[(u32, f32); LIMITER_RING]>,
    wedge_head: usize,
    wedge_tail: usize,
    boxes: [Box<[u32; LIMITER_RING]>; 2],
    sums: [u64; 2],
    half: usize,
    hold: usize,
    clock: usize,
    target: f32,
    clamp: f32,
    next_clamp: f32,
    /// Frames until `next_clamp` counts.
    settling: usize,
    release: f32,
    gain: f32,
    last_gain: f32,
}

impl Limiter {
    /// Margin between the promised ceiling and the detector target. Covers what an 8x detector
    /// under-reads and the ripple of the moving gain (measured in section 5.9).
    pub const GUARD_DB: f32 = 0.75;
    /// Extra samples the minimum is held, so the gain is flat across the interpolator's span.
    const HOLD: usize = 8;

    pub fn new(ceiling_db: f32, release_ms: f32, sample_rate: f32) -> Self {
        // 1.5 ms of lookahead, split over the two box averages.
        let half = ((sample_rate * 0.00075).round() as usize).clamp(8, 144);
        let one = GAIN_ONE as u32;
        let mut limiter = Self {
            detectors: Default::default(),
            audio: Box::new([[0.0; 2]; LIMITER_RING]),
            wedge: Box::new([(0, 1.0); LIMITER_RING]),
            wedge_head: 0,
            wedge_tail: 0,
            boxes: [Box::new([one; LIMITER_RING]), Box::new([one; LIMITER_RING])],
            sums: [u64::from(one) * half as u64; 2],
            half,
            hold: 2 * half - 1 + Self::HOLD,
            clock: 0,
            target: 1.0,
            clamp: 0.0,
            next_clamp: 0.0,
            settling: 0,
            release: 1.0,
            gain: 1.0,
            last_gain: 1.0,
        };
        limiter.configure(ceiling_db, release_ms, sample_rate);
        limiter
    }

    pub fn configure(&mut self, ceiling_db: f32, release_ms: f32, sample_rate: f32) {
        let ceiling = limit(ceiling_db, -12.0, -0.3);
        let clamp = db_to_gain(ceiling);
        self.target = db_to_gain(ceiling - Self::GUARD_DB);
        // What is inside was measured against the old ceiling, so a lower one waits until that is
        // out. Otherwise it would be clipped hard.
        self.next_clamp = clamp;
        self.settling = self.latency();
        self.clamp = self.clamp.max(clamp);
        self.release = t90_coefficient(limit(release_ms, 10.0, 1000.0), sample_rate);
    }

    pub const HEAP_BYTES: usize = LIMITER_RING * (8 + 8 + 4 + 4);

    /// Frames from input to output.
    pub fn latency(&self) -> usize {
        TRUE_PEAK_DELAY + 2 * self.half - 2 + Self::HOLD / 2
    }

    /// Gain of the last frame, at most 1.
    pub fn last_gain(&self) -> f32 {
        self.last_gain
    }

    #[inline]
    pub fn process(&mut self, frame: [f32; 2]) -> [f32; 2] {
        const MASK: usize = LIMITER_RING - 1;
        let [left, right] = &mut self.detectors;
        let peak = left.push(frame[0]).max(right.push(frame[1]));
        let needed = if peak > self.target {
            self.target / peak
        } else {
            1.0
        };

        // Sliding minimum over the last `hold` samples.
        let now = self.clock as u32;
        while self.wedge_tail != self.wedge_head
            && self.wedge[self.wedge_tail.wrapping_sub(1) & MASK].1 >= needed
        {
            self.wedge_tail = self.wedge_tail.wrapping_sub(1);
        }
        self.wedge[self.wedge_tail & MASK] = (now, needed);
        self.wedge_tail = self.wedge_tail.wrapping_add(1);
        while now.wrapping_sub(self.wedge[self.wedge_head & MASK].0) >= self.hold as u32 {
            self.wedge_head = self.wedge_head.wrapping_add(1);
        }
        let minimum = self.wedge[self.wedge_head & MASK].1;

        // Fall at once, recover exponentially.
        self.gain = minimum.min(self.gain + (1.0 - self.gain) * self.release);

        let mut value = (self.gain * GAIN_ONE) as u32;
        for (ring, sum) in self.boxes.iter_mut().zip(&mut self.sums) {
            let leaving = ring[self.clock.wrapping_sub(self.half) & MASK];
            ring[self.clock & MASK] = value;
            *sum = sum
                .wrapping_add(u64::from(value))
                .wrapping_sub(u64::from(leaving));
            value = (*sum / self.half.max(1) as u64) as u32;
        }
        self.last_gain = value as f32 * (1.0 / GAIN_ONE);

        self.audio[self.clock & MASK] = frame;
        let delayed = self.audio[self.clock.wrapping_sub(self.latency()) & MASK];
        self.clock = self.clock.wrapping_add(1);
        // `max`/`min` because `f32::clamp` panics on bad bounds. NaN becomes -clamp, never output.
        if self.settling > 0 {
            self.settling -= 1;
            if self.settling == 0 {
                self.clamp = self.next_clamp;
            }
        }
        delayed.map(|x| (x * self.last_gain).max(-self.clamp).min(self.clamp))
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    s: [f64; 2],
}

impl Biquad {
    #[inline(always)]
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.s[0];
        self.s[0] = self.b[1] * x - self.a[0] * y + self.s[1];
        self.s[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// BS.1770 K-weighting as `[shelf, high-pass]`, each `(b, a)`, for any sample rate.
pub fn k_weighting(sample_rate: f64) -> [([f64; 3], [f64; 2]); 2] {
    let k = (PI * 1681.974450955533 / sample_rate).tan();
    let q = 0.7071752369554196;
    let vh = 10f64.powf(3.999843853973347 / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = (
        [
            (vh + vb * k / q + k * k) / a0,
            2.0 * (k * k - vh) / a0,
            (vh - vb * k / q + k * k) / a0,
        ],
        [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    );
    let k = (PI * 38.13547087602444 / sample_rate).tan();
    let q = 0.5003270373238773;
    let a0 = 1.0 + k / q + k * k;
    let high_pass = (
        [1.0, -2.0, 1.0],
        [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    );
    [shelf, high_pass]
}

const LUFS_FLOOR: f64 = -70.0;
const LUFS_BINS: usize = 1000;

fn to_lufs(energy: f64) -> f64 {
    if energy > 1e-14 {
        -0.691 + 10.0 * energy.log10()
    } else {
        f64::from(SILENCE_DB)
    }
}

/// Stereo ITU-R BS.1770 / EBU R 128 loudness with fixed memory.
#[derive(Clone, Debug)]
pub struct LoudnessMeter {
    filters: [[Biquad; 2]; 2],
    /// Mean square of each of the last thirty 100 ms steps.
    steps: [f64; 30],
    step: usize,
    steps_seen: u64,
    step_frames: u32,
    frame: u32,
    sum: f64,
    /// Gated 400 ms blocks in 0.1 LU bins from -70 LUFS: count and energy sum.
    bins: Box<[(u32, f64)]>,
    momentary: f64,
    short_term: f64,
    integrated: f64,
}

impl LoudnessMeter {
    pub const HEAP_BYTES: usize = LUFS_BINS * 16;

    pub fn new(sample_rate: f32) -> Self {
        let filters =
            k_weighting(f64::from(sample_rate)).map(|(b, a)| Biquad { b, a, s: [0.0; 2] });
        Self {
            filters: [filters; 2],
            steps: [0.0; 30],
            step: 0,
            steps_seen: 0,
            step_frames: ((sample_rate * 0.1).round() as u32).max(1),
            frame: 0,
            sum: 0.0,
            bins: vec![(0, 0.0); LUFS_BINS].into_boxed_slice(),
            momentary: f64::from(SILENCE_DB),
            short_term: f64::from(SILENCE_DB),
            integrated: f64::from(SILENCE_DB),
        }
    }

    #[inline]
    pub fn push(&mut self, frame: [f32; 2]) {
        for (x, [shelf, high_pass]) in frame.into_iter().zip(&mut self.filters) {
            let y = high_pass.process(shelf.process(f64::from(x)));
            self.sum += y * y;
        }
        self.frame += 1;
        if self.frame >= self.step_frames {
            self.finish_step();
        }
    }

    fn finish_step(&mut self) {
        self.steps[self.step % 30] = self.sum / f64::from(self.step_frames);
        self.step = (self.step + 1) % 30;
        self.steps_seen = self.steps_seen.saturating_add(1);
        self.sum = 0.0;
        self.frame = 0;

        let recent = (1..=4)
            .map(|back| self.steps[(self.step + 30 - back) % 30])
            .sum::<f64>()
            / 4.0;
        self.short_term = to_lufs(self.steps.iter().sum::<f64>() / 30.0);
        self.momentary = to_lufs(recent);
        if self.steps_seen < 4 || self.momentary < LUFS_FLOOR {
            return;
        }
        let bin = ((self.momentary - LUFS_FLOOR) * 10.0) as usize;
        if let Some((count, energy)) = self.bins.get_mut(bin.min(LUFS_BINS - 1)) {
            *count = count.saturating_add(1);
            *energy += recent;
        }
        let mean_above = |first: usize| {
            let (count, energy) = self
                .bins
                .iter()
                .skip(first)
                .fold((0u64, 0.0), |(c, e), bin| (c + u64::from(bin.0), e + bin.1));
            if count == 0 {
                0.0
            } else {
                energy / count as f64
            }
        };
        let gate = to_lufs(mean_above(0)) - 10.0;
        self.integrated = to_lufs(mean_above(((gate - LUFS_FLOOR) * 10.0).max(0.0) as usize));
    }

    /// 400 ms loudness.
    pub fn momentary(&self) -> f32 {
        self.momentary as f32
    }

    /// 3 s loudness.
    pub fn short_term(&self) -> f32 {
        self.short_term as f32
    }

    /// Gated loudness since creation.
    pub fn integrated(&self) -> f32 {
        self.integrated as f32
    }
}
