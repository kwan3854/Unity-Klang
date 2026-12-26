mod common;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    //! One test per process so no other test counts towards this measurement.
    //! GlobalAlloc requires unsafe even for a transparent System forwarding shim.
    //! Neither library allows unsafe code.
    use super::common::*;
    use klang_spatial::*;
    use klang_synth::*;
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        hint::black_box,
        sync::atomic::{AtomicUsize, Ordering::Relaxed},
    };

    struct Counting;
    static BYTES: AtomicUsize = AtomicUsize::new(0);
    static FREES: AtomicUsize = AtomicUsize::new(0);

    // SAFETY: exact System pointer and layout forwarded unchanged in both
    // directions. The counters do not allocate, block or unwind.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            BYTES.fetch_add(layout.size(), Relaxed);
            // SAFETY: forwarding the caller's valid layout directly.
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            FREES.fetch_add(1, Relaxed);
            // SAFETY: all allocations above came from System with this layout.
            unsafe { System.dealloc(ptr, layout) }
        }
    }
    #[global_allocator]
    static ALLOC: Counting = Counting;

    #[test]
    fn zero_alloc_all_renderers_10000_callbacks() {
        let mut modal = ModalVoice::new(48000).unwrap();
        let mut friction =
            ContinuousFrictionSynth::new(48000, Material::WoodHard, Material::WoodSoft, 12)
                .unwrap();
        let mut fluid = FluidWindSynth::new(48000, 19).unwrap();
        let mut gib = FormantGibberishSynth::new(48000).unwrap();
        let mut hrtf = BinauralPanner::new(48000).unwrap();
        let mut path = propagation().unwrap();
        path.set_velocity(1., -9., false).unwrap();
        let mut early = EarlyReflectionEngine::new(48000).unwrap();
        let mut late = LateReverb::new(48000).unwrap();
        let (mut tx, mut pipe) = ProximityVoicePipe::new(
            48000,
            VoiceInput {
                rate: VoiceRate::Hz24000,
                gate: true,
                fx: VoiceFx::Clean,
            },
        )
        .unwrap();
        let packet = std::array::from_fn::<_, 128, _>(|i| {
            (i as f32 * std::f32::consts::TAU / 64.).sin() * 0.2
        });
        for _ in 0..5 {
            tx.push(&packet);
        }
        let mut mono = [0.; 256];
        let mut stereo = [[0.; 2]; 256];
        let mut send = [0.; 256];

        let before = BYTES.load(Relaxed);
        let released = FREES.load(Relaxed);
        for i in 0..10000 {
            if i % 70 == 0 {
                modal
                    .trigger(
                        ModalTrigger {
                            pair: MaterialPair {
                                modifier: SurfaceModifier::Wet,
                                ..hit().pair
                            },
                            wetness: 0.7,
                            ..hit()
                        },
                        i,
                    )
                    .unwrap();
                gib.trigger(
                    GibberishParams {
                        reaction: Reaction::Aha,
                        base_pitch_hz: 180.,
                        syllables_per_s: 4.,
                        contour_st: Reaction::Aha.contour(Emotion::Neutral),
                    },
                    1.,
                    0.14,
                    i,
                )
                .unwrap();
            }
            let motion = (i as f32 * 0.04).sin();
            fluid
                .set_params(FlowParams {
                    kind: FlowKind::Water,
                    flow_lps: 4.,
                    splash_litres: if i % 67 == 0 { 5. } else { 0. },
                    nozzle_pressure_kpa: 145.,
                })
                .unwrap();
            friction
                .set_params(FrictionParams {
                    slide_speed_mps: 0.8,
                    normal_force_n: 200.,
                    roughness: 0.6,
                    tension: 0.5 + 0.4 * motion,
                })
                .unwrap();
            early
                .set_probe(
                    room(motion).unwrap(),
                    Some(RoomPreset::TimberLivingRoom.settings()),
                )
                .unwrap();
            late.set_room(early.room()).unwrap();
            hrtf.set_params(pose(160. * motion), OutputMode::Headphones)
                .unwrap();
            modal.render(&mut mono);
            black_box(&mono);
            friction.render(&mut mono);
            black_box(&mono);
            fluid.render(&mut mono);
            black_box(&mono);
            gib.render(&mut mono);
            black_box(&mono);
            assert_eq!(tx.push(&packet), 128);
            pipe.set_fx(
                [VoiceFx::Clean, VoiceFx::WalkieTalkie, VoiceFx::TinCan][(i as usize / 30) % 3],
                true,
            );
            send.fill(0.);
            pipe.process_spatial(
                &mut mono,
                &mut stereo,
                Some(&mut send),
                &mut path,
                &mut hrtf,
                &mut early,
            )
            .unwrap();
            late.process(&send, &mut stereo).unwrap();
            black_box(&stereo);
        }
        let bytes = BYTES.load(Relaxed) - before;
        let frees = FREES.load(Relaxed) - released;
        println!(
            "10000 x 256 frames at 48 kHz, all processors: {bytes} bytes allocated and {frees} deallocations"
        );
        assert_eq!((bytes, frees), (0, 0));
        assert_eq!(pipe.starvations(), 0);
        assert_eq!(tx.dropped(), 0);
    }
}
