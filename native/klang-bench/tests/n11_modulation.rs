//! Gate N11 (SPEC 04 section 11.1): RTPCs, modulators, blends and shuffle. Run it with
//! `cargo test --release -p klang-bench --test n11_modulation -- --nocapture --test-threads=1`.

#![allow(clippy::unwrap_used, clippy::panic)]

mod n08_shared;

use klang_bench::engine::{Engine, clip_desc, order, param};
use klang_bench::{CountingAllocator, heap_operations};
use klang_core::abi::*;
use klang_core::defaults;
use klang_ffi::*;
use n08_shared::*;
use std::f64::consts::{FRAC_PI_2, TAU};
use std::time::Instant;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const fn source(kind: u32, index: u32) -> u32 {
    kind << 24 | index
}

/// `target += source` for all layers.
fn route(source: u32, target: u32) -> KlangModRoute {
    KlangModRoute {
        source,
        target,
        layer_mask: u32::MAX,
        curve: KLANG_CURVE_LINEAR,
        curve_max: 1.0,
        scale: 1.0,
        ..Default::default()
    }
}

fn rtpc(engine: &Engine, id: u32, edit: impl FnOnce(&mut KlangRtpcDesc)) {
    let mut desc = KlangRtpcDesc {
        struct_size: size_of::<KlangRtpcDesc>() as u32,
        max_value: 1.0,
        ..Default::default()
    };
    edit(&mut desc);
    // SAFETY: the description is a live reference.
    ok(unsafe { klang_rtpc_define(engine.handle(), id, &desc) }).unwrap();
}

fn set(engine: &Engine, id: u32, value: f32) {
    let value = KlangParamValue {
        param: param(KLANG_TARGET_RTPC, 0, 0, id),
        value,
    };
    engine.set_params(&[value], 0.0).unwrap();
}

fn modulator(engine: &Engine, id: u32, kind: u32, edit: impl FnOnce(&mut KlangModulatorDesc)) {
    let mut desc = defaults::modulator(kind).unwrap();
    edit(&mut desc);
    // SAFETY: the description is a live reference.
    ok(unsafe { klang_modulator_define(engine.handle(), id, &desc) }).unwrap();
}

fn curve(engine: &Engine, id: u32, shape: impl Fn(f64) -> f64) {
    let last = f64::from(KLANG_CURVE_POINTS - 1);
    let points: Vec<f32> = (0..KLANG_CURVE_POINTS)
        .map(|index| shape(f64::from(index) / last) as f32)
        .collect();
    let count = KLANG_CURVE_POINTS;
    // SAFETY: the pointer and its length come from one vector.
    ok(unsafe { klang_curve_define(engine.handle(), id, points.as_ptr(), count) }).unwrap();
}

/// An engine that plays a constant of 0.5 in event 0 with these routes, so its output is the gain.
struct Meter {
    engine: Engine,
    instance: KlangInstanceId,
}

const LEVEL: f32 = 0.5;

impl Meter {
    /// `prepare` runs after the definitions, `first` before the first voice.
    fn new(
        routes: &[KlangModRoute],
        layers: &[u32],
        prepare: impl FnOnce(&Engine),
        first: impl FnOnce(&Engine, KlangInstanceId),
    ) -> Self {
        let engine = Engine::new(|_| {}).unwrap();
        prepare(&engine);
        define(&engine, 0, &defaults::event_rules(), routes);
        let clip = clip(&engine, &[LEVEL; 48_000]);
        let (instance, _) = begin(&engine, &start(0, clip), None);
        first(&engine, instance);
        for index in layers {
            // A weight close to 0 must not take its lane away.
            let voice = KlangVoiceCommand {
                loop_count: -1,
                flags: KLANG_VOICE_FLAG_INSTANCE | KLANG_VOICE_FLAG_NEVER_VIRTUAL,
                ..layer(instance, *index, clip)
            };
            engine.play(&voice, None).unwrap();
        }
        Self { engine, instance }
    }

