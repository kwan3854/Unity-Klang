//! One test in its own process so the Darwin process counters cover this benchmark alone.
//! cargo test --release -p klang-bench --test tier_cycles -- --nocapture
#![allow(clippy::unwrap_used)]

use KlangCapabilityTier::*;
use klang_bench::{BlockTimes, engine::*, processor};
use klang_core::{abi::*, defaults};
use std::time::Instant;

#[cfg(target_os = "macos")]
fn cycles() -> Option<u64> {
    let mut usage = core::mem::MaybeUninit::<libc::rusage_info_v4>::uninit();
    // SAFETY: the buffer layout matches the requested flavor. Only a
    // successful call initializes it. No sampling happens in the engine.
    unsafe {
        let status = libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            usage.as_mut_ptr().cast(),
        );
        (status == 0)
            .then(|| usage.assume_init().ri_cycles)
            .filter(|n| *n != 0)
    }
}
#[cfg(not(target_os = "macos"))]
fn cycles() -> Option<u64> {
    None
}

#[test]
fn handheld_reduces_render_cost() {
    let e = Engine::new(|_| {}).unwrap();
    let pcm: Vec<_> = (0..4800)
        .map(|i| 0.04 * (std::f32::consts::TAU * i as f32 / 120.0).sin())
        .collect();
    let clip = e.clip(clip_desc(1, pcm.len()), &pcm).unwrap();
    e.rack(KLANG_BUS_REVERB_SEND, 0, KLANG_DSP_REVERB, |_| {})
        .unwrap();
    for n in 0..64 {
        e.play(
            &KlangVoiceCommand {
                priority: 255 - n,
                loop_count: -1,
                lowpass_hz: 7700.0,
                highpass_hz: 90.0,
                reverb_send: 0.35,
                source_offset_frames: u64::from(n) * 17,
                ..play(KLANG_SOURCE_CLIP, clip)
            },
            Some(&KlangSpatialParams {
                position: [n as f32 - 32.0, 0.0, 15.0],
                rolloff_factor: 0.0,
                ..defaults::spatial()
            }),
        )
        .unwrap();
    }
    let blocks = if cfg!(debug_assertions) { 24 } else { 256 };
    let mut times = [Vec::new(), Vec::new()];
    let mut counts = [Vec::new(), Vec::new()];
    let mut out = [0.0; 512];
    // Alternate order to avoid bias from warm caches or clock changes.
    for round in 0..6 {
        let order = if round % 2 == 0 {
            [Full, HandheldLite]
        } else {
            [HandheldLite, Full]
        };
        for tier in order {
            let i = tier as usize;
            e.set_tier(tier).unwrap();
            for _ in 0..48 {
                e.render(&mut out).unwrap();
            }
            e.update().unwrap();
            let t = e.telemetry().unwrap();
            assert_eq!(t.real_voices, if i == 0 { 64 } else { 32 });
            assert_eq!(t.virtual_voices + t.real_voices, 64);
            times[i].reserve(blocks);
            let before = cycles();
            for _ in 0..blocks {
                let start = Instant::now();
                e.render(&mut out).unwrap();
                times[i].push(start.elapsed().as_secs_f64() * 1e6);
            }
            if let Some((end, start)) = cycles().zip(before)
                && end > start
            {
                counts[i].push((end - start) as f64 / blocks as f64);
            }
            assert!(out.iter().any(|x| x.abs() > 1e-6));
        }
    }
    let [full, lite] = times.map(BlockTimes::of);
    println!(
        "{} | {} blocks/tier at 48k, 256 frames | Full {full:?} us, HandheldLite {lite:?} us",
        processor::machine(),
        blocks * 6
    );
    assert!(lite.p50 < full.p50, "{lite:?} vs {full:?}");
    if counts.iter().all(|v| v.len() == 6) {
        let [full, lite] = counts.map(|v| BlockTimes::of(v).p50);
        println!(
            "Median cycles/block Full {full:.0}, HandheldLite {lite:.0}, reduction {:.1}%",
            100.0 * (1.0 - lite / full)
        );
        assert!(lite < full);
    }
}
