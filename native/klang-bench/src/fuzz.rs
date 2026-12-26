//! Gate N4 of `SPEC_03` section 9: NaN, infinities, denormals, extreme values, stale and forged
//! handles. Nothing of it may crash, panic or reach the output.

use crate::engine::{Engine, clip_desc, param, track_desc};
use crate::gates::{scaled, sine, turn};
use klang_core::abi::*;
use klang_core::defaults;
use klang_core::rt::Rng;
use klang_ffi::*;
use std::cell::RefCell;
use std::ptr::null;

/// Floats and integers that break things.
const HOSTILE: [u32; 20] = [
    0x7FC0_0000, // NaN
    0xFFC0_0001,
    0x7F80_0000, // infinity
    0xFF80_0000,
    0x7F7F_FFFF, // largest finite
    0xFF7F_FFFF,
    1, // denormal
    0x8000_0001,
    0x8000_0000, // -0
    0,
    0x3F80_0000, // 1
    0xBF80_0000,
    0x4974_2400, // 1e6
    0x3089_705F, // 1e-9
    0x7149_F2CA, // 1e30
    2,
    31,
    255,
    0x7FFF_FFFF,
    u32::MAX,
];

/// Shared, because one call needs several numbers at once.
struct Fuzz(RefCell<Rng>);

impl Fuzz {
    fn word(&self) -> u32 {
        self.0.borrow_mut().next_u32()
    }

    fn bipolar(&self) -> f32 {
        self.0.borrow_mut().bipolar()
    }

    fn below(&self, count: usize) -> usize {
        self.word() as usize % count
    }

    /// Overwrites up to three words of a sound value.
    fn spoil<T: Copy>(&self, mut value: T) -> T {
        let words = size_of::<T>() / 4;
        assert!(align_of::<T>() >= 4);
        for _ in 0..self.below(4) {
            let (word, bits) = (self.below(words), HOSTILE[self.below(HOSTILE.len())]);
            // SAFETY: ABI structs are plain 32 and 64 bit numbers, so any bits are a value.
            unsafe { (&raw mut value).cast::<u32>().add(word).write(bits) };
        }
        value
    }

    /// An id that once was, never was, or is.
    fn id(&self, known: &[u64]) -> u64 {
        match self.below(8) {
            0 => u64::from(self.word()) << 32 | u64::from(self.word()),
            1 => u64::from(self.word() % 40),
            2 => self.below(4) as u64 | 1 << 32,
            3 => u64::MAX,
            _ if known.is_empty() => 0,
            _ => known[self.below(known.len())],
        }
    }
}

fn remember(list: &mut Vec<u64>, fuzz: &Fuzz, id: Result<u64, KlangStatus>) {
    if let Ok(id) = id {
        if list.len() < 64 {
            list.push(id);
        } else {
            let index = fuzz.below(64);
            list[index] = id;
        }
    }
}

