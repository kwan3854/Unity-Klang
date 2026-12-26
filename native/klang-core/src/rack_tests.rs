//! Measured behaviour of every rack module against its specification.

use crate::abi::*;
use crate::colour::{Chorus, Radio, Saturator};
use crate::defaults;
use crate::delay::Delay;
use crate::dsp::{HalfBand, SvfCoefficients, SvfKind, db_to_gain, soft_clip};
use crate::dynamics::Dynamics;
use crate::eq::Eq4;
use crate::reverb::Reverb;
use crate::rt::{QUANTUM, SILENCE, Stereo};
use crate::tests::{Noise, SR, rms, sine};

/// Runs `process` over a stereo signal, quantum by quantum.
fn run(input: &[Vec<f32>; 2], mut process: impl FnMut(&mut Stereo)) -> [Vec<f32>; 2] {
    let mut out = [Vec::new(), Vec::new()];
    for start in (0..input[0].len()).step_by(QUANTUM) {
        let mut block = SILENCE;
        for (block, input) in block.iter_mut().zip(input) {
            let part = &input[start..input.len().min(start + QUANTUM)];
            block[..part.len()].copy_from_slice(part);
        }
        process(&mut block);
        for (out, block) in out.iter_mut().zip(&block) {
            out.extend_from_slice(block);
        }
    }
    out
}

fn both(x: Vec<f32>) -> [Vec<f32>; 2] {
    [x.clone(), x]
}

fn db(gain: f64) -> f64 {
    20.0 * gain.max(1e-12).log10()
}

fn params(kind: u32, edits: &[(u32, f32)]) -> [f32; 16] {
    let mut p = defaults::dsp(kind).unwrap().p;
    for (index, value) in edits {
        p[*index as usize] = *value;
    }
    p
}

#[test]
fn eq_bands_match_their_design() {
    // Low shelf +6 dB at 200 Hz, peak -9 dB at 1 kHz, off, high-pass at 40 Hz.
    let mode = KLANG_EQ_BAND_LOW_SHELF | KLANG_EQ_BAND_PEAK << 8 | KLANG_EQ_BAND_HIGHPASS << 24;
    let mut p = [0f32; 16];
    p[..7].copy_from_slice(&[200.0, 6.0, 0.707, 0.0, 1000.0, -9.0, 1.4]);
    p[12..15].copy_from_slice(&[40.0, 0.0, 0.707]);
    let design = |hz: f64| {
        let gain = |kind, f, g, q| {
            let c = SvfCoefficients::new(kind, f, g, q, SR);
            // Transfer function of the trapezoidal SVF at s = i tan(w / 2).
            let s = (std::f64::consts::PI * hz / f64::from(SR)).tan();
            let (g, k) = (f64::from(c.g), f64::from(c.k));
            let den = (g * g - s * s, g * k * s);
            let (m0, m1, m2) = (f64::from(c.m0), f64::from(c.m1), f64::from(c.m2));
            let num = (m0 * den.0 + m2 * g * g, m0 * den.1 + m1 * g * s);
            db(num.0.hypot(num.1) / den.0.hypot(den.1))
        };
        gain(SvfKind::LowShelf, 200.0, 6.0, 0.707)
            + gain(SvfKind::Peak, 1000.0, -9.0, 1.4)
            + gain(SvfKind::HighPass, 40.0, 0.0, 0.707)
    };
    for hz in [30.0, 100.0, 200.0, 700.0, 1000.0, 3000.0, 12_000.0] {
        let mut eq = Eq4::default();
        eq.configure(mode, &p, SR, true);
        let input = both(sine(hz, 0.25, 48_000));
        let out = run(&input, |block| eq.process(1.0, block));
        let measured = db(rms(&out[0][24_000..]) / rms(&input[0][24_000..]));
        assert!(
            (measured - design(hz)).abs() < 0.05,
            "{hz} Hz: {measured:.2} dB, designed {:.2}",
            design(hz)
        );
        assert_eq!(out[0], out[1]);
    }
}

