use alloc::boxed::Box;
use core::f32::consts::TAU;
float_math!();

/// Longest stretch the processors work on at once, in frames.
pub const BLOCK: usize = 64;
/// Left and right of one block.
pub type Planar = [[f32; BLOCK]; 2];

/// The sample rates of the engine (SPEC 01 section 1).
pub fn rate(hz: u32) -> Option<f32> {
    (22_050..=192_000).contains(&hz).then_some(hz as f32)
}

#[inline(always)]
pub fn clean(x: f32) -> f32 {
    // Normal IEEE-754 exponents are 1..=254. One unsigned range test
    // handles both non-finite values and subnormals in vectorized loops.
    let exp = x.to_bits() & 0x7f80_0000;
    if exp.wrapping_sub(0x0080_0000) < 0x7f00_0000 {
        x
    } else {
        0.0
    }
}

/// `a * b + c`, in one step where that is one instruction and in two elsewhere.
#[inline(always)]
pub fn fused(a: f32, b: f32, c: f32) -> f32 {
    if cfg!(any(target_arch = "aarch64", target_feature = "fma")) {
        a.mul_add(b, c)
    } else {
        a * b + c
    }
}

#[inline]
pub fn input(x: f32) -> f32 {
    clean(x).clamp(-16., 16.)
}

pub fn pole(fs: f32, hz: f32) -> f32 {
    (-TAU * hz.min(fs * 0.45) / fs).exp()
}

// Filters do not check their memory at every sample, since a test inside the
// feedback loop costs more than the filter. Whoever owns one calls flush on it
// after every block, which takes out what decayed to subnormals.
#[inline(always)]
pub fn low(state: &mut f32, x: f32, a: f32) -> f32 {
    // Two operations in the feedback path rather than three.
    *state = (1. - a) * x + a * *state;
    *state
}

pub fn flush(states: &mut [f32]) {
    states.iter_mut().for_each(|x| *x = clean(*x));
}

// The two pole peaking EQ can be expressed as dry + scaled resonator.
// Store only the three independent coefficients [b0-1, a1, a2].
pub fn peak(fs: f32, hz: f32, q: f32, db: f32) -> [f32; 3] {
    let (s, c) = (TAU * (hz / fs).min(0.45)).sin_cos();
    let a = 10.0_f32.powf(db / 40.);
    let alpha = s / (2. * q);
    let norm = 1. / (1. + alpha / a);
    [
        alpha * (a - 1. / a) * norm,
        -2. * c * norm,
        (1. - alpha / a) * norm,
    ]
}

/// Transposed direct form II. Its first state is kept as the difference of `first` and `fed`,
/// which leaves two operations in the feedback path.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Eq {
    first: f32,
    fed: f32,
    second: f32,
}

impl Eq {
    #[inline(always)]
    pub fn tick(&mut self, x: f32, [g, a1, a2]: [f32; 3]) -> f32 {
        let u = g * x;
        let y = (u + self.first) - self.fed;
        self.first = self.second;
        self.fed = a1 * y;
        self.second = -u - a2 * y;
        x + y
    }

    pub fn flush(&mut self) {
        for x in [&mut self.first, &mut self.fed, &mut self.second] {
            *x = clean(*x);
        }
    }
}

/// Values that move in a straight line: at the first sample, and per sample.
#[derive(Clone, Copy, Debug)]
pub struct Slope<const N: usize> {
    pub start: [f32; N],
    pub step: [f32; N],
}

impl<const N: usize> Slope<N> {
    #[inline(always)]
    pub fn at<const M: usize>(&self, index: usize, fields: [usize; M]) -> [f32; M] {
        let t = index as f32;
        fields.map(|field| {
            let of = |values: &[f32; N]| values.get(field).copied().unwrap_or_default();
            of(&self.start) + of(&self.step) * t
        })
    }

    /// The fields at every sample, as an endless iterator.
    #[inline(always)]
    pub fn walk<const M: usize>(&self, fields: [usize; M]) -> impl Iterator<Item = [f32; M]> {
        let mut value = self.at(0, fields);
        let step = fields.map(|field| self.step.get(field).copied().unwrap_or_default());
        core::iter::repeat_with(move || {
            let now = value;
            value = core::array::from_fn(|i| now[i] + step[i]);
            now
        })
    }