    /// Gain of every frame, without the latency of the limiter if this is called first.
    fn gain(&self, blocks: usize) -> Vec<f64> {
        let mut gain = Vec::new();
        let heard = |audio: &[f32]| {
            gain.extend(
                audio
                    .iter()
                    .step_by(2)
                    .map(|x| f64::from(*x) / f64::from(LEVEL)),
            );
        };
        run(&self.engine, blocks, 256, heard, |_| {});
        gain
    }

    fn latency(&self) -> usize {
        self.engine.info().unwrap().latency_frames as usize
    }
}

// ---- N11.1 -------------------------------------------------------------------------------------

#[test]
fn n11_1_values_seek_along_a_straight_line() {
    const UP: f64 = 0.5;
    const DOWN: f64 = 2.0;
    let _turn = turn();
    for own in [false, true] {
        let input = route(source(KLANG_MOD_SOURCE_RTPC, 3), KLANG_MOD_WEIGHT);
        let meter = Meter::new(
            &[input],
            &[0],
            |engine| {
                rtpc(engine, 3, |desc| {
                    desc.flags = if own { KLANG_RTPC_FLAG_INSTANCE } else { 0 };
                    desc.default_value = 0.2;
                    (desc.seek_up_per_s, desc.seek_down_per_s) = (UP as f32, DOWN as f32);
                });
            },
            |_, _| {},
        );
        let aim = |value: f32| {
            if own {
                let value = [KlangParamValue { param: 3, value }];
                let (engine, instance) = (meter.engine.handle(), meter.instance);
                // SAFETY: the pointer is that of an array with one entry.
                ok(unsafe { klang_instance_set_rtpcs(engine, instance, value.as_ptr(), 1) })
                    .unwrap();
            } else {
                set(&meter.engine, 3, value);
            }
        };
        // Up, turned round halfway, and up again to the end. (blocks, goal)
        let (mut ideal, mut value) = (Vec::new(), 0.2);
        let mut gain = Vec::new();
        for (blocks, goal) in [(50, 0.2f64), (150, 1.0), (30, 0.1), (200, 0.6), (10, 0.0)] {
            aim(goal as f32);
            gain.extend(meter.gain(blocks));
            for _ in 0..blocks * 256 {
                let step = (goal - value).clamp(-DOWN / RATE, UP / RATE);
                value += step;
                ideal.push(value);
            }
        }
        let latency = meter.latency();
        let worst = gain[latency..]
            .iter()
            .zip(&ideal)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max);
        let step = DOWN * QUANTUM as f64 / RATE;
        println!(
            "N11.1: {} value within {worst:.6} of the line; a quantum moves it by up to {step:.6}",
            if own { "an instance's" } else { "the engine's" }
        );
        assert!(worst <= UP * QUANTUM as f64 / RATE, "{worst}");
    }
}

// ---- N11.2 -------------------------------------------------------------------------------------

