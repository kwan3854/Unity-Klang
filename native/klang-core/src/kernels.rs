//! Choice of the SIMD code (SPEC 04 section 7.2), made once per engine.
//!
//! The choice is an enum and not a table of function pointers: `verify-no-panic` cannot see through a
//! pointer, and one well-predicted branch per group costs nothing.

use crate::abi::KLANG_CAP_SIMD_BATCH;

/// Voices share their filters in groups of eight.
pub const CAPABILITIES: u32 = KLANG_CAP_SIMD_BATCH;

/// Environment variable that overrides the choice, for tests: `scalar`, `portable` or `avx2`.
pub const OVERRIDE: &str = "KLANG_SIMD";

/// Which build of the kernels runs. All give the same bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Simd {
    /// One voice at a time.
    #[default]
    Scalar,
    /// Eight lanes in arrays: NEON on arm64, SSE on x86-64.
    Portable,
    /// The same code compiled for AVX2.
    Avx2,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Kernels {
    simd: Simd,
}

impl Kernels {
    /// The best build for this processor, or the one that [`OVERRIDE`] names. Control thread.
    pub fn detect() -> Self {
        #[cfg(feature = "desktop")]
        let named = klang_desktop::simd_override(OVERRIDE);
        #[cfg(not(feature = "desktop"))]
        let named: Option<alloc::string::String> = None;
        let wanted = match named.as_deref() {
            Some("scalar") => Simd::Scalar,
            Some("portable") => Simd::Portable,
            _ => Simd::Avx2,
        };
        Self::of(wanted)
    }

    /// `simd`, or the next best build that this processor can run.
    pub fn of(simd: Simd) -> Self {
        let simd = match simd {
            Simd::Avx2 if !has_avx2() => Simd::Portable,
            simd => simd,
        };
        Self { simd }
    }

    /// [`Simd::Avx2`] only on a processor that has it.
    #[inline(always)]
    pub fn simd(&self) -> Simd {
        self.simd
    }
}

fn has_avx2() -> bool {
    #[cfg(feature = "desktop")]
    {
        klang_desktop::has_avx2()
    }
    #[cfg(not(feature = "desktop"))]
    {
        cfg!(target_feature = "avx2")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_gets_code_the_processor_cannot_run() {
        assert_eq!(Kernels::of(Simd::Scalar).simd(), Simd::Scalar);
        assert_eq!(Kernels::of(Simd::Portable).simd(), Simd::Portable);
        let best = Kernels::of(Simd::Avx2).simd();
        assert_eq!(best == Simd::Avx2, has_avx2());
        println!(
            "{:?} on {}",
            Kernels::detect().simd(),
            std::env::consts::ARCH
        );
    }
}
