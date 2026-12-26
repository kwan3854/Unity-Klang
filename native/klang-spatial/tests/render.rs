#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use klang_spatial::*;
    use std::f32::consts::TAU;

    fn pose(azimuth_deg: f32, elevation_deg: f32) -> HrtfParams {
        HrtfParams {
            azimuth_deg,
            elevation_deg,
            distance_m: 2.,
            head_radius_m: 0.0875,
        }
    }
    fn tone(hz: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| 0.3 * (TAU * hz * i as f32 / 48000.).sin())
            .collect()
    }
    fn energy(x: &[f32]) -> f32 {
        assert!(x.iter().all(|v| v.is_normal() || *v == 0.));
        x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32
    }
    fn averaged_hz(x: &[f32], rate: u32) -> f32 {
        x.windows(2).filter(|p| p[0] < 0. && p[1] >= 0.).count() as f32 * rate as f32
            / x.len() as f32
    }
    fn distance(curve: Rolloff) -> DistanceParams {
        DistanceParams {
            near_m: 1.,
            far_m: 60.,
            curve,
            air_loss_db_per_m_at_8k: 0.04,
        }
    }
    fn clear() -> Occlusion {
        Occlusion {
            factor: 0.,
            lpf_hz: 20000.,
        }
    }
    fn room() -> KlangAcousticProbeData {
        ProbeInput {
            walls: [Some(WallHit {
                distance_m: 2.,
                absorption_1k: 0.1,
                scattering: 0.1,
            }); 6],
            source_m: [0.; 3],
            listener_right: AXES[0],
            rays: [RayLoss::default(); 5],
        }
        .estimate()
        .unwrap()
    }

    #[test]
    fn ear_delay_impulse_shadow_and_speaker_latency() {
        for fs in [32000, 44100, 48000, 96000, 192000] {
            for angle in [-90., 90.] {
                let mut p = BinauralPanner::new(fs).unwrap();
                let h = pose(angle, 0.);
                p.set_params(h, OutputMode::Headphones).unwrap();
                let mut impulse = [0.; 256];
                impulse[0] = 1.;
                let mut y = [[0.; 2]; 256];
                p.process(&impulse, &mut y).unwrap();
                let near = usize::from(angle > 0.);
                let far = 1 - near;
                let peak = |ch: usize| {
                    y.iter()
                        .enumerate()
                        .max_by(|(_, a), (_, b)| a[ch].abs().total_cmp(&b[ch].abs()))
                        .unwrap()
                        .0
                };
                assert_eq!(peak(near), 2);
                let delay = h.cues().unwrap().itd_s.abs() * fs as f32;
                assert!(((peak(far) - 2) as f32 - delay).abs() < 1.5);
                assert!(energy(&y.map(|x| x[near])) > energy(&y.map(|x| x[far])) * 2.);
                let mut speakers = BinauralPanner::new(fs).unwrap();
                speakers
                    .set_params(h, OutputMode::Speakers { width: 1. })
                    .unwrap();
                speakers.process(&impulse, &mut y).unwrap();
                assert_eq!(y[0][near], 1.);
                assert!(y[0][far].abs() < 1e-6);
                assert!(y[1..].iter().flatten().all(|v| *v == 0.));
            }
        }
    }

    #[test]
    fn speaker_bypass_does_not_replay_headphone_history() {
        let mut p = BinauralPanner::new(48000).unwrap();
        let h = pose(90., 0.);
        let mut y = [[0.; 2]; 960];
        p.set_params(h, OutputMode::Headphones).unwrap();
        p.process(&[0.5; 960], &mut y).unwrap();
        p.set_params(h, OutputMode::Speakers { width: 1. }).unwrap();
        let mut x = [0.; 960];
        x[475] = 1.;
        p.process(&x, &mut y).unwrap();
        p.set_params(h, OutputMode::Headphones).unwrap();
        p.process(&[0.; 960], &mut y).unwrap();
        assert!(y.iter().flatten().all(|v| *v == 0.));
    }

    #[test]
    fn elevation_moves_notch_and_near_field_warms_bass() {
        let gain = |hz, elevation_deg, dist| {
            let mut p = BinauralPanner::new(48000).unwrap();
            let mut h = pose(0., elevation_deg);
            h.distance_m = dist;
            p.set_params(h, OutputMode::Headphones).unwrap();
            let mono = tone(hz, 4800);
            let mut y = [[0.; 2]; 4800];
            p.process(&mono, &mut y).unwrap();
            (energy(&y.map(|x| x[0])[480..]) / energy(&mono[480..])).sqrt()
        };
        assert!(gain(5700., 90., 1.) > 1.9 * gain(5700., -90., 1.));
        assert!(gain(10100., -90., 1.) > 1.9 * gain(10100., 90., 1.));
        assert!(gain(100., 0., 0.05) > gain(100., 0., 1.) * 1.25);
    }

    #[test]
    fn rotating_camera_and_frequent_room_updates_preserve_dc_continuity() {
        let mut p = BinauralPanner::new(48000).unwrap();
        let mut e = EarlyReflectionEngine::new(48000).unwrap();
        let mut probe = room();
        let mut prev = [0.; 2];
        let zones = [
            RoomPreset::OutdoorYard,
            RoomPreset::ConcreteGarage,
            RoomPreset::AtticWood,
            RoomPreset::TimberLivingRoom,
            RoomPreset::Hallway,
            RoomPreset::TiledBathroom,
        ];
        for i in 0..160 {
            let s = if i % 2 == 0 { 1. } else { -1. };
            p.set_params(pose(90. * s, 45. * s), OutputMode::Headphones)
                .unwrap();
            probe.taps[0].delay_s = 0.003 + i as f32 * 0.0001;
            e.set_probe(probe, Some(zones[i % 6].settings())).unwrap();
            let mut y = [[0.; 2]; 128];
            let x = [0.25; 128];
            p.process(&x, &mut y).unwrap();
            e.process(&x, &mut y, None).unwrap();
            for v in y {
                if i > 12 {
                    for ch in 0..2 {
                        assert!((v[ch] - prev[ch]).abs() < 0.002);
                    }
                }
                prev = v;
            }
        }
    }

    #[test]
    fn pressure_curves_air_and_wall_filter_real_signals() {
        for curve in [
            Rolloff::InverseSquare,
            Rolloff::Log,
            Rolloff::Custom(std::array::from_fn(|i| 1. - i as f32 / 31.)),
        ] {
            let mut p = PropagationProcessor::new(48000).unwrap();
            let d = distance(curve);
            p.set_params(d, 4., clear()).unwrap();
            let mut x = [1.; 100];
            p.process(&mut x);
            assert!((x[99] - d.evaluate(4.).unwrap().gain).abs() < 1e-6);
        }
        let gain = |hz, air, wall| {
            let mut d = distance(Rolloff::InverseSquare);
            d.air_loss_db_per_m_at_8k = air;
            let mut p = PropagationProcessor::new(48000).unwrap();
            p.set_params(d, 32., wall).unwrap();
            let mut x = tone(hz, 4800);
            let before = energy(&x[480..]);
            p.process(&mut x);
            (energy(&x[480..]) / before).sqrt() * 32.
        };
        let wall = Occlusion {
            factor: 0.5,
            lpf_hz: 1000.,
        };
        assert!(gain(8000., 0.4, clear()) < 0.4);
        assert!((gain(100., 0., wall) - 0.5).abs() < 0.01);
        assert!(gain(8000., 0., wall) < 0.01);
        let mut p = PropagationProcessor::new(48000).unwrap();
        p.process(&mut [1.; 100]);
        p.set_params(distance(Rolloff::Log), 1., wall).unwrap();
        let mut x = [1.; 4800];
        p.process(&mut x);
        assert!((x[960] - 0.684).abs() < 0.01);
        p.set_params(distance(Rolloff::Log), 1., clear()).unwrap();
        x.fill(1.);
        p.process(&mut x);
        assert!((x[3840] - 0.816).abs() < 0.01);
    }

    #[test]
    fn doppler_changes_frequency_clamps_and_returns_to_unity() {
        let mut path = PropagationProcessor::new(48000).unwrap();
        for (velocity, ratio) in [(85.75, 1.25), (999., 2.), (-999., 0.5), (0., 1.)] {
            path.set_velocity(velocity, if velocity > 900. { -250. } else { 0. }, false)
                .unwrap();
            let mut x = tone(500., 24000);
            path.process(&mut x);
            assert!((path.pitch_ratio() - ratio).abs() < 0.001);
            let hz = averaged_hz(&x[12000..], 48000);
            assert!((hz - ratio * 500.).abs() <= 5., "{hz} {ratio}");
        }
        path.set_velocity(10., -25., true).unwrap();
        assert_eq!(path.pitch_ratio(), 1.);
    }

    #[test]
    fn measured_mirror_delay_panning_late_send_and_room_decay() {
        let mut m = room();
        m.taps[1..].fill(EarlyReflection::default());
        let r = RoomPreset::ConcreteGarage.settings();
        let mut e = EarlyReflectionEngine::new(48000).unwrap();
        e.set_probe(m, Some(r)).unwrap();
        let mut x = vec![0.; 96000];
        x[0] = 1.;
        let mut stereo = vec![[0.; 2]; x.len()];
        let mut send = vec![0.; x.len()];
        e.process(&x, &mut stereo, Some(&mut send)).unwrap();
        let index = (4. * 48000. / 343.) as usize;
        assert!(stereo[..index].iter().flatten().all(|v| *v == 0.));
        assert!(
            (stereo[index][1] + stereo[index + 1][1] - r.early_gain * m.taps[0].gain).abs() < 1e-6
        );
        assert_eq!(stereo[index][0], 0.);
        assert_eq!(send[0], r.late_send);
        let mut late = LateReverb::new(48000).unwrap();
        late.set_room(r).unwrap();
        late.process(&send, &mut stereo).unwrap();
        let left: Vec<_> = stereo.iter().map(|v| v[0]).collect();
        assert_eq!(left.iter().position(|v| *v != 0.).unwrap(), 1429 + 1008);
        assert!(energy(&left[12000..24000]) > 100. * energy(&left[72000..]));
        assert!(energy(&left[72000..]) > 0.);
        let mut bad = m;
        bad.taps[0].delay_s = f32::INFINITY;
        assert!(e.set_probe(bad, None).is_none());
        assert_eq!(r, e.room());
    }

    #[test]
    fn voice_rate_conversion_gate_and_pre_fx_meter() {
        for rate in [VoiceRate::Hz16000, VoiceRate::Hz24000, VoiceRate::Hz48000] {
            for fs in [32000, 48000, 96000] {
                let input = VoiceInput {
                    rate,
                    gate: true,
                    fx: VoiceFx::Clean,
                };
                let (mut tx, mut pipe) = ProximityVoicePipe::new(fs, input).unwrap();
                let packet: Vec<_> = (0..input.frames_10ms())
                    .map(|i| 0.25 * (TAU * 400. * i as f32 / rate as u32 as f32).sin())
                    .collect();
                let mut x = vec![0.; fs as usize / 100];
                for _ in 0..2 {
                    tx.push(&packet);
                    pipe.process(&mut x);
                    assert_eq!(energy(&x), 0.);
                }
                let mut capture = Vec::new();
                for i in 0..60 {
                    tx.push(&packet);
                    let meter = pipe.process(&mut x);
                    if i >= 10 {
                        assert!(meter.speaking && meter.rms01 > 0.13 && meter.peak01 < 0.26);
                        capture.extend_from_slice(&x);
                    }
                }
                assert!((averaged_hz(&capture, fs) - 400.).abs() <= 2.);
                pipe.set_fx(VoiceFx::WalkieTalkie, true);
                for _ in 0..5 {
                    tx.push(&packet);
                    pipe.process(&mut x);
                }
                assert!(energy(&x) > energy(&capture));
                for _ in 0..30 {
                    pipe.process(&mut x);
                }
                assert_eq!(pipe.starvations(), 1);
                assert!(!pipe.levels().speaking);
                assert!(energy(&x) < 1e-10);
                for _ in 0..3 {
                    tx.push(&packet);
                }
                pipe.process(&mut x);
                assert!(energy(&x) > 0.);
            }
        }
    }

    #[test]
    fn pcm_overflow_count_bad_float_sanitization_and_catchup() {
        let (mut tx, mut pipe) = ProximityVoicePipe::new(
            48000,
            VoiceInput {
                rate: VoiceRate::Hz48000,
                gate: false,
                fx: VoiceFx::TinCan,
            },
        )
        .unwrap();
        assert_eq!(tx.push(&[f32::NAN; 9000]), 8192);
        assert_eq!(tx.dropped(), 808);
        let mut x = [0.; 480];
        pipe.process(&mut x);
        assert_eq!(pipe.discarded(), 8192 - 1440);
        assert_eq!(energy(&x), 0.);
        assert_eq!(tx.push(&[f32::MAX; 480]), 480);
        for _ in 0..6 {
            pipe.process(&mut x);
            assert!(x.iter().all(|v| v.is_finite() && v.abs() <= 0.9));
        }
        let mut y = [[0.; 2]; 4];
        let mut pan = BinauralPanner::new(48000).unwrap();
        assert!(pan.process(&[], &mut y).is_none());
        pan.process(
            &[f32::NEG_INFINITY, f32::NAN, f32::from_bits(1), 0.],
            &mut y,
        )
        .unwrap();
        assert!(y.iter().flatten().all(|v| *v == 0.));
    }

    /// White-ish noise that is the same in every run.
    fn noise(n: usize) -> Vec<f32> {
        let mut x = 0x1234_5678_u32;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as i32 as f32 / 2147483648.
        };
        (0..n).map(|_| 0.5 * next()).collect()
    }

    /// The equations of SPEC 02 section 3, one sample after the other.
    fn reference(x: &[f32], h: HrtfParams) -> Vec<[f32; 2]> {
        let fs = 48000.;
        let c = h.cues().unwrap();
        let pole = |hz: f32| (-TAU * hz / fs).exp();
        let filter = |x: &[f32], hz: f32, q: f32, db: f32| {
            let (s, cos) = (TAU * hz / fs).sin_cos();
            let a = 10f32.powf(db / 40.);
            let alpha = s / (2. * q);
            let a0 = 1. + alpha / a;
            let b = [1. + alpha * a, -2. * cos, 1. - alpha * a].map(|v| v / a0);
            let a = [-2. * cos / a0, (1. - alpha / a) / a0];
            let mut y = vec![0f32; x.len()];
            for n in 0..x.len() {
                let at = |v: &[f32], back: usize| if n >= back { v[n - back] } else { 0. };
                y[n] = b[0] * x[n] + b[1] * at(x, 1) + b[2] * at(x, 2)
                    - a[0] * at(&y, 1)
                    - a[1] * at(&y, 2);
            }
            y
        };
        let shelf = |x: &[f32], a: f32, dry: f32, wet: f32| {
            let mut state = 0f32;
            x.iter()
                .map(|x| {
                    state = (1. - a) * x + a * state;
                    dry * x + wet * state
                })
                .collect::<Vec<_>>()
        };
        let boost = 10f32.powf(c.near_bass_db / 20.) - 1.;
        let warm = shelf(x, pole(180.), 1., boost);
        let common = filter(&warm, c.pinna_notch_hz, 3., -10.);
        let common = filter(&common, c.pinna_peak_hz, 1.3, 4.);
        let ear = |index: usize| {
            let sign = [1., -1.][index];
            let delay = 2. + (sign * c.itd_s * fs).max(0.);
            let read = |n: usize| {
                let whole = delay as usize;
                let at = |back: usize| if n >= back { common[n - back] } else { 0. };
                hermite(
                    [at(whole - 1), at(whole), at(whole + 1), at(whole + 2)],
                    delay - whole as f32,
                )
            };
            let late: Vec<f32> = (0..x.len()).map(read).collect();
            let k = 10f32.powf(c.shadow_db[index] / 20.);
            shelf(&late, pole(c.shadow_corner_hz), k, 1. - k)
        };
        ear(0)
            .into_iter()
            .zip(ear(1))
            .map(|(l, r)| [l, r])
            .collect()
    }

    #[test]
    fn blocks_match_the_equations_sample_by_sample() {
        let x = noise(2000);
        for (azimuth, elevation, distance_m) in [
            (0., 0., 2.),
            (37., 20., 0.3),
            (-90., 0., 5.),
            (140., -35., 1.),
        ] {
            let mut h = pose(azimuth, elevation);
            h.distance_m = distance_m;
            let mut p = BinauralPanner::new(48000).unwrap();
            p.set_params(h, OutputMode::Headphones).unwrap();
            let mut y = vec![[0.; 2]; x.len()];
            p.process(&x, &mut y).unwrap();
            for (n, (a, b)) in y.iter().zip(reference(&x, h)).enumerate() {
                for ear in 0..2 {
                    assert!((a[ear] - b[ear]).abs() < 2e-5, "{azimuth} {n} {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn a_moving_source_sounds_the_same_in_blocks_of_any_length() {
        let x = noise(9600);
        let run = |block: usize| {
            let mut pan = BinauralPanner::new(48000).unwrap();
            let mut path = PropagationProcessor::without_doppler(48000).unwrap();
            let mut early = EarlyReflectionEngine::new(48000).unwrap();
            let mut y = vec![[0.; 2]; x.len()];
            // Every 960 samples another pose, on both sides of the middle, and another room.
            for (step, (x, y)) in x.chunks(960).zip(y.chunks_mut(960)).enumerate() {
                let side = if step % 2 == 0 { 1. } else { -1. };
                pan.set_params(pose(70. * side, 10. * step as f32), OutputMode::Headphones)
                    .unwrap();
                let wall = Occlusion {
                    factor: 0.05 * step as f32,
                    lpf_hz: 20000. - 1500. * step as f32,
                };
                let air = DirectPath {
                    gain: 1.,
                    air_lpf_hz: 9000. + 500. * step as f32,
                };
                path.set_path(air, wall).unwrap();
                let mut probe = room();
                probe.taps[0].delay_s = 0.004 + 0.001 * step as f32;
                early
                    .set_probe(probe, Some(RoomPreset::Hallway.settings()))
                    .unwrap();
                for (x, y) in x.chunks(block).zip(y.chunks_mut(block)) {
                    let mut x = x.to_vec();
                    path.process(&mut x);
                    pan.process(&x, y).unwrap();
                    early.process(&x, y, None).unwrap();
                }
            }
            y
        };
        let whole = run(960);
        for block in [1, 64, 113] {
            for (n, (a, b)) in run(block).iter().zip(&whole).enumerate() {
                for ear in 0..2 {
                    // The lines of the transitions are drawn block by block.
                    assert!((a[ear] - b[ear]).abs() < 2e-4, "{block} {n} {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn a_reset_processor_is_as_good_as_a_new_one() {
        let x = noise(640);
        let mut pan = BinauralPanner::new(48000).unwrap();
        let mut path = PropagationProcessor::new(48000).unwrap();
        let mut early = EarlyReflectionEngine::new(48000).unwrap();
        let mut run = |azimuth: f32| {
            let (mut mono, mut y) = (x.clone(), vec![[0.; 2]; x.len()]);
            pan.set_params(pose(azimuth, 0.), OutputMode::Headphones)
                .unwrap();
            path.set_params(distance(Rolloff::Log), 9., clear())
                .unwrap();
            early.set_probe(room(), None).unwrap();
            path.process(&mut mono);
            pan.process(&mono, &mut y).unwrap();
            early.process(&mono, &mut y, None).unwrap();
            let ringing = early.is_ringing();
            pan.reset();
            path.reset();
            early.reset();
            assert!(ringing && !early.is_ringing());
            y
        };
        let first = run(50.);
        run(-120.);
        assert_eq!(first, run(50.));
    }

    #[test]
    fn reflections_ring_as_long_as_their_longest_tap() {
        let mut e = EarlyReflectionEngine::new(48000).unwrap();
        let mut taps = [EarlyReflection::default(); 6];
        taps[3] = EarlyReflection {
            delay_s: 0.02,
            gain: 0.5,
            pan: 0.,
        };
        // Out of range, so silent.
        taps[4].delay_s = 3.;
        taps[4].gain = 0.5;
        e.set_room(taps, RoomPreset::Hallway.settings());
        assert!(!e.is_ringing());
        let mut x = [0.; BLOCK];
        let mut out = [[0.; BLOCK]; 2];
        x[0] = 1.;
        e.process_block(&x, &mut out);
        let mut heard = 0.;
        let mut blocks = 1;
        while e.is_ringing() {
            e.process_block(&[0.; BLOCK], &mut out);
            heard += out.as_flattened().iter().sum::<f32>();
            blocks += 1;
            assert!(blocks < 100);
        }
        // 960 samples are 15 blocks.
        assert_eq!(blocks, 17);
        let expected = 0.5 * 0.56 * 2f32.sqrt();
        assert!((heard - expected).abs() < 1e-3, "{heard} {expected}");
        e.process_block(&[0.; BLOCK], &mut out);
        assert_eq!(out, [[0.; BLOCK]; 2]);
    }
}
