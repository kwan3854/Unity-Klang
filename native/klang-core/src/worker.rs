//! The streaming worker (SPEC 04 sections 4.3 and 4.4) and the control half of encoded clips. One
//! thread per engine reads files and runs codecs. The audio thread never waits for it or wakes it.
//!
//! **Base of v0.2: the shape is here, the feature is not.** Track G3 fills this module in.

use crate::abi::*;
use crate::clip::ClipData;
use crate::encoded::Media;
use crate::parts::{Desk, MISSING, Outcome, check};
use crate::seat::Supply;
use crate::valid;

/// Work for the thread.
#[derive(Debug)]
pub enum Request {}

/// Control end of the thread. Dropping it stops the thread and waits for it.
#[derive(Debug)]
pub struct Worker {}

impl Worker {
    pub fn spawn(_config: &KlangStreamingConfig) -> Outcome<Self> {
        Err(MISSING)
    }

    /// Queues work and wakes the thread. Never blocks.
    pub fn request(&mut self, request: Request) -> Outcome {
        match request {}
    }

    pub fn stop(self) {}
}

/// Bytes of an encoded clip. Whoever makes one from a pointer keeps the promise of the ABI: borrowed
/// bytes stay valid until `KLANG_EVENT_CLIP_RELEASED`.
#[derive(Clone, Copy, Debug)]
pub enum Bytes<'a> {
    Memory(&'a [u8]),
    /// Opened by the worker. A length of 0 reaches to the end of the file.
    File {
        path: &'a str,
        offset: u64,
        length: u64,
    },
}

/// Control half.
#[derive(Debug)]
pub struct Streaming {
    supply: Supply<Media>,
    worker: Option<Worker>,
}

impl Streaming {
    pub(crate) fn new(supply: Supply<Media>) -> Self {
        Self {
            supply,
            worker: None,
        }
    }

    /// `klang_engine_set_streaming`
    pub fn configure(&mut self, config: &KlangStreamingConfig, _desk: &mut Desk<'_>) -> Outcome {
        valid::size_of_struct::<KlangStreamingConfig>(config.struct_size)?;
        check(valid::streaming(config))?;
        if let Some(old) = self.worker.take() {
            old.stop();
        }
        self.worker = Some(Worker::spawn(config)?);
        Ok(())
    }

    /// `klang_clip_create_encoded` and `klang_clip_create_file`
    pub fn create(
        &mut self,
        desc: &KlangEncodedClipDesc,
        _bytes: Bytes<'_>,
        _desk: &mut Desk<'_>,
    ) -> Outcome<KlangClipId> {
        valid::size_of_struct::<KlangEncodedClipDesc>(desc.struct_size)?;
        check(valid::encoded_clip(desc))?;
        Err(MISSING)
    }

    /// The audio thread has let go of a clip. Returns it if it can be freed now. If the worker still
    /// reads its bytes, the clip stays here until [`Self::update`] reports it with
    /// [`crate::events::Inbox::released`].
    pub(crate) fn hold(&mut self, clip: Box<ClipData>) -> Option<Box<ClipData>> {
        Some(clip)
    }

    pub fn heap_bytes(&self) -> usize {
        0
    }

    pub(crate) fn update(&mut self, _desk: &mut Desk<'_>) {
        self.supply.collect();
    }
}
