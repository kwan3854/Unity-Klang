//! Gate N8 (SPEC 04 section 11.1): admission, polyphony and the HDR window. Run it with
//! `cargo test --release -p klang-bench --test n08_admission -- --nocapture --test-threads=1`.

#![allow(clippy::unwrap_used, clippy::panic)]

mod n08_shared;

use klang_bench::engine::Engine;
use klang_bench::{CountingAllocator, heap_operations};
use klang_core::abi::*;
use klang_core::clip::ClipData;
use klang_core::defaults;
use klang_core::rt::Rng;
use klang_ffi::*;
use n08_shared::*;
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::time::Instant;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

// ---- N8.1 --------------------------------------------------------------------------------------

/// The 50 bricks of section 3.3, 400 times.
#[test]
fn n8_1_fifty_bricks() {
    const SEEDS: u32 = 400;
    let _turn = turn();
    // A tone of -14 dBFS RMS and 0.9 s.
    let brick = sine(997.0, 10f64.powf(-14.0 / 20.0) * 2f64.sqrt(), 43_200);
    let [
        mut started,
        mut culled,
        mut cooldown,
        mut refused,
        mut stolen,
    ] = [0u32; 5];
    let (mut most, mut most_voices, mut loops) = (0, 0, 0);
    for seed in 1..=SEEDS {
        let engine = Engine::new(|_| {}).unwrap();
        let clip = clip(&engine, &brick);
        let rules = KlangEventRules {
            max_polyphony: 8,
            steal_policy: KLANG_STEAL_QUIETEST,
            cooldown_ms: 20.0,
            audibility_cull_db: -45.0,
            max_distance_m: 60.0,
            ..defaults::event_rules()
        };
        define(&engine, 0, &rules, &[]);
        define(&engine, 1, &rules, &[]);
        let mut rng = Rng::new(seed);
        let mut unit = move || f64::from(rng.bipolar()) * 0.5 + 0.5;
        let mut impacts: Vec<_> = (0..50)
            .map(|_| (unit() * 0.6, 3.0 + unit() * 37.0, -18.0 + unit() * 18.0))
            .collect();
        impacts.sort_by(|a, b| a.0.total_cmp(&b.0));

        // A river far beyond every limit.
        let river = KlangInstanceDesc {
            flags: KLANG_INSTANCE_FLAG_LOOP,
            gain: 0.01,
            ..start(1, clip)
        };
        loops += u32::from(begin(&engine, &river, Some(&at(61.0 + seed as f32))).0 != 0);

        let (mut live, mut next) = (0i32, 0);
        for step in 0..1_200 {
            let now = f64::from(step) * QUANTUM as f64 / RATE;
            while let Some((_, distance, level)) = impacts.get(next).filter(|x| x.0 <= now) {
                next += 1;
                let spatial = at(*distance as f32);
                let desc = KlangInstanceDesc {
                    gain: 10f64.powf(level / 20.0) as f32,
                    user_data: 7,
                    ..start(0, clip)
                };
                let (id, admission) = begin(&engine, &desc, Some(&spatial));
                match admission.result {
                    KLANG_ADMIT_OK => live += 1,
                    KLANG_ADMIT_STOLE => stolen += 1,
                    KLANG_ADMIT_COOLDOWN => cooldown += 1,
                    KLANG_ADMIT_CULLED_AUDIBILITY => culled += 1,
                    KLANG_ADMIT_POLYPHONY => refused += 1,
                    other => panic!("{other}"),
                }
                if id != 0 {
                    started += 1;
                    let voice = KlangVoiceCommand {
                        gain: desc.gain,
                        ..layer(id, 0, clip)
                    };
                    engine.play(&voice, Some(&spatial)).unwrap();
                    assert_eq!(live as u32, admission.live, "seed {seed}");
                }
                most = most.max(live);
            }
            let ended = |event: &KlangEvent| {
                let own = event.kind == KLANG_EVENT_INSTANCE_ENDED && event.user_data == 7;
                live -= i32::from(own && event.detail != KLANG_END_STOLEN);
            };
            run(&engine, 1, QUANTUM, |_| {}, ended);
            most_voices = most_voices.max(engine.telemetry().unwrap().real_voices);
        }
        assert_eq!((live, next), (0, 50), "seed {seed}");
    }
    let mean = |count: u32| f64::from(count) / f64::from(SEEDS);
    println!(
        "N8.1: started {:.2}, culled {:.2}, cooldown {:.2}, stolen {:.2}, refused {:.2}; at most \
         {most} live and {most_voices} real voices; {loops} of {SEEDS} far loops started",
        mean(started),
        mean(culled),
        mean(cooldown),
        mean(stolen),
        mean(refused)
    );
    assert!(most <= 8, "{most}");
    assert!((mean(started) - 10.2).abs() <= 1.0, "{}", mean(started));
    assert_eq!(loops, SEEDS);
}

