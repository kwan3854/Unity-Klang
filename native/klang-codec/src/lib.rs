//! Codecs of Unity-Klang (SPEC 04 sections 4.2 and 4.5): IMA ADPCM, Vorbis and Opus.
//!
//! File data is untrusted. Vorbis and Opus run on the streaming worker only, ADPCM also on the audio
//! thread.
//!
//! **Base of v0.2: the crate and its pinned dependencies are here, the codecs are not.** Track G3
//! fills them in.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

// Take these out as soon as the wrappers use the crates.
#[cfg(feature = "codec-vorbis")]
use lewton as _;
#[cfg(any(feature = "codec-vorbis", feature = "codec-opus"))]
use ogg as _;
#[cfg(feature = "codec-opus")]
use unsafe_libopus as _;

/// Whether this build can read Ogg Vorbis.
pub const VORBIS: bool = cfg!(feature = "codec-vorbis");

/// Whether this build can read Ogg Opus.
pub const OPUS: bool = cfg!(feature = "codec-opus");
