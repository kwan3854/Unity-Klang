//! Klang's block ADPCM and worker-side Ogg decoders.
#![cfg_attr(not(any(feature = "codec-vorbis", feature = "codec-opus")), no_std)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

extern crate alloc;

pub mod adpcm;
#[cfg(feature = "codec-vorbis")]
mod books;
#[cfg(any(feature = "codec-vorbis", feature = "codec-opus"))]
mod stream;
#[cfg(any(feature = "codec-vorbis", feature = "codec-opus"))]
pub use stream::Decoder;

pub const VORBIS: bool = cfg!(feature = "codec-vorbis");
pub const OPUS: bool = cfg!(feature = "codec-opus");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Vorbis,
    Opus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Truncated,
    Unsupported,
    Io,
}

#[cfg(any(feature = "codec-vorbis", feature = "codec-opus"))]
impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self {
        Self::Io
    }
}

#[cfg(not(any(feature = "codec-vorbis", feature = "codec-opus")))]
#[derive(Debug)]
pub struct Decoder<R> {
    channels: usize,
    rate: u32,
    format: Format,
    _input: R,
}
#[cfg(not(any(feature = "codec-vorbis", feature = "codec-opus")))]
impl<R> Decoder<R> {
    pub fn format(&self) -> Format {
        self.format
    }
    pub fn channels(&self) -> usize {
        self.channels
    }
    pub fn rate(&self) -> u32 {
        self.rate
    }
    pub fn open(_: R) -> Result<Self, Error> {
        Err(Error::Unsupported)
    }
    pub fn position(&self) -> u64 {
        0
    }
    pub fn seek(&mut self, _: u64) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    pub fn read(&mut self, _: &mut [f32]) -> Result<usize, Error> {
        Err(Error::Unsupported)
    }
}
