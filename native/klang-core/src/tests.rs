use crate::abi::*;
use crate::dsp::*;
use crate::engine::{Controller, Renderer, create, default_config, validate};
use crate::music::MusicClock;
use crate::{rt, sync};
use alloc::vec::Vec;
use core::f64::consts::{PI, TAU};

pub const SR: f32 = 48_000.0;

/// Small deterministic noise source in -1..1.
pub struct Noise(pub u64);

impl Noise {
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / 8_388_608.0 - 1.0
    }
}

pub fn sine(hz: f64, amplitude: f64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| (amplitude * (TAU * hz * i as f64 / f64::from(SR)).sin()) as f32)
        .collect()
}

pub fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

#[test]
fn ring_keeps_order_across_threads() {
    const COUNT: u64 = 400_000;
    let (mut tx, mut rx) = sync::ring::<[u64; 9], 4096>();
    let writer = std::thread::spawn(move || {
        for i in 0..COUNT {
            while !tx.push([i; 9], 0) {
                core::hint::spin_loop();
            }
        }
    });
    for expected in 0..COUNT {
        let item = loop {
            if let Some(item) = rx.pop() {
                break item;
            }
            core::hint::spin_loop();
        };
        assert_eq!(item, [expected; 9]);
    }
    writer.join().unwrap();
    assert!(rx.is_empty());
}

#[test]
fn ring_batches_are_all_or_nothing_and_respect_the_reserve() {
    let (mut tx, mut rx) = sync::ring::<u32, 8>();
    assert!(tx.push_all(&[1, 2, 3, 4, 5], 2));
    assert!(!tx.push_all(&[6, 7], 2), "would eat into the reserve");
    assert!(tx.push_all(&[6, 7, 8], 0), "critical traffic may use it");
    assert!(!tx.push(9, 0));
    assert_eq!((rx.len(), tx.high_water()), (8, 8));
    assert_eq!(
        core::iter::from_fn(|| rx.pop()).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5, 6, 7, 8]
    );
    assert!(tx.push_all(&[0; 8], 0));
}

#[test]
fn immediate_push_cannot_overwrite_staged_slots() {
    let (mut tx, mut rx) = sync::ring::<u32, 4>();
    assert!(tx.stage(1, 0) && tx.stage(2, 0));
    assert!(!tx.push(3, 0) && !tx.push_all(&[4, 5], 0));
    assert!(rx.is_empty());
    tx.rewind(1);
    assert!(tx.stage(6, 0));
    tx.commit();
    assert!(tx.push(7, 0));
    assert_eq!(
        [rx.pop(), rx.pop(), rx.pop(), rx.pop()],
        [Some(1), Some(6), Some(7), None]
    );
    assert!(tx.stage(8, 0));
    tx.rewind(0);
    assert!(tx.push(9, 0));
    assert_eq!(rx.pop(), Some(9));
}

#[test]
fn mailbox_never_tears_or_goes_back() {
    let (mut tx, mut rx) = sync::mailbox([0u64; 20]);
    let writer = std::thread::spawn(move || (1..=200_000).for_each(|i| tx.publish([i; 20])));
    let mut last = 0;
    while last < 200_000 {
        let value = rx.read();
        assert!(value.iter().all(|v| *v == value[0]) && value[0] >= last);
        last = value[0];
    }
    writer.join().unwrap();
}

#[test]
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
fn fp_guard_flushes_denormals_and_restores() {
    let halve = || core::hint::black_box(f32::MIN_POSITIVE) * core::hint::black_box(0.5);
    assert!(halve() > 0.0);
    {
        let _fp = rt::FpGuard::enter();
        assert_eq!(halve(), 0.0);
    }
    assert!(halve() > 0.0);
}

#[test]
fn sanitize_replaces_only_non_finite_samples() {
    let mut x = [1.0, f32::NAN, -0.5, f32::INFINITY, f32::NEG_INFINITY];
    assert_eq!(rt::sanitize(&mut x), 3);
    assert_eq!(x, [1.0, 0.0, -0.5, 0.0, 0.0]);
}

#[test]
fn virtual_playhead_matches_a_real_voice_exactly() {
    let start = Playhead {
        position: 7 << 32,
        step: Playhead::step_for(1.337, 44_100, 48_000),
    };
    for delta in [0, 12_345, -9_876] {
        let (mut real, mut virt) = (start, start);
        (0..100_003).for_each(|_| real.advance(1, delta));
        virt.advance(100_003, delta);
        assert_eq!(real, virt);
    }
    // Looping: wrapping every sample equals wrapping once at the end.
    let (mut real, mut virt) = (start, start);
    let mut wraps = 0;
    for _ in 0..50_000 {
        real.advance(1, 0);
        wraps += real.wrap(100, 1_357);
    }
    virt.advance(50_000, 0);
    assert_eq!(virt.wrap(100, 1_357), wraps);
    assert_eq!(real, virt);
}

