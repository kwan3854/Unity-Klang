//! Files for the listening test of the soundfield (SPEC 04 section 11.3): the same walk around the
//! head with an HRTF per voice and with a field of order 1 and 2, all equally loud.
//!
//! They go to `native/target/n07/`, to be heard on headphones. The numbers printed here are no
//! verdict on how they sound.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use klang_bench::{AudioReport, write_wav};
use klang_core::abi::*;
use klang_core::clip::ClipData;
use klang_core::control::Controller;
use klang_core::defaults;
use klang_core::engine::{self, Renderer};
use klang_spatial::hrtf::fibonacci;
use std::f32::consts::{PI, TAU};
use std::fs;
use std::io::BufWriter;
use std::path::Path;

const RATE: usize = 48_000;
/// Frames between two calls of the host.
const FRAMES: usize = 256;
/// Loudness of every file. The field can be told apart by where things are, not by its level.
const LUFS: f32 = -23.0;

type Vec3 = [f32; 3];

/// How voices reach the ears.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// Every voice has its own HRTF, as in v0.1.
    Own,
    /// All voices go into a field of this order.
    Field(u32),
}

const WAYS: [Way; 3] = [Way::Own, Way::Field(1), Way::Field(2)];

impl Way {
    fn name(self) -> String {
        match self {
            Self::Own => "own-hrtf".to_owned(),
            Self::Field(order) => format!("order-{order}"),
        }
    }
}

struct Stage {
    control: Controller,
    renderer: Renderer,
}

impl Stage {
    fn new(way: Way) -> Self {
        let (control, renderer) = engine::create(&engine::default_config()).unwrap();
        let mut stage = Self { control, renderer };
        if let Way::Field(order) = way {
            stage.soundfield(|config| {
                config.order = order;
                config.direct_voices = 0;
            });
        }
        stage
    }

    fn soundfield(&mut self, edit: impl FnOnce(&mut KlangSoundfieldConfig)) {
        let mut config = defaults::soundfield();
        edit(&mut config);
        let sent = self
            .control
            .feature(|features, desk| features.field.configure(&config, desk));
        sent.unwrap();
    }

    fn play(&mut self, pcm: &[f32], place: Vec3) -> KlangVoiceId {
        let desc = KlangClipDesc {
            struct_size: size_of::<KlangClipDesc>() as u32,
            format: KLANG_FORMAT_F32,
            channels: 1,
            sample_rate: RATE as u32,
            frame_count: pcm.len() as u64,
            ..Default::default()
        };
        // SAFETY: the description says how long the slice is, and it is copied.
        let clip = unsafe { ClipData::build(&desc, pcm.as_ptr().cast()) }.unwrap();
        let clip = self.control.add_clip(Box::new(clip)).unwrap();
        let command = KlangVoiceCommand {
            source: clip,
            loop_count: -1,
            gain: 0.25,
            flags: KLANG_VOICE_FLAG_SPATIAL | KLANG_VOICE_FLAG_NEVER_VIRTUAL,
            ..defaults::voice_command()
        };
        self.control.play(&command, Some(&at(place))).unwrap()
    }

    /// Renders `seconds`; `step` moves things before each callback and gets the time.
    fn render(&mut self, seconds: f32, mut step: impl FnMut(&mut Self, f32)) -> Vec<f32> {
        let blocks = (seconds * RATE as f32) as usize / FRAMES;
        let mut all = vec![0.0; blocks * 2 * FRAMES];
        for (block, out) in all.chunks_mut(2 * FRAMES).enumerate() {
            step(self, (block * FRAMES) as f32 / RATE as f32);
            self.control.update();
            self.renderer.render_interleaved(out, 2);
        }
        all
    }
}

fn at(position: Vec3) -> KlangSpatialParams {
    KlangSpatialParams {
        position,
        air_absorption: 0.0,
        doppler_factor: 0.0,
        ..defaults::spatial()
    }
}

/// A point on a circle around the head, clockwise from in front.
fn around(turn: f32, up: f32, distance: f32) -> Vec3 {
    let (sin, cos) = (turn * TAU).sin_cos();
    [distance * sin, up, distance * cos]
}

