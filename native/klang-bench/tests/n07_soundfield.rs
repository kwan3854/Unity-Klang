//! Gate N7 (`SPEC_04` 11.1) at the level of the engine. N7.1 and N7.2 are about the kernels alone and
//! live in `klang-spatial/tests/soundfield.rs`; N7.6 needs a second build and is the example
//! `compat_session`.
//!
//! ```sh
//! cargo test --release -p klang-bench --test n07_soundfield -- --nocapture --test-threads=1
//! ```

#![allow(clippy::unwrap_used)]

use klang_bench::{AudioReport, BlockTimes, CountingAllocator, heap_operations};
use klang_core::abi::*;
use klang_core::clip::ClipData;
use klang_core::control::Controller;
use klang_core::defaults;
use klang_core::engine::{self, Renderer};
use klang_core::mixer::mix;
use klang_core::stats::FieldStats;
use klang_spatial::hrtf::{ParametricHead, dual_band, fibonacci, mag_ls};
use klang_spatial::reflections::Spread;
use klang_spatial::soundfield::{
    Frames, Gains, HrtfTable, Memory, Rotation, Samples, Sums, Vec3, aim, encode,
};
use klang_spatial::{
    BLOCK, BinauralCues, BinauralPanner, EarlyReflection, EarlyReflectionEngine, OutputMode, Planar,
};
use std::f32::consts::TAU;
use std::hint::black_box;
use std::time::Instant;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const RATE: usize = 48_000;
/// Frames of one callback.
const FRAMES: usize = 256;
/// First use of the soundfield may take so much (roadmap 3.3).
const BUDGET: u64 = 479_232;

/// An engine whose two halves live on one thread.
struct Rig {
    control: Controller,
    renderer: Renderer,
    /// Allocations and frees while rendering.
    heap: u64,
}

impl Rig {
    fn new() -> Self {
        Self::with(|_| {})
    }

    fn with(edit: impl FnOnce(&mut KlangEngineConfig)) -> Self {
        let mut config = engine::default_config();
        edit(&mut config);
        let (control, renderer) = engine::create(&config).unwrap();
        Self {
            control,
            renderer,
            heap: 0,
        }
    }

    fn soundfield(&mut self, edit: impl FnOnce(&mut KlangSoundfieldConfig)) {
        self.try_soundfield(edit).unwrap();
    }

    fn try_soundfield(
        &mut self,
        edit: impl FnOnce(&mut KlangSoundfieldConfig),
    ) -> Result<(), KlangStatus> {
        let mut config = defaults::soundfield();
        edit(&mut config);
        self.control
            .feature(|features, desk| features.field.configure(&config, desk))
    }

    fn head(&mut self, table: Option<(&KlangHrtfTableDesc, &[f32])>) -> Result<(), KlangStatus> {
        self.control
            .feature(|features, desk| features.field.set_table(table, desk))
    }

    fn clip(&mut self, pcm: &[f32]) -> KlangClipId {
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
        self.control.add_clip(Box::new(clip)).unwrap()
    }

    fn play(&mut self, clip: KlangClipId, spatial: &KlangSpatialParams) -> KlangVoiceId {
        self.play_with(clip, spatial, |_| {})
    }

    fn play_with(
        &mut self,
        clip: KlangClipId,
        spatial: &KlangSpatialParams,
        edit: impl FnOnce(&mut KlangVoiceCommand),
    ) -> KlangVoiceId {
        let mut command = KlangVoiceCommand {
            source: clip,
            loop_count: -1,
            flags: KLANG_VOICE_FLAG_SPATIAL | KLANG_VOICE_FLAG_NEVER_VIRTUAL,
            ..defaults::voice_command()
        };
        edit(&mut command);
        self.control.play(&command, Some(spatial)).unwrap()
    }

    fn update(&mut self) {
        self.control.update();
    }

    /// Renders `blocks` callbacks into the two sides, with one update after each.
    fn run(&mut self, blocks: usize) -> [Vec<f32>; 2] {
        let mut sides = [const { Vec::new() }; 2];
        let mut out = [0f32; 2 * FRAMES];
        for _ in 0..blocks {
            let before = heap_operations();
            self.renderer.render_interleaved(&mut out, 2);
            self.heap += heap_operations() - before;
            self.update();
            for frame in out.as_chunks::<2>().0 {
                sides[0].push(frame[0]);
                sides[1].push(frame[1]);
            }
        }
        sides
    }

    fn stats(&mut self) -> FieldStats {
        self.control.feature(|_, desk| desk.all_stats().audio.field)
    }

    fn listen(&mut self, output_mode: u32, yaw_deg: f32) {
        self.control
            .set_listener(&listener(output_mode, yaw_deg))
            .unwrap();
    }

    fn bytes(&self) -> u64 {
        self.control.info().memory_bytes
    }
}

fn listener(output_mode: u32, yaw_deg: f32) -> KlangListenerParams {
    let (sin, cos) = yaw_deg.to_radians().sin_cos();
    KlangListenerParams {
        forward: [sin, 0.0, cos],
        up: [0.0, 1.0, 0.0],
        head_radius_m: 0.0875,
        output_mode,
        ..Default::default()
    }
}