#[test]
fn switching_eq_bands_and_wet_never_clicks() {
    let on = KLANG_EQ_BAND_PEAK | KLANG_EQ_BAND_LOW_SHELF << 8;
    let mut p = [0f32; 16];
    p[..7].copy_from_slice(&[1000.0, 12.0, 1.0, 0.0, 300.0, -12.0, 0.7]);
    let mut eq = Eq4::default();
    let input = both(sine(1000.0, 0.1, 48_000));
    let mut index = 0;
    let out = run(&input, |block| {
        let mode = if index / 40 % 2 == 0 { 0 } else { on };
        eq.configure(mode, &p, SR, false);
        eq.process(if index / 100 % 2 == 0 { 1.0 } else { 0.0 }, block);
        index += 1;
    });
    let steady = 0.1 * db_to_gain(12.0) * 2.0 * (std::f32::consts::PI * 1000.0 / 48_000.0).sin();
    let step = out[0]
        .windows(2)
        .fold(0f32, |peak, w| peak.max((w[1] - w[0]).abs()));
    assert!(step < 1.5 * steady, "{step} against {steady}");
}

#[test]
fn compressor_follows_its_static_curve_and_times() {
    // Threshold -20 dB, ratio 4, no knee, peak detector.
    let p = params(
        KLANG_DSP_COMPRESSOR,
        &[
            (KLANG_COMP_P_THRESHOLD_DB, -20.0),
            (KLANG_COMP_P_RATIO, 4.0),
            (KLANG_COMP_P_KNEE_DB, 0.0),
            (KLANG_COMP_P_ATTACK_MS, 10.0),
            (KLANG_COMP_P_RELEASE_MS, 200.0),
            (KLANG_COMP_P_MAKEUP_DB, 3.0),
            (KLANG_COMP_P_KEY_HPF_HZ, 0.0),
        ],
    );
    let gain_after = |level_db: f32, mode: u32| {
        let mut dynamics = Dynamics::default();
        // A square wave has the same peak and RMS level.
        let level = db_to_gain(level_db);
        let input = both(vec![level; 48_000]);
        let out = run(&input, |block| {
            dynamics.configure(KLANG_DSP_COMPRESSOR, mode, &p, SR);
            dynamics.process(1.0, block, None);
        });
        (db(f64::from(out[0][47_999] / level)), out[0].clone(), level)
    };
    for mode in [KLANG_COMP_MODE_RMS, KLANG_COMP_MODE_PEAK] {
        assert!((gain_after(-30.0, mode).0 - 3.0).abs() < 0.05);
        // 12 dB over the threshold at 4:1 leaves 3 dB over it: -9 dB, plus 3 dB of make-up.
        assert!((gain_after(-8.0, mode).0 + 6.0).abs() < 0.05);
    }
    // T90 attack: 90 % of the reduction after 10 ms.
    let (_, out, level) = gain_after(-8.0, KLANG_COMP_MODE_PEAK);
    let at_attack = db(f64::from(out[480] / level)) - 3.0;
    assert!((at_attack + 8.1).abs() < 0.3, "{at_attack} dB after 10 ms");
}

#[test]
fn gate_and_ducker_open_and_close() {
    let mut gate = Dynamics::default();
    let p = params(KLANG_DSP_GATE, &[(KLANG_GATE_P_KEY_HPF_HZ, 0.0)]);
    // -30 dB for 0.5 s, -70 dB for 1 s.
    let mut input = sine(500.0, 0.0447, 24_000);
    input.extend(sine(500.0, 0.000_447, 48_000));
    let input = both(input);
    let out = run(&input, |block| {
        gate.configure(KLANG_DSP_GATE, 0, &p, SR);
        gate.process(1.0, block, None);
    });
    let gain =
        |from: usize| db(rms(&out[0][from..from + 4_800]) / rms(&input[0][from..from + 4_800]));
    assert!(gain(12_000).abs() < 0.1, "open: {}", gain(12_000));
    assert!(
        (gain(66_000) + 60.0).abs() < 1.0,
        "closed: {}",
        gain(66_000)
    );

    // Voice at -20 dB from 0.25 s to 0.75 s ducks music by 9 dB.
    let mut ducker = Dynamics::default();
    let p = params(KLANG_DSP_DUCKER, &[]);
    let music = both(sine(300.0, 0.5, 96_000));
    let voice: Vec<f32> = sine(1000.0, 0.1414, 96_000)
        .into_iter()
        .enumerate()
        .map(|(i, x)| {
            if (12_000..36_000).contains(&i) {
                x
            } else {
                0.0
            }
        })
        .collect();
    let mut start = 0;
    let out = run(&music, |block| {
        let mut key = SILENCE;
        for channel in &mut key {
            channel.copy_from_slice(&voice[start..start + QUANTUM]);
        }
        start += QUANTUM;
        ducker.configure(KLANG_DSP_DUCKER, 0, &p, SR);
        ducker.process(1.0, block, Some(&key));
    });
    let gain = |from: usize| db(rms(&out[0][from..from + 960]) / rms(&music[0][from..from + 960]));
    assert!(gain(10_000).abs() < 0.01);
    assert!((gain(30_000) + 9.0).abs() < 0.05, "{}", gain(30_000));
    // Still held 100 ms after the voice stops, back up after hold and release.
    assert!((gain(40_800) + 9.0).abs() < 0.1, "{}", gain(40_800));
    assert!(gain(90_000).abs() < 0.2, "{}", gain(90_000));
    assert!((ducker.take_reduction() - 9.0).abs() < 0.05);
    assert_eq!(ducker.take_reduction(), 0.0);
}

