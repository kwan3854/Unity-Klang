//! Console tier regressions through the same C entry points as the player.
#![allow(clippy::unwrap_used)]

use KlangCapabilityTier::*;
use klang_bench::{AudioReport, CountingAllocator, engine::*, heap_operations, write_wav};
use klang_core::{abi::*, defaults};
use std::f32::consts::TAU;

#[global_allocator]
static HEAP: CountingAllocator = CountingAllocator;
const RATE: u32 = 48_000;

fn tone(e: &Engine, amplitude: f32) -> u64 {
    let pcm: Vec<_> = (0..4800)
        .map(|i| amplitude * (TAU * i as f32 / 480.0).sin())
        .collect();
    e.clip(clip_desc(1, pcm.len()), &pcm).unwrap()
}

fn looping(clip: u64) -> KlangVoiceCommand {
    KlangVoiceCommand {
        loop_count: -1,
        ..play(KLANG_SOURCE_CLIP, clip)
    }
}

#[test]
fn budgets_preserve_virtual_time_and_tactile_starts() {
    for (capacity, lite) in [(64, 32), (80, 40), (96, 40)] {
        let e = Engine::new(|c| {
            c.max_real_voices = capacity;
            c.tier = KLANG_TIER_HANDHELD_LITE;
        })
        .unwrap();
        let clip = tone(&e, 0.004);
        let mut handles = Vec::new();
        for i in 0..capacity {
            handles.push(
                e.play(
                    &KlangVoiceCommand {
                        priority: i,
                        flags: KLANG_VOICE_FLAG_END_WHEN_INAUDIBLE,
                        ..looping(clip)
                    },
                    None,
                )
                .unwrap(),
            );
        }
        let mut out = [0.; 512];
        let mut events = [KlangEvent::default(); 512];
        for (tier, budget) in [(HandheldLite, lite), (UltraCompact, 24), (Full, capacity)] {
            e.set_tier(tier).unwrap();
            for _ in 0..12 {
                e.render(&mut out).unwrap();
                e.update().unwrap();
            }
            let stats = e.telemetry().unwrap();
            assert_eq!(
                (stats.real_voices, stats.virtual_voices),
                (budget, capacity - budget)
            );
            assert_eq!(stats.telemetry_dropped, 0);
            assert_eq!(
                e.state(*handles.last().unwrap()).unwrap().state,
                KLANG_VOICE_STATE_REAL
            );
            let first = e.state(handles[0]).unwrap();
            assert_eq!(
                first.state,
                if tier == Full {
                    KLANG_VOICE_STATE_REAL
                } else {
                    KLANG_VOICE_STATE_VIRTUAL
                }
            );
            assert_eq!(
                first.playhead_q32,
                e.state(*handles.last().unwrap()).unwrap().playhead_q32
            );
            let _ = e.poll(&mut events).unwrap();
            if tier == Full {
                continue;
            }
            // Even a quiet low-priority contact gets a lane in a full crowd.
            let beat = e
                .play(
                    &KlangVoiceCommand {
                        bus: KLANG_BUS_FOLEY,
                        priority: 0,
                        start_sample: stats.sample_clock + 17,
                        ..play(KLANG_SOURCE_CLIP, clip)
                    },
                    None,
                )
                .unwrap();
            e.render(&mut out).unwrap();
            e.update().unwrap();
            assert_eq!(e.state(beat).unwrap().state, KLANG_VOICE_STATE_REAL);
            let events = e.poll(&mut events).unwrap();
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event.kind == KLANG_EVENT_VOICE_STARTED
                        && event.voice == beat
                        && event.sample_time == stats.sample_clock + 17)
                    .count(),
                1
            );
            for _ in 0..20 {
                e.render(&mut out).unwrap();
                e.update().unwrap();
            }
        }
    }
}

