//! Reference kernels: the normative form of the formulas in sections 4 to 6.

use core::f32::consts::FRAC_PI_2;
use core::f64::consts::PI;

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
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::EqualPower => (t * FRAC_PI_2).sin(),
            Self::SCurve => t * t * (3.0 - 2.0 * t),
            Self::Linear => t,
        }
    }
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
    pub fn new(kind: SvfKind, hz: f32, gain_db: f32, q: f32, sample_rate: f32) -> Self {
        let hz = hz.clamp(10.0, sample_rate * 0.49);
        let g = (core::f32::consts::PI * hz / sample_rate).tan();
        let k = 1.0 / q.clamp(0.1, 40.0);
        let a = 10f32.powf(gain_db.clamp(-48.0, 48.0) / 40.0);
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

    #[inline(always)]
    fn lerp(self, to: Self, t: f32) -> Self {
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
            let a1 = 1.0 / (1.0 + c.g * (c.g + c.k));
            let a2 = c.g * a1;
            let a3 = c.g * a2;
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
    let rt60 = rt60.clamp(0.2, 12.0);
    let dc = gain(rt60);
    let r2 = (gain(rt60 * hf_ratio.clamp(0.1, 1.0)) / dc).powi(2);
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

fn bessel_i0(x: f64) -> f64 {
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
            clamp: 1.0,
            release: 1.0,
            gain: 1.0,
            last_gain: 1.0,
        };
        limiter.configure(ceiling_db, release_ms, sample_rate);
        limiter
    }

    pub fn configure(&mut self, ceiling_db: f32, release_ms: f32, sample_rate: f32) {
        let ceiling = ceiling_db.clamp(-12.0, -0.3);
        self.target = db_to_gain(ceiling - Self::GUARD_DB);
        self.clamp = db_to_gain(ceiling);
        self.release = t90_coefficient(release_ms.clamp(10.0, 1000.0), sample_rate);
    }

    pub const HEAP_BYTES: usize = LIMITER_RING * (8 + 8 + 4 + 4);

    /// Frames from input to output.
    pub fn latency(&self) -> usize {
        TRUE_PEAK_DELAY + 2 * self.half - 2 + Self::HOLD / 2
    }

    /// Gain reduction of the last frame in dB, 0 or more.
    pub fn reduction_db(&self) -> f32 {
        -gain_to_db(self.last_gain)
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
