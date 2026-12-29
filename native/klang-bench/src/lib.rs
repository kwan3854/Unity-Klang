//! Offline verification harness. Renders through the public C ABI, exactly as Unity does, and
//! measures what comes out: levels, clicks, loudness, allocations and block time.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod engine;
#[cfg(test)]
mod fuzz;
#[cfg(test)]
mod gates;
pub mod processor;
pub mod scene;

use klang_core::dsp::{LoudnessMeter, TruePeakDetector, gain_to_db};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::io::{self, Write};
use std::time::Instant;

thread_local! {
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

/// System allocator that counts allocations, reallocations and frees per thread. Install it with
/// `#[global_allocator]`.
#[derive(Clone, Copy, Debug, Default)]
pub struct CountingAllocator;

fn count() {
    // `try_with` because the allocator also runs while a thread's locals are being destroyed.
    let _ = ALLOCATIONS.try_with(|total| total.set(total.get() + 1));
}

// SAFETY: forwards every call unchanged to `System`; counting does not allocate.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count();
        // SAFETY: same contract as the caller's.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
        // SAFETY: same contract as the caller's.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// Heap operations this thread has made so far.
pub fn heap_operations() -> u64 {
    ALLOCATIONS.with(Cell::get)
}

/// Quantitative audio gate for a stereo render.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AudioReport {
    pub frames: usize,
    pub non_finite: usize,
    pub rms_db: f32,
    pub sample_peak_db: f32,
    pub true_peak_db: f32,
    /// Largest step between neighbouring samples of one channel; a click shows up here.
    pub max_step: f32,
    pub integrated_lufs: f32,
}

impl AudioReport {
    pub fn measure(stereo: &[f32], sample_rate: u32) -> Self {
        let mut detectors = [TruePeakDetector::default(), TruePeakDetector::default()];
        let mut loudness = LoudnessMeter::new(sample_rate as f32);
        let (mut energy, mut peak, mut true_peak, mut step) = (0f64, 0f32, 0f32, 0f32);
        let mut non_finite = 0;
        let mut previous: Option<[f32; 2]> = None;
        let (frames, _) = stereo.as_chunks::<2>();
        for frame in frames {
            non_finite += frame.iter().filter(|x| !x.is_finite()).count();
            let frame = frame.map(|x| if x.is_finite() { x } else { 0.0 });
            loudness.push(frame);
            for (channel, detector) in detectors.iter_mut().enumerate() {
                let x = frame[channel];
                energy += f64::from(x) * f64::from(x);
                peak = peak.max(x.abs());
                true_peak = true_peak.max(detector.push(x));
                step = step.max(previous.map_or(0.0, |p| (x - p[channel]).abs()));
            }
            previous = Some(frame);
        }
        Self {
            frames: frames.len(),
            non_finite,
            rms_db: gain_to_db((energy / (frames.len().max(1) * 2) as f64).sqrt() as f32),
            sample_peak_db: gain_to_db(peak),
            true_peak_db: gain_to_db(true_peak),
            max_step: step,
            integrated_lufs: loudness.integrated(),
        }
    }
}

/// Writes 32-bit float WAV.
pub fn write_wav(
    mut out: impl Write,
    samples: &[f32],
    channels: u16,
    sample_rate: u32,
) -> io::Result<()> {
    let bytes = u32::try_from(size_of_val(samples)).map_err(io::Error::other)?;
    let block = channels.saturating_mul(4);
    out.write_all(b"RIFF")?;
    out.write_all(&bytes.saturating_add(36).to_le_bytes())?;
    out.write_all(b"WAVEfmt \x10\0\0\0\x03\0")?;
    out.write_all(&channels.to_le_bytes())?;
    out.write_all(&sample_rate.to_le_bytes())?;
    out.write_all(&sample_rate.saturating_mul(u32::from(block)).to_le_bytes())?;
    out.write_all(&block.to_le_bytes())?;
    out.write_all(b"\x20\0data")?;
    out.write_all(&bytes.to_le_bytes())?;
    samples
        .iter()
        .try_for_each(|x| out.write_all(&x.to_le_bytes()))
}

/// Block-time percentiles in microseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlockTimes {
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}

impl BlockTimes {
    pub fn of(mut times: Vec<f64>) -> Self {
        times.sort_by(f64::total_cmp);
        let at = |q: f64| {
            times
                .get((times.len() as f64 * q) as usize)
                .or(times.last())
                .copied()
                .unwrap_or(0.0)
        };
        Self {
            p50: at(0.50),
            p95: at(0.95),
            p99: at(0.99),
            max: at(1.0),
        }
    }
}