/// A point source without air loss or Doppler, near enough for full gain.
fn at(direction: Vec3, mode: u32) -> KlangSpatialParams {
    KlangSpatialParams {
        position: direction.map(|x| x * 1.0),
        air_absorption: 0.0,
        doppler_factor: 0.0,
        mode,
        ..defaults::spatial()
    }
}

/// Directions all around that are neither on an axis nor mirrored.
fn around(count: usize) -> Vec<Vec3> {
    fibonacci(count)
}

/// One second of a whole number of periods.
fn sine(hz: f32, gain: f32) -> Vec<f32> {
    let hz = hz.round();
    (0..RATE)
        .map(|i| gain * ((i as f32 * hz) % RATE as f32 / RATE as f32 * TAU).sin())
        .collect()
}

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    fn take(&mut self, count: usize, gain: f32) -> Vec<f32> {
        (0..count).map(|_| self.next() * gain).collect()
    }
}

fn load() -> String {
    let output = std::process::Command::new("uptime").output();
    let text = output.map_or(String::new(), |out| {
        String::from_utf8_lossy(&out.stdout).into_owned()
    });
    text.split_once("load")
        .map_or("?", |(_, load)| load)
        .trim()
        .to_owned()
}

/// Spreads the work over a few threads and keeps the order.
fn spread<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(index) else {
                            return done;
                        };
                        done.push((index, work(item)));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect()
    });
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, result)| result).collect()
}

// ---- N7.3 ---------------------------------------------------------------------------------------

/// 64 voices with their own HRTF against 64 in a field, block by block in one run. Every voice moves
/// its gains and its place once per tick of 4 quanta, as in the engine; `moving` false leaves both.
fn race(moving: bool, taps: bool, blocks: usize) -> [BlockTimes; 2] {
    const VOICES: usize = 64;
    let head = ParametricHead {
        sample_rate: RATE as u32,
        radius_m: 0.0875,
    };
    let table = mag_ls(&head.set().unwrap(), 2, 128)
        .unwrap()
        .table()
        .unwrap();
    let mut noise = Noise(7);
    let sounds: Vec<Samples> = (0..VOICES)
        .map(|_| std::array::from_fn(|_| 0.1 * noise.next()))
        .collect();
    let places = around(VOICES);
    let walls = || {
        let mut room = EarlyReflectionEngine::new(RATE as u32).unwrap();
        let taps = std::array::from_fn(|i| EarlyReflection {
            delay_s: 0.004 + 0.0031 * i as f32,
            gain: 0.2,
            pan: 0.3 * i as f32 - 0.8,
        });
        let axes = [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ];
        room.set_images(taps, 0.45, &axes, 0.0);
        room
    };
    let mut panners: Vec<_> = (0..VOICES)
        .map(|_| BinauralPanner::new(RATE as u32).unwrap())
        .collect();
    let mut rooms: [Vec<_>; 2] = [0, 1].map(|_| (0..VOICES).map(|_| walls()).collect());
    let mut gains: Vec<(Gains, Gains)> = places
        .iter()
        .map(|p| (aim(*p, 1.0), aim(*p, 1.0)))
        .collect();
    let mut past = [Frames::SILENCE; 4];
    let mut memory = Memory::new(table.blocks());
    let mut turned = Rotation::NONE;
    let mut times = [const { Vec::new() }; 2];
    let warm = blocks / 20;
    for block in 0..blocks + warm {
        let mut spent = [0.0; 2];
        for quantum in 0..FRAMES / BLOCK {
            let now = block * (FRAMES / BLOCK) + quantum;
            // A turn of 20 degrees per second around the listener, who shakes their head.
            let (sin, cos) = if moving {
                (now as f32 * 0.000_465).sin_cos()
            } else {
                (0.0, 1.0)
            };
            let place = |[x, y, z]: Vec3| [x * cos + z * sin, y, z * cos - x * sin];
            let tick = quantum == 0 && (moving || now == 0);
            let swing = if moving { 0.2 } else { 0.0 };
            let level = |now: usize| 0.8 + swing * (now as f32 * 0.01).sin();
            let space = [level(now), level(now + 1)];

            let clock = Instant::now();
            let mut bus: Planar = [[0.0; BLOCK]; 2];
            for (((x, p), panner), room) in sounds
                .iter()
                .zip(&places)
                .zip(&mut panners)
                .zip(&mut rooms[0])
            {
                if tick {
                    let cues = BinauralCues::toward(place(*p), 2.0, 0.0875);
                    panner.set_cues(&cues, OutputMode::Headphones).unwrap();
                }
                let mut direct = [[0.0; BLOCK]; 2];
                panner.process_block(black_box(x), &mut direct);
                mix(&mut bus, &direct, space);
                if taps {
                    let mut reflected = [[0.0; BLOCK]; 2];
                    room.process_block(x, &mut reflected);
                    mix(&mut bus, &reflected, space);
                }
            }
            black_box(&bus);
            spent[0] += clock.elapsed().as_secs_f64() * 1e6;

            let clock = Instant::now();
            let mut bus: Planar = [[0.0; BLOCK]; 2];
            let mut field = Sums::SILENCE;
            for (((x, p), (from, to)), room) in sounds
                .iter()
                .zip(&places)
                .zip(&mut gains)
                .zip(&mut rooms[1])
            {
                if tick {
                    *to = aim(place(*p), 1.0);
                }
                let share = 1.0 / (FRAMES / BLOCK - quantum) as f32;
                let first = from.map(|x| x * space[0]);
                for (from, to) in from.iter_mut().zip(to) {
                    *from += (*to - *from) * share;
                }
                let last = from.map(|x| x * space[1]);
                if taps {
                    let spread = Spread {
                        channels: &mut field.0,
                        gain: space,
                        direct: Some([first, last]),
                    };
                    room.process_images(black_box(x), None, Some(spread));
                } else {
                    encode(black_box(x), &first, &last, &mut field.0);
                }
            }
            let turn = if moving {
                let (sin, cos) = (0.3 * (now as f32 * 0.01).sin()).sin_cos();
                Rotation::new([cos, 0.0, -sin], [0.0, 1.0, 0.0], [sin, 0.0, cos])
            } else {
                Rotation::NONE
            };
            let mut heard = [[0.0; BLOCK]; 9];
            turn.apply(&turned, &field.0, &mut heard);
            turned = turn;
            past[now & 3] = Frames::new(&heard);
            let block = |back: usize| past.get((now + 4 - back) & 3);
            table.decode(None, block, Some(&mut memory), &mut bus);
            black_box(&bus);
            spent[1] += clock.elapsed().as_secs_f64() * 1e6;
        }
        if block >= warm {
            for (times, spent) in times.iter_mut().zip(spent) {
                times.push(spent);
            }
        }
    }
    times.map(BlockTimes::of)
}