// ---- Sounds -------------------------------------------------------------------------------------

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / 8_388_608.0 - 1.0
    }
}

/// Knocks on wood over a soft rustle: attacks for the time between the ears, treble for the level.
fn knocks(seed: u32, per_second: f32, pitch: f32) -> Vec<f32> {
    let mut noise = Noise(seed);
    let period = (RATE as f32 / per_second) as usize;
    let count = RATE.div_ceil(period).max(1) * period;
    let mut soft = 0.0;
    (0..count)
        .map(|i| {
            let t = (i % period) as f32 / RATE as f32;
            let modes = [(1.0, 1.0, 45.0), (2.71, 0.6, 70.0), (5.2, 0.35, 110.0)];
            let body: f32 = modes
                .iter()
                .map(|(ratio, gain, decay)| {
                    gain * (-t * decay).exp() * (TAU * pitch * ratio * t).sin()
                })
                .sum();
            let x = noise.next();
            soft += 0.3 * (x - soft);
            0.7 * body + 0.8 * (-t * 180.0).exp() * x + 0.05 * soft
        })
        .collect()
}

/// A dark drone with harmonics up to 3 kHz.
fn drone(hz: f32) -> Vec<f32> {
    (0..RATE)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let parts = (1..=(3_000.0 / hz) as usize).map(|n| {
                let n = n as f32;
                (TAU * hz * n * t).sin() / (n * (1.0 + n * hz / 900.0))
            });
            0.6 * parts.sum::<f32>()
        })
        .collect()
}

// ---- Scenes -------------------------------------------------------------------------------------

/// Once around the head at the height of the ears.
fn circle(way: Way) -> Vec<f32> {
    let mut stage = Stage::new(way);
    let voice = stage.play(&knocks(1, 6.0, 420.0), around(0.0, 0.0, 1.5));
    stage.render(12.0, |stage, t| {
        let place = at(around(t / 12.0, 0.0, 1.5));
        stage.control.set_spatial(voice, &place).unwrap();
    })
}

/// From below over the front to the top and down behind, a little to the right.
fn elevation(way: Way) -> Vec<f32> {
    let mut stage = Stage::new(way);
    let along = |t: f32| {
        let angle = (-60.0 + 240.0 * t / 10.0).to_radians();
        [0.45, 1.5 * angle.sin(), 1.5 * angle.cos()]
    };
    let voice = stage.play(&knocks(2, 6.0, 520.0), along(0.0));
    stage.render(10.0, |stage, t| {
        stage.control.set_spatial(voice, &at(along(t))).unwrap();
    })
}

/// Three sounds that stay where they are while the head turns by 90 degrees to either side.
fn head_turn(way: Way) -> Vec<f32> {
    let mut stage = Stage::new(way);
    stage.play(&drone(98.0), around(-0.2, 0.0, 2.0));
    stage.play(&knocks(3, 4.0, 380.0), around(0.0, 0.2, 1.5));
    stage.play(&knocks(4, 9.0, 1_300.0), around(0.22, 0.4, 2.0));
    stage.render(12.0, |stage, t| {
        let yaw = 0.5 * PI * (TAU * t / 6.0).sin();
        let listener = KlangListenerParams {
            forward: [yaw.sin(), 0.0, yaw.cos()],
            up: [0.0, 1.0, 0.0],
            ..Default::default()
        };
        stage.control.set_listener(&listener).unwrap();
    })
}

/// 24 sounds in a room, each with six reflections.
fn crowd(way: Way) -> Vec<f32> {
    let mut stage = Stage::new(way);
    let room = KlangAcousticState {
        room_volume_m3: 180.0,
        rt60_s: 0.6,
        transmission_lpf_hz: 20_000.0,
        tap_delay_ms: [7.0, 9.5, 13.0, 16.0, 19.0, 24.0],
        tap_gain: [0.4, 0.35, 0.3, 0.3, 0.25, 0.2],
        tap_pan: [-0.8, 0.8, 0.1, -0.1, 0.4, -0.4],
        early_gain: 0.5,
        hf_ratio: 0.5,
        ..Default::default()
    };
    stage.control.set_acoustic_state(0, &room).unwrap();
    for (index, [x, y, z]) in fibonacci(24).into_iter().enumerate() {
        let far = 2.0 + 0.37 * (index % 7) as f32;
        let pitch = 220.0 * 1.13f32.powi(index as i32 % 13);
        let speed = 1.0 + 0.31 * (index % 5) as f32;
        let sound = knocks(10 + index as u32, speed, pitch);
        stage.play(&sound, [far * x, 0.4 * far * y, far * z]);
    }
    stage.render(10.0, |_, _| {})
}