#[test]
fn a_priority_steal_fades_over_eight_ms() {
    let e = Engine::new(|c| c.tier = KLANG_TIER_HANDHELD_LITE).unwrap();
    let clip = e.clip(clip_desc(1, 4800), &[0.02; 4800]).unwrap();
    for _ in 0..31 {
        e.play(
            &KlangVoiceCommand {
                pan: 1.0,
                priority: 245,
                gain: 0.25,
                ..looping(clip)
            },
            None,
        )
        .unwrap();
    }
    let victim = e
        .play(
            &KlangVoiceCommand {
                pan: -1.0,
                priority: 8,
                ..looping(clip)
            },
            None,
        )
        .unwrap();
    e.render(&mut [0.; 4096]).unwrap();
    let newcomer = e
        .play(
            &KlangVoiceCommand {
                pan: 1.0,
                priority: 200,
                ..looping(clip)
            },
            None,
        )
        .unwrap();
    let mut out = [0.; 4096];
    e.render(&mut out).unwrap();
    e.update().unwrap();
    assert_eq!(e.state(victim).unwrap().state, KLANG_VOICE_STATE_VIRTUAL);
    assert_eq!(e.state(newcomer).unwrap().state, KLANG_VOICE_STATE_REAL);
    let latency = e.info().unwrap().latency_frames as usize;
    let left: Vec<_> = out
        .as_chunks::<2>()
        .0
        .iter()
        .skip(latency)
        .map(|x| x[0])
        .collect();
    assert!(left[0] > 0.019 && left[350] > 0.001 && left[384].abs() < 1e-5);
    // Compare every sample to the equal-power envelope. An extreme pan
    // multiplies the mono level by sqrt(2) for unity gain at the center.
    for (i, sample) in left.iter().enumerate() {
        let fraction = ((i + 1) as f32 / 384.0).min(1.0);
        let expected = 0.02 * 2f32.sqrt() * (0.25 * TAU * fraction).cos();
        assert!(
            (sample - expected).abs() < 1e-6,
            "frame {i}: {sample} vs {expected}"
        );
    }
}

