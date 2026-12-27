//! Audio-to-control messages (section 2.4).

use crate::abi::*;
use crate::sync::Producer;
use alloc::boxed::Box;
use alloc::collections::VecDeque;

pub const TELEMETRY: usize = KLANG_TELEMETRY_RING_CAPACITY as usize;
/// Bound live clips plus releases that the application has not polled.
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
    lifecycle: VecDeque<KlangEvent>,
    outstanding: usize,
    telemetry_ahead: usize,
    /// Events that did not fit.
    pub dropped: u64,
}

impl Default for Inbox {
    fn default() -> Self {
        Self {
            events: vec![KlangEvent::default(); TELEMETRY].into_boxed_slice(),
            head: 0,
            count: 0,
            lifecycle: VecDeque::new(),
            outstanding: 0,
            telemetry_ahead: 0,
            dropped: 0,
        }
    }
}

impl Inbox {
    pub fn heap_bytes(&self) -> usize {
        size_of_val(&*self.events) + self.lifecycle.capacity() * size_of::<KlangEvent>()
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

    /// Reserve on control before publishing an asset. At most one ready, one later
    /// failure and one release can be queued per clip. Retired clips retain their
    /// reservation until poll delivers the cookie.
    pub(crate) fn reserve_clip(&mut self) -> Result<(), KlangStatus> {
        if self.outstanding >= RELEASES {
            return Err(KlangStatus::CapacityExceeded);
        }
        let needed = 3 * (self.outstanding + 1);
        self.lifecycle
            .try_reserve(needed.saturating_sub(self.lifecycle.len()))
            .map_err(|_| KlangStatus::OutOfMemory)
    }

    pub(crate) fn admitted(&mut self) {
        self.outstanding += 1;
    }

    pub(crate) fn lifecycle(&mut self, event: KlangEvent) {
        // Freeze the number already queued. Later telemetry cannot overtake
        // a pending release, even if the FFI consumer requests one event at a time.
        if self.lifecycle.is_empty() {
            self.telemetry_ahead = self.count;
        }
        self.lifecycle.push_back(event);
    }

    pub(crate) fn released(&mut self, user_data: u64, sample_time: u64) {
        self.lifecycle(KlangEvent {
            kind: KLANG_EVENT_CLIP_RELEASED,
            sample_time,
            user_data,
            ..Default::default()
        });
    }

    /// FIFO within each queue. Alternate even when the caller polls a single event.
    pub fn poll(&mut self, out: &mut [KlangEvent]) -> usize {
        let count = (self.count + self.lifecycle.len()).min(out.len());
        for slot in &mut out[..count] {
            if self.telemetry_ahead == 0
                && let Some(event) = self.lifecycle.pop_front()
            {
                if event.kind == KLANG_EVENT_CLIP_RELEASED {
                    self.outstanding -= 1;
                }
                *slot = event;
                self.telemetry_ahead = self.count.min(1);
            } else {
                *slot = self.events[self.head];
                self.head = (self.head + 1) % TELEMETRY;
                self.count -= 1;
                self.telemetry_ahead = self.telemetry_ahead.saturating_sub(1);
            }
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_poll_cannot_drop_or_starve_clip_lifetimes() {
        let mut inbox = Inbox::default();
        for _ in 0..TELEMETRY * 2 {
            inbox.event(KlangEvent::default());
        }
        for cookie in 0..RELEASES as u64 {
            inbox.reserve_clip().unwrap();
            inbox.admitted();
            inbox.lifecycle(KlangEvent {
                kind: KLANG_EVENT_CLIP_READY,
                user_data: cookie,
                detail: (cookie % 2) as u32,
                ..Default::default()
            });
            inbox.released(cookie, cookie);
        }
        assert_eq!(inbox.reserve_clip(), Err(KlangStatus::CapacityExceeded));
        let mut out = [KlangEvent::default()];
        for _ in 1..TELEMETRY {
            assert_eq!(inbox.poll(&mut out), 1);
            assert_eq!(out[0].kind, 0);
            inbox.event(KlangEvent::default());
        }
        for cookie in 0..RELEASES as u64 {
            for kind in [KLANG_EVENT_CLIP_READY, KLANG_EVENT_CLIP_RELEASED] {
                assert_eq!(inbox.poll(&mut out), 1);
                assert_eq!(out[0].kind, 0);
                inbox.event(KlangEvent::default());
                assert_eq!(inbox.poll(&mut out), 1);
                assert_eq!((out[0].kind, out[0].user_data), (kind, cookie));
            }
        }
        assert!(inbox.reserve_clip().is_ok());
        assert_eq!(inbox.outstanding, 0);
        assert_eq!(inbox.dropped, TELEMETRY as u64);
    }
}