/// A sound that changes between its own HRTF and the field every 1.5 seconds. The other version of
/// the file stays with its own HRTF.
fn crossfade(way: Way) -> Vec<f32> {
    let mut stage = Stage::new(way);
    if way == Way::Own {
        stage.soundfield(|_| {});
    }
    let mut place = at(around(0.17, 0.0, 1.5));
    let voice = stage.play(&knocks(5, 5.0, 450.0), place.position);
    stage.play(&drone(131.0), around(-0.12, 0.0, 2.0));
    stage.render(12.0, |stage, t| {
        let inside = way != Way::Own && (t / 1.5) as u32 % 2 == 1;
        place.mode = if inside {
            KLANG_SPATIAL_SOUNDFIELD
        } else {
            KLANG_SPATIAL_HRTF_DIRECT
        };
        stage.control.set_spatial(voice, &place).unwrap();
    })
}

/// Level of the left ear over the right one in dB, every 50 ms.
fn balance(stereo: &[f32]) -> Vec<f32> {
    let window = 2 * RATE / 20;
    let energy = |part: &[f32], side: usize| -> f32 {
        part.iter()
            .skip(side)
            .step_by(2)
            .map(|x| x * x + 1e-12)
            .sum()
    };
    let parts = stereo.chunks_exact(window);
    parts
        .map(|part| 10.0 * (energy(part, 0) / energy(part, 1)).log10())
        .collect()
}

#[test]
fn listening_files() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("../n07");
    fs::create_dir_all(&folder).unwrap();
    type Scene = (&'static str, fn(Way) -> Vec<f32>);
    let scenes: [Scene; 5] = [
        ("circle", circle),
        ("elevation", elevation),
        ("head-turn", head_turn),
        ("crossfade", crossfade),
        ("crowd", crowd),
    ];
    println!("file                         gain   LUFS   true peak  ears against own HRTF");
    std::thread::scope(|scope| {
        for (name, scene) in scenes {
            let folder = &folder;
            scope.spawn(move || {
                let mut own = Vec::new();
                for way in WAYS {
                    let mut stereo = scene(way);
                    let raw = AudioReport::measure(&stereo, RATE as u32);
                    let gain = LUFS - raw.integrated_lufs;
                    for x in &mut stereo {
                        *x *= 10f32.powf(0.05 * gain);
                    }
                    let report = AudioReport::measure(&stereo, RATE as u32);
                    let ears = balance(&stereo);
                    if way == Way::Own {
                        own.clone_from(&ears);
                    }
                    let apart = ears.iter().zip(&own).map(|(a, b)| (a - b).abs());
                    let apart = apart.sum::<f32>() / ears.len() as f32;
                    let file = format!("{name}_{}.wav", way.name());
                    println!(
                        "{file:28} {gain:+5.2}  {:5.2}  {:6.2} dB   {apart:4.2} dB",
                        report.integrated_lufs, report.true_peak_db
                    );
                    let out = BufWriter::new(fs::File::create(folder.join(&file)).unwrap());
                    write_wav(out, &stereo, 2, RATE as u32).unwrap();
                    assert_eq!(report.non_finite, 0, "{file}");
                    // The files of one scene may differ by 0.5 LU.
                    assert!((report.integrated_lufs - LUFS).abs() < 0.1, "{file}");
                    assert!(
                        report.true_peak_db < -1.0,
                        "{file}: {}",
                        report.true_peak_db
                    );
                }
            });
        }
    });
    println!("in {}", folder.canonicalize().unwrap().display());
}
