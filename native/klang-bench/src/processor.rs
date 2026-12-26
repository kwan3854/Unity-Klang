//! Timing on a machine that has other things to do.

/// Time the calling thread has spent on a processor, in microseconds, where the system tells.
pub fn time() -> Option<f64> {
    #[cfg(target_os = "macos")]
    {
        const THREAD_CPUTIME: u32 = 16;
        unsafe extern "C" {
            fn clock_gettime_nsec_np(clock: u32) -> u64;
        }
        // SAFETY: takes and returns plain numbers.
        Some(unsafe { clock_gettime_nsec_np(THREAD_CPUTIME) } as f64 / 1_000.0)
    }
    #[cfg(not(target_os = "macos"))]
    None
}