/// Blocks for a timing. A debug build only shows that the code runs: there the loops are not SIMD.
fn blocks(release: usize) -> usize {
    if cfg!(debug_assertions) {
        println!("N7.3  not judged in a debug build");
        release / 100
    } else {
        release
    }
}

#[test]
fn n7_3_the_field_takes_a_fraction_of_the_time() {
    let blocks = blocks(20_000);
    println!(
        "N7.3  64 voices, 256 frames, {blocks} blocks each, load {}",
        load()
    );
    let mut slow = Vec::new();
    for (moving, taps, least) in [
        (true, false, 5.0),
        (true, true, 4.0),
        (false, false, 5.0),
        (false, true, 4.0),
    ] {
        let [own, field] = race(moving, taps, blocks);
        let ratio = own.p50 / field.p50;
        println!(
            "N7.3  {} {}: own HRTF {:6.2} us, field {:6.2} us, {ratio:.2}x (p95 {:.2} / {:.2})",
            if moving { "moving" } else { "still " },
            if taps {
                "with 6 reflections"
            } else {
                "direct sound only "
            },
            own.p50,
            field.p50,
            own.p95,
            field.p95,
        );
        if ratio < least {
            slow.push((moving, taps, ratio));
        }
    }
    assert!(
        slow.is_empty() || cfg!(debug_assertions),
        "below the target: {slow:?}"
    );
}

/// Not a gate: what an engine with 64 voices gains as a whole.
#[test]
fn n7_3_whole_engine() {
    let make = |on: bool| {
        let mut rig = Rig::new();
        if on {
            rig.soundfield(|config| config.direct_voices = 0);
        }
        let clip = rig.clip(&Noise(3).take(RATE, 0.02));
        for place in around(64) {
            rig.play(clip, &at(place, KLANG_SPATIAL_HRTF));
        }
        rig.run(100);
        rig
    };
    let mut rigs = [make(false), make(true)];
    let mut out = [0f32; 2 * FRAMES];
    let mut times = [const { Vec::new() }; 2];
    for _ in 0..blocks(8_000) {
        for (rig, times) in rigs.iter_mut().zip(&mut times) {
            let clock = Instant::now();
            rig.renderer.render_interleaved(&mut out, 2);
            times.push(clock.elapsed().as_secs_f64() * 1e6);
        }
    }
    let [off, on] = times.map(BlockTimes::of);
    println!(
        "N7.3  whole engine, 64 still voices: {:.1} us per block without, {:.1} us with the field, \
         {:.2}x (load {})",
        off.p50,
        on.p50,
        off.p50 / on.p50,
        load()
    );
    assert_eq!(rigs[1].stats().soundfield_voices, 64);
}

// ---- N7.4 ---------------------------------------------------------------------------------------

/// What changes while a voice plays.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    IntoField,
    OutOfField,
    FieldToSpeakers,
    FieldFromSpeakers,
    OwnToSpeakers,
    OwnFromSpeakers,
    On,
    Off,
    OrderDown,
    OrderUp,
    OtherTable,
}

const CHANGES: [Change; 11] = [
    Change::IntoField,
    Change::OutOfField,
    Change::FieldToSpeakers,
    Change::FieldFromSpeakers,
    Change::OwnToSpeakers,
    Change::OwnFromSpeakers,
    Change::On,
    Change::Off,
    Change::OrderDown,
    Change::OrderUp,
    Change::OtherTable,
];

