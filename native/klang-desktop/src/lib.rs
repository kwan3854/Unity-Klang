//! Host services. Only control and decoder threads may enter this crate.
mod bank;
mod runner;
pub use bank::{Backing, Bank, Provider, Reader, Source};
pub use runner::{Runner, Task};
pub use std::sync::{OnceLock, mpsc};

pub fn simd_override(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

pub fn has_avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    false
}

pub fn guard<T>(action: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(action)).ok()
}

/// Measures the hardware ticks rate against the OS clock. Control thread only; takes about 2 ms.
pub fn microseconds_per_tick(ticks: fn() -> u64) -> f64 {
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