#[test]
fn n11_2_an_oscillator_keeps_its_phase_for_an_hour() {
    const HZ: f32 = 0.37;
    let _turn = turn();
    let blocks = if cfg!(debug_assertions) {
        67_500
    } else {
        675_000
    };
    // A saw as weight is the phase itself.
    let saw = KlangModRoute {
        scale: 0.5,
        offset: 0.5,
        ..route(source(KLANG_MOD_SOURCE_MODULATOR, 9), KLANG_MOD_WEIGHT)
    };
    let define = |engine: &Engine| {
        modulator(engine, 9, KLANG_MODULATOR_LFO, |desc| {
            (desc.waveform, desc.rate_hz) = (KLANG_LFO_SAW, HZ);
        });
    };
    let meter = Meter::new(&[saw], &[0], define, |_, _| {});
    let latency = meter.latency();
    let (mut worst, mut checked, mut frame) = (0f64, 0u32, 0usize);
    let heard = |audio: &[f32]| {
        for x in audio.iter().step_by(2) {
            // Whole quanta after the start: frame n has the gain of the clock n + 1.
            let clock = (frame + 1).wrapping_sub(latency);
            frame += 1;
            if frame > latency + QUANTUM && clock.is_multiple_of(QUANTUM) {
                let cycles = f64::from(HZ) * clock as f64 / RATE;
                let phase = cycles - cycles.floor();
                worst = worst.max((f64::from(*x) / f64::from(LEVEL) - phase).abs());
                checked += 1;
            }
        }
    };
    run(&meter.engine, blocks, 256, heard, |_| {});
    let hours = blocks as f64 * 256.0 / RATE / 3_600.0;
    println!(
        "N11.2: phase error at most {worst:.2e} cycles over {hours:.1} h, {checked} edges checked"
    );
    assert!(worst < 1e-6, "{worst}");
}

#[test]
fn n11_2_a_tremolo_of_20_hz_does_not_droop() {
    let _turn = turn();
    for flags in [0, KLANG_MODULATOR_FLAG_AUDIO_RATE] {
        let (mut lowest, mut off) = (f64::MAX, 0f64);
        // Peaks that fall on every part of a quantum.
        for step in 0..16 {
            let define = |engine: &Engine| {
                modulator(engine, 0, KLANG_MODULATOR_LFO, |desc| {
                    (desc.rate_hz, desc.depth, desc.flags) = (20.0, 6.0, flags);
                    desc.phase = step as f32 / 16.0 / 37.5;
                });
            };
            let input = route(source(KLANG_MOD_SOURCE_MODULATOR, 0), KLANG_MOD_GAIN_DB);
            // Halved, so that 6 dB more stay below the ceiling.
            let half = KlangModRoute {
                scale: 0.0,
                offset: -6.0,
                ..route(source(KLANG_MOD_SOURCE_CONSTANT, 0), KLANG_MOD_GAIN_DB)
            };
            let meter = Meter::new(&[input, half], &[0], define, |_, _| {});
            let gain = meter.gain(100);
            let level: Vec<f64> = gain[meter.latency() + 2_400..]
                .iter()
                .map(|x| db(*x) + 6.0)
                .collect();
            for cycle in level.as_chunks::<2_400>().0 {
                lowest = lowest.min(cycle.iter().copied().fold(f64::MIN, f64::max));
                off = off.max(cycle.iter().copied().fold(f64::MAX, f64::min) + 6.0);
            }
        }
        println!(
            "N11.2: 20 Hz at {}: peaks at most {:.4} dB too low, valleys {off:.4} dB too high",
            if flags == 0 {
                "block rate"
            } else {
                "audio rate"
            },
            6.0 - lowest
        );
        assert!(6.0 - lowest <= 0.03 && off <= 0.03);
    }
}

// ---- N11.3 -------------------------------------------------------------------------------------

/// Weight of child `index` at `x`, as section 5.4 defines it.
fn weight(positions: &[f64], index: usize, x: f64) -> f64 {
    let own = positions[index];
    let share = |other: f64| ((x - own) / (other - own)).clamp(0.0, 1.0);
    if x < own && index > 0 {
        (share(positions[index - 1]) * FRAC_PI_2).cos()
    } else if x > own && index + 1 < positions.len() {
        (share(positions[index + 1]) * FRAC_PI_2).cos()
    } else {
        1.0
    }
}