/// Callbacks before the change, and in all.
const BEFORE: usize = 24;
const WHOLE: usize = 72;

/// Plays `pcm` from `place` through one change. The change lands on a random quantum of the tick,
/// like everything a host does.
fn through(change: Change, place: Vec3, pcm: &[f32]) -> [Vec<f32>; 2] {
    let mut rig = Rig::new();
    let own = matches!(
        change,
        Change::IntoField | Change::OwnToSpeakers | Change::OwnFromSpeakers
    );
    let mode = |own| {
        if own {
            KLANG_SPATIAL_HRTF_DIRECT
        } else {
            KLANG_SPATIAL_SOUNDFIELD
        }
    };
    let speakers = matches!(change, Change::FieldFromSpeakers | Change::OwnFromSpeakers);
    if change != Change::On {
        let order = if change == Change::OrderUp { 1 } else { 2 };
        rig.soundfield(|config| config.order = order);
    }
    rig.listen(u32::from(speakers), 0.0);
    let clip = rig.clip(pcm);
    let voice = rig.play(clip, &at(place, mode(own)));
    let mut sides = rig.run(BEFORE);
    match change {
        Change::IntoField | Change::OutOfField => {
            let params = at(place, mode(!own));
            rig.control.set_spatial(voice, &params).unwrap();
        }
        Change::FieldToSpeakers | Change::OwnToSpeakers => rig.listen(1, 0.0),
        Change::FieldFromSpeakers | Change::OwnFromSpeakers => rig.listen(0, 0.0),
        Change::On => rig.soundfield(|_| {}),
        Change::Off => rig.soundfield(|config| config.order = 0),
        Change::OrderDown => rig.soundfield(|config| config.order = 1),
        Change::OrderUp => rig.soundfield(|_| {}),
        Change::OtherTable => rig.soundfield(|config| config.decode_mode = KLANG_DECODE_DUAL_BAND),
    }
    let after = rig.run(WHOLE - BEFORE);
    for (side, after) in sides.iter_mut().zip(after) {
        side.extend(after);
    }
    assert_eq!(rig.heap, 0, "{change:?} went to the heap");
    sides
}

/// Power of a sine over time, from windows of at least 2.5 ms that hold whole half periods.
fn power(x: &[f32], hz: f32) -> Vec<f32> {
    let half = RATE as f32 / hz * 0.5;
    let window = ((0.0025 * RATE as f32 / half).ceil() * half).round() as usize;
    let step = 48;
    (0..(x.len() - window) / step)
        .map(|i| {
            let part = &x[i * step..i * step + window];
            part.iter().map(|x| x * x).sum::<f32>() / window as f32
        })
        .collect()
}

#[test]
fn n7_4_nothing_dips_or_clicks_on_the_way() {
    // Whole hertz. The two bands of the gate.
    let tones: Vec<f32> = (0..10)
        .map(|i| 100.0 * 14.5f32.powf(i as f32 / 9.0))
        .chain((0..14).map(|i| 1_600.0 * 9.0f32.powf(i as f32 / 13.0)))
        .map(f32::round)
        .collect();
    let split = tones.iter().filter(|hz| **hz < 1_500.0).count();
    let places = around(7);
    let jobs: Vec<(Change, Vec3)> = CHANGES
        .iter()
        .flat_map(|change| places.iter().map(|place| (*change, *place)))
        .collect();
    let dips = spread(&jobs, |(change, place)| {
        let heard: Vec<_> = tones
            .iter()
            .map(|hz| (*hz, through(*change, *place, &sine(*hz, 0.1))))
            .collect();
        // One value per band: the level of the quieter end over the least on the way, both ears.
        [&heard[..split], &heard[split..]].map(|band| {
            let mut sum = vec![0f32; 1_000];
            for (hz, sides) in band {
                for side in sides {
                    let power = power(side, *hz);
                    sum.truncate(power.len());
                    for (sum, x) in sum.iter_mut().zip(power) {
                        *sum += x;
                    }
                }
            }
            let mean = |x: &[f32]| x.iter().sum::<f32>() / x.len() as f32;
            let first = BEFORE * FRAMES / 48;
            let (from, to) = (
                mean(&sum[first / 2..first - 8]),
                mean(&sum[sum.len() - 60..]),
            );
            let least = sum[first - 4..].iter().copied().fold(f32::MAX, f32::min);
            10.0 * (from.min(to) / least).log10()
        })
    });
    let steps = spread(&jobs, |(change, place)| {
        [(1_000.0, 0), (100.0, 1)].map(|(hz, _)| {
            let sides = through(*change, *place, &sine(hz, 0.25));
            let step = |x: &[f32]| {
                x.windows(2)
                    .map(|w| (w[1] - w[0]).abs())
                    .fold(0.0, f32::max)
            };
            let cut = BEFORE * FRAMES;
            let worst = sides.iter().map(|side| {
                let still = step(&side[cut / 2..cut]).max(step(&side[side.len() - cut / 2..]));
                step(&side[cut - FRAMES..]) / still
            });
            worst.fold(0.0, f32::max)
        })
    });
    println!(
        "N7.4  change              dip <1.5k mean/worst   dip >1.5k mean/worst   step 1 kHz / 100 Hz"
    );
    let mut bad = Vec::new();
    for (index, change) in CHANGES.iter().enumerate() {
        let range = index * places.len()..(index + 1) * places.len();
        let of = |pick: &dyn Fn(usize) -> f32| {
            let all: Vec<f32> = range.clone().map(pick).collect();
            let worst = all.iter().copied().fold(f32::MIN, f32::max);
            (all.iter().sum::<f32>() / all.len() as f32, worst)
        };
        let (low, high) = (of(&|i| dips[i][0]), of(&|i| dips[i][1]));
        let (fast, slow) = (of(&|i| steps[i][0]).1, of(&|i| steps[i][1]).1);
        println!(
            "N7.4  {:<18}  {:5.2} / {:5.2} dB       {:5.2} / {:5.2} dB       {fast:.2} / {slow:.2}",
            format!("{change:?}"),
            low.0,
            low.1,
            high.0,
            high.1
        );
        if low.1 > 1.0 || high.1 > 4.0 || fast > 1.5 || slow > 2.0 {
            bad.push(*change);
        }
    }
    assert!(bad.is_empty(), "too much: {bad:?}");
}

