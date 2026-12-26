//! `klang-bake hrtf`: turns a SOFA file into a table for the soundfield decoder (SPEC 04 section
//! 2.7).
//!
//! **Base of v0.2: the command is here, the import is not.** Track G1 fills this module in.

use crate::Failure;
// Pinned for the import. Take this out as soon as it uses them.
use {klang_spatial as _, realfft as _, sha2 as _, sofar as _};

/// Arguments of the command, as the help prints them.
pub const USAGE: &str = "hrtf IN.sofa OUT.klhr [--order 2] [--rate 48000] [--taps 128]";

/// `args` starts behind the name of the command.
pub fn run(_args: &[String]) -> Result<(), Failure> {
    Err(Failure::NotImplemented)
}