    /// The field rests at this value.
    pub fn rests(&self, field: usize, value: f32) -> bool {
        self.start.get(field) == Some(&value) && self.step.get(field) == Some(&0.)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Ramp<const N: usize> {
    pub value: [f32; N],
    target: [f32; N],
    delta: [f32; N],
    remaining: u32,
}

impl<const N: usize> Ramp<N> {
    pub fn new(value: [f32; N]) -> Self {
        Self {
            value,
            target: value,
            delta: [0.; N],
            remaining: 0,
        }
    }

    pub fn set(&mut self, target: [f32; N], samples: u32) {
        if self.target != target {
            self.remaining = samples.max(1);
            self.delta = core::array::from_fn(|i| {
                clean((target[i] - self.value[i]) / self.remaining as f32)
            });
            self.target = target;
        }
    }

    pub fn settled(&self) -> bool {
        self.remaining == 0
    }

    /// Moves on by up to `most` samples, as far as one straight line goes. Returns their number.
    pub fn advance(&mut self, most: usize) -> (usize, Slope<N>) {
        if self.remaining == 0 {
            let slope = Slope {
                start: self.value,
                step: [0.; N],
            };
            return (most, slope);
        }
        let count = most.min(self.remaining as usize);
        let step = self.delta;
        let start = core::array::from_fn(|i| self.value[i] + step[i]);
        self.remaining -= count as u32;
        self.value = if self.remaining == 0 {
            self.target
        } else {
            core::array::from_fn(|i| self.value[i] + step[i] * count as f32)
        };
        (count, Slope { start, step })
    }

    #[inline(always)]
    pub fn next(&mut self) -> [f32; N] {
        if self.remaining != 0 {
            self.remaining -= 1;
            if self.remaining == 0 {
                self.value = self.target;
            } else {
                for (val, d) in self.value.iter_mut().zip(self.delta) {
                    *val = clean(*val + d);
                }
            }
        }
        self.value
    }
}

/// Delay line for whole blocks. The start is repeated past the end, so that a read is one slice.
#[derive(Debug)]
pub struct Line {
    data: Box<[f32]>,
    len: usize,
    pos: usize,
}

/// A block and the sample before it.
const MIRROR: usize = BLOCK + 1;

impl Line {
    /// Serves delays up to `most`.
    pub fn new(most: usize) -> Self {
        // Whole blocks, so that a caller with whole blocks never writes across the end.
        let len = (most + MIRROR).next_multiple_of(BLOCK);
        Self {
            data: vec![0.; len + MIRROR].into_boxed_slice(),
            len,
            pos: 0,
        }
    }

    pub fn heap_bytes(&self) -> usize {
        size_of_val(&*self.data)
    }

    pub fn clear(&mut self) {
        self.data.fill(0.);
        self.pos = 0;
    }

    fn put(&mut self, at: usize, part: &[f32]) {
        let place = self.data.get_mut(at..).unwrap_or_default();
        if let (Some(place), Some(whole)) = (place.first_chunk_mut(), part.first_chunk::<BLOCK>()) {
            *place = *whole;
        } else {
            for (to, x) in place.iter_mut().zip(part) {
                *to = *x;
            }
        }
        if at < MIRROR {
            let copy = self.data.iter_mut().skip(self.len + at);
            for (to, x) in copy.zip(part) {
                *to = *x;
            }
        }
    }

    /// Appends up to one block.
    pub fn push(&mut self, block: &[f32]) {
        let room = self.len - self.pos;
        let (first, rest) = block.split_at_checked(room).unwrap_or((block, &[]));
        self.put(self.pos, first);
        if !rest.is_empty() {
            self.put(0, rest);
        }
        self.pos += block.len();
        if self.pos >= self.len {
            self.pos -= self.len;
        }
    }

    /// The last `count` samples pushed as they were `delay` samples ago, after the one before them.
    pub fn read(&self, delay: usize, count: usize) -> &[f32] {
        let back = delay + count + 1;
        let start = if self.pos >= back {
            self.pos - back
        } else {
            (self.pos + self.len).saturating_sub(back)
        };
        self.data
            .get(start..start.saturating_add(count + 1))
            .unwrap_or_default()
    }
}

/// Power-of-two delay. The current sample has delay 0 after push.
#[derive(Debug)]
pub struct History {
    data: Box<[f32]>,
    pos: usize,
    mask: usize,
}

impl History {
    pub fn new(max_delay: usize) -> Self {
        let len = (max_delay + 4).next_power_of_two();
        Self {
            data: vec![0.; len].into_boxed_slice(),
            pos: 0,
            mask: len - 1,
        }
    }

    pub fn clear(&mut self) {
        self.data.fill(0.);
    }

    #[inline]
    pub fn push(&mut self, x: f32) {
        self.pos = self.pos.wrapping_sub(1) & self.mask;
        if let Some(slot) = self.data.get_mut(self.pos) {
            *slot = clean(x);
        }
    }

    #[inline]
    pub fn get(&self, delay: usize) -> f32 {
        let index = self.pos.wrapping_add(delay) & self.mask;
        self.data.get(index).copied().unwrap_or_default()
    }

    #[inline]
    pub fn cubic(&self, delay: f32) -> f32 {
        let n = delay as usize;
        let t = delay - n as f32;
        crate::hermite(
            [
                self.get(n.wrapping_sub(1)),
                self.get(n),
                self.get(n + 1),
                self.get(n + 2),
            ],
            t,
        )
    }
}