// ---- N7.5 ---------------------------------------------------------------------------------------

#[test]
fn n7_5_one_decode_wherever_it_happens() {
    let scene = |rack: bool| {
        let mut rig = Rig::new();
        rig.soundfield(|config| config.direct_voices = 0);
        if rack {
            let eq = defaults::dsp(KLANG_DSP_EQ4).unwrap();
            rig.control.set_bus_dsp(KLANG_BUS_SFX, 0, &eq).unwrap();
        }
        for (index, place) in around(12).into_iter().enumerate() {
            let clip = rig.clip(&Noise(11 + index as u32).take(RATE, 0.03));
            rig.play(clip, &at(place, KLANG_SPATIAL_HRTF));
        }
        rig.run(20);
        let heard = rig.run(200);
        (heard, rig.stats())
    };
    let ((plain, stats), (racked, with_rack)) = (scene(false), scene(true));
    let rms = |x: &[f32]| 10.0 * (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).log10();
    let apart: Vec<f32> = plain
        .iter()
        .zip(&racked)
        .map(|(a, b)| (rms(a) - rms(b)).abs())
        .collect();
    let rest: Vec<f32> = plain[0]
        .iter()
        .zip(&racked[0])
        .map(|(a, b)| a - b)
        .collect();
    println!(
        "N7.5  decodes {} without and {} with a flat EQ; levels differ by {:.4} / {:.4} dB, \
         difference {:.1} dB below the sound",
        stats.decodes,
        with_rack.decodes,
        apart[0],
        apart[1],
        rms(&plain[0]) - rms(&rest)
    );
    assert_eq!((stats.decodes, with_rack.decodes), (1, 1));
    assert_eq!((stats.direct_voices, stats.soundfield_voices), (0, 12));
    assert!(apart.iter().all(|x| *x < 0.1));
}

// ---- Around the gates -----------------------------------------------------------------------------

fn decibels(ratio: f32) -> f32 {
    10.0 * ratio.max(1e-30).log10()
}

fn energy(x: &[f32]) -> f32 {
    x.iter().map(|x| x * x).sum()
}

/// `heard` against `pcm` through `filter`: the level of the one over the other, and what is left of
/// `heard` without it, both in dB. The engine may add a delay of its own.
fn against(heard: &[f32], pcm: &[f32], filter: &[f32]) -> [f32; 2] {
    const FROM: usize = 2_048;
    const SPAN: usize = 8_192;
    let heard = &heard[FROM..FROM + SPAN];
    let want: Vec<f32> = (0..FROM + SPAN)
        .map(|now| {
            let past = pcm[..=now].iter().rev();
            past.zip(filter).map(|(x, tap)| x * tap).sum()
        })
        .collect();
    let product = |late: usize| -> f32 {
        let want = &want[FROM - late..][..SPAN];
        want.iter().zip(heard).map(|(a, b)| a * b).sum()
    };
    let late = (0..FROM / 2)
        .max_by(|a, b| product(*a).total_cmp(&product(*b)))
        .unwrap();
    let want = &want[FROM - late..][..SPAN];
    let gain = product(late) / energy(want);
    let rest: Vec<f32> = heard.iter().zip(want).map(|(a, b)| a - gain * b).collect();
    [
        decibels(energy(heard) / energy(want)),
        decibels(energy(&rest) / energy(heard)),
    ]
}

