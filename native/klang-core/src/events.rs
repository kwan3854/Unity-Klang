//! Audio-to-control messages (section 2.4).

use crate::abi::*;
use crate::sync::Producer;
use std::collections::VecDeque;

pub const TELEMETRY: usize = KLANG_TELEMETRY_RING_CAPACITY as usize;
/// `CLIP_RELEASED` events kept for an application that does not poll.
const RELEASES: usize = 65_536;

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

/// Events that wait for `klang_engine_poll_events`. Control thread.
#[derive(Debug)]
pub struct Inbox {
    events: Box<[KlangEvent]>,
    head: usize,
    count: usize,
    releases: VecDeque<KlangEvent>,
    /// Events that did not fit.
    pub dropped: u64,
}

impl Default for Inbox {
    fn default() -> Self {
        Self {
            events: vec![KlangEvent::default(); TELEMETRY].into_boxed_slice(),
            head: 0,
            count: 0,
            releases: VecDeque::new(),
            dropped: 0,
        }
    }
}

impl Inbox {
    pub fn heap_bytes(&self) -> usize {
        size_of_val(&*self.events)
    }

    pub fn event(&mut self, event: KlangEvent) {
        if self.count == TELEMETRY {
            self.dropped += 1; // the application stopped polling: keep the oldest
            return;
        }
        let index = (self.head + self.count) % TELEMETRY;
        self.events[index] = event;
        self.count += 1;
    }

    /// Reports that the memory of a clip is no longer read. This must not get lost with ordinary
    /// events, because a borrowed clip can only be freed after it.
    pub fn released(&mut self, user_data: u64, sample_time: u64) {
        if self.releases.len() == RELEASES {
            self.dropped += 1;
            return;
        }
        self.releases.push_back(KlangEvent {
            kind: KLANG_EVENT_CLIP_RELEASED,
            sample_time,
            user_data,
            ..Default::default()
        });
    }

    /// Moves events into `out`, oldest first, and returns how many.
    pub fn poll(&mut self, out: &mut [KlangEvent]) -> usize {
        let count = self.count.min(out.len());
        let (first, rest) = out.split_at_mut(count);
        for slot in first {
            *slot = self.events[self.head];
            self.head = (self.head + 1) % TELEMETRY;
        }
        self.count -= count;
        let released = self.releases.len().min(rest.len());
        for (slot, event) in rest.iter_mut().zip(self.releases.drain(..released)) {
            *slot = event;
        }
        count + released
    }
}