/// Decay time from the -5 to -35 dB part of the backward-integrated energy (ISO 3382).
fn t30(response: &[f32], hz: f32) -> f64 {
    let q = 6.0;
    let band = SvfCoefficients::new(SvfKind::BandPass, hz, 0.0, q, SR);
    let mut filtered = response.to_vec();
    for _ in 0..2 {
        crate::dsp::Svf::new(band).process(band, &mut filtered);
    }
    let mut energy: Vec<f64> = filtered.iter().map(|x| f64::from(*x).powi(2)).collect();
    let mut sum = 0.0;
    for x in energy.iter_mut().rev() {
        sum += *x;
        *x = sum;
    }
    let crossing = |level: f64| {
        let wanted = energy[0] * 10f64.powf(level / 10.0);
        energy.iter().position(|x| *x < wanted).unwrap() as f64
    };
    (crossing(-35.0) - crossing(-5.0)) / f64::from(SR) * 2.0
}

fn impulse(seconds: f64) -> [Vec<f32>; 2] {
    let mut x = vec![0f32; (seconds * f64::from(SR)) as usize / QUANTUM * QUANTUM];
    x[0] = 1.0;
    both(x)
}

#[test]
fn reverb_decays_in_the_requested_time() {
    for rt60 in [0.3f32, 0.7, 1.5, 4.0, 12.0] {
        for (size, hf_ratio) in [(1.0, 0.5), (0.5, 0.8), (1.6, 0.35)] {
            // A line longer than the decay cannot resolve it.
            if rt60 < 0.5 && size > 1.0 {
                continue;
            }
            let p = params(
                KLANG_DSP_REVERB,
                &[
                    (KLANG_REVERB_P_RT60_S, rt60),
                    (KLANG_REVERB_P_ROOM_SIZE, size),
                    (KLANG_REVERB_P_HF_RATIO, hf_ratio),
                    (KLANG_REVERB_P_EARLY_GAIN, 0.0),
                    (KLANG_REVERB_P_LOW_CUT_HZ, 20.0),
                ],
            );
            let mut reverb = Reverb::new(SR, 7);
            let out = run(&impulse(f64::from(rt60) * 1.2 + 0.5), |block| {
                reverb.configure(&p, None);
                reverb.process(1.0, block);
            });
            for (hz, target) in [(250.0, rt60), (5000.0, rt60 * hf_ratio)] {
                if target < 0.2 {
                    continue;
                }
                let measured = out.each_ref().map(|x| t30(x, hz));
                let measured = 0.5 * (measured[0] + measured[1]);
                let error = measured / f64::from(target) - 1.0;
                println!(
                    "RT60 {rt60} s, size {size}, {hz} Hz: {measured:.3} s ({:+.1} %)",
                    error * 100.0
                );
                assert!(
                    error.abs() < 0.10,
                    "{hz} Hz: {measured} s instead of {target}"
                );
            }
        }
    }
}