/// Through the whole engine, a voice in the field comes out as its table says, and a voice with an
/// HRTF of its own as that says. How far the two are apart is then up to the table, see N7.2.
#[test]
fn both_ways_through_the_engine_sound_like_their_filters() {
    let pcm = Noise(5).take(RATE, 0.1);
    let head = ParametricHead {
        sample_rate: RATE as u32,
        radius_m: 0.0875,
    };
    let filters = mag_ls(&head.set().unwrap(), 2, 128).unwrap();
    // The head looks somewhere else, so that the rotation takes part.
    let yaw = 130f32;
    let (sin, cos) = yaw.to_radians().sin_cos();
    let places = around(24);
    let mut levels = [Vec::new(), Vec::new()];
    let mut rests = [f32::MIN; 2];
    for [x, y, z] in &places {
        let play = |mode| {
            let mut rig = Rig::new();
            rig.soundfield(|_| {});
            rig.listen(0, yaw);
            let clip = rig.clip(&pcm);
            rig.play(clip, &at([*x, *y, *z], mode));
            rig.run(48)
        };
        let seen = [x * cos - z * sin, *y, x * sin + z * cos];
        let ways = [
            (KLANG_SPATIAL_SOUNDFIELD, filters.response(&aim(seen, 1.0))),
            (KLANG_SPATIAL_HRTF_DIRECT, head.response(seen).unwrap()),
        ];
        for (((mode, filters), levels), worst) in ways.iter().zip(&mut levels).zip(&mut rests) {
            for (ear, filter) in play(*mode).iter().zip(filters) {
                let [level, rest] = against(ear, &pcm, filter);
                levels.push(level);
                *worst = worst.max(rest);
            }
        }
    }
    let all = levels.concat();
    let most = all.iter().copied().fold(f32::MIN, f32::max);
    let least = all.iter().copied().fold(f32::MAX, f32::min);
    println!(
        "      engine against filters: gains within {:.3} dB of each other, {:.1} dB (field) and \
         {:.1} dB (own HRTF) of anything else",
        most - least,
        rests[0],
        rests[1],
    );
    assert!(most - least < 0.1, "{least} {most}");
    assert!(rests[0] < -50.0 && rests[1] < -40.0, "{rests:?}");
}

#[test]
fn memory_comes_on_first_use_and_goes_again() {
    let mut rig = Rig::new();
    let base = rig.bytes();
    // Asking for nothing costs nothing.
    rig.soundfield(|config| config.order = 0);
    rig.run(4);
    assert_eq!(rig.bytes(), base);

    let clip = rig.clip(&Noise(9).take(4_800, 0.05));
    let with_clip = rig.bytes() - base;
    for place in around(20) {
        rig.play(clip, &at(place, KLANG_SPATIAL_HRTF));
    }
    rig.run(4);
    let mut most = 0;
    let mut watch = |rig: &mut Rig, blocks: usize| {
        most = most.max(rig.bytes() - base - with_clip);
        for _ in 0..blocks {
            rig.run(1);
            most = most.max(rig.bytes() - base - with_clip);
        }
        rig.bytes() - base - with_clip
    };
    rig.soundfield(|_| {});
    let on = watch(&mut rig, 40);
    // Every kind of head after every other, each at once.
    for taps in [256, 64, 128] {
        rig.soundfield(|config| config.taps = taps);
        watch(&mut rig, 20);
    }
    let desc = KlangHrtfTableDesc {
        struct_size: size_of::<KlangHrtfTableDesc>() as u32,
        sample_rate: RATE as u32,
        order: 2,
        taps: 256,
        flags: 0,
        latency_frames: 40.0,
        head_radius_m: 0.09,
        reserved: 0,
    };
    let zeros = vec![0.0; 2 * 9 * 256];
    for _ in 0..2 {
        rig.head(Some((&desc, &zeros))).unwrap();
        watch(&mut rig, 20);
    }
    // Heads that come faster than the audio thread can take them.
    let mut refused = 0;
    for _ in 0..8 {
        let sent = rig.head(Some((&desc, &zeros)));
        refused += u32::from(sent == Err(KlangStatus::CommandRingFull));
        watch(&mut rig, 0);
    }
    assert!((1..8).contains(&refused), "{refused}");
    watch(&mut rig, 20);
    rig.head(Some((&desc, &zeros))).unwrap();
    watch(&mut rig, 20);
    // Off, and on again with the longest filters and a head at once.
    rig.soundfield(|config| config.order = 0);
    watch(&mut rig, 60);
    rig.soundfield(|config| config.taps = 256);
    rig.head(Some((&desc, &zeros))).unwrap();
    watch(&mut rig, 20);
    rig.soundfield(|config| config.order = 0);
    watch(&mut rig, 60);
    let left = rig.bytes() - base - with_clip;
    println!(
        "      memory: {base} bytes without, {on} more with the default field, at most {most} \
         while heads change (budget {BUDGET}), {left} after switching off"
    );
    assert!(most <= BUDGET, "{most}");
    // What the control thread keeps, among it the last configuration.
    assert!(left < 256, "{left}");
    assert_eq!(rig.heap, 0);
}