// ---- N8.2 --------------------------------------------------------------------------------------

/// An instance as section 3.2 describes it.
#[derive(Clone, Copy, Debug)]
struct Model {
    id: KlangInstanceId,
    event: u32,
    emitter: u64,
    level: i32,
    distance: u32,
}

/// Index of the victim among `scope`, which is in the order of the starts.
fn victim(policy: u32, scope: &[(usize, Model)], new: &Model) -> Option<usize> {
    let first = |better: &dyn Fn(&Model, &Model) -> bool| {
        let mut best = scope.first()?;
        for item in scope {
            if better(&item.1, &best.1) {
                best = item;
            }
        }
        Some(*best)
    };
    match policy {
        KLANG_STEAL_OLDEST => scope.first().map(|item| item.0),
        KLANG_STEAL_QUIETEST => first(&|a, b| a.level < b.level)
            .filter(|item| new.level > item.1.level)
            .map(|item| item.0),
        KLANG_STEAL_FURTHEST => first(&|a, b| a.distance > b.distance)
            .filter(|item| new.distance < item.1.distance)
            .map(|item| item.0),
        _ => None,
    }
}

#[test]
fn n8_2_every_victim_is_the_one_of_the_table() {
    const EVENT_LIMIT: usize = 4;
    const GROUP_LIMIT: usize = 6;
    let _turn = turn();
    let (mut cases, mut starts, mut thefts, mut refusals) = (0, 0, 0, 0);
    for policy in KLANG_STEAL_REJECT..=KLANG_STEAL_FURTHEST {
        for scope in [KLANG_SCOPE_GLOBAL, KLANG_SCOPE_EMITTER] {
            for group in [None]
                .into_iter()
                .chain((KLANG_STEAL_REJECT..=KLANG_STEAL_FURTHEST).map(Some))
            {
                cases += 1;
                let what = format!("policy {policy}, scope {scope}, group {group:?}");
                let engine = Engine::new(|_| {}).unwrap();
                let clip = clip(&engine, &sine(997.0, 0.2, 24_000));
                if let Some(policy) = group {
                    let limit = GROUP_LIMIT as u32;
                    ok(klang_polyphony_group_define(
                        engine.handle(),
                        5,
                        limit,
                        policy,
                    ))
                    .unwrap();
                }
                let rules = KlangEventRules {
                    // Half of the instances never get a voice.
                    flags: KLANG_RULE_FLAG_KEEP_OPEN,
                    max_polyphony: EVENT_LIMIT as u32,
                    steal_policy: policy,
                    scope,
                    group: if group.is_some() { 5 } else { 0 },
                    ..defaults::event_rules()
                };
                define(&engine, 0, &rules, &[]);
                define(&engine, 1, &rules, &[]);

                let mut rng = Rng::new(cases);
                let mut pick = move |count: u32| (rng.next_u32() >> 8) % count;
                let mut live: Vec<Model> = Vec::new();
                // What each instance has to end with.
                let mut fate: HashMap<u64, u32> = HashMap::new();
                let mut ended: Vec<(u64, u32)> = Vec::new();
                for turn in 0..400u64 {
                    let new = Model {
                        id: 0,
                        event: pick(2),
                        emitter: u64::from(pick(3)),
                        // Few values, so that there are many ties.
                        level: -6 * pick(5) as i32,
                        distance: [2, 5, 9, 20][pick(4) as usize],
                    };
                    let mine = |other: &Model| {
                        other.event == new.event
                            && (scope == KLANG_SCOPE_GLOBAL || other.emitter == new.emitter)
                    };
                    let numbered = || live.iter().copied().enumerate();
                    let own: Vec<_> = numbered().filter(|item| mine(&item.1)).collect();
                    let mut gone = Vec::new();
                    let mut expected = KLANG_ADMIT_OK;
                    if own.len() >= EVENT_LIMIT {
                        match victim(policy, &own, &new) {
                            Some(index) => gone.push(index),
                            None => expected = KLANG_ADMIT_POLYPHONY,
                        }
                    }
                    if expected == KLANG_ADMIT_OK
                        && let Some(policy) = group
                    {
                        let all: Vec<_> =
                            numbered().filter(|item| !gone.contains(&item.0)).collect();
                        if all.len() >= GROUP_LIMIT {
                            match victim(policy, &all, &new) {
                                Some(index) => gone.push(index),
                                None => (expected, gone) = (KLANG_ADMIT_GROUP, Vec::new()),
                            }
                        }
                    }
                    let stolen = gone.first().map_or(0, |index| live[*index].id);
                    if stolen != 0 {
                        expected = KLANG_ADMIT_STOLE;
                    }

                    let desc = KlangInstanceDesc {
                        emitter: new.emitter,
                        user_data: 1_000 + turn,
                        gain: 10f32.powf(new.level as f32 / 20.0),
                        ..start(new.event, clip)
                    };
                    let spatial = KlangSpatialParams {
                        spatial_blend: 0.0,
                        ..at(new.distance as f32)
                    };
                    let (id, admission) = begin(&engine, &desc, Some(&spatial));
                    assert_eq!(
                        (admission.result, admission.stolen),
                        (expected, stolen),
                        "{what}, start {turn}: {new:?} among {live:?}"
                    );
                    assert_eq!(id != 0, expected <= KLANG_ADMIT_STOLE, "{what}");
                    gone.sort_unstable();
                    for index in gone.iter().rev() {
                        let old = live.remove(*index);
                        thefts += 1;
                        *fate.get_mut(&old.id).unwrap() = KLANG_END_STOLEN;
                        // Nothing starts in an instance that is on its way out.
                        let late = engine.play(&layer(old.id, 0, clip), None);
                        assert_eq!(late, Err(KlangStatus::InvalidHandle), "{what}");
                    }
                    if id == 0 {
                        refusals += 1;
                    } else {
                        starts += 1;
                        live.push(Model { id, ..new });
                        fate.insert(id, KLANG_END_STOPPED);
                        let count = live.iter().filter(|other| mine(other)).count();
                        assert_eq!(admission.live as usize, count, "{what}");
                        if turn % 2 == 0 {
                            let voice = KlangVoiceCommand {
                                gain: desc.gain,
                                loop_count: -1,
                                ..layer(id, 0, clip)
                            };
                            engine.play(&voice, Some(&spatial)).unwrap();
                        }
                    }
                    if turn % 7 == 3 && !live.is_empty() {
                        let old = live.remove(pick(live.len() as u32) as usize);
                        ok(klang_instance_stop(engine.handle(), old.id, 3.0)).unwrap();
                    }
                    let end = |event: &KlangEvent| {
                        if event.kind == KLANG_EVENT_INSTANCE_ENDED {
                            ended.push((event.user_data, event.detail));
                        }
                    };
                    run(&engine, 1, 256, |_| {}, end);
                }
                for old in &live {
                    ok(klang_instance_stop(engine.handle(), old.id, 3.0)).unwrap();
                }
                let end = |event: &KlangEvent| {
                    if event.kind == KLANG_EVENT_INSTANCE_ENDED {
                        ended.push((event.user_data, event.detail));
                    }
                };
                run(&engine, 20, 256, |_| {}, end);
                // One report each, and every id is dead afterwards.
                assert_eq!(ended.len(), fate.len(), "{what}");
                let count = |reason: u32| fate.values().filter(|x| **x == reason).count();
                let reported = |reason: u32| ended.iter().filter(|x| x.1 == reason).count();
                for reason in [KLANG_END_STOLEN, KLANG_END_STOPPED] {
                    assert_eq!(count(reason), reported(reason), "{what}");
                }
                let mut names: Vec<_> = ended.iter().map(|x| x.0).collect();
                names.sort_unstable();
                names.dedup();
                assert_eq!(names.len(), ended.len(), "{what}");
                for id in fate.keys() {
                    let status = klang_instance_stop(engine.handle(), *id, 0.0);
                    assert_eq!(status, KlangStatus::InvalidHandle, "{what}");
                }
                assert_eq!(engine.telemetry().unwrap().virtual_voices, 0, "{what}");
            }
        }
    }
    println!(
        "N8.2: {cases} combinations of policy, scope and group: {starts} starts, {thefts} victims \
         and {refusals} refusals as in the table, one report per instance"
    );
    assert!(thefts > 1_000 && refusals > 1_000);
}