#[test]
fn hermite_passes_through_samples_and_reproduces_quadratics() {
    assert_eq!(hermite4(0.0, 0.3, 0.7, -0.2, 0.9), 0.7);
    let f = |t: f32| 0.5 - 0.25 * t + 0.125 * t * t;
    for i in 0..=16 {
        let t = i as f32 / 16.0;
        assert!((hermite4(t, f(-1.0), f(0.0), f(1.0), f(2.0)) - f(t)).abs() < 1e-6);
    }
}

#[test]
fn fades_hit_their_end_points_and_equal_power_holds() {
    for fade in [Fade::EqualPower, Fade::SCurve, Fade::Linear] {
        assert_eq!(fade.gain(0.0), 0.0);
        assert!((fade.gain(1.0) - 1.0).abs() < 1e-6);
    }
    for i in 0..=100 {
        let t = i as f32 / 100.0;
        let power = Fade::EqualPower.gain(t).powi(2) + Fade::EqualPower.gain(1.0 - t).powi(2);
        assert!((power - 1.0).abs() < 1e-6);
    }
}

fn svf_gain_db(coefficients: SvfCoefficients, hz: f64) -> f64 {
    let mut x = sine(hz, 0.5, 48_000);
    Svf::new(coefficients).process(coefficients, &mut x);
    20.0 * (rms(&x[24_000..]) / (0.5 / 2f64.sqrt())).log10()
}

#[test]
fn svf_responses_match_their_design() {
    let q = core::f32::consts::FRAC_1_SQRT_2;
    let cases = [
        (SvfKind::LowPass, 0.0, q, 1000.0, -3.01),
        (SvfKind::LowPass, 0.0, q, 100.0, 0.0),
        (SvfKind::HighPass, 0.0, q, 1000.0, -3.01),
        (SvfKind::BandPass, 0.0, 2.0, 1000.0, 0.0),
        (SvfKind::Peak, 9.0, 1.4, 1000.0, 9.0),
        (SvfKind::Peak, -12.0, 1.4, 1000.0, -12.0),
        (SvfKind::LowShelf, 6.0, q, 30.0, 6.0),
        (SvfKind::LowShelf, 6.0, q, 15_000.0, 0.0),
        (SvfKind::HighShelf, -6.0, q, 20_000.0, -6.0),
        (SvfKind::HighShelf, -6.0, q, 30.0, 0.0),
    ];
    for (kind, gain, q, hz, expected) in cases {
        let measured = svf_gain_db(SvfCoefficients::new(kind, 1000.0, gain, q, SR), hz);
        assert!(
            (measured - expected).abs() < 0.05,
            "{kind:?} at {hz}: {measured} vs {expected}"
        );
    }
}

#[test]
fn svf_stays_bounded_under_violent_modulation() {
    let mut noise = Noise(42);
    let mut random = |q: f32| {
        let hz = 20.0 * 1000f32.powf(noise.next() * 0.5 + 0.5);
        SvfCoefficients::new(SvfKind::LowPass, hz, 0.0, q, SR)
    };
    let mut filter = Svf::new(random(1.0));
    let input = sine(440.0, 1.0, 64 * 4000);
    let peak = input.chunks(64).fold(0f32, |peak, chunk| {
        let mut block = chunk.to_vec();
        filter.process(random(1.0), &mut block);
        block.iter().fold(peak, |p, v| p.max(v.abs()))
    });
    assert!(peak < 4.0, "peak {peak}");
}

#[test]
fn k_weighting_matches_the_bs1770_table() {
    let [(b1, a1), (b2, a2)] = k_weighting(48_000.0);
    let expected = [
        (b1[0], 1.53512485958697),
        (b1[1], -2.69169618940638),
        (b1[2], 1.19839281085285),
        (a1[0], -1.69065929318241),
        (a1[1], 0.73248077421585),
        (b2[1], -2.0),
        (a2[0], -1.99004745483398),
        (a2[1], 0.99007225036621),
    ];
    for (actual, table) in expected {
        assert!((actual - table).abs() < 1e-8, "{actual} vs {table}");
    }
}