/// The limit of the memory is for heads in a row, not for one change at a time: that always works, at
/// any sample rate and with the largest heads.
#[test]
fn a_single_change_of_head_does_not_have_to_wait() {
    for rate in [44_100, 48_000, 96_000, 192_000] {
        let mut rig = Rig::with(|config| config.sample_rate = rate);
        let zeros = vec![0.0; 2 * 9 * 256];
        let head = |rig: &mut Rig, order: u32| {
            let desc = KlangHrtfTableDesc {
                struct_size: size_of::<KlangHrtfTableDesc>() as u32,
                sample_rate: rate,
                order,
                taps: 256,
                flags: 0,
                latency_frames: 40.0,
                head_radius_m: 0.09,
                reserved: 0,
            };
            let count = 2 * (order as usize + 1).pow(2) * 256;
            rig.head(Some((&desc, &zeros[..count])))
        };
        for taps in [128, 256] {
            for order in [2, 1, 2, 0, 1, 0, 2] {
                // As `KlangEngine.SetSoundfield` does it for a measured head.
                let sent = rig.try_soundfield(|config| (config.order, config.taps) = (order, taps));
                assert_eq!(sent, Ok(()), "{rate} Hz, {taps} taps, order {order}");
                if order > 0 {
                    let sent = head(&mut rig, order);
                    assert_eq!(
                        sent,
                        Ok(()),
                        "{rate} Hz, {taps} taps, head of order {order}"
                    );
                }
                rig.run(40);
            }
            rig.head(None).unwrap();
            rig.run(40);
            for taps in [64, 256, 128, 256] {
                rig.soundfield(|config| config.taps = taps);
                rig.run(40);
            }
        }
        assert_eq!(rig.heap, 0);
    }
}

/// What `KlangV02SoundfieldTests` does from C#: 512 frames per block, an update after each, and
/// nothing that plays. A field that was switched off gives its memory back within two of them. Until
/// then there is no room for another one.
#[test]
fn a_field_comes_back_once_its_memory_is_free() {
    let mut rig = Rig::new();
    let base = rig.bytes();
    let render = |rig: &mut Rig| {
        rig.renderer.render_interleaved(&mut [0.0; 1024], 2);
        rig.update();
        assert!(rig.bytes() - base <= BUDGET);
    };
    let head = |rig: &mut Rig, order: u32, taps: u32| {
        let desc = KlangHrtfTableDesc {
            struct_size: size_of::<KlangHrtfTableDesc>() as u32,
            sample_rate: RATE as u32,
            order,
            taps,
            flags: 0,
            latency_frames: 40.0,
            head_radius_m: 0.093,
            reserved: 0,
        };
        let count = 2 * (order + 1).pow(2) * taps;
        let sent = rig.head(Some((&desc, &vec![0.0; count as usize])));
        assert!(rig.bytes() - base <= BUDGET);
        sent
    };
    let set = |rig: &mut Rig, order: u32| {
        let sent = rig.try_soundfield(|config| config.order = order);
        assert!(rig.bytes() - base <= BUDGET);
        sent
    };
    for order in [2, 1, 0, 1] {
        assert_eq!(set(&mut rig, order), Ok(()), "order {order}");
        if order > 0 {
            assert_eq!(head(&mut rig, order, 64 * order), Ok(()), "order {order}");
        }
        render(&mut rig);
        render(&mut rig);
    }
    // The first block after switching off finds that nobody needs the memory, and the next one gives
    // it back.
    assert_eq!(set(&mut rig, 0), Ok(()));
    render(&mut rig);
    assert_eq!(set(&mut rig, 1), Err(KlangStatus::CommandRingFull));
    render(&mut rig);
    assert_eq!(set(&mut rig, 1), Ok(()));
    assert_eq!(head(&mut rig, 1, 64), Ok(()));
    render(&mut rig);
}

