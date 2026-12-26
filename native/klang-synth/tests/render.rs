#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use klang_synth::*;

    const FS: u32 = 48_000;

    fn event(target: Material) -> ModalTrigger {
        ModalTrigger {
            pair: MaterialPair {
                striker: Material::WoodHard,
                target,
                modifier: SurfaceModifier::Dry,
            },
            mass_kg: target.preset().reference_mass_kg,
            velocity_mps: 5.,
            position: 0.37,
            wetness: 0.,
            striker_hardness: 0.78,
        }
    }

    fn energy(x: &[f32]) -> f32 {
        assert!(x.iter().all(|x| x.is_normal() || *x == 0.));
        x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32
    }

    #[test]
    fn all_1536_pairs_render_and_each_texture_changes_the_pcm() {
        use SurfaceModifier::*;
        let mut seen = [false; 1536];
        let mut dry = [0.; 768];
        for target in Material::ALL {
            for striker in Material::ALL {
                for modifier in [Dry, Wet, Grass, Dust, Gravel, Snow] {
                    let pair = MaterialPair {
                        striker,
                        target,
                        modifier,
                    };
                    let mut voice = ModalVoice::new(FS).unwrap();
                    let hit = ModalTrigger {
                        pair,
                        striker_hardness: striker.preset().hardness,
                        wetness: 0.6,
                        ..event(target)
                    };
                    voice.trigger(hit, 113).unwrap();
                    let mut x = [0.; 768];
                    voice.render(&mut x);
                    assert!(energy(&x) > 1e-8, "{pair:?}");
                    assert_eq!(x[0], 0.);
                    if modifier == Dry {
                        dry = x;
                    } else {
                        assert_ne!(x, dry);
                    }
                    seen[pair.index()] = true;
                }
            }
        }
        assert!(seen.iter().all(|v| *v));
    }

    #[test]
    fn rendered_single_pole_pitch_decay_and_sleep() {
        let hit = event(Material::EnamelPot);
        let mut voice = ModalVoice::new(FS).unwrap();
        let modes = [Mode {
            hz: 600.,
            gain: 1.,
            t60_s: 0.5,
        }];
        for (mass, hz) in [(1., 600), (8., 300)] {
            voice
                .trigger_patch(
                    ModalTrigger {
                        mass_kg: hit.mass_kg * mass,
                        ..hit
                    },
                    ModalPatch {
                        modes: &modes,
                        ..ModalPatch::preset(hit.pair.target)
                    },
                    1,
                )
                .unwrap();
            let mut x = [0.; 48000];
            voice.render(&mut x);
            let crossings = x[4800..14400]
                .windows(2)
                .filter(|p| p[0] < 0. && p[1] >= 0.)
                .count();
            assert_eq!(crossings, hz / 5);
            let db = 10. * (energy(&x[28800..29760]) / energy(&x[4800..5760])).log10();
            println!("{hz} Hz mode lost {db:.3} dB in 500 ms");
            assert!((db + 60.).abs() < 0.1);
            assert!(!voice.is_active());
            assert!(x[37000..].iter().all(|v| *v == 0.));
            let last = x.iter().rfind(|v| **v != 0.).unwrap();
            assert!(last.abs() < 0.000032);
        }
    }

    #[test]
    fn extended_bank_restrike_invalid_trigger_and_partition_invariance() {
        let mut a = ModalVoice::new(FS).unwrap();
        let mut b = ModalVoice::new(FS).unwrap();
        let hit = event(Material::HeavySteel);
        let mut modes = [Mode {
            hz: 700.,
            gain: 0.,
            t60_s: 0.7,
        }; 16];
        modes[15].gain = 1.;
        let patch = ModalPatch {
            modes: &modes,
            ..ModalPatch::preset(hit.pair.target)
        };
        for voice in [&mut a, &mut b] {
            voice.trigger_patch(hit, patch, 7).unwrap();
        }
        let mut x = [0.; 4800];
        let mut y = x;
        a.render(&mut x);
        for block in y.chunks_mut(113) {
            b.render(block);
        }
        assert_eq!(x, y);
        assert!(energy(&x[3200..]) > 1e-7);
        assert!(
            b.trigger(
                ModalTrigger {
                    velocity_mps: f32::NAN,
                    ..hit
                },
                33
            )
            .is_none()
        );
        a.trigger_patch(hit, patch, 8).unwrap();
        a.render(&mut x);
        b.render(&mut y);
        assert_eq!(x[0], y[0]);
        assert!(energy(&x) > energy(&y));
        assert!(
            a.trigger_patch(
                hit,
                ModalPatch {
                    modes: &[],
                    ..patch
                },
                0
            )
            .is_none()
        );
    }

    #[test]
    fn velocities_and_load_change_real_pcm_without_retuning_support() {
        for m in [
            Material::EnamelPot,
            Material::ClaySkinSlap,
            Material::ThinTin,
            Material::PlasticHard,
            Material::Rubber,
        ] {
            let energies = [0.45, 2., 6.].map(|velocity_mps| {
                let mut s = ModalVoice::new(FS).unwrap();
                s.trigger(
                    ModalTrigger {
                        velocity_mps,
                        ..event(m)
                    },
                    3,
                )
                .unwrap();
                let mut x = [0.; 4800];
                s.render(&mut x);
                energy(&x)
            });
            assert!(energies.windows(2).all(|p| p[1] > p[0]));
        }
        let step = FootstepParams {
            shoe: Shoe::LeatherBoot,
            phase: FootPhase::HeelStrike,
            target: Material::HollowPlank,
            modifier: SurfaceModifier::Dry,
            wetness: 0.,
            speed_mps: 2.,
            supported_mass_kg: 75.,
            squat: 0.,
            slip_mps: 0.,
        };
        let mut scratch = [0.; 4800];
        for wetness in [0., 0.8] {
            for squat in [0., 1.] {
                let p = FootstepParams {
                    wetness,
                    squat,
                    ..step
                }
                .plan()
                .unwrap();
                let mut voice = ModalVoice::new(FS).unwrap();
                voice.trigger_step(p, 9).unwrap();
                voice.render(&mut scratch);
                assert!(energy(&scratch) > 1e-6);
            }
        }
    }

    #[test]
    fn live_scrape_creak_and_metal_decay_after_release() {
        for (target, tension) in [
            (Material::WoodSoft, 0.1),
            (Material::WoodHard, 0.9),
            (Material::HeavySteel, 0.3),
        ] {
            let mut s = ContinuousFrictionSynth::new(FS, Material::WoodHard, target, 72).unwrap();
            let drag = FrictionParams {
                slide_speed_mps: 0.8,
                normal_force_n: 230.,
                roughness: 0.6,
                tension,
            };
            s.set_params(drag).unwrap();
            let mut x = [0.; 4800];
            s.render(&mut x);
            let active = energy(&x);
            assert!(active > 1e-6);
            let prev = x[4799];
            s.set_params(FrictionParams {
                normal_force_n: 0.,
                ..drag
            })
            .unwrap();
            assert!(
                s.set_params(FrictionParams {
                    tension: f32::INFINITY,
                    ..drag
                })
                .is_none()
            );
            s.render(&mut x);
            assert!((x[0] - prev).abs() < 0.2);
            assert!(energy(&x) > 1e-8);
            for _ in 0..50 {
                s.render(&mut x);
            }
            assert!(energy(&x) < 1e-9);
        }
    }

    #[test]
    fn one_shot_splash_and_sustained_water_wind_air_jet() {
        let base = FlowParams {
            kind: FlowKind::Water,
            flow_lps: 0.,
            splash_litres: 5.,
            nozzle_pressure_kpa: 0.,
        };
        let mut x = [0.; 4800];
        for kind in [FlowKind::Water, FlowKind::Wind, FlowKind::AirJet] {
            let mut s = FluidWindSynth::new(FS, 19).unwrap();
            s.set_params(FlowParams { kind, ..base }).unwrap();
            s.render(&mut x);
            assert_eq!(energy(&x) > 0., kind == FlowKind::Water);
            for _ in 0..20 {
                s.render(&mut x);
            }
            assert!(energy(&x) < 1e-10);
            s.set_params(FlowParams {
                kind,
                flow_lps: 7.,
                splash_litres: 0.,
                nozzle_pressure_kpa: 210.,
            })
            .unwrap();
            for _ in 0..4 {
                s.render(&mut x);
                assert!(energy(&x) > 1e-6);
            }
        }
    }

    #[test]
    fn phrase_interruption_starts_at_previous_sample() {
        let mut synth = FormantGibberishSynth::new(FS).unwrap();
        let params = GibberishParams {
            reaction: Reaction::Hey,
            base_pitch_hz: 192.,
            syllables_per_s: 4.,
            contour_st: [0.; 3],
        };
        let mut x = [0.; 3271];
        synth.trigger(params, 1., 0.1, 23).unwrap();
        synth.render(&mut x);
        let last = x[3270];
        assert!(last.abs() > 0.001);
        synth
            .trigger(
                GibberishParams {
                    reaction: Reaction::Hm,
                    ..params
                },
                1.,
                0.2,
                26,
            )
            .unwrap();
        synth.render(&mut x);
        assert_eq!(x[0], last);
        assert!(energy(&x[480..]) > 0.001);
    }

    #[test]
    fn puppet_meter_tracks_all_phrases_and_releases_to_silence() {
        for reaction in [Reaction::Aha, Reaction::Hm, Reaction::UhOh, Reaction::Hey] {
            let mut s = FormantGibberishSynth::new(FS).unwrap();
            let p = GibberishParams {
                reaction,
                base_pitch_hz: 170.,
                syllables_per_s: 4.,
                contour_st: reaction.contour(Emotion::Neutral),
            };
            s.trigger(p, 1., 0.05, 17).unwrap();
            let mut x = [0.; 480];
            let first = s.render(&mut x);
            assert!(first.speaking && first.rms01 > 0. && first.pitch_hz > 100.);
            let mut count = 1;
            let mut silent = 0;
            while s.envelope().speaking && count < 60 {
                s.render(&mut x);
                if energy(&x) == 0. {
                    // The aspirated break before the second syllable of "Aha".
                    assert_eq!(reaction, Reaction::Aha);
                    assert!((22..25).contains(&count));
                    silent += 1;
                }
                assert!(s.envelope().peak01 <= 1.);
                count += 1;
            }
            assert!(silent <= 2);
            assert_eq!(count, (100. * p.frame(0.).unwrap().duration_s) as usize);
            for _ in 0..100 {
                s.render(&mut x);
            }
            assert_eq!(energy(&x), 0.);
            assert!(s.envelope().rms01 < 1e-4 && s.envelope().peak01 < 1e-4);
        }
    }
}
