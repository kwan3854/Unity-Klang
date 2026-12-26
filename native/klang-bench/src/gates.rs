//! The native gates N1 to N6 of `SPEC_03` section 9, and the music and memory gates of `SPEC_01`
//! section 9. All of them go through the C ABI. Run them with
//! `cargo test --release -p klang-bench -- --nocapture --test-threads=1` to see the figures.

use crate::engine::{Engine, clip_desc, order, param, play, track_desc};
use crate::scene::{FRAME, Options, Scene, timed};
use crate::{AudioReport, CountingAllocator, heap_operations};
use klang_core::abi::*;
use klang_core::rt::Rng;
use klang_ffi::*;
use std::f64::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// The process has eight engine slots and one stopwatch, so tests take turns.
pub fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    klang_shutdown();
    turn
}

/// Full length in release builds, a tenth of it otherwise.
pub fn scaled(count: usize) -> usize {
    if cfg!(debug_assertions) {
        count / 10
    } else {
        count
    }
}

/// Bit equality with a short message.
#[track_caller]
fn same(a: &[f32], b: &[f32], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    let differs = |(x, y): (&f32, &f32)| x.to_bits() != y.to_bits();
    let first = a.iter().zip(b).position(differs);
    assert_eq!(first, None, "{what}: first difference");
}

pub fn sine(hz: f64, amplitude: f64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| (amplitude * (TAU * hz * i as f64 / 48_000.0).sin()) as f32)
        .collect()
}

// ---- N1 ----------------------------------------------------------------------------------------

#[test]
fn n1_render_never_allocates_with_everything_running() {
    let _turn = turn();
    let mut scene = Scene::new(Options::EVERYTHING).unwrap();
    let mut block = [0f32; 512];
    let (mut on_audio, mut on_control, mut least_real, mut energy) = (0, 0, u32::MAX, 0f64);
    let mut freeing = 0;
    let mut visitor = 0;
    for callback in 0..10_000 {
        if callback % 3 == 0 {
            let before = heap_operations();
            scene.step(FRAME).unwrap();
            // `klang_engine_update` frees what has been destroyed, which here is a clip.
            match callback % 200 {
                130..150 => freeing += heap_operations() - before,
                _ => on_control += heap_operations() - before,
            }
        }
        // A clip comes, plays and goes, so blocks change hands with the audio thread too.
        if callback % 200 == 100 {
            let pcm = vec![0.1; 48_000];
            visitor = scene.engine.clip(clip_desc(1, 0), &pcm).unwrap();
            let guest = KlangVoiceCommand {
                flags: KLANG_VOICE_FLAG_NEVER_VIRTUAL,
                priority: 255,
                ..play(KLANG_SOURCE_CLIP, visitor)
            };
            scene.engine.play(&guest, None).ok();
        } else if callback % 200 == 130 {
            assert_eq!(
                klang_clip_destroy(scene.engine.handle(), visitor),
                KlangStatus::Ok
            );
        }
        let before = heap_operations();
        scene.engine.render(&mut block).unwrap();
        on_audio += heap_operations() - before;
        energy += block.iter().map(|x| f64::from(x * x)).sum::<f64>();
        if callback > 100 && callback % 100 == 0 {
            least_real = least_real.min(scene.engine.telemetry().unwrap().real_voices);
        }
    }
    let telemetry = scene.engine.telemetry().unwrap();
    println!("N1: {on_audio} heap operations in 10,000 callbacks, {on_control} in game frames,");
    println!("    {freeing} to free 50 clips in klang_engine_update");
    println!("    events by kind {:?}", scene.seen);
    println!("    {telemetry:?}");
    assert_eq!((on_audio, on_control), (0, 0));
    assert!(energy > 1.0, "the scene is audible");
    assert!(least_real >= 60, "{least_real} real voices");
    assert!(telemetry.voices_stolen > 1_000);
    assert_eq!(telemetry.sanitized_samples, 0);
    // Everything that can happen did.
    for kind in [
        KLANG_EVENT_VOICE_STARTED,
        KLANG_EVENT_VOICE_ENDED,
        KLANG_EVENT_VOICE_VIRTUALIZED,
        KLANG_EVENT_VOICE_REALIZED,
        KLANG_EVENT_CLIP_RELEASED,
        KLANG_EVENT_MUSIC_SUBDIVISION,
        KLANG_EVENT_MUSIC_BEAT,
        KLANG_EVENT_MUSIC_BAR,
        KLANG_EVENT_MUSIC_TRANSITION,
        KLANG_EVENT_MUSIC_MARKER,
    ] {
        assert!(scene.seen[kind as usize] > 0, "event {kind} never came");
    }
}