/// Rendering never reaches the allocator, whatever a host does to the field.
#[test]
fn the_audio_thread_does_not_allocate() {
    let mut rig = Rig::new();
    let mut noise = Noise(21);
    let clip = rig.clip(&noise.take(9_600, 0.05));
    let room = KlangAcousticState {
        room_volume_m3: 60.0,
        rt60_s: 0.5,
        transmission_lpf_hz: 20_000.0,
        tap_delay_ms: [4.0, 6.0, 8.0, 9.5, 11.0, 13.0],
        tap_gain: [0.3; 6],
        tap_pan: [-0.8, 0.8, 0.0, 0.0, 0.3, -0.3],
        early_gain: 0.5,
        late_gain: 0.2,
        hf_ratio: 0.5,
        ..Default::default()
    };
    rig.control.set_acoustic_state(0, &room).unwrap();
    let mut voices = Vec::new();
    for (index, place) in around(90).into_iter().enumerate() {
        let mode = [
            KLANG_SPATIAL_HRTF,
            KLANG_SPATIAL_SOUNDFIELD,
            KLANG_SPATIAL_HRTF_DIRECT,
            KLANG_SPATIAL_STEREO_PAN,
            KLANG_SPATIAL_2D,
        ][index % 5];
        let voice = rig.play_with(clip, &at(place, mode), |command| {
            command.flags = KLANG_VOICE_FLAG_SPATIAL;
            command.gain = 0.3 + 0.7 * (index % 7) as f32 / 7.0;
            command.reverb_send = 0.2;
            command.delay_send = 0.1;
        });
        voices.push((voice, place, mode));
    }
    let mut report = Vec::new();
    let mut refused = 0;
    for turn in 0..160 {
        let mut sent = Ok(());
        match turn % 16 {
            0 => sent = rig.try_soundfield(|config| config.reflection_voices = 20),
            3 => sent = rig.try_soundfield(|config| config.order = 1),
            5 => rig.listen(1, 20.0),
            6 => {
                sent = rig.try_soundfield(|config| {
                    config.direct_voices = 3;
                    config.taps = 256;
                });
            }
            8 => rig.listen(0, -70.0),
            9 => sent = rig.try_soundfield(|config| config.reflection_order = 0),
            11 => {
                let eq = defaults::dsp(KLANG_DSP_EQ4).unwrap();
                rig.control.set_bus_dsp(KLANG_BUS_SFX, 1, &eq).unwrap();
            }
            13 => {
                let none = KlangDspParams {
                    kind: KLANG_DSP_NONE,
                    ..defaults::dsp(KLANG_DSP_NONE).unwrap()
                };
                rig.control.set_bus_dsp(KLANG_BUS_SFX, 1, &none).unwrap();
            }
            14 => sent = rig.try_soundfield(|config| config.order = 0),
            _ => {}
        }
        // These come faster than heads fade, so there is not always room for another one.
        match sent {
            Ok(()) => {}
            Err(status) => {
                assert_eq!(status, KlangStatus::CommandRingFull);
                refused += 1;
            }
        }
        for (voice, place, mode) in &voices {
            let step = noise.next() * 0.2;
            let place = [place[0] + step, place[1], place[2] - step];
            let _ = rig.control.set_spatial(*voice, &at(place, *mode));
        }
        for side in rig.run(1 + turn % 5) {
            report.extend(side.iter().flat_map(|x| [*x, *x]));
        }
    }
    let report = AudioReport::measure(&report, RATE as u32);
    println!(
        "      hostile session: {} heap operations, {} samples not finite, true peak {:.2} dB; \
         {refused} of 50 changes had to wait",
        rig.heap, report.non_finite, report.true_peak_db
    );
    assert_eq!((rig.heap, report.non_finite), (0, 0));
    assert!(refused < 25);
    assert!(report.rms_db > -60.0 && report.true_peak_db <= -0.29);
}

/// Heads from files: refused when they do not fit, heard when they do, and forgotten on demand.
#[test]
fn a_head_of_the_host_replaces_the_built_in_one() {
    let head = ParametricHead {
        sample_rate: RATE as u32,
        radius_m: 0.0875,
    };
    let filters = dual_band(&head.set().unwrap(), 2, 128).unwrap();
    let desc = KlangHrtfTableDesc {
        struct_size: size_of::<KlangHrtfTableDesc>() as u32,
        sample_rate: RATE as u32,
        order: 2,
        taps: 128,
        flags: KLANG_HRTF_FLAG_SYMMETRIC,
        latency_frames: filters.latency_frames,
        head_radius_m: filters.head_radius_m,
        reserved: 0,
    };
    let own: &[f32] = &filters.coefficients;
    let mut rig = Rig::new();
    assert_eq!(rig.head(Some((&desc, own))), Err(KlangStatus::InvalidState));
    assert_eq!(rig.head(None), Ok(()));
    rig.soundfield(|_| {});
    let other = KlangHrtfTableDesc { order: 1, ..desc };
    assert_eq!(
        rig.head(Some((&other, &own[..4 * 128]))),
        Err(KlangStatus::InvalidState)
    );
    let other = KlangHrtfTableDesc {
        sample_rate: 44_100,
        ..desc
    };
    assert_eq!(
        rig.head(Some((&other, own))),
        Err(KlangStatus::UnsupportedFormat)
    );
    assert_eq!(
        rig.head(Some((&desc, &own[1..]))),
        Err(KlangStatus::InvalidArgument)
    );

    let clip = rig.clip(&Noise(5).take(RATE, 0.1));
    let place = around(7)[2];
    rig.play(clip, &at(place, KLANG_SPATIAL_SOUNDFIELD));
    rig.run(20);
    rig.head(Some((&desc, own))).unwrap();
    // The same config again leaves the head of the host alone.
    rig.soundfield(|config| config.direct_voices = 2);
    let custom = rig.run(180);
    let mut same = Rig::new();
    same.soundfield(|config| config.decode_mode = KLANG_DECODE_DUAL_BAND);
    let clip = same.clip(&Noise(5).take(RATE, 0.1));
    same.play(clip, &at(place, KLANG_SPATIAL_SOUNDFIELD));
    same.run(20);
    let built_in = same.run(180);
    let tail = 100 * FRAMES;
    let apart = custom[0][tail..].iter().zip(&built_in[0][tail..]);
    let apart = apart.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(apart < 1e-6, "{apart}");
    rig.head(None).unwrap();
    let back = rig.run(180);
    assert_ne!(back[0][tail..], built_in[0][tail..]);
    assert!(rig.control.info().latency_frames > Rig::new().control.info().latency_frames);
    let _ = HrtfTable::new(2, true, 40.0, 0.09, own).unwrap();
}
