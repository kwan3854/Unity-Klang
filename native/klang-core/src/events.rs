//! Audio-to-control messages (section 2.4).

use crate::abi::*;
use crate::sync::Producer;

pub const TELEMETRY: usize = KLANG_TELEMETRY_RING_CAPACITY as usize;

/// Audio-to-control message.
#[derive(Clone, Copy, Debug)]
pub enum Telemetry {
    Event(KlangEvent),
    Meter(KlangMeterFrame),
    Envelope(KlangVoiceEnvelope),
}

// The slab size promised in section 2: 64 bytes and a tag.
const _: () = assert!(size_of::<Telemetry>() == 72);

/// Audio end of the telemetry ring.
#[derive(Debug)]
pub struct Outbox {
    ring: Producer<Telemetry, TELEMETRY>,
    /// Records that did not fit.
    pub dropped: u64,
}

impl Outbox {
    pub fn new(ring: Producer<Telemetry, TELEMETRY>) -> Self {
        Self { ring, dropped: 0 }
    }

    fn push(&mut self, record: Telemetry, reserve: usize) {
        self.dropped += u64::from(!self.ring.push(record, reserve));
    }

    pub fn event(&mut self, event: KlangEvent) {
        self.push(Telemetry::Event(event), 0);
    }

    /// Meters and envelopes leave the last entries to discrete events.
    pub fn meter(&mut self, frame: KlangMeterFrame) {
        self.push(
            Telemetry::Meter(frame),
            KLANG_TELEMETRY_RING_RESERVE as usize,
        );
    }

    pub fn envelope(&mut self, envelope: KlangVoiceEnvelope) {
        self.push(
            Telemetry::Envelope(envelope),
            KLANG_TELEMETRY_RING_RESERVE as usize,
        );
    }

    pub fn high_water(&self) -> usize {
        self.ring.high_water()
    }
}