/// Times `blocks` calls of `render`.
pub fn time_blocks(blocks: usize, mut render: impl FnMut()) -> BlockTimes {
    let times = (0..blocks).map(|_| {
        let start = Instant::now();
        render();
        start.elapsed().as_secs_f64() * 1e6
    });
    BlockTimes::of(times.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gates::turn;
    use klang_core::abi::*;
    use klang_ffi::*;

    struct Engine(KlangEngineHandle);

    impl Engine {
        fn new(flags: u32) -> Self {
            let mut config = KlangEngineConfig::default();
            let mut handle = 0;
            // SAFETY: valid locals.
            unsafe {
                assert_eq!(klang_engine_config_default(&mut config), KlangStatus::Ok);
                config.flags = flags;
                assert_eq!(klang_engine_create(&config, &mut handle), KlangStatus::Ok);
            }
            Self(handle)
        }

        fn render(&self, out: &mut [f32]) {
            // SAFETY: stereo buffer of the stated length.
            let status = unsafe {
                klang_engine_render_interleaved_f32(
                    self.0,
                    out.as_mut_ptr(),
                    (out.len() / 2) as u32,
                    2,
                )
            };
            assert_eq!(status, KlangStatus::Ok);
        }
    }

    impl Drop for Engine {
        fn drop(&mut self) {
            klang_engine_destroy(self.0);
        }
    }

    #[test]
    fn render_never_allocates_in_ten_thousand_callbacks() {
        let _turn = turn();
        let before = heap_operations();
        drop(std::hint::black_box(vec![0u8; 16]));
        assert_eq!(heap_operations() - before, 2, "the counter works");

        let engine = Engine::new(KLANG_ENGINE_FLAG_TEST_TONE);
        let desc = KlangMusicClockDesc {
            bpm: 180.0,
            beats_per_bar: 4,
            beat_unit: 4,
            subdivisions: 4,
            ..Default::default()
        };
        let mut block = [0f32; 512];
        let mut events = [KlangEvent::default(); 64];
        let mut polled = 0;
        let before = heap_operations();
        for i in 0..10_000 {
            // SAFETY: valid locals.
            unsafe {
                if i % 500 == 0 {
                    assert_eq!(klang_music_set_clock(engine.0, &desc), KlangStatus::Ok);
                }
                engine.render(&mut block);
                if i % 3 == 0 {
                    let mut count = 0;
                    assert_eq!(klang_engine_update(engine.0), KlangStatus::Ok);
                    assert_eq!(
                        klang_engine_poll_events(engine.0, events.as_mut_ptr(), 64, &mut count),
                        KlangStatus::Ok
                    );
                    polled += count;
                }
            }
        }
        assert_eq!(heap_operations() - before, 0);
        assert!(polled > 600, "{polled} events");
    }

    #[test]
    fn changed_output_rate_allocates_nothing_and_keeps_its_level() {
        let _turn = turn();
        let engine = Engine::new(KLANG_ENGINE_FLAG_TEST_TONE);
        for rate in [44_100, 96_000, 48_000] {
            let mut audio = vec![0f32; rate as usize * 2];
            let mut warm = [0.; 512];
            for _ in 0..32 {
                engine.render(&mut warm);
            }
            // Include the first frame after reconnecting. Priming a fresh true-peak
            // detector halfway through a sine would introduce a step from zero.
            assert_eq!(
                klang_engine_set_output_rate(engine.0, rate),
                KlangStatus::Ok
            );
            let before = heap_operations();
            for block in audio.chunks_mut(512) {
                engine.render(block);
            }
            assert_eq!(heap_operations(), before);
            let report = AudioReport::measure(&audio, rate);
            println!("device {rate} {report:?}");
            assert!(audio[0].abs() < 1e-6, "new device must fade in");
            assert_eq!(report.non_finite, 0);
            assert!((report.true_peak_db + 20.0).abs() < 0.15);
            assert!((report.integrated_lufs + 20.0).abs() < 0.35);
            assert!(report.max_step < 0.015, "click on the adapted output");
        }
    }

    #[test]
    fn test_tone_is_calibrated_end_to_end() {
        let _turn = turn();
        let engine = Engine::new(KLANG_ENGINE_FLAG_TEST_TONE);
        let mut audio = vec![0f32; 48_000 * 2 * 5];
        audio
            .chunks_mut(1024)
            .for_each(|block| engine.render(block));
        let report = AudioReport::measure(&audio, 48_000);
        println!("{report:?}");
        assert_eq!(report.non_finite, 0);
        assert!((report.sample_peak_db + 20.0).abs() < 0.01);
        assert!((report.true_peak_db + 20.0).abs() < 0.1);
        // A stereo 1 kHz sine reads its peak level in LUFS (EBU Tech 3341, case 1).
        assert!((report.integrated_lufs + 20.0).abs() < 0.1);
        // The steepest step of a 0.1 amplitude 1 kHz sine is 0.1 * 2 * sin(pi / 48) = 0.0131.
        assert!(report.max_step < 0.0132, "click");

        let (mut telemetry, mut meter, mut count) = Default::default();
        // SAFETY: valid locals.
        unsafe {
            assert_eq!(klang_engine_update(engine.0), KlangStatus::Ok);
            assert_eq!(
                klang_engine_get_telemetry(engine.0, &mut telemetry),
                KlangStatus::Ok
            );
            assert_eq!(
                klang_engine_read_meters(engine.0, &mut meter, 1, &mut count),
                KlangStatus::Ok
            );
        }
        assert_eq!(
            (telemetry.sample_clock, telemetry.sanitized_samples),
            (240_000, 0)
        );
        assert!((telemetry.lufs_integrated - report.integrated_lufs).abs() < 0.01);
        assert_eq!(count, 1);
        assert!((meter.true_peak_l - 0.1).abs() < 0.001);
    }

    #[test]
    fn wav_header_is_well_formed() {
        let mut bytes = Vec::new();
        write_wav(&mut bytes, &[0.5, -0.5, 0.25, -0.25], 2, 48_000).unwrap();
        assert_eq!(bytes.len(), 44 + 16);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 52);
        assert_eq!(u16::from_le_bytes(bytes[20..22].try_into().unwrap()), 3);
        assert_eq!(
            u32::from_le_bytes(bytes[28..32].try_into().unwrap()),
            384_000
        );
        assert_eq!(&bytes[36..40], b"data");
    }

    /// Prints the cost of the master stage; run with `--release -- --nocapture`.
    #[test]
    fn master_stage_block_time() {
        let _turn = turn();
        let engine = Engine::new(KLANG_ENGINE_FLAG_TEST_TONE);
        let mut block = [0f32; 512];
        let times = time_blocks(4_000, || engine.render(&mut block));
        println!("master stage, 256 frames: {times:.2?} us");
        // The real gate (section 9) is for release builds; this only catches a stall.
        assert!(times.p50 < 5_333.0, "slower than real time");
    }
}
