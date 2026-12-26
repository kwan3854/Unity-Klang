//! Encoded clips (SPEC 04 section 4), data and audio half: ADPCM is decoded where it is played,
//! Vorbis and Opus come from the rings that the worker fills.
//!
//! **Base of v0.2: the shape is here, the feature is not.** Track G3 fills this module in.

use crate::abi::*;
use crate::clip::ClipData;
use crate::events::Outbox;
use crate::resample::{Cursor, Feed, Window};
use crate::seat::Part;

/// `KLANG_CAP_ENCODED_CLIPS | CODECS` once they work.
pub const CAPABILITIES: u32 = 0;

/// The codecs that were compiled in. ADPCM always is.
pub const CODECS: u32 = (klang_codec::VORBIS as u32 * KLANG_CAP_CODEC_VORBIS)
    | (klang_codec::OPUS as u32 * KLANG_CAP_CODEC_OPUS);

/// What a clip holds instead of samples. See [`ClipData::encoded`].
#[derive(Debug)]
pub struct Encoded {}

impl Encoded {
    pub fn heap_bytes(&self) -> usize {
        0
    }
}

/// Control to audio.
#[derive(Clone, Copy, Debug)]
pub enum Message {}

/// Who reads a clip. Every reader keeps its own decoder state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    /// A voice, or the tail that fades out in the lane it has left. Both have the same `voice`, and
    /// both read near the same position, so they can share a ring.
    Lane {
        lane: usize,
        voice: KlangVoiceId,
    },
    Stem {
        deck: usize,
        stem: usize,
    },
    Stinger {
        index: usize,
    },
}

/// Where a reader is in the clip.
#[derive(Clone, Copy, Debug)]
pub struct Place<'a> {
    pub cursor: &'a Cursor,
    /// Loop passes left, `u32::MAX` for ever.
    pub passes: u32,
    /// It has gone round at least once.
    pub wrapped: bool,
    /// First sample of the quantum that belongs to the reader.
    pub offset: usize,
}

/// Decoded audio around the position of one reader.
#[derive(Debug)]
pub struct EncodedFeed<'a> {
    clip: &'a ClipData,
    /// Gain at the first sample and its change per sample, around an underrun.
    pub fade: Option<(f32, f32)>,
}

impl Feed for EncodedFeed<'_> {
    fn channels(&self) -> usize {
        self.clip.channels()
    }

    fn level_for(&self, _step: u64) -> usize {
        0
    }

    fn scale(&self, _level: usize) -> (u32, u32) {
        (0, 0)
    }

    fn fill(&self, _level: usize, _first: i64, count: usize, window: &mut Window) {
        for channel in window.run(0, count) {
            channel.fill(0.0);
        }
    }
}

/// Decoder states and rings on the audio thread. There is one from the first encoded clip on.
#[derive(Debug, Default)]
pub struct Media {}

impl Part for Media {}

impl Media {
    pub fn apply(&mut self, message: &Message, _now: u64) {
        match *message {}
    }

    /// Before the first reader of a quantum.
    pub fn begin(&mut self, _now: u64) {}

    /// Audio for one quantum of `reader`, or `None` while there is none: the reader is silent and its
    /// playhead moves on. Called by `lane.rs` and `music_player.rs`.
    pub fn feed<'a>(
        &'a mut self,
        _reader: Reader,
        _clip: &'a ClipData,
        _encoded: &'a Encoded,
        _place: &Place<'_>,
    ) -> Option<EncodedFeed<'a>> {
        None
    }

    /// After the last reader of a quantum. Whoever has not read lets go of its ring.
    pub fn finish(&mut self, _now: u64, _outbox: &mut Outbox) {}
}
