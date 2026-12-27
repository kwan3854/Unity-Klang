//! Sample-accurate musical time (section 7).

use crate::abi::{
    KLANG_QUANTIZE_NEXT_BAR, KLANG_QUANTIZE_NEXT_BEAT, KlangMusicClockDesc, KlangMusicPosition,
};
use crate::valid::LATEST;
float_math!();

/// Tempo grid. A tick is one subdivision; positions are computed from the tick index, never
/// accumulated, so the grid cannot drift.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MusicClock {
    /// Time of tick 0: a sample and a fraction of one. It may lie before the start of the engine.
    origin: i64,
    fraction: f64,
    pub bpm: f64,
    pub samples_per_tick: f64,
    pub ticks_per_beat: u32,
    pub beats_per_bar: u32,
}

impl MusicClock {
    /// Returns `None` if any field is outside the range documented in `klang.h`.
    pub fn new(desc: &KlangMusicClockDesc, sample_rate: u32) -> Option<Self> {
        let valid = (20.0..=400.0).contains(&desc.bpm)
            && (1..=32).contains(&desc.beats_per_bar)
            && matches!(desc.beat_unit, 1 | 2 | 4 | 8 | 16)
            && (1..=16).contains(&desc.subdivisions)
            && desc.flags == 0;
        valid.then(|| Self {
            origin: desc.origin_sample.min(LATEST) as i64,
            fraction: 0.0,
            bpm: desc.bpm,
            samples_per_tick: f64::from(sample_rate) * 60.0 / desc.bpm * 4.0
                / f64::from(desc.beat_unit)
                / f64::from(desc.subdivisions),
            ticks_per_beat: desc.subdivisions,
            beats_per_bar: desc.beats_per_bar,
        })
    }

    /// The same grid with tick 0 at `origin + fraction`.
    pub fn anchored(self, origin: i64, fraction: f64) -> Self {
        Self {
            origin,
            fraction,
            ..self
        }
    }

    pub fn origin(&self) -> i64 {
        self.origin
    }

    /// First sample of a tick. Ticks before the start of the engine report 0.
    #[inline]
    pub fn sample_of(&self, tick: u64) -> u64 {
        let elapsed = (tick as f64 * self.samples_per_tick + self.fraction).round();
        self.origin.saturating_add(elapsed as i64).max(0) as u64
    }

    /// First multiple of `every` ticks that starts at or after `sample`.
    #[inline]
    pub fn next_tick(&self, sample: u64, every: u32) -> u64 {
        let every = u64::from(every.max(1));
        // The last sample that a tick can have.
        let sample = sample.min(i64::MAX as u64);
        let elapsed = (sample as i64).saturating_sub(self.origin).max(0) as f64;
        // The estimate can be one step low or high because ticks are rounded to samples. Beyond
        // 2^53 samples, which is 5,900 years, it is less exact, hence a limit to the search.
        let step = ((elapsed / (self.samples_per_tick * every as f64)) as u64).saturating_sub(1);
        (0..4)
            .map(|next| step.saturating_add(next).saturating_mul(every))
            .find(|tick| self.sample_of(*tick) >= sample)
            .unwrap_or(step.saturating_mul(every))
    }

    pub fn ticks_per_bar(&self) -> u32 {
        self.ticks_per_beat.saturating_mul(self.beats_per_bar)
    }

    /// Sample at which a request made at `sample` takes effect. A request that lands exactly on
    /// a boundary uses it. Markers belong to tracks and are resolved by the music player.
    pub fn quantize(&self, sample: u64, quantize: u32) -> u64 {
        match quantize {
            KLANG_QUANTIZE_NEXT_BEAT => self.sample_of(self.next_tick(sample, self.ticks_per_beat)),
            KLANG_QUANTIZE_NEXT_BAR => self.sample_of(self.next_tick(sample, self.ticks_per_bar())),
            _ => sample,
        }
    }

    /// Splits a tick into (bar, beat, subdivision), all zero-based.
    #[inline]
    pub fn split(&self, tick: u64) -> (u32, u32, u32) {
        let per_beat = u64::from(self.ticks_per_beat.max(1));
        let per_bar = u64::from(self.beats_per_bar.max(1));
        let beat = tick / per_beat;
        (
            (beat / per_bar) as u32,
            (beat % per_bar) as u32,
            (tick % per_beat) as u32,
        )
    }

    pub fn position(&self, sample: u64) -> KlangMusicPosition {
        let next = self.next_tick(sample.saturating_add(1), 1);
        let tick = next.saturating_sub(1);
        let (bar, beat, subdivision) = self.split(tick);
        let beat_start = self.sample_of(tick - u64::from(subdivision));
        let beat_length = self.samples_per_tick * f64::from(self.ticks_per_beat);
        KlangMusicPosition {
            sample_time: sample,
            next_beat_sample: self
                .sample_of(self.next_tick(sample.saturating_add(1), self.ticks_per_beat)),
            next_bar_sample: self
                .sample_of(self.next_tick(sample.saturating_add(1), self.ticks_per_bar())),
            bpm: self.bpm,
            bar,
            beat,
            subdivision,
            running: 1,
            beat_phase: (sample.saturating_sub(beat_start) as f64 / beat_length).min(1.0) as f32,
            ..Default::default()
        }
    }
}
