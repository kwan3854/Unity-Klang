use std::f32::consts::{PI, TAU};

pub fn rate(hz: u32) -> Option<f32> {
    (32_000..=192_000).contains(&hz).then_some(hz as f32)
}

#[inline]
pub fn clean(x: f32) -> f32 {
    // One unsigned range check for normal IEEE-754 exponents 1..=254.
    let exp = x.to_bits() & 0x7f80_0000;
    if exp.wrapping_sub(0x0080_0000) < 0x7f00_0000 {
        x
    } else {
        0.0
    }
}

/// Transparent below the knee. Dense re-strikes and overlapping droplets
/// can occasionally add coherently before the host's master limiter.
#[inline]
pub fn bounded(x: f32) -> f32 {
    let v = clean(x);
    if v.abs() <= 0.8 {
        v
    } else {
        (0.8 + 0.13 * ((v.abs() - 0.8) / 0.13).tanh()).copysign(v)
    }
}

#[derive(Debug)]
pub struct Noise(pub u32);

impl Noise {
    pub fn white(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as i32) as f32 * (1.0 / 2147483648.0)
    }
}

pub fn pole(fs: f32, hz: f32) -> f32 {
    (-TAU * hz.min(fs * 0.45) / fs).exp()
}

#[inline]
pub fn low(state: &mut f32, x: f32, pole: f32) -> f32 {
    *state = clean(x + pole * (*state - x));
    *state
}

// Trapezoidal state-variable filter. Solving the feedback loop analytically
// gives the unity-at-centre bandpass even while the coefficients move.
#[derive(Default, Clone, Copy, Debug)]
pub struct Band {
    s1: f32,
    s2: f32,
    g: f32,
    k: f32,
    a: f32,
}

impl Band {
    pub fn tune(&mut self, fs: f32, hz: f32, q: f32) {
        self.g = (PI * (hz / fs).min(0.45)).tan();
        self.k = 1.0 / q;
        self.a = 1.0 / (1.0 + self.g * (self.g + self.k));
    }

    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        let bp = (self.s1 + self.g * (x - self.s2)) * self.a;
        self.s1 = clean(2.0 * bp - self.s1);
        self.s2 = clean(self.s2 + 2.0 * self.g * bp);
        clean(bp * self.k)
    }
}

// Linear target changes, including a new target during a ramp. Repeated
// identical commands do not keep resetting the time to convergence.
#[derive(Clone, Copy, Debug)]
pub struct Ramp<const N: usize> {
    pub value: [f32; N],
    target: [f32; N],
    step: [f32; N],
    left: u32,
}

impl<const N: usize> Ramp<N> {
    pub fn new(value: [f32; N]) -> Self {
        Self {
            value,
            target: value,
            step: [0.0; N],
            left: 0,
        }
    }

    pub fn set(&mut self, target: [f32; N], samples: u32) {
        if target != self.target {
            self.target = target;
            self.left = samples.max(1);
            self.step =
                std::array::from_fn(|i| clean((target[i] - self.value[i]) / self.left as f32));
        }
    }

    #[inline]
    pub fn next(&mut self) -> [f32; N] {
        if self.left != 0 {
            self.left -= 1;
            if self.left == 0 {
                self.value = self.target;
            } else {
                for (x, dx) in self.value.iter_mut().zip(self.step) {
                    *x = clean(*x + dx);
                }
            }
        }
        self.value
    }
}