#[test]
fn reverb_keeps_its_loudness_and_moves_between_rooms_without_clicks() {
    let mut noise = Noise(3);
    let input: [Vec<f32>; 2] =
        core::array::from_fn(|_| (0..96_000).map(|_| 0.1 * noise.next()).collect());
    let mut levels = Vec::new();
    for rt60 in [0.4f32, 1.2, 4.0] {
        let p = params(
            KLANG_DSP_REVERB,
            &[
                (KLANG_REVERB_P_RT60_S, rt60),
                (KLANG_REVERB_P_MOD_DEPTH, 0.0),
                (KLANG_REVERB_P_EARLY_GAIN, 0.0),
                (KLANG_REVERB_P_HF_RATIO, 1.0),
            ],
        );
        let mut reverb = Reverb::new(SR, 7);
        let out = run(&input, |block| {
            reverb.configure(&p, None);
            reverb.process(1.0, block);
        });
        levels.push(db(rms(&out[0][70_000..]) / rms(&input[0])));
    }
    println!("late level: {levels:.1?} dB");
    assert!(levels.iter().all(|x| x.abs() < 1.5), "{levels:?}");

    // Every geometry parameter jumps four times a second under a sine.
    let mut reverb = Reverb::new(SR, 7);
    let mut index = 0;
    let out = run(&both(sine(300.0, 0.5, 192_000)), |block| {
        let step = index / 188;
        let p = params(
            KLANG_DSP_REVERB,
            &[
                (KLANG_REVERB_P_RT60_S, [0.4, 2.0, 1.0][step % 3]),
                (KLANG_REVERB_P_ROOM_SIZE, [1.0, 0.4, 2.0, 0.7][step % 4]),
                (KLANG_REVERB_P_PRE_DELAY_MS, [5.0, 60.0, 0.0][step % 3]),
            ],
        );
        reverb.configure(&p, None);
        reverb.process(1.0, block);
        index += 1;
    });
    // The steepest step of a sine of that peak would be 0.0393 x peak; allow half as much again.
    let peak = out[0].iter().fold(0f32, |p, x| p.max(x.abs()));
    let step = out[0]
        .windows(2)
        .fold(0f32, |p, w| p.max((w[1] - w[0]).abs()));
    assert!(step < 1.5 * 0.0393 * peak, "step {step}, peak {peak}");
}

#[test]
fn delay_echoes_land_on_time_and_cross_over() {
    let p = params(
        KLANG_DSP_DELAY,
        &[
            (KLANG_DELAY_P_TIME_L_MS, 100.0),
            (KLANG_DELAY_P_TIME_R_MS, 150.0),
            (KLANG_DELAY_P_FEEDBACK, 0.5),
            (KLANG_DELAY_P_LOWPASS_HZ, 20_000.0),
            (KLANG_DELAY_P_HIGHPASS_HZ, 10.0),
        ],
    );
    let echoes = |mode: u32, input: &[Vec<f32>; 2], beat: Option<f64>, p: &[f32; 16]| {
        let mut delay = Delay::new(SR);
        run(input, |block| {
            delay.configure(mode, p, beat);
            delay.process(1.0, block);
        })
    };
    let input = impulse(1.0);
    let out = echoes(KLANG_DELAY_MODE_STEREO, &input, None, &p);
    assert!((out[0][4_800] - 1.0).abs() < 1e-3 && (out[1][7_200] - 1.0).abs() < 1e-3);
    assert!(out[0][..4_790].iter().all(|x| x.abs() < 1e-3));
    // The filters smear the second echo, so its sum tells the feedback gain; the first one lost a
    // little in the soft clip.
    let second: f32 = out[0][9_580..9_680].iter().sum();
    assert!(
        (second - 0.5 * soft_clip(1.0)).abs() < 0.02,
        "second echo {second}"
    );

    // Ping-pong: left at 100 ms, right at 100 + 150 ms.
    let out = echoes(KLANG_DELAY_MODE_PING_PONG, &input, None, &p);
    assert!((out[0][4_800] - 1.0).abs() < 1e-3);
    assert!(out[1][..11_990].iter().all(|x| x.abs() < 1e-3));
    assert!(out[1][11_990..12_020].iter().any(|x| x.abs() > 0.25));

    // Synced to a quarter note at 120 bpm.
    let mut synced = p;
    synced[KLANG_DELAY_P_SYNC_BEATS as usize] = 0.5;
    let out = echoes(KLANG_DELAY_MODE_STEREO, &input, Some(24_000.0), &synced);
    assert!((out[0][12_000] - 1.0).abs() < 1e-3);
}