#[test]
fn tier_changes_never_allocate_or_click_with_reverb_and_portals() {
    let e = Engine::new(|_| {}).unwrap();
    let clip = tone(&e, 0.15);
    e.set_soundfield(1, 0, 8).unwrap();
    e.rack(KLANG_BUS_REVERB_SEND, 0, KLANG_DSP_REVERB, |_| {})
        .unwrap();
    e.rack(KLANG_BUS_SFX, 0, KLANG_DSP_REVERB, |p| p.wet = 0.25)
        .unwrap();
    let portal = KlangPortalDesc {
        id: 1,
        room_a: 1,
        room_b: 2,
        center: [0., 0., 8.],
        right: [1., 0., 0.],
        up: [0., 1., 0.],
        half_width_m: 1.,
        half_height_m: 1.,
        openness: 1.,
        loss_db: [10., 20., 30.],
        ..Default::default()
    };
    // SAFETY: every pointer refers to a live single-element input.
    let result = unsafe { klang_ffi::klang_portal_update(e.handle(), &portal, 1) };
    assert_eq!(result, KlangStatus::Ok);
    assert_eq!(
        klang_ffi::klang_listener_set_room(e.handle(), 1),
        KlangStatus::Ok
    );
    let spatial = KlangSpatialParams {
        position: [4., 0., 16.],
        rolloff_factor: 0.,
        ..defaults::spatial()
    };
    let voice = e
        .play(
            &KlangVoiceCommand {
                reverb_send: 0.45,
                lowpass_hz: 4300.,
                ..looping(clip)
            },
            Some(&spatial),
        )
        .unwrap();
    // SAFETY: both pointers refer to live single-element inputs.
    let result = unsafe { klang_ffi::klang_voice_set_room(e.handle(), &voice, &2, 1) };
    assert_eq!(result, KlangStatus::Ok);
    let mut samples = vec![0.; 512 * 750];
    for (n, out) in samples.as_chunks_mut::<512>().0.iter_mut().enumerate() {
        let tier = match n {
            0..=119 | 510..=639 => Full,
            120..=249 | 380..=509 => HandheldLite,
            250..=379 => UltraCompact,
            _ => [Full, UltraCompact, HandheldLite][n / 3 % 3],
        };
        e.set_tier(tier).unwrap();
        let openness = 0.5 + 0.5 * (TAU * n as f32 / 140.).cos();
        // SAFETY: both pointers refer to live single-element inputs.
        let status = unsafe { klang_ffi::klang_portal_set_openness(e.handle(), &1, &openness, 1) };
        assert_eq!(status, KlangStatus::Ok);
        e.update().unwrap();
        let before = heap_operations();
        e.render(out).unwrap();
        assert_eq!(heap_operations(), before, "render {n}");
    }
    e.update().unwrap();
    let telemetry = e.telemetry().unwrap();
    assert_eq!(telemetry.sample_clock, 192_000);
    assert_eq!(telemetry.sanitized_samples, 0);
    assert_eq!(telemetry.pcm_underruns, 0);
    assert_eq!(telemetry.telemetry_dropped, 0);
    let report = AudioReport::measure(&samples, RATE);
    println!(
        "Live transitions {report:?}, latency {} frames, heap ops 0",
        e.info().unwrap().latency_frames
    );
    assert_eq!(report.non_finite, 0);
    assert!(report.true_peak_db <= -0.3 && report.rms_db > -48.);
    assert!(report.max_step < 0.012, "{report:?}");
    for slice in samples.as_chunks::<{ 512 * 50 }>().0 {
        assert!(slice.iter().any(|v| v.abs() > 0.0001), "lost signal");
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/tiers");
    std::fs::create_dir_all(&dir).unwrap();
    write_wav(
        std::fs::File::create(dir.join("transitions.wav")).unwrap(),
        &samples,
        2,
        RATE,
    )
    .unwrap();
}

#[test]
fn compact_is_dry_and_an_old_tail_never_returns() {
    let e = Engine::new(|_| {}).unwrap();
    e.rack(KLANG_BUS_REVERB_SEND, 0, KLANG_DSP_REVERB, |_| {})
        .unwrap();
    let clip = tone(&e, 0.15);
    e.play(
        &KlangVoiceCommand {
            reverb_send: 1.,
            ..play(KLANG_SOURCE_CLIP, clip)
        },
        None,
    )
    .unwrap();
    e.render(&mut vec![0.; 2 * 6144]).unwrap();
    e.set_tier(UltraCompact).unwrap();
    let mut out = vec![0.; 2 * 4096];
    e.render(&mut out).unwrap();
    let latency = e.info().unwrap().latency_frames as usize;
    let peak = |s: &[f32]| s.iter().map(|x| x.abs()).fold(0f32, f32::max);
    assert!(peak(&out[2 * (latency + 1200)..2 * (latency + 1600)]) > 0.00001);
    assert!(peak(&out[2 * (latency + 1920)..]) < 1e-7);
    e.set_tier(Full).unwrap();
    e.render(&mut out).unwrap();
    assert!(peak(&out) < 1e-7);
}

#[test]
fn pending_pins_and_rejected_commands_do_not_change_tier() {
    let e = Engine::new(|_| {}).unwrap();
    let clip = tone(&e, 0.003);
    let play = KlangVoiceCommand {
        flags: KLANG_VOICE_FLAG_NEVER_VIRTUAL,
        ..looping(clip)
    };
    for _ in 0..25 {
        e.play(&play, None).unwrap();
    }
    assert_eq!(e.set_tier(UltraCompact), Err(KlangStatus::VoiceLimit));
    e.set_tier(HandheldLite).unwrap();
    for _ in 25..32 {
        e.play(&play, None).unwrap();
    }
    assert_eq!(e.play(&play, None), Err(KlangStatus::VoiceLimit));
    e.render(&mut [0.; 512]).unwrap();
    e.update().unwrap();
    assert_eq!(e.telemetry().unwrap().real_voices, 32);
}

#[test]
fn reversing_a_downgrade_reuses_fading_clips_without_an_extra_peak() {
    let e = Engine::new(|_| {}).unwrap();
    let clip = e.clip(clip_desc(1, 4800), &[0.005; 4800]).unwrap();
    for _ in 0..64 {
        e.play(&looping(clip), None).unwrap();
    }
    e.render(&mut [0.; 2048]).unwrap();
    let mut out = [0.; 512];
    let mut previous = 0.32;
    let before = heap_operations();
    for n in 0..60 {
        let tier = [UltraCompact, Full, HandheldLite, Full][n % 4];
        e.set_tier(tier).unwrap();
        e.render(&mut out).unwrap();
        for [x, _] in out.as_chunks::<2>().0 {
            assert!(*x <= 0.32001 && *x >= 0.11999, "block {n} level {x}");
            assert!((x - previous).abs() < 0.003);
            previous = *x;
        }
    }
    assert_eq!(heap_operations(), before);
    e.update().unwrap();
    assert_eq!(e.telemetry().unwrap().real_voices, 64);
}

#[test]
fn handheld_preserves_near_voices_and_changes_only_beyond_twelve_metres() {
    let render = |tier, distance| {
        let e = Engine::new(|c| c.tier = tier).unwrap();
        let clip = tone(&e, 0.1);
        e.play(
            &looping(clip),
            Some(&KlangSpatialParams {
                position: [distance, 0., 0.],
                rolloff_factor: 0.,
                ..defaults::spatial()
            }),
        )
        .unwrap();
        let mut out = vec![0.; 4800];
        e.render(&mut out).unwrap();
        out
    };
    assert_eq!(
        render(KLANG_TIER_FULL, 12.),
        render(KLANG_TIER_HANDHELD_LITE, 12.)
    );
    let lite = render(KLANG_TIER_HANDHELD_LITE, 12.01);
    assert_ne!(render(KLANG_TIER_FULL, 12.01), lite);
    assert!(lite.as_chunks::<2>().0.iter().all(|[l, _]| l.abs() < 1e-6));
    assert!(lite.as_chunks::<2>().0.iter().any(|[_, r]| r.abs() > 0.01));
}

/// The left channel carries a full bed of looping voices, while only the
/// contacts reach the right channel. Verify the rendered beats, not just events.
#[test]
fn every_recorded_footfall_reaches_the_output_in_a_full_crowd() {
    let e = Engine::new(|_| {}).unwrap();
    let crowd = tone(&e, 0.0008);
    for _ in 0..64 {
        e.play(
            &KlangVoiceCommand {
                pan: -1.,
                ..looping(crowd)
            },
            None,
        )
        .unwrap();
    }
    let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio");
    let feet = ["foot_wood_01.wav", "foot_concrete_01.wav"].map(|name| {
        let x =
            klang_bake::encode::Audio::wav(&std::fs::read(samples.join(name)).unwrap()).unwrap();
        assert_eq!((x.channels, x.rate), (1, RATE));
        e.clip(clip_desc(1, x.pcm.len()), &x.pcm).unwrap()
    });
    e.render(&mut [0.; 4096]).unwrap();
    e.update().unwrap();
    let mut out = vec![0.; 8 * 96 * 512];
    let mut events = [KlangEvent::default(); 512];
    for (i, beat) in out.as_chunks_mut::<{ 96 * 512 }>().0.iter_mut().enumerate() {
        e.set_tier([Full, HandheldLite, UltraCompact, HandheldLite][i % 4])
            .unwrap();
        let expected = e.telemetry().unwrap().sample_clock + 31;
        let foot = e
            .play(
                &KlangVoiceCommand {
                    bus: KLANG_BUS_FOLEY,
                    priority: 255,
                    start_sample: expected,
                    gain: 0.5,
                    ..play(KLANG_SOURCE_CLIP, feet[i % 2])
                },
                None,
            )
            .unwrap();
        let mut started = 0;
        for block in beat.as_chunks_mut::<512>().0 {
            let before = heap_operations();
            e.render(block).unwrap();
            assert_eq!(heap_operations(), before);
            e.update().unwrap();
            for event in e.poll(&mut events).unwrap() {
                if event.voice == foot && event.kind == KLANG_EVENT_VOICE_STARTED {
                    assert_eq!(event.sample_time, expected);
                    started += 1;
                }
            }
        }
        assert_eq!(started, 1);
        assert!(
            beat.as_chunks::<2>()
                .0
                .iter()
                .any(|[_, right]| right.abs() > 0.005),
            "missing footfall {i}"
        );
    }
    let stats = e.telemetry().unwrap();
    assert_eq!(
        (
            stats.telemetry_dropped,
            stats.pcm_underruns,
            stats.sanitized_samples
        ),
        (0, 0, 0)
    );
    let report = AudioReport::measure(&out, RATE);
    assert!(report.non_finite == 0 && report.true_peak_db <= -0.3);
    println!("8/8 footfalls {report:?}");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/tiers");
    std::fs::create_dir_all(&dir).unwrap();
    write_wav(
        std::fs::File::create(dir.join("footfalls.wav")).unwrap(),
        &out,
        2,
        RATE,
    )
    .unwrap();
}
