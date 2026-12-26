//! Prints the figures of gate N2 and, with `--wav DIR`, renders scenes for listening.
//!
//! ```sh
//! cargo run --release -p klang-bench -- --wav /tmp/klang
//! ```

mod foley;

use klang_bench::engine::{Engine, Outcome, clip_desc, param, play, track_desc};
use klang_bench::scene::{FRAME, Options, Scene, timed};
use klang_bench::{AudioReport, write_wav};
use klang_core::abi::*;
use klang_core::defaults;
use klang_core::rt::Rng;
use std::f32::consts::TAU;
use std::io::BufWriter;
use std::path::Path;
use std::process::{Command, ExitCode};

const RATE: usize = 48_000;
const BLOCKS: usize = 20_000;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let result = match args.next().as_deref() {
        None => speed(),
        Some("--wav") => match args.next() {
            Some(directory) => listen(Path::new(&directory)),
            None => Err("--wav needs a directory".into()),
        },
        Some(other) => Err(format!("unknown option {other}; try --wav DIR").into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

type Done = Result<(), Box<dyn std::error::Error>>;

fn named(status: KlangStatus) -> String {
    format!("the engine answered {status:?}")
}

fn cpu() -> String {
    Command::new("sysctl")
        .args(["-n", "machdep.cpu.brand_string"])
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| std::env::consts::ARCH.to_owned())
}

/// Block times of three scenes.
fn speed() -> Done {
    println!(
        "{}, one core, 256 frames at 48 kHz (5,333 us), {BLOCKS} blocks",
        cpu()
    );
    println!("| Scene | p50 us | p95 us | p99 us | max us | p99 load | p99 us on the processor |");
    println!("|---|---|---|---|---|---|---|");
    let more = Options {
        real: 128,
        ..Options::SPEED
    };
    for (name, options) in [
        (
            "512 voices, 64 real, 8 EQs, reverb, master (gate N2)",
            Options::SPEED,
        ),
        (
            "the same with every effect, synth, stream and music",
            Options::EVERYTHING,
        ),
        ("512 voices, 128 real, 8 EQs, reverb, master", more),
    ] {
        let mut scene = Scene::new(options).map_err(named)?;
        timed(&mut scene, 1_000).map_err(named)?;
        let times = timed(&mut scene, BLOCKS).map_err(named)?;
        let (clock, processor) = (times.clock, times.processor);
        println!(
            "| {name} | {:.0} | {:.0} | {:.0} | {:.0} | {:.1} % | {} |",
            clock.p50,
            clock.p95,
            clock.p99,
            clock.max,
            100.0 * clock.p99 / 5_333.3,
            processor.map_or("unknown".into(), |times| format!("{:.0}", times.p99))
        );
    }
    let info = Engine::new(|_| {}).and_then(|engine| engine.info());
    let bytes = info.map_err(named)?.memory_bytes;
    println!(
        "Memory of a default engine: {:.2} MiB",
        bytes as f64 / 1_048_576.0
    );
    Ok(())
}

/// A tour of the engine as WAV files.
fn listen(directory: &Path) -> Done {
    type Demo = fn() -> Outcome<Vec<f32>>;
    let demos: [(&str, Demo); 8] = [
        ("1_everything_at_once", everything),
        ("2_music_transitions", music),
        ("3_room_grows", room),
        ("4_around_the_head", around),
        ("5_effects_one_by_one", effects),
        ("6_struck_bodies", bodies),
        ("7_rubbed_blown_and_spoken", foley::continuous),
        ("8_through_the_house", foley::rooms),
    ];
    std::fs::create_dir_all(directory)?;
    println!("| File | s | LUFS | true peak dB | largest step | NaN |");
    println!("|---|---|---|---|---|---|");
    for (name, demo) in demos {
        let audio = demo().map_err(named)?;
        let path = directory.join(name).with_extension("wav");
        let file = BufWriter::new(std::fs::File::create(&path)?);
        write_wav(file, &audio, 2, RATE as u32)?;
        let report = AudioReport::measure(&audio, RATE as u32);
        println!(
            "| {name}.wav | {:.0} | {:.1} | {:.2} | {:.3} | {} |",
            report.frames as f32 / RATE as f32,
            report.integrated_lufs,
            report.true_peak_db,
            report.max_step,
            report.non_finite
        );
    }
    Ok(())
}

/// Renders `seconds`, with `edit` called before every game frame with its time.
fn render(
    engine: &Engine,
    seconds: usize,
    mut edit: impl FnMut(f32) -> Outcome,
) -> Outcome<Vec<f32>> {
    let mut audio = vec![0.0; 2 * RATE * seconds];
    for (index, block) in audio.chunks_mut(2 * FRAME).enumerate() {
        edit((index * FRAME) as f32 / RATE as f32)?;
        engine.render(block)?;
        engine.update()?;
    }
    Ok(audio)
}

/// True once, in the game frame that contains `time`.
fn at(now: f32, time: f32) -> bool {
    now <= time && time < now + FRAME as f32 / RATE as f32
}

fn everything() -> Outcome<Vec<f32>> {
    let mut scene = Scene::new(Options {
        voices: 160,
        gain: 0.12,
        ..Options::EVERYTHING
    })?;
    let mut audio = vec![0.0; 2 * RATE * 25];
    for block in audio.chunks_mut(2 * FRAME) {
        scene.step(FRAME)?;
        scene.engine.render(block)?;
    }
    Ok(audio)
}

/// A plucked note with a few harmonics, `length` frames.
fn note(hz: f32, length: usize) -> impl Iterator<Item = f32> {
    (0..length).map(move |i| {
        let t = i as f32 / RATE as f32;
        let attack = (i as f32 / 96.0).min(1.0);
        let body: f32 = (1..=6)
            .map(|k| (TAU * hz * k as f32 * t).sin() * (-t * 3.0 * k as f32).exp() / k as f32)
            .sum();
        let out = ((length - i) as f32 / 240.0).min(1.0);
        0.4 * body * attack * out
    })
}

fn sequence(notes: &[f32], length: usize) -> Vec<f32> {
    notes.iter().flat_map(|hz| note(*hz, length)).collect()
}

/// Calm and tense tracks of two bars, changed on the bar and on the beat, with stems and a stinger.
fn music() -> Outcome<Vec<f32>> {
    let engine = Engine::new(|_| {})?;
    let loops = |notes: [&[f32]; 3], beat: usize| -> Outcome<[u64; 3]> {
        let mut clips = [0; 3];
        for (clip, notes) in clips.iter_mut().zip(notes) {
            *clip = engine.clip(
                clip_desc(1, 0),
                &sequence(notes, 8 * beat / notes.len().max(1)),
            )?;
        }
        Ok(clips)
    };
    let calm = loops(
        [
            &[110.0, 82.4],
            &[220.0, 261.6, 329.6, 261.6, 164.8, 246.9, 329.6, 246.9],
            &[659.3, 523.3, 493.9, 659.3],
        ],
        24_000,
    )?;
    let tense = loops(
        [
            &[73.4, 73.4, 77.8, 73.4],
            &[
                293.7, 311.1, 293.7, 440.0, 293.7, 311.1, 466.2, 440.0, 293.7, 311.1, 293.7, 440.0,
                523.3, 466.2, 440.0, 311.1,
            ],
            &[880.0, 932.3, 880.0, 1_174.7],
        ],
        20_000,
    )?;
    let looped = |clips: &[u64], bpm: f64, beat: u64| KlangMusicTrackDesc {
        loop_end_frame: 8 * beat,
        ..track_desc(clips, bpm)
    };
    let calm = engine.track(&looped(&calm, 120.0, 24_000), &[])?;
    let tense = engine.track(&looped(&tense, 144.0, 20_000), &[])?;
    let stinger = engine.clip(clip_desc(1, 0), &sequence(&[1_318.5], 48_000))?;
    let go = |track, quantize, fade, stinger| {
        engine.transition(&KlangMusicTransition {
            track,
            quantize,
            fade_in_ms: fade,
            fade_out_ms: fade,
            stinger,
            stinger_gain: 0.8,
            ..Default::default()
        })
    };
    engine.set_send(KLANG_BUS_MUSIC, KLANG_BUS_REVERB_SEND, 0.25)?;
    engine.rack(KLANG_BUS_REVERB_SEND, 0, KLANG_DSP_REVERB, |_| {})?;
    engine.set_stem_gain(calm, 2, 0.0, 0)?;
    go(calm, KLANG_QUANTIZE_IMMEDIATE, 0.0, 0)?;
    render(&engine, 24, |now| {
        if at(now, 4.3) {
            engine.set_stem_gain(calm, 2, 1.0, KLANG_QUANTIZE_NEXT_BAR)?;
        }
        if at(now, 8.7) {
            go(tense, KLANG_QUANTIZE_NEXT_BAR, 30.0, stinger)?;
        }
        if at(now, 15.2) {
            go(calm, KLANG_QUANTIZE_NEXT_BEAT, 250.0, 0)?;
        }
        if at(now, 21.0) {
            go(0, KLANG_QUANTIZE_NEXT_BAR, 1_500.0, 0)?;
        }
        Ok(())
    })
}

/// Claps in a room that grows from a cupboard to a cathedral.
fn room() -> Outcome<Vec<f32>> {
    let engine = Engine::new(|_| {})?;
    engine.rack(KLANG_BUS_REVERB_SEND, 0, KLANG_DSP_REVERB, |_| {})?;
    let mut rng = Rng::new(5);
    let clap: Vec<f32> = (0..2_400)
        .map(|i| 0.7 * rng.bipolar() * (-i as f32 / 250.0).exp())
        .collect();
    let clap = engine.clip(clip_desc(1, 0), &clap)?;
    let rooms = [
        (0.3, 0.5, 2.0),
        (0.8, 0.8, 8.0),
        (2.0, 1.2, 20.0),
        (6.0, 2.0, 45.0),
    ];
    let mut next = 0;
    render(&engine, 24, |now| {
        if now < next as f32 * 1.5 {
            return Ok(());
        }
        if let Some((rt60, size, delay)) = rooms.get(next / 4) {
            engine.rack(KLANG_BUS_REVERB_SEND, 0, KLANG_DSP_REVERB, |reverb| {
                reverb.p[KLANG_REVERB_P_RT60_S as usize] = *rt60;
                reverb.p[KLANG_REVERB_P_ROOM_SIZE as usize] = *size;
                reverb.p[KLANG_REVERB_P_PRE_DELAY_MS as usize] = *delay;
            })?;
            let command = KlangVoiceCommand {
                reverb_send: 0.7,
                ..play(KLANG_SOURCE_CLIP, clap)
            };
            engine.play(&command, None)?;
        }
        next += 1;
        Ok(())
    })
}

/// Footstep-like ticks that circle the listener twice, near and then far.
fn around() -> Outcome<Vec<f32>> {
    let engine = Engine::new(|_| {})?;
    engine.rack(KLANG_BUS_REVERB_SEND, 0, KLANG_DSP_REVERB, |_| {})?;
    let mut rng = Rng::new(6);
    let ticks: Vec<f32> = (0..12_000)
        .map(|i| 0.8 * rng.bipolar() * (-i as f32 / 900.0).exp())
        .collect();
    let clip = engine.clip(clip_desc(1, 0), &ticks)?;
    let place = |now: f32| {
        let (sin, cos) = (TAU * now / 8.0).sin_cos();
        let radius = if now < 8.0 { 1.5 } else { 8.0 };
        KlangSpatialParams {
            position: [radius * sin, 0.0, radius * cos],
            ..defaults::spatial()
        }
    };
    let command = KlangVoiceCommand {
        flags: KLANG_VOICE_FLAG_SPATIAL,
        loop_count: -1,
        reverb_send: 0.15,
        ..play(KLANG_SOURCE_CLIP, clip)
    };
    let voice = engine.play(&command, Some(&place(0.0)))?;
    render(&engine, 16, |now| {
        engine.set_spatial(&[voice], &[place(now)])
    })
}

/// The same phrase dry and then through each effect.
fn effects() -> Outcome<Vec<f32>> {
    let engine = Engine::new(|_| {})?;
    let phrase = sequence(
        &[220.0, 277.2, 329.6, 440.0, 329.6, 277.2, 220.0, 164.8],
        12_000,
    );
    let clip = engine.clip(clip_desc(1, 0), &phrase)?;
    let command = KlangVoiceCommand {
        loop_count: -1,
        ..play(KLANG_SOURCE_CLIP, clip)
    };
    engine.play(&command, None)?;
    let kinds = [
        KLANG_DSP_NONE,
        KLANG_DSP_EQ4,
        KLANG_DSP_COMPRESSOR,
        KLANG_DSP_SATURATOR,
        KLANG_DSP_RADIO,
        KLANG_DSP_CHORUS,
        KLANG_DSP_DELAY,
        KLANG_DSP_REVERB,
    ];
    let mut next = 0;
    render(&engine, 32, |now| {
        // Four seconds each.
        if now < next as f32 * 4.0 {
            return Ok(());
        }
        let kind = kinds.get(next).copied().unwrap_or(KLANG_DSP_NONE);
        next += 1;
        engine.rack(KLANG_BUS_SFX, 0, kind, |params| {
            // Their defaults are for a send bus, without the dry signal.
            if matches!(kind, KLANG_DSP_DELAY | KLANG_DSP_REVERB) {
                params.wet = 0.35;
            }
            if kind == KLANG_DSP_EQ4 {
                // A sweepable low-pass instead of the neutral default.
                params.mode = KLANG_EQ_BAND_LOWPASS;
                (params.p[0], params.p[2]) = (4_000.0, 2.0);
            }
        })?;
        if kind == KLANG_DSP_EQ4 {
            let cutoff = KlangParamValue {
                param: param(KLANG_TARGET_DSP, KLANG_BUS_SFX, 0, 0),
                value: 250.0,
            };
            engine.set_params(&[cutoff], 3_500.0)?;
        }
        Ok(())
    })
}

/// Every target material struck soft and hard.
fn bodies() -> Outcome<Vec<f32>> {
    let engine = Engine::new(|_| {})?;
    let mut next = 0u32;
    render(&engine, 16, |now| {
        if now < next as f32 * 0.5 {
            return Ok(());
        }
        let hit = KlangModalTrigger {
            striker_material: KLANG_MATERIAL_WOOD_HARD,
            target_material: next / 2 % KLANG_MATERIAL_COUNT,
            velocity_mps: if next.is_multiple_of(2) { 1.0 } else { 5.0 },
            mass_kg: 0.5,
            hardness: 0.7,
            strike_position: 0.3,
            size_scale: 1.0,
            damping_scale: 1.0,
            brightness: 1.0,
            gain: 1.0,
            seed: next,
            ..Default::default()
        };
        next += 1;
        engine
            .play_modal(&play(KLANG_SOURCE_MODAL, 0), None, &hit)
            .map(drop)
    })
}
