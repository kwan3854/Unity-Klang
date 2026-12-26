use std::f32::consts::TAU;

pub fn rate(hz: u32) -> Option<f32> {
    (32_000..=192_000).contains(&hz).then_some(hz as f32)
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

#[inline]
pub fn input(x: f32) -> f32 {
    clean(x).clamp(-16., 16.)
}

pub fn pole(fs: f32, hz: f32) -> f32 {
    (-TAU * hz.min(fs * 0.45) / fs).exp()
}

#[inline(always)]
pub fn low(state: &mut f32, x: f32, a: f32) -> f32 {
    *state = clean(x + a * (*state - x));
    *state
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

#[derive(Default, Debug)]
pub struct Eq(f32, f32);
impl Eq {
    #[inline(always)]
    pub fn tick(&mut self, x: f32, [g, a1, a2]: [f32; 3]) -> f32 {
        let u = g * x;
        let y = u + self.0;
        self.0 = clean(self.1 - a1 * y);
        self.1 = clean(-u - a2 * y);
        clean(x + y)
    }
}

#[derive(Debug)]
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
            self.delta =
                std::array::from_fn(|i| clean((target[i] - self.value[i]) / self.remaining as f32));
            self.target = target;
        }
    }

    pub fn settled(&self) -> bool {
        self.remaining == 0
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

    #[inline]
    pub fn push(&mut self, x: f32) {
        self.pos = self.pos.wrapping_sub(1) & self.mask;
        self.data[self.pos] = clean(x);
    }

    #[inline]
    pub fn get(&self, delay: usize) -> f32 {
        self.data[self.pos.wrapping_add(delay) & self.mask]
    }

    #[inline]
    pub fn cubic(&self, delay: f32) -> f32 {
        let n = delay as usize;
        let t = delay - n as f32;
        crate::hermite(
            [
                self.get(n - 1),
                self.get(n),
                self.get(n + 1),
                self.get(n + 2),
            ],
            t,
        )
    }
}
