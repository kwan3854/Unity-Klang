//! Choice of the SIMD code (SPEC 04 section 7.2), made once per engine.
//!
//! The choice is an enum and not a table of function pointers: `verify-no-panic` cannot see through a
//! pointer, and one well-predicted branch per group costs nothing.
//!
//! **Base of v0.2: the shape is here, the feature is not.** Track G5 fills this module in.

/// `KLANG_CAP_SIMD_BATCH` once it works.
pub const CAPABILITIES: u32 = 0;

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
    pub simd: Simd,
}

impl Kernels {
    /// The best build for this processor. Control thread.
    pub fn detect() -> Self {
        Self::default()
    }
}