#[test]
fn delay_stays_bounded_and_moves_smoothly() {
    for mode in [
        KLANG_DELAY_MODE_STEREO,
        KLANG_DELAY_MODE_PING_PONG,
        KLANG_DELAY_MODE_TAPE,
    ] {
        for feedback in [0.0, 0.98] {
            let mut delay = Delay::new(SR);
            let mut index = 0;
            let out = run(&both(sine(200.0, 0.5, 192_000)), |block| {
                let time = |of: [f32; 3]| of[index / 300 % 3];
                let p = params(
                    KLANG_DSP_DELAY,
                    &[
                        (KLANG_DELAY_P_TIME_L_MS, time([200.0, 90.0, 400.0])),
                        (KLANG_DELAY_P_TIME_R_MS, time([300.0, 120.0, 45.0])),
                        (KLANG_DELAY_P_FEEDBACK, feedback),
                        (KLANG_DELAY_P_WOW_DEPTH_MS, 2.0),
                    ],
                );
                delay.configure(mode, &p, None);
                delay.process(1.0, block);
                index += 1;
            });
            let out = &out[0][24_000..];
            let peak = out.iter().fold(0f32, |p, x| p.max(x.abs()));
            assert!(peak < 3.0, "mode {mode}: peak {peak}");
            if feedback == 0.0 {
                // The steepest slope of the sine, twice for the octave tape may bend by.
                let step = out.windows(2).fold(0f32, |p, w| p.max((w[1] - w[0]).abs()));
                assert!(step < 2.2 * 0.0262 * 0.5, "mode {mode}: step {step}");
            }
        }
    }
}

#[test]
fn saturator_lines_up_its_paths_and_does_not_alias() {
    let half_band = HalfBand::new();
    let mut p = params(
        KLANG_DSP_SATURATOR,
        &[(KLANG_SAT_P_DRIVE_DB, 0.0), (KLANG_SAT_P_TONE_HZ, 20_000.0)],
    );
    // A quiet signal passes unchanged at any blend, 23 samples late.
    for wet in [0.0, 0.5, 1.0] {
        let mut saturator = Saturator::new(SR);
        let input = both(sine(3000.0, 0.01, 9_600));
        let out = run(&input, |block| {
            saturator.configure(&p);
            saturator.process(&half_band, wet, block);
        });
        let worst = (4_800..9_600)
            .map(|i| (out[0][i] - input[0][i - Saturator::LATENCY]).abs())
            .fold(0f32, f32::max);
        assert!(worst < 1e-4, "wet {wet}: {worst}");
    }
    // Hard drive on 7 kHz: the third harmonic at 21 kHz survives, the fifth would fold to 13 kHz.
    p[KLANG_SAT_P_DRIVE_DB as usize] = 18.0;
    let mut saturator = Saturator::new(SR);
    let out = run(&both(sine(7000.0, 0.5, 48_000)), |block| {
        saturator.configure(&p);
        saturator.process(&half_band, 1.0, block);
    });
    let level = |x: &[f32], hz: f64| {
        let w = std::f64::consts::TAU * hz / f64::from(SR);
        let (re, im) = x.iter().enumerate().fold((0.0, 0.0), |(re, im), (i, x)| {
            let (s, c) = (w * i as f64).sin_cos();
            (re + f64::from(*x) * c, im + f64::from(*x) * s)
        });
        db(2.0 * re.hypot(im) / x.len() as f64)
    };
    let fundamental = level(&out[0][24_000..], 7000.0);
    let folded = level(&out[0][24_000..], 13_000.0) - fundamental;
    let direct: Vec<f32> = sine(7000.0, 0.5 * f64::from(db_to_gain(18.0)), 24_000)
        .into_iter()
        .map(soft_clip)
        .collect();
    let naive = level(&direct, 13_000.0) - level(&direct, 7000.0);
    println!("alias at 13 kHz: {folded:.1} dB, without oversampling {naive:.1} dB");
    assert!(folded < -45.0 && folded < naive - 20.0);
}