#[test]
fn loudness_follows_ebu_tech_3341() {
    // Case 1: a stereo 1 kHz sine at -23 dBFS reads -23.0 +/- 0.1 LUFS.
    let tone = |db: f32, seconds: usize| sine(1000.0, f64::from(db_to_gain(db)), 48_000 * seconds);
    let mut meter = LoudnessMeter::new(SR);
    tone(-23.0, 5).iter().for_each(|x| meter.push([*x; 2]));
    for value in [meter.momentary(), meter.short_term(), meter.integrated()] {
        assert!((value + 23.0).abs() < 0.1, "{value}");
    }
    // Relative gate: quiet passages 13 LU below do not pull the integrated value down.
    let mut meter = LoudnessMeter::new(SR);
    for (db, seconds) in [(-36.0, 4), (-23.0, 20), (-36.0, 4)] {
        tone(db, seconds).iter().for_each(|x| meter.push([*x; 2]));
    }
    assert!(
        (meter.integrated() + 23.0).abs() < 0.1,
        "{}",
        meter.integrated()
    );
}

/// Independent 32x meter with a 128-tap Kaiser sinc, far stricter than BS.1770 requires.
fn true_peak_db(x: &[f32]) -> f64 {
    const HALF: usize = 64;
    let bessel = |x: f64| {
        let mut term = 1.0;
        (1..50).fold(1.0, |sum, k| {
            term *= (x / 2.0 / f64::from(k)).powi(2);
            sum + term
        })
    };
    (0..32)
        .fold(0f64, |peak, phase| {
            let taps: Vec<f32> = (0..2 * HALF)
                .map(|tap| {
                    let t = tap as f64 - (HALF as f64 - 1.0) - f64::from(phase) / 32.0;
                    let sinc = if t == 0.0 {
                        1.0
                    } else {
                        (PI * t).sin() / (PI * t)
                    };
                    let window = 1.0 - (t / HALF as f64).powi(2);
                    (sinc * bessel(9.0 * window.max(0.0).sqrt()) / bessel(9.0)) as f32
                })
                .collect();
            x.windows(2 * HALF).fold(peak, |peak, window| {
                let value: f32 = window.iter().zip(&taps).map(|(a, b)| a * b).sum();
                peak.max(f64::from(value.abs()))
            })
        })
        .log10()
        * 20.0
}

#[test]
fn limiter_holds_the_true_peak_ceiling_on_hostile_input() {
    let mut noise = Noise(88_172_645_463_325_252);
    let n = 9_600;
    let wave = |cycles: f64, phase: f64, gain: f64| -> Vec<f32> {
        (0..n)
            .map(|i| (gain * (TAU * cycles * f64::from(i) + phase).sin()) as f32)
            .collect()
    };
    let signals = [
        (
            "white noise +12 dB",
            (0..n).map(|_| 4.0 * noise.next()).collect(),
        ),
        ("fs/4 at 45 degrees", wave(0.25, PI / 4.0, 4.0)),
        ("0.4 fs", wave(0.4, 0.2, 4.0)),
        ("0.45 fs", wave(0.45, 0.1, 4.0)),
        (
            "997 Hz square",
            (0..n)
                .map(|i| if i % 48 < 24 { 2.0 } else { -2.0 })
                .collect(),
        ),
        (
            "impulses",
            (0..n)
                .map(|i| if i % 777 == 0 { 10.0 } else { 0.05 })
                .collect(),
        ),
    ];
    for sample_rate in [48_000.0, 96_000.0] {
        for (name, signal) in &signals {
            let mut limiter = Limiter::new(-0.3, 10.0, sample_rate);
            let output: Vec<f32> = signal
                .iter()
                .map(|x| limiter.process([*x, -*x])[0])
                .collect();
            let peak = true_peak_db(&output);
            println!("{name} @ {sample_rate}: {peak:.3} dBTP");
            assert!(peak <= -0.3, "{name} @ {sample_rate}: {peak} dBTP");
        }
    }
}

#[test]
fn limiter_is_transparent_below_the_ceiling() {
    let mut limiter = Limiter::new(-0.3, 80.0, SR);
    let latency = limiter.latency();
    let input = sine(997.0, 0.8, 4_800);
    let output: Vec<f32> = input.iter().map(|x| limiter.process([*x; 2])[0]).collect();
    assert_eq!(output[latency..], input[..input.len() - latency]);
}