#[test]
fn n4_nothing_hostile_gets_through() {
    let _turn = turn();
    // For longer sessions with other seeds: KLANG_FUZZ_SEED=100 KLANG_FUZZ_BLOCKS=100000.
    let given = |name| std::env::var(name).ok().and_then(|text| text.parse().ok());
    let first: u32 = given("KLANG_FUZZ_SEED").unwrap_or(1);
    let blocks = given("KLANG_FUZZ_BLOCKS").map_or(scaled(15_000), |blocks| blocks as usize);
    let seeds: Vec<u32> = (first..first + 4).collect();
    let results: Vec<_> = std::thread::scope(|scope| {
        let threads: Vec<_> = seeds
            .iter()
            .map(|seed| scope.spawn(move || abuse(*seed, blocks)))
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    for (calls, accepted, blocks, loud) in results {
        println!("N4: {calls} hostile calls, {accepted} accepted, {blocks} blocks, {loud} audible");
        assert!(accepted > calls / 20, "the fuzzer reaches past validation");
        assert!(loud > blocks / 20, "the engine still plays");
    }
}

/// Calls random functions with spoilt arguments and checks what is rendered in between.
fn abuse(seed: u32, blocks: usize) -> (usize, usize, usize, usize) {
    let fuzz = &Fuzz(RefCell::new(Rng::new(seed)));
    let engine = Engine::new(|config| {
        config.max_clips = 48;
        config.max_pcm_streams = 8;
        config.max_synth_patches = 8;
        config.max_music_tracks = 8;
    })
    .unwrap();
    let handle = engine.handle();
    // Borrowed memory with every kind of bad sample in it, and good audio in between.
    let mut poison = sine(440.0, 0.5, 8_192);
    for _ in 0..500 {
        let at = fuzz.below(poison.len());
        poison[at] = f32::from_bits(HOSTILE[fuzz.below(HOSTILE.len())]);
    }
    let markers = [0u64, 500, 3_000].map(|frame| KlangMusicMarker {
        frame,
        marker_id: 1 + frame as u32,
        flags: 0,
    });
    let [mut clips, mut patches, mut streams, mut voices, mut tracks] = [const { Vec::new() }; 5];
    let (mut calls, mut accepted, mut loud) = (0, 0, 0);
    let mut out = vec![0f32; 8 * 1_024];
    for _ in 0..blocks {
        for _ in 0..fuzz.below(12) {
            calls += 1;
            let clip = fuzz.id(&clips);
            let voice = fuzz.id(&voices);
            let track = fuzz.id(&tracks);
            let stream = fuzz.id(&streams);
            let bus = [0, 1, 2, 3, 4, 5, 6, 7, 8, 20, 31, 32, u32::MAX][fuzz.below(13)];
            let mut command = fuzz.spoil(KlangVoiceCommand {
                kind: 1 + fuzz.below(7) as u32,
                flags: fuzz.word() & 0x7F,
                voice,
                source: clip,
                loop_count: fuzz.below(3) as i32 - 1,
                pitch: 0.125 + fuzz.below(8) as f32,
                param_mask: fuzz.word() & 0x7FF,
                quantize: fuzz.below(4) as u32,
                ..defaults::voice_command()
            });
            let trigger = fuzz.spoil(crate::scene::strike(&mut Rng::new(seed)));
            let spatial = fuzz.spoil(KlangSpatialParams {
                position: [2.0, 0.0, 1.0],
                ..defaults::spatial()
            });
            // SAFETY: every pointer is valid for the length that goes with it, and `poison` outlives
            // the engine. Everything else is meant to be wrong.
            let status = unsafe {
                match fuzz.below(29) {
                    0 | 1 => {
                        let sound = KlangClipDesc {
                            format: 1 + fuzz.below(2) as u32,
                            flags: fuzz.word() & 7,
                            loop_start_frame: 100,
                            ..clip_desc(1 + fuzz.below(2) as u32, 2_048)
                        };
                        let mut desc = fuzz.spoil(sound);
                        // The one thing that nobody can check is the size of the memory.
                        desc.frame_count = desc.frame_count.min(4_096);
                        let mut id = 0;
                        let status =
                            klang_clip_create(handle, &desc, poison.as_ptr().cast(), &mut id);
                        remember(&mut clips, fuzz, (id != 0).then_some(id).ok_or(status));
                        status
                    }
                    2 => klang_clip_destroy(handle, clip),
                    3 => {
                        let mut desc = KlangSynthPatchDesc {
                            struct_size: size_of::<KlangSynthPatchDesc>() as u32,
                            mode_count: 16,
                            reference_mass_kg: 1.0,
                            freq_hz: [440.0; 16],
                            gain: [0.2; 16],
                            t60_s: [1.0; 16],
                            ..Default::default()
                        };
                        desc = fuzz.spoil(desc);
                        let id = engine.patch(&desc);
                        remember(&mut patches, fuzz, id);
                        id.err().unwrap_or(KlangStatus::Ok)
                    }
                    4 => klang_synth_patch_destroy(handle, fuzz.id(&patches)),
                    5 => {
                        let desc = fuzz.spoil(KlangPcmStreamDesc {
                            struct_size: size_of::<KlangPcmStreamDesc>() as u32,
                            sample_rate: 24_000,
                            channels: 1,
                            flags: fuzz.below(2) as u32,
                            capacity_frames: 2_048,
                            target_latency_ms: 10.0,
                            user_data: 0,
                        });
                        let mut id = 0;
                        let status = klang_pcm_stream_create(handle, &desc, &mut id);
                        remember(&mut streams, fuzz, (id != 0).then_some(id).ok_or(status));
                        status
                    }
                    6 | 7 => {
                        let mut written = 0;
                        let frames = fuzz.below(4_096) as u32;
                        klang_pcm_stream_write_f32(
                            handle,
                            stream,
                            poison.as_ptr(),
                            frames,
                            &mut written,
                        )
                    }
                    8 if fuzz.below(4) == 0 => klang_pcm_stream_end(handle, stream),
                    8 => klang_pcm_stream_destroy(handle, stream),
                    9..=12 => {
                        command.kind = KLANG_VOICE_CMD_PLAY;
                        if fuzz.below(4) == 0 {
                            command.source_kind = KLANG_SOURCE_PCM_STREAM;
                            command.source = stream;
                        }
                        let mut id = 0;
                        let status = klang_voice_play(handle, &command, &spatial, &mut id);
                        remember(&mut voices, fuzz, (id != 0).then_some(id).ok_or(status));
                        status
                    }
                    13 => {
                        command.kind = KLANG_VOICE_CMD_PLAY;
                        command.source_kind = KLANG_SOURCE_MODAL;
                        command.source = if fuzz.below(2) == 0 {
                            0
                        } else {
                            fuzz.id(&patches)
                        };
                        let id = engine.play_modal(&command, Some(&spatial), &trigger);
                        remember(&mut voices, fuzz, id);
                        id.err().unwrap_or(KlangStatus::Ok)
                    }
                    14 => {
                        command.kind = KLANG_VOICE_CMD_PLAY;
                        command.source_kind = KLANG_SOURCE_CONTINUOUS;
                        command.source = 0;
                        let flow = fuzz.spoil(KlangContinuousSynthParams {
                            model: fuzz.below(6) as u32,
                            gain: 1.0,
                            flow_rate_lps: 10.0,
                            slide_speed_mps: 1.0,
                            normal_force_n: 10.0,
                            pitch_hz: 150.0,
                            formant_shift: 1.0,
                            syllable_rate_hz: 5.0,
                            ..Default::default()
                        });
                        let id = engine.play_continuous(&command, None, &flow);
                        remember(&mut voices, fuzz, id);
                        klang_voice_set_continuous(handle, voice, &flow)
                    }
                    15 => klang_voice_strike_modal(handle, voice, &trigger),
                    16 => {
                        let ids = [voice, fuzz.id(&voices)];
                        let places = [spatial, fuzz.spoil(spatial)];
                        klang_voice_set_spatial(handle, ids.as_ptr(), places.as_ptr(), 2)
                    }
                    17 | 18 => {
                        let mut accepted = 0;
                        klang_voice_submit(handle, &mut command, 1, &mut accepted)
                    }
                    19 => {
                        let listener = fuzz.spoil(KlangListenerParams {
                            forward: [0.0, 0.0, 1.0],
                            up: [0.0, 1.0, 0.0],
                            head_radius_m: 0.0875,
                            ..Default::default()
                        });
                        klang_engine_set_listener(handle, &listener)
                    }
                    20 => {
                        let state = fuzz.spoil(KlangAcousticState {
                            rt60_s: 2.0,
                            hf_ratio: 0.5,
                            direct_occlusion: 0.5,
                            transmission_lpf_hz: 1_000.0,
                            blend_ms: 50.0,
                            ..Default::default()
                        });
                        let of = if fuzz.below(2) == 0 { 0 } else { voice };
                        klang_engine_set_acoustic_state(handle, of, &state)
                    }
                    21 => {
                        let mut curve = [0.5f32; 32];
                        curve[3] = f32::from_bits(HOSTILE[fuzz.below(HOSTILE.len())]);
                        let count = [32, 32, 31, 33, u32::MAX][fuzz.below(5)];
                        let index = fuzz.below(5) as u32;
                        klang_engine_set_rolloff_curve(handle, index, curve.as_ptr(), count)
                    }
                    22 => klang_bus_set_parent(handle, bus, fuzz.below(34) as u32),
                    23 => {
                        let params = fuzz.spoil(KlangBusParams {
                            gain: 1.0,
                            width: 1.0,
                            ..Default::default()
                        });
                        klang_bus_set_params(handle, bus, &params)
                    }
                    24 => {
                        let send = fuzz.spoil(KlangSendParams {
                            gain: 0.3,
                            ..Default::default()
                        });
                        klang_bus_set_send(handle, bus, fuzz.below(34) as u32, &send)
                    }
                    25 => {
                        let kind = fuzz.below(10) as u32;
                        let params = fuzz.spoil(defaults::dsp(kind).unwrap());
                        klang_bus_set_dsp(handle, bus, fuzz.below(9) as u32, &params)
                    }
                    26 => {
                        let values: [KlangParamValue; 4] = core::array::from_fn(|_| {
                            fuzz.spoil(KlangParamValue {
                                param: param(
                                    1 + fuzz.below(4) as u32,
                                    fuzz.below(9) as u32,
                                    fuzz.below(3) as u32,
                                    fuzz.below(17) as u32,
                                ),
                                value: fuzz.bipolar() * 100.0,
                            })
                        });
                        let index = fuzz.below(65) as u32;
                        klang_snapshot_define(handle, index, values.as_ptr(), 4);
                        klang_snapshot_apply(
                            handle,
                            index,
                            &fuzz.spoil(KlangSnapshotTransition {
                                weight: 1.0,
                                duration_ms: 20.0,
                                curve: KLANG_FADE_S_CURVE,
                                ..Default::default()
                            }),
                        );
                        klang_engine_set_params(handle, values.as_ptr(), 4, 5.0)
                    }
                    27 => {
                        let sound = KlangMusicTrackDesc {
                            marker_count: 3,
                            loop_end_frame: 2_048 * fuzz.below(2) as u64,
                            ..track_desc(&[clip, clip], 200.0)
                        };
                        let mut id = 0;
                        let desc = fuzz.spoil(sound);
                        let count = desc.marker_count.min(3);
                        // As with clips, the length of the list has to be true.
                        let desc = KlangMusicTrackDesc {
                            marker_count: if desc.marker_count > 256 {
                                desc.marker_count
                            } else {
                                count
                            },
                            ..desc
                        };
                        let status =
                            klang_music_track_create(handle, &desc, markers.as_ptr(), &mut id);
                        remember(&mut tracks, fuzz, (id != 0).then_some(id).ok_or(status));
                        status
                    }
                    _ => {
                        let change = fuzz.spoil(KlangMusicTransition {
                            track,
                            quantize: fuzz.below(4) as u32,
                            stinger: clip,
                            stinger_gain: 0.5,
                            sync_position: fuzz.below(2) as u32,
                            ..Default::default()
                        });
                        let clock = fuzz.spoil(KlangMusicClockDesc {
                            bpm: 120.0,
                            beats_per_bar: 4,
                            beat_unit: 4,
                            subdivisions: 4,
                            ..Default::default()
                        });
                        let gain = f32::from_bits(HOSTILE[fuzz.below(HOSTILE.len())]);
                        klang_music_set_clock(handle, if gain > 1.0 { null() } else { &clock });
                        klang_music_set_stem_gain(
                            handle,
                            track,
                            fuzz.below(9) as u32,
                            gain,
                            1.0,
                            1,
                        );
                        if fuzz.below(8) == 0 {
                            klang_music_track_destroy(handle, track);
                        }
                        klang_music_transition(handle, &change)
                    }
                }
            };
            accepted += usize::from(status == KlangStatus::Ok);
        }
        // Any legal block, and now and then an illegal one or a forged handle.
        let channels = 1 + fuzz.below(KLANG_MAX_OUTPUT_CHANNELS as usize);
        let frames = 1 + fuzz.below(1_024);
        let used = &mut out[..frames * channels];
        assert!(render_by_handle(handle, used, frames, channels));
        // A bus or master gain of zero is a legal wish, so not every block has to sound.
        assert!(
            used.iter().all(|x| x.abs() <= 0.967),
            "NaN, infinite or too loud"
        );
        loud += usize::from(used.iter().any(|x| x.abs() > 1e-4));
        // Not a guess at a neighbour's engine: that one would be right.
        let forged = fuzz.id(&[]) | 1 << 63;
        assert!(!render_by_handle(forged, &mut out[..64], 32, 2));
        assert_eq!(klang_engine_update(forged), KlangStatus::InvalidEngine);
        engine.update().unwrap();
        // Bring the levels back, so that the rest of the run is not a study of silence.
        if fuzz.below(100) == 0 {
            let back = [
                param(KLANG_TARGET_ENGINE, 0, 0, KLANG_ENGINE_P_MASTER_GAIN),
                param(KLANG_TARGET_BUS, 0, 0, KLANG_BUS_P_GAIN),
                param(KLANG_TARGET_BUS, KLANG_BUS_SFX, 0, KLANG_BUS_P_GAIN),
            ]
            .map(|param| KlangParamValue { param, value: 1.0 });
            engine.set_params(&back, 5.0).ok();
            let open = KlangBusParams {
                gain: 1.0,
                width: 1.0,
                ..Default::default()
            };
            for bus in 0..32 {
                engine.set_bus(bus, &open).ok();
            }
        }
    }
    let telemetry = engine.telemetry().unwrap();
    assert!(telemetry.true_peak_db <= -0.3 + 0.01, "{telemetry:?}");
    drop(engine);
    (calls, accepted, blocks, loud)
}
