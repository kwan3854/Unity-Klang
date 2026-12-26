//! N12.4/5 and door listening material through the same ABI that Unity calls.
#![allow(clippy::unwrap_used)]
use klang_bench::{
    AudioReport, BlockTimes, CountingAllocator, engine::*, heap_operations, write_wav,
};
use klang_core::{abi::*, defaults};
use klang_ffi::*;
use std::{f32::consts::TAU, time::Instant};

#[global_allocator]
static HEAP: CountingAllocator = CountingAllocator;
const FS: u32 = 48000;

fn door(id: u32, a: u32, b: u32, x: f32, z: f32) -> KlangPortalDesc {
    KlangPortalDesc {
        id,
        room_a: a,
        room_b: b,
        center: [x, 0., z],
        right: [1., 0., 0.],
        up: [0., 1., 0.],
        half_width_m: 0.85,
        half_height_m: 1.2,
        openness: 1.,
        loss_db: [15., 24., 33.],
        ..Default::default()
    }
}
fn doors(e: &Engine, ds: &[KlangPortalDesc]) {
    assert_eq!(
        // SAFETY: count and pointer describe the same slice.
        unsafe { klang_portal_update(e.handle(), ds.as_ptr(), ds.len() as u32) },
        KlangStatus::Ok
    );
}
fn open(e: &Engine, id: u32, o: f32) {
    assert_eq!(
        // SAFETY: each input points at one value.
        unsafe { klang_portal_set_openness(e.handle(), &id, &o, 1) },
        KlangStatus::Ok
    );
}
fn room(e: &Engine, id: u64, r: u32) {
    assert_eq!(
        // SAFETY: each input points at one value.
        unsafe { klang_voice_set_room(e.handle(), &id, &r, 1) },
        KlangStatus::Ok
    );
}
fn paths(e: &Engine, v: u64) -> ([KlangPathInfo; 2], usize) {
    let (mut out, mut n) = ([KlangPathInfo::default(); 2], 0);
    assert_eq!(
        // SAFETY: two writable elements and a separate count.
        unsafe { klang_voice_get_paths(e.handle(), v, out.as_mut_ptr(), 2, &mut n) },
        KlangStatus::Ok
    );
    (out, n as usize)
}
fn listener(e: &Engine, r: u32, x: f32, z: f32) {
    assert_eq!(klang_listener_set_room(e.handle(), r), KlangStatus::Ok);
    e.set_listener(&KlangListenerParams {
        position: [x, 0., z],
        forward: [0., 0., 1.],
        up: [0., 1., 0.],
        ..Default::default()
    })
    .unwrap();
}
fn emitter(e: &Engine, clip: u64, p: [f32; 3], r: u32) -> u64 {
    let v = e
        .play(
            &KlangVoiceCommand {
                loop_count: -1,
                ..play(KLANG_SOURCE_CLIP, clip)
            },
            Some(&KlangSpatialParams {
                position: p,
                rolloff_factor: 0.,
                air_absorption: 0.,
                mode: KLANG_SPATIAL_STEREO_PAN,
                ..defaults::spatial()
            }),
        )
        .unwrap();
    room(e, v, r);
    v
}
fn engine(tone: bool) -> (Engine, u64) {
    let e = Engine::new(|_| {}).unwrap();
    let mut seed = 73u32;
    let mut low = 0.;
    let pcm: Vec<_> = (0..4800)
        .map(|i| {
            if tone {
                return 0.25118864 * (TAU * (i % 48) as f32 / 48.).sin();
            }
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            low = 0.72 * low + 0.28 * (seed as f32 / u32::MAX as f32 - 0.5);
            low
        })
        .collect();
    let clip = e.clip(clip_desc(1, pcm.len()), &pcm).unwrap();
    (e, clip)
}