#[test]
fn fdn_decays_at_the_requested_rate() {
    let is_prime = |n: u32| {
        (2..n)
            .take_while(|d| d * d <= n)
            .all(|d| !n.is_multiple_of(d))
    };
    assert!(FDN_DELAYS_48K.iter().all(|d| is_prime(*d)));
    let unit = hadamard8([0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    assert!((unit.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 1e-6);

    let (rt60, frames) = (0.8f32, 48_000);
    let filters = FDN_DELAYS_48K.map(|d| fdn_damping(d as f32, rt60, 1.0, SR));
    let mut lines = FDN_DELAYS_48K.map(|d| vec![0f32; d as usize]);
    let mut energy = vec![0f64; frames];
    for (i, slot) in energy.iter_mut().enumerate() {
        let read = core::array::from_fn(|k| filters[k].0 * lines[k][i % lines[k].len()]);
        *slot = read.iter().map(|v| f64::from(*v).powi(2)).sum();
        for (line, fed) in lines.iter_mut().zip(hadamard8(read)) {
            let index = i % line.len();
            line[index] = fed + if i == 0 { 1.0 } else { 0.0 };
        }
    }
    // Schroeder integration, T30 extrapolated to 60 dB.
    for i in (1..frames).rev() {
        energy[i - 1] += energy[i];
    }
    let time = |db: f64| {
        energy
            .iter()
            .position(|e| 10.0 * (e / energy[0]).log10() < db)
            .unwrap()
    };
    let measured = 2.0 * (time(-35.0) - time(-5.0)) as f32 / SR;
    assert!((measured / rt60 - 1.0).abs() < 0.05, "{measured}");
}

#[test]
fn fdn_damping_hits_the_reference_frequency() {
    let (gain, pole) = fdn_damping(2_000.0, 2.0, 0.5, SR);
    let w = TAU * f64::from(FDN_HF_REFERENCE_HZ / SR);
    let (g, p) = (f64::from(gain), f64::from(pole));
    let response = g * (1.0 - p) / (1.0 - 2.0 * p * w.cos() + p * p).sqrt();
    let expected = 10f64.powf(-3.0 * 2_000.0 / 48_000.0);
    assert!(
        (response - expected).abs() < 1e-5,
        "{response} vs {expected}"
    );
}

fn clock(bpm: f64, beats_per_bar: u32, beat_unit: u32, subdivisions: u32) -> KlangMusicClockDesc {
    KlangMusicClockDesc {
        bpm,
        beats_per_bar,
        beat_unit,
        subdivisions,
        flags: 0,
        origin_sample: 1_000,
    }
}

#[test]
fn music_clock_does_not_drift_and_quantizes_exactly() {
    let grid = MusicClock::new(&clock(120.0, 4, 4, 4), 48_000).unwrap();
    // 120 bpm at 48 kHz: 24 000 samples per beat, 96 000 per bar.
    assert_eq!(grid.sample_of(16 * 1_000_000), 1_000 + 96_000 * 1_000_000);
    assert_eq!(
        grid.quantize(1_000, KLANG_QUANTIZE_NEXT_BAR),
        1_000,
        "on the boundary is on time"
    );
    assert_eq!(grid.quantize(1_001, KLANG_QUANTIZE_NEXT_BEAT), 25_000);
    assert_eq!(grid.quantize(1_001, KLANG_QUANTIZE_NEXT_BAR), 97_000);
    assert_eq!(grid.quantize(5, KLANG_QUANTIZE_IMMEDIATE), 5);
    // A request for the end of time must still get an answer.
    for far in [1 << 53, i64::MAX as u64, 1 << 63, u64::MAX] {
        assert!(grid.quantize(far, KLANG_QUANTIZE_NEXT_BAR) > far / 4);
    }
    // 6/8 counts eighths, so a beat at 120 quarter notes per minute is 12 000 samples.
    let compound = MusicClock::new(&clock(120.0, 6, 8, 1), 48_000).unwrap();
    assert_eq!(compound.sample_of(1), 13_000);

    let odd = MusicClock::new(&clock(133.7, 7, 8, 3), 44_100).unwrap();
    for tick in (0..2_000_000).step_by(977) {
        let sample = odd.sample_of(tick);
        assert_eq!(odd.next_tick(sample, 1), tick);
        assert_eq!(odd.next_tick(sample + 1, 1), tick + 1);
        let position = odd.position(sample);
        assert_eq!(
            (position.bar, position.beat, position.subdivision),
            odd.split(tick)
        );
    }
    assert!(MusicClock::new(&clock(f64::NAN, 4, 4, 1), 48_000).is_none());
    assert!(MusicClock::new(&clock(120.0, 4, 3, 1), 48_000).is_none());
}

fn engine(flags: u32) -> (Controller, Renderer) {
    create(&KlangEngineConfig {
        flags,
        ..default_config()
    })
    .unwrap()
}

#[test]
fn config_is_validated() {
    assert_eq!(validate(&default_config()), KlangStatus::Ok);
    let bad = |edit: fn(&mut KlangEngineConfig)| {
        let mut config = default_config();
        edit(&mut config);
        validate(&config)
    };
    assert_eq!(bad(|c| c.struct_size = 12), KlangStatus::AbiMismatch);
    assert_eq!(
        bad(|c| c.max_real_voices = 32),
        KlangStatus::InvalidArgument
    );
    assert_eq!(
        bad(|c| c.limiter_ceiling_db = f32::NAN),
        KlangStatus::InvalidArgument
    );
    assert_eq!(bad(|c| c.reserved[3] = 1), KlangStatus::InvalidArgument);
}

#[test]
fn output_and_events_do_not_depend_on_call_sizes() {
    let run = |sizes: &[usize]| {
        let (mut control, mut renderer) = engine(KLANG_ENGINE_FLAG_TEST_TONE);
        let desc = KlangMusicClockDesc {
            origin_sample: 0,
            ..clock(171.3, 3, 4, 2)
        };
        assert_eq!(control.set_clock(Some(&desc)), KlangStatus::Ok);
        let mut audio = Vec::new();
        let mut events = Vec::new();
        for size in sizes.iter().cycle() {
            let mut block = vec![f32::NAN; size.min(&(48_000 - audio.len() / 2)) * 2];
            if block.is_empty() {
                break;
            }
            renderer.render_interleaved(&mut block, 2);
            audio.extend(block);
            control.update();
            let mut out = [KlangEvent::default(); 16];
            let count = control.poll_events(&mut out);
            events.extend_from_slice(&out[..count]);
        }
        (audio, events)
    };
    let reference = run(&[64]);
    assert_eq!(
        reference.1.first().map(|e| (e.kind, e.sample_time)),
        Some((KLANG_EVENT_MUSIC_BAR, 0))
    );
    // 171.3 bpm in half beats over one second: ticks 0..=5.
    assert_eq!(reference.1.len(), 6);
    for sizes in [&[256][..], &[1024], &[1, 63, 7, 500, 129], &[333]] {
        assert!(run(sizes) == reference, "partition {sizes:?}");
    }
}

#[test]
fn channel_layouts_and_partial_frames_are_defined() {
    let (_control, mut renderer) = engine(KLANG_ENGINE_FLAG_TEST_TONE);
    renderer.render_interleaved(&mut [0.0; 512], 2);
    let mut surround = [f32::NAN; 6 * 100 + 5];
    renderer.render_interleaved(&mut surround, 6);
    assert!(
        surround
            .chunks(6)
            .all(|f| f.get(2..).is_none_or(|rest| rest.iter().all(|x| *x == 0.0)))
    );
    assert!(surround[..600].chunks(6).any(|f| f[0] != 0.0));
    let mut mono = [f32::NAN; 64];
    renderer.render_interleaved(&mut mono, 1);
    assert!(mono.iter().all(|x| x.is_finite()));
}

#[test]
fn full_command_ring_is_reported_and_recovers() {
    let (mut control, mut renderer) = engine(0);
    let accepted = (0..5_000)
        .filter(|_| control.set_clock(None) == KlangStatus::Ok)
        .count();
    assert_eq!(
        accepted as u32,
        KLANG_COMMAND_RING_CAPACITY - KLANG_COMMAND_RING_RESERVE
    );
    renderer.render_interleaved(&mut [0.0; 128], 2);
    control.update();
    assert_eq!(control.set_clock(None), KlangStatus::Ok);
    let telemetry = control.telemetry();
    assert_eq!(telemetry.commands_processed, accepted as u64);
    assert_eq!(telemetry.commands_rejected, 5_000 - accepted as u64);
}

#[cfg(feature = "desktop")]
#[test]
fn tick_counter_tracks_the_os_clock() {
    let scale = rt::microseconds_per_tick();
    let (clock, start) = (std::time::Instant::now(), rt::ticks());
    while clock.elapsed().as_millis() < 20 {}
    let measured = rt::ticks().wrapping_sub(start) as f64 * scale;
    let actual = clock.elapsed().as_secs_f64() * 1e6;
    assert!(
        (measured / actual - 1.0).abs() < 0.02,
        "{measured} us vs {actual} us"
    );
}