#[test]
fn n11_3_a_blend_keeps_its_power() {
    let _turn = turn();
    for positions in [
        vec![0.0, 0.5, 1.0],
        vec![0.0, 0.3, 0.45, 1.0],
        vec![0.0, 1.0],
    ] {
        let input = source(KLANG_MOD_SOURCE_RTPC, 0);
        let last = positions.len() - 1;
        let mut power = Vec::new();
        for index in 0..=last {
            // Every child alone, because the sum of constants says nothing about power.
            let (low, high) = (
                positions[index.saturating_sub(1)],
                positions[(index + 1).min(last)],
            );
            let child = KlangModRoute {
                layer_mask: 1 << index,
                curve: 10 + index as u32,
                curve_min: low as f32,
                curve_max: high as f32,
                ..route(input, KLANG_MOD_WEIGHT)
            };
            let define = |engine: &Engine| {
                rtpc(engine, 0, |desc| {
                    (desc.seek_up_per_s, desc.seek_down_per_s) = (0.5, 0.5);
                });
                curve(engine, 10 + index as u32, |t| {
                    weight(&positions, index, low + t * (high - low))
                });
            };
            let meter = Meter::new(&[child], &[index as u32], define, |_, _| {});
            set(&meter.engine, 0, 1.0);
            let gain = meter.gain(400);
            let gain = &gain[meter.latency()..];
            power.resize(gain.len(), 0.0);
            for (sum, x) in power.iter_mut().zip(gain) {
                *sum += x * x;
            }
        }
        let edge = |pick: fn(f64, f64) -> f64, first: f64| {
            power.iter().map(|x| 0.5 * db(*x)).fold(first, pick)
        };
        let (low, high) = (edge(f64::min, f64::MAX), edge(f64::max, f64::MIN));
        println!("N11.3: children at {positions:?}: power sum {low:+.4} to {high:+.4} dB");
        assert!(low >= -0.1 && high <= 0.1);
    }
}

// ---- N11.4 -------------------------------------------------------------------------------------

/// Section 5.3. The C# side (`KlangShuffle`) has to give the same sequence.
struct Shuffle {
    count: u32,
    window: usize,
    seed: u64,
    draws: u64,
    bag: u64,
    last: Vec<u32>,
}