#[test]
fn abi_snapshot_switches_both_ends_and_ranks_wall_rays() {
    let (e, c) = engine(true);
    let d = door(256, 1, 2, 0., 0.);
    doors(&e, &[d]);
    listener(&e, 1, 0., -0.1);
    let v = emitter(&e, c, [0., 0., 1.], 2);
    e.update().unwrap();
    let (p, n) = paths(&e, v);
    assert_eq!((n, p[0].kind, p[0].portals[0]), (1, KLANG_PATH_PORTAL, 256));
    open(&e, 256, 0.);
    assert_eq!(paths(&e, v).0, p);
    open(&e, 256, 1.);
    listener(&e, 1, 0., 0.);
    e.update().unwrap();
    assert_eq!(paths(&e, v).0[0].kind, KLANG_PATH_DIRECT);
    listener(&e, 1, 0., 0.2);
    e.update().unwrap();
    assert_eq!(paths(&e, v).0[0].kind, KLANG_PATH_DIRECT);
    e.set_spatial(
        &[v],
        &[KlangSpatialParams {
            position: [0., 0., 0.],
            ..defaults::spatial()
        }],
    )
    .unwrap();
    e.update().unwrap();
    assert_eq!(paths(&e, v).0[0].kind, KLANG_PATH_PORTAL);
    e.set_spatial(
        &[v],
        &[KlangSpatialParams {
            position: [0., 0., -1.],
            ..defaults::spatial()
        }],
    )
    .unwrap();
    e.set_acoustics(
        v,
        &KlangAcousticState {
            direct_occlusion: 0.25,
            transmission_lpf_hz: 2800.,
            ..Default::default()
        },
    )
    .unwrap();
    open(&e, 256, 0.);
    listener(&e, 2, 0., 1.);
    room(&e, v, 1);
    e.update().unwrap();
    let (p, n) = paths(&e, v);
    assert_eq!(
        (p[0].kind, p[1].kind, n),
        (KLANG_PATH_TRANSMISSION, KLANG_PATH_PORTAL, 2)
    );
    assert!((p[1].loss_db[1] - 24.).abs() < 0.01);
    doors(
        &e,
        &[KlangPortalDesc {
            id: 256,
            ..Default::default()
        }],
    );
    assert_eq!(paths(&e, v).0, p);
    e.update().unwrap();
    assert_eq!(paths(&e, v).1, 1);
}

fn render(e: &Engine, out: &mut [f32]) {
    let before = heap_operations();
    e.render(out).unwrap();
    assert_eq!(heap_operations(), before);
}
#[test]
fn n12_4_open_and_close_without_clicks_or_allocations() {
    let (e, c) = engine(true);
    listener(&e, 1, 0., -2.);
    doors(&e, &[door(1, 1, 2, 0., 0.)]);
    let v = emitter(&e, c, [0., 0., 2.], 2);
    open(&e, 1, 0.);
    e.update().unwrap();
    let mut block = [0.; 960];
    for _ in 0..40 {
        render(&e, &mut block);
    }
    let mut samples = vec![0.; 96000];
    let mut previous = 0.;
    let mut energy = [0f32; 100];
    for (i, part) in samples.as_chunks_mut::<960>().0.iter_mut().enumerate() {
        let o = if i <= 50 {
            i as f32 / 50.
        } else {
            (99 - i) as f32 / 49.
        };
        open(&e, 1, o);
        e.update().unwrap();
        let loss = paths(&e, v).0[0].loss_db[1];
        if i > 0 {
            assert!(if i <= 50 {
                loss <= previous + 1e-4
            } else {
                loss >= previous - 1e-4
            });
        }
        previous = loss;
        render(&e, part);
        energy[i] = part.iter().map(|x| x * x).sum();
    }
    // The block and limiter add latency. Allow it to displace the peak,
    // but never allow a reversal on either side of the rendered peak.
    let peak = energy
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap()
        .0;
    println!(
        "N12.4 rendered peak at {} ms, monotone on each side",
        peak * 10
    );
    assert!((50..=54).contains(&peak));
    for (i, pair) in energy.windows(2).enumerate() {
        let change = 10. * (pair[1] / pair[0]).log10();
        assert!(
            if i < peak {
                change >= -1e-4
            } else {
                change <= 1e-4
            },
            "reversal at {i}: {change} dB"
        );
    }
    let report = AudioReport::measure(&samples, FS);
    println!("N12.4 {report:?}, render heap operations 0");
    assert!(
        report.max_step <= 1.5 * 0.0329 && report.non_finite == 0 && report.true_peak_db <= -0.3
    );
    let quiet = AudioReport::measure(&samples[..960], FS).rms_db;
    let loud = AudioReport::measure(&samples[48000..48960], FS).rms_db;
    println!("wood measured {} dB", loud - quiet);
    assert!((loud - quiet - 24.).abs() < 3.);
}

#[test]
fn two_routes_trading_places_stay_click_free() {
    let (e, c) = engine(true);
    listener(&e, 1, 0., -1.);
    doors(&e, &[door(1, 1, 2, -1.1, 0.), door(2, 1, 2, 1.1, 0.)]);
    let v = emitter(&e, c, [0., 0., 1.], 2);
    let mut samples = vec![0.; 96_000];
    let mut leads = [false; 2];
    for (i, part) in samples.as_chunks_mut::<960>().0.iter_mut().enumerate() {
        let x = (i as f32 * 0.15).sin();
        listener(&e, 1, x, -1.);
        e.update().unwrap();
        let (p, n) = paths(&e, v);
        assert_eq!(n, 2);
        leads[(p[0].portals[0] - 1) as usize] = true;
        render(&e, part);
    }
    let r = AudioReport::measure(&samples, FS);
    println!("two changing routes {r:?}");
    assert_eq!(leads, [true; 2]);
    assert!(r.non_finite == 0 && r.max_step < 1.5 * 0.0329);
}