// ---- N8.3 --------------------------------------------------------------------------------------

/// The example of section 3.4, with the window read after every quantum.
#[test]
fn n8_3_the_window_follows_the_explosion() {
    const LENGTH: usize = 38_400;
    let _turn = turn();
    let level = |db: f64| 10f64.powf(db / 20.0) * 2f64.sqrt();
    let config = klang_core::engine::default_config();
    let (mut control, mut renderer) = klang_core::engine::create(&config).unwrap();
    let latency = control.info().latency_frames as usize;
    let mut add = |pcm: &[f32]| {
        let desc = KlangClipDesc {
            struct_size: size_of::<KlangClipDesc>() as u32,
            format: KLANG_FORMAT_F32,
            channels: 1,
            sample_rate: 48_000,
            frame_count: pcm.len() as u64,
            ..Default::default()
        };
        // SAFETY: the slice is as long as the description says, and it is copied.
        let clip = unsafe { ClipData::build(&desc, pcm.as_ptr().cast()) }.unwrap();
        control.add_clip(Box::new(clip)).unwrap()
    };
    // The example has levels that do not move, so whole periods fit into every entry of the level
    // table, and all periods are the same bit for bit. The hold starts with the slightest decay.
    let mut tone_of = |period: usize, db: f64, frames: usize| {
        let once = sine(RATE / period as f64, level(db), period);
        add(&once.repeat(frames / period))
    };
    let wind = tone_of(128, -30.0, 4 * 48_000);
    let blast = tone_of(32, -14.0, LENGTH);
    let start_of = |control: &mut klang_core::engine::Controller, event, bus, clip| {
        let desc = KlangInstanceDesc {
            bus,
            ..start(event, clip)
        };
        let (id, _) = control
            .feature(|features, desk| features.instances.begin(&desc, None, &features.hdr, desk))
            .unwrap();
        let voice = KlangVoiceCommand {
            bus,
            ..layer(id, 0, clip)
        };
        control.play(&voice, None).unwrap()
    };
    control.feature(|features, desk| {
        features.hdr.configure(&defaults::hdr(), desk).unwrap();
        for (event, hdr_level_db) in [(0, 0.0), (1, 24.0)] {
            let rules = KlangEventRules {
                hdr_level_db,
                ..defaults::event_rules()
            };
            let modulation = &mut features.modulation;
            features
                .instances
                .define_event(event, Some(&rules), &[], modulation, desk)
                .unwrap();
        }
    });

    let (mut left, mut window, mut limited) = (Vec::new(), Vec::new(), Vec::new());
    start_of(&mut control, 0, KLANG_BUS_AMBIENCE, wind);
    let mut block = [0f32; 2 * QUANTUM];
    // The explosion starts after half a second.
    for quantum in 0..2_625 {
        if quantum == 375 {
            start_of(&mut control, 1, KLANG_BUS_SFX, blast);
        }
        renderer.render_interleaved(&mut block, 2);
        control.update();
        left.extend(block.iter().step_by(2).copied());
        let stats = control.feature(|_, desk| desk.all_stats());
        window.push(f64::from(stats.audio.hdr.window_top_db));
        limited.push(control.telemetry().limiter_reduction_db.abs());
    }

    // Loudness is at most 256 frames old, so each edge may be that late.
    let rises = window.iter().position(|w| *w > -13.99).unwrap();
    let peak = window.iter().copied().fold(f64::MIN, f64::max);
    let falls = window.iter().rposition(|w| *w > peak - 0.01).unwrap() + 1;
    let late = |edge: usize, due: usize| edge as i64 - due as i64;
    // The release starts after 100 ms of hold, which are 75 quanta.
    let delays = (late(rises, 375), late(falls, 375 + LENGTH / QUANTUM + 75));
    assert!(
        (0..=4).contains(&delays.0) && (-1..=5).contains(&delays.1),
        "{delays:?}"
    );
    let dt = QUANTUM as f64 / RATE;
    let mut worst = 0f64;
    for (index, w) in window.iter().enumerate() {
        let since = |edge: usize| (index + 1).saturating_sub(edge) as f64 * dt;
        let ideal = if index < rises {
            -14.0
        } else if index < falls {
            10.0 - 24.0 * 10f64.powf(-since(rises) / 0.010)
        } else {
            (10.0 - 20.0 * since(falls)).max(-14.0)
        };
        worst = worst.max((w - ideal).abs());
        assert!(
            (w - ideal).abs() <= 0.5,
            "quantum {index}: {w} instead of {ideal}"
        );
    }

    // Level of a tone in 98.7 ms from `from` seconds on. Whole periods of both fit in there.
    let tone = |hz: f64, from: f64| {
        let first = latency + (from * RATE) as usize;
        let (mut a, mut b) = (0.0, 0.0);
        for (index, x) in left[first..first + 4_736].iter().enumerate() {
            let (sin, cos) = (TAU * hz * index as f64 / RATE).sin_cos();
            (a, b) = (a + f64::from(*x) * sin, b + f64::from(*x) * cos);
        }
        db(a.hypot(b) / 2_368.0 / 2f64.sqrt())
    };
    let before = tone(375.0, 0.3);
    println!(
        "N8.3: window within {worst:.3} dB of the closed form at all {} quanta, edges {delays:?} \
         quanta late; ambience {before:.2} dBFS before",
        window.len()
    );
    assert!((before + 30.0).abs() < 0.1);
    for step in 0..7 {
        let from = 0.55 + 0.1 * f64::from(step);
        let (loud, quiet) = (tone(1_500.0, from), tone(375.0, from) - before);
        // For its first milliseconds the explosion is up to 24 dB louder than the window lets it be
        // later. HDR replaces no limiter: the one in the master takes that, and needs a moment to
        // let go of it.
        let quanta = (from / dt) as usize..((from + 0.0987) / dt) as usize;
        let limiter = limited[quanta].iter().copied().fold(0f32, f32::max);
        println!(
            "  {from:.2} s: explosion {loud:.2} dBFS, ambience {quiet:+.2} dB, limiter {limiter:.2} dB"
        );
        if limiter > 0.5 {
            assert_eq!(step, 0, "the limiter is still at work");
        } else {
            assert!((loud + 14.0).abs() <= 0.5 && (quiet + 24.0).abs() <= 0.5);
        }
    }
    let after = tone(375.0, 2.7) - before;
    assert!(after.abs() < 0.1, "{after}");
}

