//! `klang-bake encode`: makes ADPCM, Vorbis and Opus out of WAV files (SPEC 04 sections 4.1 and
//! 4.5).
//!
//! **Base of v0.2: the command is here, the encoders are not.** Track G3 fills this module in.

use crate::Failure;
// Pinned for the encoders. Take this out as soon as they use them.
use {klang_codec as _, ogg as _, unsafe_libopus as _, vorbis_rs as _};

/// Arguments of the command, as the help prints them.
pub const USAGE: &str = "encode IN.wav OUT";

/// `args` starts behind the name of the command.
pub fn run(_args: &[String]) -> Result<(), Failure> {
    Err(Failure::NotImplemented)
}