#[test]
fn radio_is_band_limited_and_silent_when_idle() {
    let p = params(
        KLANG_DSP_RADIO,
        &[
            (KLANG_RADIO_P_BITS, 24.0),
            (KLANG_RADIO_P_HOLD_RATE_HZ, 48_000.0),
            (KLANG_RADIO_P_NOISE_DB, -120.0),
            (KLANG_RADIO_P_DRIVE_DB, 0.0),
        ],
    );
    let gain = |hz: f64| {
        let mut radio = Radio::new(SR, 5);
        let input = both(sine(hz, 0.05, 24_000));
        let out = run(&input, |block| {
            radio.configure(&p);
            radio.process(1.0, block);
        });
        db(rms(&out[0][12_000..]) / rms(&input[0][12_000..]))
    };
    assert!(gain(1000.0).abs() < 0.3, "{}", gain(1000.0));
    assert!(
        gain(60.0) < -25.0 && gain(12_000.0) < -20.0,
        "{} {}",
        gain(60.0),
        gain(12_000.0)
    );

    let p = params(KLANG_DSP_RADIO, &[]);
    let mut radio = Radio::new(SR, 5);
    let mut input = sine(1000.0, 0.2, 24_000);
    input.extend(vec![0.0; 48_000]);
    let out = run(&both(input), |block| {
        radio.configure(&p);
        radio.process(1.0, block);
    });
    assert!(rms(&out[0][12_000..24_000]) > 0.05);
    assert!(rms(&out[0][60_000..]) < 1e-6, "hiss without a signal");
}

#[test]
fn chorus_is_wide_and_bounded() {
    let p = params(KLANG_DSP_CHORUS, &[(KLANG_CHORUS_P_FEEDBACK, 0.9)]);
    let mut chorus = Chorus::new(SR);
    let input = both(sine(440.0, 0.5, 192_000));
    let out = run(&input, |block| {
        chorus.configure(&p);
        chorus.process(0.5, block);
    });
    let peak = out[0].iter().fold(0f32, |p, x| p.max(x.abs()));
    assert!(peak < 2.5, "{peak}");
    let side: Vec<f32> = out[0].iter().zip(&out[1]).map(|(l, r)| l - r).collect();
    assert!(
        rms(&side[48_000..]) > 0.05,
        "a 90 degree offset separates the sides"
    );
}

#[test]
fn modules_survive_any_parameter() {
    let half_band = HalfBand::new();
    let mut noise = Noise(99);
    let values = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.0,
        -1.0,
        1e30,
        -1e30,
        1e-30,
        1.0,
        440.0,
    ];
    for _ in 0..200 {
        let p: [f32; 16] =
            core::array::from_fn(|_| values[(noise.next().abs() * 9.99) as usize % values.len()]);
        let room = KlangAcousticState {
            rt60_s: p[0],
            tap_delay_ms: [p[1]; 6],
            tap_gain: [p[2]; 6],
            tap_pan: [p[3]; 6],
            hf_ratio: p[4],
            pre_delay_ms: p[5],
            early_gain: p[6],
            late_gain: p[7],
            ..Default::default()
        };
        let mode = (noise.next().abs() * 1e9) as u32;
        let mut eq = Eq4::default();
        let mut dynamics = Dynamics::default();
        let mut reverb = Reverb::new(SR, 1);
        let mut delay = Delay::new(SR);
        let mut saturator = Saturator::new(SR);
        let mut radio = Radio::new(SR, 1);
        let mut chorus = Chorus::new(SR);
        for _ in 0..8 {
            let mut fresh = || {
                let mut block = SILENCE;
                block
                    .as_flattened_mut()
                    .iter_mut()
                    .for_each(|x| *x = noise.next());
                block
            };
            let mut blocks = [(); 7].map(|()| fresh());
            eq.configure(mode, &p, SR, false);
            eq.process(1.0, &mut blocks[0]);
            dynamics.configure(KLANG_DSP_COMPRESSOR + mode % 3, mode, &p, SR);
            dynamics.process(1.0, &mut blocks[1], None);
            reverb.configure(&p, mode.is_multiple_of(2).then_some(&room));
            reverb.process(1.0, &mut blocks[2]);
            delay.configure(mode % 4, &p, Some(f64::from(p[3])));
            delay.process(1.0, &mut blocks[3]);
            saturator.configure(&p);
            saturator.process(&half_band, 1.0, &mut blocks[4]);
            radio.configure(&p);
            radio.process(1.0, &mut blocks[5]);
            chorus.configure(&p);
            chorus.process(1.0, &mut blocks[6]);
            for (index, block) in blocks.iter().enumerate() {
                assert!(
                    block
                        .as_flattened()
                        .iter()
                        .all(|x| x.is_finite() && x.abs() < 1e12),
                    "module {index} with {p:?}"
                );
            }
        }
    }
}