// ---- N8.4 --------------------------------------------------------------------------------------

/// 99 % of all entries are below the result.
fn p99(mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    times[(times.len() * 99).div_ceil(100) - 1]
}

/// A limit in µs, so it only means something when nothing else runs. `check-all.sh` picks release
/// tests by the word "alloc", and this one must not be among them.
#[test]
fn n8_4_a_start_among_1024_is_fast() {
    for (what, p99, _) in starts_among_1024(20_000) {
        assert!(p99 < 5.0 || cfg!(debug_assertions), "{what}: {p99}");
    }
}

#[test]
fn n8_4_a_start_among_1024_never_allocates() {
    for (what, _, heap) in starts_among_1024(5_000) {
        assert_eq!(heap, 0, "{what}");
    }
}

/// 99th percentile in µs and heap operations of `starts` starts in each situation.
fn starts_among_1024(starts: usize) -> [(&'static str, f64, u64); 3] {
    const LIVE: usize = KLANG_MAX_INSTANCES as usize;
    let _turn = turn();
    let engine = Engine::new(|_| {}).unwrap();
    let clip = clip(&engine, &sine(997.0, 0.2, 24_000));
    let group =
        klang_polyphony_group_define(engine.handle(), 1, LIVE as u32 - 1, KLANG_STEAL_QUIETEST);
    ok(group).unwrap();
    // The event looks at all of them for its own limit, and the group does so again.
    let rules = KlangEventRules {
        flags: KLANG_RULE_FLAG_KEEP_OPEN,
        max_polyphony: LIVE as u32 - 1,
        steal_policy: KLANG_STEAL_QUIETEST,
        scope: KLANG_SCOPE_GLOBAL,
        cooldown_ms: 0.01,
        audibility_cull_db: -80.0,
        max_distance_m: 1_000.0,
        group: 1,
        ..defaults::event_rules()
    };
    define(&engine, 0, &rules, &[]);
    let open = KlangEventRules {
        max_polyphony: 0,
        group: 0,
        ..rules
    };
    define(&engine, 1, &open, &[]);
    let mut rng = Rng::new(8);
    let mut desc = |event| KlangInstanceDesc {
        gain: 0.1 + 0.9 * rng.bipolar().abs(),
        ..start(event, clip)
    };
    let quiet = |_: &[f32]| {};
    let advance = |engine: &Engine| run(engine, 1, QUANTUM, quiet, |_| {});
    for index in 0..LIVE - 1 {
        assert_ne!(begin(&engine, &desc(0), Some(&at(5.0))).0, 0);
        if index % 256 == 0 {
            advance(&engine);
        }
        advance(&engine);
    }

    let mut measure = |what: &'static str, event: u32, expected: &[u32]| {
        let (mut times, mut heap) = (Vec::with_capacity(starts), 0);
        let mut seen = [0usize; 8];
        while times.len() < starts {
            advance(&engine);
            let desc = KlangInstanceDesc {
                gain: 1.0 + times.len() as f32 * 1e-4,
                ..desc(event)
            };
            let spatial = at(5.0);
            let before = heap_operations();
            let clock = Instant::now();
            let (id, admission) = begin(&engine, &desc, Some(&spatial));
            times.push(clock.elapsed().as_secs_f64() * 1e6);
            heap += heap_operations() - before;
            assert!(
                expected.contains(&admission.result),
                "{what}: {admission:?}"
            );
            seen[admission.result as usize] += 1;
            if id != 0 && admission.stolen == 0 {
                ok(klang_instance_stop(engine.handle(), id, 0.0)).unwrap();
            }
        }
        let middle = {
            let mut sorted = times.clone();
            sorted.sort_by(f64::total_cmp);
            sorted[sorted.len() / 2]
        };
        let p99 = p99(times);
        println!("N8.4: {what}: median {middle:.2} µs, p99 {p99:.2} µs, {heap} allocations");
        (what, p99, heap)
    };
    let steal = measure("1,023 live, one of them goes", 0, &[KLANG_ADMIT_STOLE]);
    let last = measure("1,023 live, the last place", 1, &[KLANG_ADMIT_OK]);
    assert_ne!(begin(&engine, &start(1, clip), Some(&at(5.0))).0, 0);
    let full = measure("1,024 live, no place left", 1, &[KLANG_ADMIT_CAPACITY]);
    [steal, last, full]
}
