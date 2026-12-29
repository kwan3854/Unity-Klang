//! Convert the final stereo signal without retiming a playing deck or its automation.
//! Constructed only on the control thread while the old device is detached.
use crate::abi::{KLANG_ENGINE_P_LIMITER_CEILING_DB, KLANG_ENGINE_P_LIMITER_RELEASE_MS};
use crate::dsp::Limiter;
use crate::snapshots::{Params, Target};
use alloc::boxed::Box;
use core::f32::consts::PI;
float_math!();

const TAPS: usize = 32;
const PHASES: usize = 128;
type Kernel = [f32; TAPS];

#[derive(Debug)]
pub(crate) struct Device {
    source: u32,
    rate: u32,
    phase: u32,
    next: usize,
    history: [[f32; 2]; TAPS],
    kernels: Box<[Kernel]>,
    limiter: Limiter,
}

impl Device {
    pub fn new(source: u32, rate: u32, params: &Params) -> Self {
        // Hann-windowed sinc with the lower of the two Nyquist limits. Interpolate
        // two neighbouring phases. All division and trigonometry for taps happen here.
        let cutoff = (rate as f32 / source as f32).min(1.0) * 0.94;
        let mut kernels = vec![[0.0; TAPS]; PHASES + 1].into_boxed_slice();
        for (index, kernel) in kernels.iter_mut().enumerate() {
            let fraction = index as f32 / PHASES as f32;
            let mut sum = 0.0;
            for (i, weight) in kernel.iter_mut().enumerate() {
                let t = i as f32 - (TAPS / 2 - 1) as f32 - fraction;
                let x = PI * t * cutoff;
                let sinc = if x == 0.0 { 1.0 } else { x.sin() / x };
                *weight = sinc * (0.5 + 0.5 * (PI * t / (TAPS / 2) as f32).cos());
                sum += *weight;
            }
            for weight in kernel {
                *weight /= sum;
            }
        }
        // A resampled peak can lie between the peaks seen by the engine's limiter.
        let limiter = Limiter::new(
            params.get(Target::Engine {
                field: KLANG_ENGINE_P_LIMITER_CEILING_DB,
            }),
            params.get(Target::Engine {
                field: KLANG_ENGINE_P_LIMITER_RELEASE_MS,
            }),
            rate as f32,
        );
        Self {
            source,
            rate,
            phase: rate,
            next: 0,
            history: [[0.0; 2]; TAPS],
            kernels,
            limiter,
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn bytes(&self) -> usize {
        size_of::<Self>() + size_of_val(&*self.kernels) + Limiter::HEAP_BYTES
    }

    // Leave the interpolator and the new limiter time to fill before the reconnect
    // fade starts. Otherwise the first nonzero frame can arrive halfway up the ramp.
    pub fn priming_frames(&self) -> u32 {
        self.limiter.latency() as u32 + (TAPS as u32 * self.rate).div_ceil(self.source)
    }

    pub fn latency(&self) -> u32 {
        (TAPS / 2) as u32 + (self.limiter.latency() as u32 * self.source).div_ceil(self.rate)
    }

    pub fn needs_frame(&self) -> bool {
        self.phase >= self.rate
    }

    pub fn push(&mut self, frame: [f32; 2]) {
        self.history[self.next & (TAPS - 1)] = frame;
        self.next = (self.next + 1) & (TAPS - 1);
        self.phase -= self.rate;
    }

    pub fn pull(&mut self) -> [f32; 2] {
        let position = self.phase as f32 * (PHASES as f32 / self.rate as f32);
        let first = (position as usize).min(PHASES - 1);
        let fraction = position - first as f32;
        self.phase += self.source;
        let mut pair = [0.0; 2];
        if let (Some(a), Some(b)) = (self.kernels.get(first), self.kernels.get(first + 1)) {
            for (offset, (&a, &b)) in a.iter().zip(b).enumerate() {
                let [l, r] = self.history[(self.next + offset) & (TAPS - 1)];
                let gain = a + (b - a) * fraction;
                pair[0] += l * gain;
                pair[1] += r * gain;
            }
        }
        self.limiter.process(pair)
    }
}
