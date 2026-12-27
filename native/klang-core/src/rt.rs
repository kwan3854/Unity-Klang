//! Real-time thread hygiene (section 1).

use core::marker::PhantomData;
float_math!();

/// Flushes denormals to zero on this thread until dropped, then restores the caller's mode.
#[derive(Debug)]
pub struct FpGuard {
    saved: u64,
    _not_send: PhantomData<*const ()>,
}

impl FpGuard {
    #[inline(always)]
    pub fn enter() -> Self {
        let saved = read_fp_control();
        write_fp_control(saved | FLUSH_BITS);
        Self {
            saved,
            _not_send: PhantomData,
        }
    }
}

impl Drop for FpGuard {
    #[inline(always)]
    fn drop(&mut self) {
        write_fp_control(self.saved);
    }
}

/// FPCR.FZ on AArch64; MXCSR FTZ and DAZ on x86-64; nothing elsewhere (wasm has no control).
const FLUSH_BITS: u64 = if cfg!(target_arch = "aarch64") {
    1 << 24
} else if cfg!(target_arch = "x86_64") {
    1 << 15 | 1 << 6
} else {
    0
};

#[cfg(target_arch = "aarch64")]
#[inline(always)]
fn read_fp_control() -> u64 {
    let value: u64;
    // SAFETY: reading FPCR has no side effects and is allowed in user mode.
    unsafe { core::arch::asm!("mrs {}, fpcr", out(reg) value, options(nomem, nostack)) };
    value
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
fn write_fp_control(value: u64) {
    // SAFETY: only the flush-to-zero bit ever differs from the caller's value. The missing
    // `nomem` keeps the compiler from moving memory-visible float work across the switch.
    unsafe { core::arch::asm!("msr fpcr, {}", in(reg) value, options(nostack)) };
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn read_fp_control() -> u64 {
    let mut value = 0u32;
    // SAFETY: stores MXCSR into a live local.
    unsafe { core::arch::asm!("stmxcsr [{}]", in(reg) &mut value, options(nostack)) };
    u64::from(value)
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn write_fp_control(value: u64) {
    let value = value as u32;
    // SAFETY: only FTZ and DAZ ever differ from the caller's value; no exception is unmasked.
    unsafe { core::arch::asm!("ldmxcsr [{}]", in(reg) &value, options(nostack)) };
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
fn read_fp_control() -> u64 {
    0
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
fn write_fp_control(_: u64) {}

/// Frames of one quantum, the unit of all work on the audio thread (section 1.5).
pub const QUANTUM: usize = crate::abi::KLANG_QUANTUM_FRAMES as usize;
/// One channel of one quantum.
pub type Block = [f32; QUANTUM];
/// Left and right of one quantum.
pub type Stereo = [Block; 2];
/// A silent quantum.
pub const SILENCE: Stereo = [[0.0; QUANTUM]; 2];

/// Added to feedback paths where the CPU cannot flush denormals (wasm, 32-bit ARM).
pub const ANTI_DENORMAL: f32 = if FLUSH_BITS == 0 { 1e-20 } else { 0.0 };

/// Total version of `f32::clamp`, which panics when `low > high`. NaN becomes `low`.
#[inline(always)]
pub fn limit(x: f32, low: f32, high: f32) -> f32 {
    x.max(low).min(high)
}

/// Element `index`, or the default value past the end. Never panics.
#[inline(always)]
pub fn at<T: Copy + Default>(items: &[T], index: usize) -> T {
    items.get(index).copied().unwrap_or_default()
}

/// Whole quanta that cover `ms`.
#[inline]
pub fn quanta(ms: f32, sample_rate: f32) -> u32 {
    (limit(ms, 0.0, 3.6e6) * 0.001 * sample_rate * (1.0 / QUANTUM as f32)).ceil() as u32
}

/// Small deterministic noise source. The same seed gives the same sequence on every target.
#[derive(Clone, Copy, Debug)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(if seed == 0 { 1 } else { seed })
    }

    #[inline(always)]
    pub fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// Uniform in -1..1.
    #[inline(always)]
    pub fn bipolar(&mut self) -> f32 {
        self.next_u32() as i32 as f32 * (1.0 / 2_147_483_648.0)
    }
}

/// Replaces NaN and infinity by silence and returns how many samples were bad. A non-zero
/// count means the producing module must also reset its state (section 1.4).
#[inline]
pub fn sanitize(buffer: &mut [f32]) -> u32 {
    let mut bad = 0u32;
    for sample in buffer {
        let finite = sample.is_finite();
        bad += u32::from(!finite);
        *sample = if finite { *sample } else { 0.0 };
    }
    bad
}

/// Hardware tick counter, read with one user-mode instruction (0 where there is none).
#[inline(always)]
pub fn ticks() -> u64 {
    #[cfg(all(target_arch = "aarch64", not(target_os = "none")))]
    {
        let value: u64;
        // SAFETY: CNTVCT_EL0 is readable from user mode on every supported AArch64 OS.
        unsafe { core::arch::asm!("mrs {}, cntvct_el0", out(reg) value, options(nomem, nostack)) };
        value
    }
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: RDTSC is baseline on x86-64.
        unsafe { core::arch::x86_64::_rdtsc() }
    }
    #[cfg(not(any(
        all(target_arch = "aarch64", not(target_os = "none")),
        target_arch = "x86_64"
    )))]
    0
}

/// Read the architectural frequency where available. Hosts without a
/// calibrated clock report zero timing telemetry. No wall clock is needed.
pub fn microseconds_per_tick() -> f64 {
    #[cfg(all(target_arch = "aarch64", not(target_os = "none")))]
    {
        let hz: u64;
        // SAFETY: same user-mode generic timer access as CNTVCT_EL0 in ticks().
        unsafe { core::arch::asm!("mrs {}, cntfrq_el0", out(reg) hz, options(nomem, nostack)) };
        if hz == 0 { 0.0 } else { 1e6 / hz as f64 }
    }
    #[cfg(not(all(target_arch = "aarch64", not(target_os = "none"))))]
    {
        #[cfg(feature = "desktop")]
        {
            klang_desktop::microseconds_per_tick(ticks)
        }
        #[cfg(not(feature = "desktop"))]
        {
            0.0
        }
    }
}