fn splitmix64(x: u64) -> u64 {
    let x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let x = (x ^ x >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let x = (x ^ x >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ x >> 31
}

impl Shuffle {
    fn new(count: u32, no_repeat: u32, seed: u64) -> Self {
        Self {
            count,
            window: no_repeat.min(count - 1) as usize,
            seed,
            draws: 0,
            bag: 0,
            last: Vec::new(),
        }
    }

    fn draw(&mut self) -> u32 {
        if self.bag == 0 {
            self.bag = u64::MAX >> (64 - self.count);
        }
        let recent = self.last.iter().fold(0u64, |mask, pick| mask | 1 << pick);
        let mut eligible = self.bag & !recent;
        let random = splitmix64(self.seed.wrapping_add(self.draws)) >> 32;
        self.draws += 1;
        for _ in 0..(random * u64::from(eligible.count_ones())) >> 32 {
            eligible &= eligible - 1;
        }
        let pick = eligible.trailing_zeros();
        self.bag &= !(1 << pick);
        self.last.push(pick);
        if self.last.len() > self.window {
            self.last.remove(0);
        }
        pick
    }
}

#[test]
fn n11_4_a_shuffle_repeats_nothing_too_soon() {
    let _turn = turn();
    let cases: Vec<(u32, u32)> = (2..=64)
        .flat_map(|n| (0..=8).map(move |w| (n, w)))
        .collect();
    let draws = 1_000_000usize.div_ceil(cases.len());
    let mut total = 0;
    for (count, no_repeat) in &cases {
        let mut shuffle = Shuffle::new(*count, *no_repeat, u64::from(count * 100 + no_repeat));
        let (mut counts, mut last) = ([0u32; 64], [usize::MAX; 64]);
        for index in 0..draws {
            let pick = shuffle.draw() as usize;
            let what = format!("n {count}, w {no_repeat}, draw {index}: {pick}");
            assert!(pick < *count as usize, "{what}");
            let gap = index.wrapping_sub(last[pick]);
            assert!(last[pick] == usize::MAX || gap > shuffle.window, "{what}");
            last[pick] = index;
            counts[pick] += 1;
            let used = &counts[..*count as usize];
            let spread = used.iter().max().unwrap() - used.iter().min().unwrap();
            assert!(spread <= 1, "{what}: {used:?}");
            total += 1;
        }
    }
    println!(
        "N11.4: {total} draws, {} pairs of n and w: no early repeat, counts differ by 1 at most",
        cases.len()
    );
    // The same numbers stand in the test of the C# side.
    let mut five = Shuffle::new(5, 2, 1_234);
    let first: Vec<u32> = (0..20).map(|_| five.draw()).collect();
    println!("N11.4: n 5, w 2, seed 1234: {first:?}");
    let mut sum = 0u64;
    let mut large = Shuffle::new(64, 8, 0xDEAD_BEEF_0000_0001);
    for _ in 0..10_000 {
        sum = sum.wrapping_mul(31).wrapping_add(u64::from(large.draw()));
    }
    println!("N11.4: n 64, w 8, seed 0xDEADBEEF00000001: checksum {sum:#018x}");
}

// ---- N11.5 -------------------------------------------------------------------------------------

#[test]
fn n11_5_a_virtual_voice_bends_like_a_real_one() {
    let _turn = turn();
    let engine = Engine::new(|_| {}).unwrap();
    modulator(&engine, 0, KLANG_MODULATOR_LFO, |desc| {
        (desc.rate_hz, desc.depth) = (5.3, 7.0);
    });
    modulator(&engine, 1, KLANG_MODULATOR_LFO, |desc| {
        (desc.waveform, desc.rate_hz, desc.depth) = (KLANG_LFO_SMOOTH_RANDOM, 11.0, 2.0);
    });
    let routes = [0, 1].map(|index| {
        let input = source(KLANG_MOD_SOURCE_MODULATOR, index);
        route(input, KLANG_MOD_PITCH_SEMITONES)
    });
    define(&engine, 0, &defaults::event_rules(), &routes);
    let clip = clip(&engine, &sine(441.0, 0.2, 48_000 * 30));
    let [hidden, heard] = [0, 1].map(|_| {
        let desc = KlangInstanceDesc {
            seed: 99,
            ..start(0, clip)
        };
        let (id, _) = begin(&engine, &desc, None);
        engine.play(&layer(id, 0, clip), None).unwrap()
    });
    let gain = |value: f32| {
        let gain = KlangVoiceCommand {
            param_mask: KLANG_VOICE_PARAM_GAIN,
            gain: value,
            ..order(KLANG_VOICE_CMD_SET_PARAMS, hidden)
        };
        engine.submit(&mut [gain]);
    };
    let same = |blocks: usize, state: u32| {
        for _ in 0..blocks {
            run(&engine, 1, 256, |_| {}, |_| {});
            let [a, b] = [hidden, heard].map(|voice| engine.state(voice).unwrap());
            assert_eq!(a.playhead_q32, b.playhead_q32);
            assert_eq!((a.state, b.state), (state, KLANG_VOICE_STATE_REAL));
        }
    };
    same(20, KLANG_VOICE_STATE_REAL);
    gain(0.0);
    run(&engine, 20, 256, |_| {}, |_| {});
    // 1,875 blocks of 256 are 10 s.
    same(1_875, KLANG_VOICE_STATE_VIRTUAL);
    let away = engine.state(hidden).unwrap().playhead_q32;
    gain(1.0);
    run(&engine, 20, 256, |_| {}, |_| {});
    same(100, KLANG_VOICE_STATE_REAL);
    println!(
        "N11.5: after 10 s without a lane both voices are at frame {:.6}, bit for bit",
        away as f64 / 2f64.powi(32)
    );
    assert_ne!(away as u32, 0, "the pitch never moved");
}

// ---- N11.6 -------------------------------------------------------------------------------------

/// 128 real voices, with 8 routes each or as plain voices.
fn crowd(modulated: bool) -> Engine {
    let engine = Engine::new(|config| {
        config.max_real_voices = 128;
        config.max_virtual_voices = 512;
    })
    .unwrap();
    let clip = clip(&engine, &sine(441.0, 0.01, 48_000));
    curve(&engine, 0, |t| t * t);
    for id in 0..8 {
        rtpc(&engine, id, |desc| {
            desc.flags = if id < 2 { KLANG_RTPC_FLAG_INSTANCE } else { 0 };
            (desc.seek_up_per_s, desc.seek_down_per_s) = (0.01, 0.01);
        });
        let wave = KLANG_LFO_SINE + id % (KLANG_LFO_SMOOTH_RANDOM + 1);
        modulator(&engine, id, KLANG_MODULATOR_LFO, |desc| {
            (desc.waveform, desc.rate_hz) = (wave, 1.0 + id as f32);
        });
    }
    modulator(&engine, 8, KLANG_MODULATOR_ENVELOPE, |desc| {
        desc.attack_ms = 60_000.0
    });
    let kinds = [
        (KLANG_MOD_SOURCE_RTPC, 0, KLANG_MOD_GAIN_DB),
        (KLANG_MOD_SOURCE_RTPC, 5, KLANG_MOD_WEIGHT),
        (KLANG_MOD_SOURCE_MODULATOR, 0, KLANG_MOD_PITCH_SEMITONES),
        (KLANG_MOD_SOURCE_MODULATOR, 5, KLANG_MOD_PITCH_SEMITONES),
        (KLANG_MOD_SOURCE_MODULATOR, 1, KLANG_MOD_PAN),
        (KLANG_MOD_SOURCE_MODULATOR, 8, KLANG_MOD_GAIN_DB),
        (
            KLANG_MOD_SOURCE_BUILTIN,
            KLANG_BUILTIN_AGE_S,
            KLANG_MOD_REVERB_SEND_DB,
        ),
        (KLANG_MOD_SOURCE_CONSTANT, 0, KLANG_MOD_GAIN_DB),
    ];
    let routes = kinds.map(|(kind, index, target)| KlangModRoute {
        curve: if index == 0 { 0 } else { KLANG_CURVE_LINEAR },
        scale: 0.1,
        offset: 0.5,
        ..route(source(kind, index), target)
    });
    define(&engine, 0, &defaults::event_rules(), &routes);
    for index in 0..128u32 {
        let mut command = layer(0, 0, clip);
        if modulated {
            let (id, _) = begin(&engine, &start(0, clip), None);
            command = layer(id, 0, clip);
            let value = [KlangParamValue {
                param: 0,
                value: 1.0,
            }];
            // SAFETY: the pointer is that of an array with one entry.
            ok(unsafe { klang_instance_set_rtpcs(engine.handle(), id, value.as_ptr(), 1) })
                .unwrap();
        } else {
            (command.flags, command.user_data) = (0, 0);
            // A bent voice needs the resampler, whoever bends it.
            command.pitch = 1.01;
        }
        command.flags |= KLANG_VOICE_FLAG_NEVER_VIRTUAL;
        command.loop_count = -1;
        command.source_offset_frames = u64::from(index) * 300;
        engine.play(&command, None).unwrap();
        if index % 16 == 0 {
            run(&engine, 1, 256, |_| {}, |_| {});
        }
    }
    run(&engine, 40, 256, |_| {}, |_| {});
    assert_eq!(engine.telemetry().unwrap().real_voices, 128);
    engine
}

#[test]
fn n11_6_128_voices_with_8_routes_each() {
    const BLOCKS: usize = 6_000;
    let _turn = turn();
    let engines = [crowd(false), crowd(true)];
    let mut times = [Vec::with_capacity(BLOCKS), Vec::with_capacity(BLOCKS)];
    let mut audio = [0f32; 512];
    let mut heap = 0;
    // Block by block in turns, so that a busy machine hits both alike.
    for index in 0..BLOCKS {
        for (engine, times) in engines.iter().zip(&mut times) {
            let before = heap_operations();
            let clock = Instant::now();
            engine.render(&mut audio).unwrap();
            times.push(clock.elapsed().as_secs_f64() * 1e6);
            heap += heap_operations() - before;
            if index % 16 == 0 {
                engine.update().unwrap();
            }
        }
    }
    let [plain, full] = times.map(|mut times| {
        times.sort_by(f64::total_cmp);
        [times.len() / 2, times.len() * 95 / 100].map(|index| times[index])
    });
    let cost = full[0] - plain[0];
    println!(
        "N11.6: 128 voices, 256 frames: {:.1} µs plain, {:.1} µs with 8 routes each: {cost:.1} µs \
         more (median), {:.1} µs at p95; {heap} allocations",
        plain[0],
        full[0],
        full[1] - plain[1]
    );
    assert_eq!(heap, 0);
    assert!(cost <= 40.0 || cfg!(debug_assertions), "{cost}");
}

/// Largest step of the left channel.
fn max_step(x: &[f32]) -> f32 {
    x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
}

#[test]
fn n11_6_no_target_clicks() {
    let _turn = turn();
    // Name, target, value before and after the jump.
    let targets = [
        ("gain", KLANG_MOD_GAIN_DB, 0.0, -60.0),
        ("pitch", KLANG_MOD_PITCH_SEMITONES, 0.0, -12.0),
        ("low-pass", KLANG_MOD_LOWPASS_OCTAVES, 0.0, -9.0),
        ("high-pass", KLANG_MOD_HIGHPASS_OCTAVES, 0.0, 9.0),
        ("pan", KLANG_MOD_PAN, 0.0, 1.0),
        ("width", KLANG_MOD_WIDTH, 0.0, -1.0),
        ("reverb send", KLANG_MOD_REVERB_SEND_DB, -80.0, 0.0),
        ("delay send", KLANG_MOD_DELAY_SEND_DB, -80.0, 0.0),
        ("spread", KLANG_MOD_SPREAD_DEG, 0.0, 180.0),
        ("HDR level", KLANG_MOD_HDR_LEVEL_DB, 0.0, 12.0),
        ("weight", KLANG_MOD_WEIGHT, 1.0, 0.0),
    ];
    for (hz, amplitude, limit) in [(1_000.0, 0.25, 1.5), (100.0, 0.4, 2.0)] {
        let period = (RATE / hz) as u64;
        for (name, target, from, to) in targets {
            let mut worst = 0f32;
            for (from, to) in [(from, to), (to, from)] {
                for eighth in 0..8 {
                    let offset = eighth * period / 8;
                    worst = worst.max(jump(hz, amplitude, target, (from, to), offset, name));
                }
            }
            println!("N11.6: {hz} Hz, {name}: step {worst:.2} x the steady one");
            assert!(worst <= limit, "{hz} Hz, {name}: {worst}");
        }
    }

    /// Largest step around a jump of the input, as a multiple of the largest one before or after it.
    fn jump(
        hz: f64,
        amplitude: f64,
        target: u32,
        (from, to): (f32, f32),
        offset: u64,
        name: &str,
    ) -> f32 {
        let engine = Engine::new(|_| {}).unwrap();
        // Different channels, so that the width matters.
        let tone = sine(hz, amplitude, 96_000);
        let stereo: Vec<f32> = tone.iter().flat_map(|x| [*x, -0.3 * x]).collect();
        let clip = if target == KLANG_MOD_WIDTH {
            engine.clip(clip_desc(2, 0), &stereo).unwrap()
        } else {
            clip(&engine, &tone)
        };
        rtpc(&engine, 0, |desc| {
            (desc.min_value, desc.max_value) = (from.min(to), from.max(to));
            desc.default_value = from;
        });
        define(
            &engine,
            0,
            &defaults::event_rules(),
            &[route(source(KLANG_MOD_SOURCE_RTPC, 0), target)],
        );
        if target == KLANG_MOD_HDR_LEVEL_DB {
            // No window to push up: the level alone.
            let hdr = KlangHdrConfig {
                window_top_db: 0.0,
                max_top_db: 0.0,
                ..defaults::hdr()
            };
            // SAFETY: the configuration is a live reference.
            ok(unsafe { klang_engine_set_hdr(engine.handle(), &hdr) }).unwrap();
        }
        let spatial = KlangSpatialParams {
            mode: KLANG_SPATIAL_HRTF,
            ..at(1.0)
        };
        let spatial = (target == KLANG_MOD_SPREAD_DEG).then_some(&spatial);
        let (id, _) = begin(&engine, &start(0, clip), spatial);
        let voice = KlangVoiceCommand {
            source_offset_frames: offset,
            // Something to multiply.
            reverb_send: f32::from(target == KLANG_MOD_REVERB_SEND_DB),
            delay_send: f32::from(target == KLANG_MOD_DELAY_SEND_DB),
            highpass_hz: 20.0,
            lowpass_hz: 19_000.0,
            ..layer(id, 0, clip)
        };
        engine.play(&voice, spatial).unwrap();
        let mut left = Vec::new();
        let mut render = |blocks| {
            run(
                &engine,
                blocks,
                256,
                |audio| left.extend(audio.iter().step_by(2).copied()),
                |_| {},
            );
        };
        render(80);
        set(&engine, 0, to);
        render(100);
        // The jump is at 20,480.
        let (before, after) = (&left[12_000..20_000], &left[36_000..44_000]);
        let rms = |x: &[f32]| (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt();
        let (old, new) = (rms(before), rms(after));
        // Ears do not hear where 100 Hz come from, and neither does an HRTF.
        let same =
            target == KLANG_MOD_PITCH_SEMITONES || target == KLANG_MOD_SPREAD_DEG && hz < 500.0;
        assert!(
            (old - new).abs() > 0.02 * old.max(new) || same,
            "{name} did nothing: {old} {new}"
        );
        max_step(&left[20_000..30_000]) / max_step(before).max(max_step(after))
    }
}

/// Shapes with edges at block rate, on every target that reaches the gain.
#[test]
fn n11_6_square_and_saw_do_not_click() {
    let _turn = turn();
    for (name, waveform) in [("square", KLANG_LFO_SQUARE), ("saw", KLANG_LFO_SAW)] {
        let engine = Engine::new(|_| {}).unwrap();
        modulator(&engine, 0, KLANG_MODULATOR_LFO, |desc| {
            (desc.waveform, desc.rate_hz) = (waveform, 7.3);
        });
        let half = KlangModRoute {
            scale: 0.5,
            offset: 0.5,
            ..route(source(KLANG_MOD_SOURCE_MODULATOR, 0), KLANG_MOD_WEIGHT)
        };
        define(&engine, 0, &defaults::event_rules(), &[half]);
        let tone = sine(1_000.0, 0.25, 96_000);
        let clip = clip(&engine, &tone);
        let (id, _) = begin(&engine, &start(0, clip), None);
        engine.play(&layer(id, 0, clip), None).unwrap();
        let mut left = Vec::new();
        let heard = |audio: &[f32]| left.extend(audio.iter().step_by(2).copied());
        run(&engine, 300, 256, heard, |_| {});
        let ratio = max_step(&left[1_000..]) / max_step(&tone);
        println!("N11.6: {name} on the weight: step {ratio:.2} x the steady one");
        assert!(ratio <= 1.5);
    }
    // TAU keeps the tone honest: one period of it is 48 frames.
    assert!((TAU * 1_000.0 / RATE * 48.0 - TAU).abs() < 1e-9);
}