/// The same with an audio thread that waits for nobody, as in a game. Worth running with the thread
/// sanitizer.
#[test]
fn n1_audio_thread_never_allocates_beside_a_busy_control_thread() {
    let _turn = turn();
    let mut scene = Scene::new(Options::EVERYTHING).unwrap();
    let handle = scene.engine.handle();
    let (done, blocks) = (AtomicBool::new(false), AtomicUsize::new(0));
    std::thread::scope(|scope| {
        let audio = scope.spawn(|| {
            let mut block = [0f32; 512];
            let mut worst = 0f32;
            let before = heap_operations();
            while !done.load(Ordering::Relaxed) {
                assert!(render_by_handle(handle, &mut block, 256, 2));
                worst = block.iter().fold(worst, |worst, x| worst.max(x.abs()));
                assert!(block.iter().all(|x| x.is_finite()));
                blocks.fetch_add(1, Ordering::Relaxed);
            }
            (worst, heap_operations() - before)
        });
        let mut frame = 0;
        while !audio.is_finished() && blocks.load(Ordering::Relaxed) < scaled(3_000) {
            scene.step(FRAME).unwrap();
            if frame % 50 == 0 {
                let clip = scene.engine.clip(clip_desc(1, 0), &[0.1; 4_800]).unwrap();
                scene.engine.play(&play(KLANG_SOURCE_CLIP, clip), None).ok();
                klang_clip_destroy(handle, clip);
            }
            frame += 1;
            // Leaves room in the command ring, which a game does by waiting for the next frame.
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
        done.store(true, Ordering::Relaxed);
        let (worst, operations) = audio.join().unwrap();
        let blocks = blocks.load(Ordering::Relaxed);
        println!("N1: {operations} heap operations in {blocks} callbacks on their own thread");
        assert_eq!(operations, 0);
        assert!(
            blocks > 100 && worst > 0.01 && worst <= 0.967,
            "{blocks} {worst}"
        );
    });
}

// ---- N2 ----------------------------------------------------------------------------------------

/// Other programs can only add time, never remove any. So the time on the processor has to meet the
/// limit in every run, and the time by the clock in one run out of three.
#[test]
fn n2_block_time() {
    let _turn = turn();
    const LIMIT: f64 = 800.0;
    let mut scene = Scene::new(Options::SPEED).unwrap();
    timed(&mut scene, 1_000).unwrap();
    let met = (1..=3).any(|run| {
        let times = timed(&mut scene, scaled(20_000)).unwrap();
        println!("N2, run {run}: by the clock {:.1?} us", times.clock);
        if let Some(processor) = times.processor {
            println!("           on the processor {processor:.1?} us");
            let p99 = processor.p99;
            assert!(p99 < LIMIT || cfg!(debug_assertions), "p99 {p99} us");
        }
        times.clock.p99 < LIMIT || cfg!(debug_assertions)
    });
    let telemetry = scene.engine.telemetry().unwrap();
    assert_eq!(telemetry.real_voices, 64);
    assert_eq!(telemetry.real_voices + telemetry.virtual_voices, 512);
    assert!(
        met,
        "p99 above {LIMIT} us in every run; is the machine busy?"
    );
}

// ---- N3 ----------------------------------------------------------------------------------------

#[test]
fn n3_output_is_identical_for_every_block_size() {
    let _turn = turn();
    const SPAN: usize = 4_096;
    // 10 s, long enough for snapshots, transitions and acoustic changes to begin and end.
    let spans = scaled(1_180);
    let render = |size: usize| {
        let mut scene = Scene::new(Options::EVERYTHING).unwrap();
        let mut audio = vec![0f32; 2 * SPAN * spans];
        for span in audio.chunks_mut(2 * SPAN) {
            scene.step(SPAN).unwrap();
            for block in span.chunks_mut(2 * size) {
                scene.engine.render(block).unwrap();
            }
        }
        audio
    };
    let sizes = [1, 64, 255, 256, 1_024, 4_096];
    let renders: Vec<Vec<f32>> = std::thread::scope(|scope| {
        let threads = sizes.map(|size| scope.spawn(move || render(size)));
        threads.map(|thread| thread.join().unwrap()).into()
    });
    let report = AudioReport::measure(&renders[0], 48_000);
    println!("N3: {} frames, {report:?}", SPAN * spans);
    assert!(report.rms_db > -40.0 && report.non_finite == 0);
    for (size, audio) in sizes.iter().zip(&renders) {
        same(audio, &renders[0], &format!("blocks of {size}"));
    }
}

// ---- N5 ----------------------------------------------------------------------------------------

/// Highest value between the samples: 32 phases of a 96-tap windowed sinc, independent of the
/// detector inside the limiter.
fn true_peak(x: &[f32]) -> f32 {
    const HALF: usize = 48;
    let kernels: Vec<[f32; 2 * HALF]> = (0..32)
        .map(|phase| {
            core::array::from_fn(|tap| {
                let t = tap as f64 - (HALF as f64 - 1.0) - f64::from(phase) / 32.0;
                let window = 0.5 + 0.5 * (TAU / 2.0 * t / HALF as f64).cos();
                let sinc = if t == 0.0 {
                    1.0
                } else {
                    (TAU / 2.0 * t).sin() / (TAU / 2.0 * t)
                };
                (sinc * window) as f32
            })
        })
        .collect();
    x.windows(2 * HALF)
        // Peaks are near large samples.
        .filter(|w| w[HALF - 1].abs().max(w[HALF].abs()) > 0.5)
        .flat_map(|w| {
            kernels
                .iter()
                .map(move |k| k.iter().zip(w).map(|(a, b)| a * b).sum::<f32>().abs())
        })
        .fold(0.0, f32::max)
}

#[test]
fn n5_true_peak_stays_under_the_ceiling() {
    let _turn = turn();
    let mut rng = Rng::new(9);
    let square = |period: usize| -> Vec<f32> {
        (0..48_000)
            .map(|i| if i % period < period / 2 { 1.0 } else { -1.0 })
            .collect()
    };
    let signals: Vec<(&str, Vec<f32>)> = vec![
        // Samples at 0.707, peaks at 1 between them.
        ("fs/4 at 45 degrees", {
            (0..48_000)
                .map(|i| (TAU * (0.25 * f64::from(i) + 0.125)).sin() as f32 * 1.4)
                .map(|x| x.clamp(-1.0, 1.0))
                .collect()
        }),
        ("1 kHz sine", sine(1_000.0, 1.0, 48_000)),
        ("50 Hz sine", sine(50.0, 1.0, 48_000)),
        ("19 kHz sine", sine(19_000.0, 1.0, 48_000)),
        ("square", square(96)),
        ("high square", square(6)),
        ("white noise", (0..48_000).map(|_| rng.bipolar()).collect()),
        ("impulses", {
            (0..48_000)
                .map(|i| if i % 4_801 == 0 { 1.0 } else { 0.0 })
                .collect()
        }),
        ("bursts", {
            let tone = sine(3_000.0, 1.0, 48_000);
            let on = |i: usize| i % 9_600 < 2_400;
            tone.iter()
                .enumerate()
                .map(|(i, x)| if on(i) { *x } else { 0.0 })
                .collect()
        }),
    ];
    for (name, pcm) in &signals {
        let engine = Engine::new(|_| {}).unwrap();
        let clip = engine.clip(clip_desc(1, 0), pcm).unwrap();
        for _ in 0..64 {
            let loud = KlangVoiceCommand {
                gain: 4.0,
                loop_count: -1,
                ..play(KLANG_SOURCE_CLIP, clip)
            };
            engine.play(&loud, None).unwrap();
        }
        let mut audio = vec![0f32; 2 * 48_000];
        for block in audio.chunks_mut(512) {
            engine.render(block).unwrap();
        }
        let left: Vec<f32> = audio.chunks(2).map(|frame| frame[0]).collect();
        let (independent, report) = (true_peak(&left), AudioReport::measure(&audio, 48_000));
        let db = 20.0 * independent.log10();
        println!(
            "N5: {name}: {db:.3} dBTP (32x), {:.3} dBTP (meter), {:.1} LUFS",
            report.true_peak_db, report.integrated_lufs
        );
        assert_eq!(report.non_finite, 0);
        assert!(db <= -0.3, "{name}: {db} dBTP");
        assert!(report.true_peak_db <= -0.3 + 1e-3, "{name}");
        assert!(report.sample_peak_db <= -0.3, "{name}");
        // Limited, not muted.
        assert!(db > -6.0, "{name}: {db} dBTP");
    }
}

#[test]
fn n5_the_whole_scene_stays_under_the_ceiling() {
    let _turn = turn();
    for gain in [0.25, 4.0] {
        let mut scene = Scene::new(Options {
            gain,
            ..Options::EVERYTHING
        })
        .unwrap();
        let mut audio = vec![0f32; 2 * FRAME * scaled(620)];
        for block in audio.chunks_mut(2 * FRAME) {
            scene.step(FRAME).unwrap();
            scene.engine.render(block).unwrap();
        }
        let left: Vec<f32> = audio.chunks(2).map(|frame| frame[0]).collect();
        let db = 20.0 * true_peak(&left).log10();
        let report = AudioReport::measure(&audio, 48_000);
        println!("N5: scene at gain {gain}: {db:.3} dBTP (32x), {report:?}");
        assert!(db <= -0.3 && report.true_peak_db <= -0.3 + 1e-3);
        assert_eq!(report.non_finite, 0);
    }
}

// ---- N6 ----------------------------------------------------------------------------------------

fn max_step(x: &[f32]) -> f32 {
    x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
}

#[test]
fn n6_no_edit_clicks() {
    // Engine, clip, voice, and how far into the clip the wave is where it is cut.
    type Edit = fn(&Engine, KlangClipId, KlangVoiceId, u64);
    let _turn = turn();
    // Name, gain of the EQ band on the tone beforehand, edit.
    let edits: [(&str, f32, Edit); 14] = [
        ("start", 0.0, |engine, clip, _, offset| {
            // In the middle of a block.
            let command = KlangVoiceCommand {
                source_offset_frames: offset,
                start_sample: 20_011,
                ..play(KLANG_SOURCE_CLIP, clip)
            };
            engine.play(&command, None).unwrap();
        }),
        ("stop", 0.0, |engine, _, voice, _| {
            let stop = KlangVoiceCommand {
                fade_out_ms: 0.0,
                stop_sample: 20_012,
                ..order(KLANG_VOICE_CMD_STOP, voice)
            };
            engine.submit(&mut [stop]);
        }),
        ("stop all", 0.0, |engine, _, _, _| {
            klang_engine_stop_all(engine.handle(), 0.0);
        }),
        ("steal", 0.0, |engine, clip, _, _| {
            for _ in 0..64 {
                let silent = KlangVoiceCommand {
                    flags: KLANG_VOICE_FLAG_NEVER_VIRTUAL,
                    gain: 0.0,
                    ..play(KLANG_SOURCE_CLIP, clip)
                };
                engine.play(&silent, None).unwrap();
            }
        }),
        ("pause", 0.0, |engine, _, voice, _| {
            engine.submit(&mut [order(KLANG_VOICE_CMD_PAUSE, voice)]);
        }),
        ("seek", 0.0, |engine, _, voice, _| {
            let seek = KlangVoiceCommand {
                source_offset_frames: 60_007,
                ..order(KLANG_VOICE_CMD_SEEK, voice)
            };
            engine.submit(&mut [seek]);
        }),
        ("voice gain jump", 0.0, |engine, _, voice, _| {
            let gain = KlangVoiceCommand {
                param_mask: KLANG_VOICE_PARAM_GAIN,
                gain: 0.0,
                ramp_ms: 0.0,
                ..order(KLANG_VOICE_CMD_SET_PARAMS, voice)
            };
            engine.submit(&mut [gain]);
        }),
        ("RTPC jump on a bus gain", 0.0, |engine, _, _, _| {
            let value = [KlangParamValue {
                param: param(KLANG_TARGET_BUS, KLANG_BUS_SFX, 0, KLANG_BUS_P_GAIN),
                value: 0.0,
            }];
            engine.set_params(&value, 0.0).unwrap();
        }),
        ("RTPC jump on an EQ gain", 0.0, |engine, _, _, _| {
            let value = [KlangParamValue {
                param: param(KLANG_TARGET_DSP, KLANG_BUS_SFX, 0, 5),
                value: -24.0,
            }];
            engine.set_params(&value, 0.0).unwrap();
        }),
        ("RTPC jump on an EQ frequency", -12.0, |engine, _, _, _| {
            let value = [KlangParamValue {
                param: param(KLANG_TARGET_DSP, KLANG_BUS_SFX, 0, 4),
                value: 5_000.0,
            }];
            engine.set_params(&value, 0.0).unwrap();
        }),
        ("snapshot in no time", 0.0, |engine, _, _, _| {
            engine.apply_snapshot(0, 1.0, 0.0).unwrap();
        }),
        ("snapshot in 100 ms", 0.0, |engine, _, _, _| {
            engine.apply_snapshot(0, 1.0, 100.0).unwrap();
        }),
        ("bypass", -12.0, |engine, _, _, _| {
            engine
                .rack(KLANG_BUS_SFX, 0, KLANG_DSP_EQ4, |eq| {
                    eq.flags = KLANG_DSP_FLAG_BYPASS;
                })
                .unwrap();
        }),
        ("mute", 0.0, |engine, _, _, _| {
            let mute = KlangBusParams {
                gain: 1.0,
                width: 1.0,
                flags: KLANG_BUS_FLAG_MUTE,
                ..Default::default()
            };
            engine.set_bus(KLANG_BUS_SFX, &mute).unwrap();
        }),
    ];
    // (frequency, amplitude, limit over the steady step)
    for (hz, amplitude, limit) in [(1_000.0, 10f64.powf(-12.0 / 20.0), 1.5), (100.0, 0.5, 2.0)] {
        let pcm = sine(hz, amplitude, 96_000);
        let steady = max_step(&pcm);
        let period = (48_000.0 / hz) as u64;
        for (name, gain, edit) in &edits {
            let mut worst = 0f32;
            for eighth in 0..8 {
                worst = worst.max(edited(
                    &pcm,
                    (hz as f32, *gain),
                    name,
                    *edit,
                    eighth * period / 8,
                ));
            }
            println!(
                "N6: {hz} Hz, {name}: step {worst:.4}, {:.2} x the steady {steady:.4}",
                worst / steady
            );
            assert!(worst <= limit * steady, "{hz} Hz, {name}");
        }
    }

    /// Largest step of a sine that is edited in full swing. `band` is an EQ peak on it.
    fn edited(pcm: &[f32], band: (f32, f32), name: &str, edit: Edit, offset: u64) -> f32 {
        {
            let engine = Engine::new(|_| {}).unwrap();
            let clip = engine.clip(clip_desc(1, 0), pcm).unwrap();
            // A peak on the tone itself, so that every change to it matters.
            engine
                .rack(KLANG_BUS_SFX, 0, KLANG_DSP_EQ4, |eq| {
                    (eq.p[4], eq.p[5]) = band;
                })
                .unwrap();
            let gain = KlangParamValue {
                param: param(KLANG_TARGET_BUS, KLANG_BUS_SFX, 0, KLANG_BUS_P_GAIN),
                value: 0.1,
            };
            engine.define_snapshot(0, &[gain]).unwrap();
            let voice = if name == "start" {
                0
            } else {
                let command = KlangVoiceCommand {
                    source_offset_frames: offset,
                    ..play(KLANG_SOURCE_CLIP, clip)
                };
                engine.play(&command, None).unwrap()
            };
            let mut audio = vec![0f32; 2 * 48_000];
            let (before, after) = audio.split_at_mut(2 * 18_176);
            for block in before.chunks_mut(512) {
                engine.render(block).unwrap();
            }
            edit(&engine, clip, voice, offset);
            for (index, block) in after.chunks_mut(512).enumerate() {
                if name == "pause" && index == 30 {
                    engine.submit(&mut [order(KLANG_VOICE_CMD_RESUME, voice)]);
                }
                engine.render(block).unwrap();
            }
            let left: Vec<f32> = audio.chunks(2).map(|frame| frame[0]).collect();
            // The edit really happened.
            let rms = |x: &[f32]| (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt();
            let (old, new) = (rms(&left[8_000..18_000]), rms(&left[22_000..25_000]));
            assert!(
                (old - new).abs() > 0.01 * old || name == "seek",
                "{name} did nothing: {old} {new}"
            );
            // Without the start of the voice that is edited.
            max_step(&left[16_000..])
        }
    }
}

// ---- Music and memory --------------------------------------------------------------------------

/// SPEC_01 9.4: events and stem starts on the exact sample for an hour, stems bit-aligned.
#[test]
fn music_stays_on_the_sample_for_an_hour() {
    let _turn = turn();
    const RATE: u64 = 48_000;
    // 137 bpm, so a beat is 21,021.897... samples, looped every 8 beats rounded to a frame.
    let bpm = 137.0;
    let beat = 60.0 * RATE as f64 / bpm;
    let loop_end = (8.0 * beat).round() as usize;
    let engine = Engine::new(|_| {}).unwrap();
    let mut rng = Rng::new(3);
    let noise: Vec<f32> = (0..loop_end).map(|_| 0.4 * rng.bipolar()).collect();
    let inverse: Vec<f32> = noise.iter().map(|x| -x).collect();
    let mut clicks = vec![0.0; loop_end];
    clicks[0] = 0.5;
    clicks[70_001] = 0.25;
    let clips = [&noise, &inverse, &clicks].map(|pcm| engine.clip(clip_desc(1, 0), pcm).unwrap());
    let desc = KlangMusicTrackDesc {
        loop_end_frame: loop_end as u64,
        subdivisions: 1,
        ..track_desc(&clips, bpm)
    };
    let track = engine.track(&desc, &[]).unwrap();
    engine
        .transition(&KlangMusicTransition {
            track,
            ..Default::default()
        })
        .unwrap();
    let latency = u64::from(engine.info().unwrap().latency_frames);
    let hour = scaled(3_600 * RATE as usize);
    let mut block = vec![0f32; 2 * 4_800];
    let mut events = vec![KlangEvent::default(); 256];
    let (mut heard, mut beats, mut wrong) = (Vec::new(), Vec::new(), 0u64);
    for first in (0..hour).step_by(4_800) {
        engine.render(&mut block).unwrap();
        for (offset, frame) in block.as_chunks::<2>().0.iter().enumerate() {
            if frame[0] != 0.0 {
                heard.push(((first + offset) as u64 - latency, frame[0]));
            }
        }
        engine.update().unwrap();
        for event in engine.poll(&mut events).unwrap() {
            // The first beat of a bar is reported as the bar.
            if matches!(event.kind, KLANG_EVENT_MUSIC_BEAT | KLANG_EVENT_MUSIC_BAR) {
                beats.push(event.sample_time);
            }
        }
    }
    // Two stems cancel for an hour, so all that is left are the clicks of the third.
    let start = heard[0].0;
    let passes = heard.len() / 2;
    for (pass, pair) in heard.as_chunks::<2>().0.iter().enumerate() {
        let at = start + (pass * loop_end) as u64;
        wrong += u64::from(pair[0] != (at, 0.5) || pair[1] != (at + 70_001, 0.25));
    }
    println!(
        "Music: {passes} passes in {} s, {wrong} off, {} beats",
        hour / RATE as usize,
        beats.len()
    );
    assert_eq!(wrong, 0);
    assert!(passes >= hour / loop_end - 1);
    // Every beat is the frame nearest to its true time within its pass.
    for (index, sample) in beats.iter().enumerate() {
        let (pass, within) = (index / 8, index % 8);
        let expected = start + (pass * loop_end) as u64 + (within as f64 * beat).round() as u64;
        assert_eq!(*sample, expected, "beat {index}");
    }
}

/// SPEC_01 9.2: under 12 MiB with per-voice state.
#[test]
fn memory_is_within_budget() {
    let _turn = turn();
    for real in [64, 128] {
        let engine = Engine::new(|config| config.max_real_voices = real).unwrap();
        let bytes = engine.info().unwrap().memory_bytes;
        println!(
            "Memory with {real} real voices: {:.2} MiB",
            bytes as f64 / 1_048_576.0
        );
        assert!(bytes < 12 << 20 || real > 64);
    }
}
