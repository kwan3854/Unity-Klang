//! Real-time thread hygiene (section 1).

use core::marker::PhantomData;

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
    #[cfg(target_arch = "aarch64")]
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
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    0
}

/// Measures the [`ticks`] rate against the OS clock. Control thread only; takes about 2 ms.
pub fn microseconds_per_tick() -> f64 {
    let clock = std::time::Instant::now();
    let start = ticks();
    while clock.elapsed().as_micros() < 2_000 {
        core::hint::spin_loop();
    }
    let elapsed = ticks().wrapping_sub(start);
    if elapsed == 0 {
        0.0
    } else {
        clock.elapsed().as_secs_f64() * 1e6 / elapsed as f64
    }
}