#[test]
fn n12_5_control_update() {
    let (e, c) = engine(true);
    let mut grid = Vec::new();
    for i in 0..36 {
        let x = 4. * (i % 6) as f32;
        let z = 4. * (i / 6) as f32;
        if i % 6 != 5 {
            let mut d = door(grid.len() as u32 + 1, i, i + 1, x + 2., z);
            d.right = [0., 0., 1.];
            grid.push(d);
        }
        if i < 30 {
            grid.push(door(grid.len() as u32 + 1, i, i + 6, x, z + 2.));
        }
    }
    doors(&e, &grid);
    listener(&e, 14, 8., 8.);
    let mut ids = [0; 64];
    for (i, v) in ids.iter_mut().enumerate() {
        let room = [7, 9, 19, 21, 8, 13, 15, 20][i % 8];
        *v = emitter(
            &e,
            c,
            [
                4. * (room % 6) as f32 + (i / 8) as f32 * 0.25 - 1.,
                0.,
                4. * (room / 6) as f32,
            ],
            room,
        );
    }
    e.update().unwrap();
    let count: usize = ids.iter().map(|&v| paths(&e, v).1).sum();
    assert_eq!(count, 128);
    let n = if cfg!(debug_assertions) { 100 } else { 20_000 };
    let mut times = Vec::with_capacity(n);
    let mut control = Vec::with_capacity(n);
    let baseline = Engine::new(|_| {}).unwrap();
    let plain = baseline.clip(clip_desc(1, 480), &[0.1; 480]).unwrap();
    for _ in 0..64 {
        baseline
            .play(&play(KLANG_SOURCE_CLIP, plain), Some(&defaults::spatial()))
            .unwrap();
    }
    for _ in 0..128 {
        e.update().unwrap();
        baseline.update().unwrap();
    }
    let before = heap_operations();
    for i in 0..n {
        listener(&e, 14, 8. + (i as f32 * 0.01).sin(), 8.);
        open(&e, (i % 60 + 1) as u32, 0.5);
        for (scene, t) in [(&baseline, &mut control), (&e, &mut times)] {
            let start = Instant::now();
            scene.update().unwrap();
            t.push(start.elapsed().as_secs_f64() * 1e6);
        }
    }
    let ops = heap_operations() - before;
    let times = BlockTimes::of(times);
    let baseline = BlockTimes::of(control);
    println!(
        "N12.5 {n} updates, {count} ways, heap operations {ops}, µs {times:?}, interleaved no portals {baseline:?}, p95 ratio {:.2}",
        times.p95 / baseline.p95
    );
    assert_eq!(ops, 0);
    if !cfg!(debug_assertions) {
        assert!(times.p95 < 150.);
    }
}

#[test]
fn render_listening_files() {
    if cfg!(debug_assertions) {
        return;
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/n12");
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["through", "past", "opening"] {
        let (e, c) = engine(false);
        doors(&e, &[door(1, 1, 2, 0., 0.)]);
        emitter(&e, c, [1.4, 0., 3.], 2);
        let mut samples = vec![0.; FS as usize * 2 * 6];
        for (i, part) in samples.as_chunks_mut::<960>().0.iter_mut().enumerate() {
            let t = i as f32 * 0.01;
            let (x, z) = match name {
                "through" => (0.35, t - 3.),
                "past" => (t - 3., -1.),
                _ => {
                    open(&e, 1, (1. - (t - 3.).abs() * 0.5).max(0.));
                    (0., -2.)
                }
            };
            listener(&e, if z >= 0.2 { 2 } else { 1 }, x, z);
            e.update().unwrap();
            render(&e, part);
        }
        let gain = 10f32.powf((-26. - AudioReport::measure(&samples, FS).integrated_lufs) / 20.);
        samples.iter_mut().for_each(|x| *x *= gain);
        let r = AudioReport::measure(&samples, FS);
        println!("{name}.wav {r:?}");
        assert!(
            r.non_finite == 0 && r.true_peak_db <= -0.3 && (r.integrated_lufs + 26.).abs() < 0.5
        );
        write_wav(
            std::fs::File::create(dir.join(format!("{name}.wav"))).unwrap(),
            &samples,
            2,
            FS,
        )
        .unwrap();
    }
}
