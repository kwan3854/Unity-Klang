//! Listening scenes for the live synths and rooms of `klang-synth` and `klang-spatial`.

use crate::{RATE, at, render};
use klang_bench::engine::{Engine, Outcome, play};
use klang_core::abi::*;
use klang_core::defaults;
use klang_spatial::{
    KlangAcousticProbeData, OPEN_LPF_HZ, ProbeInput, RayLoss, RoomPreset, WallHit,
};
use klang_synth::Material;

/// A setting that is easy to change for one model.
fn still(model: u32) -> KlangContinuousSynthParams {
    KlangContinuousSynthParams {
        model,
        body_material: KLANG_MATERIAL_HOLLOW_PLANK,
        surface_material: KLANG_MATERIAL_STONE_CONCRETE,
        roughness: 0.65,
        tension: 0.1,
        turbulence: 0.5,
        formant_shift: 1.0,
        smoothing_ms: 30.0,
        gain: 1.0,
        ..Default::default()
    }
}

/// Rises and falls once within `length` seconds.
fn swell(now: f32, length: f32) -> f32 {
    (std::f32::consts::PI * (now / length).clamp(0.0, 1.0))
        .sin()
        .powi(2)
}

/// Four seconds of each continuous model, then the three phrases in three moods.
pub fn continuous() -> Outcome<Vec<f32>> {
    let engine = Engine::new(|_| {})?;
    let setting = |now: f32| {
        let (index, t) = ((now / 4.0) as u32, now % 4.0);
        let push = swell(t, 3.6);
        match index {
            // A crate over concrete, a rope under load, a pan, waves, a squall and a burst pipe.
            0 => KlangContinuousSynthParams {
                slide_speed_mps: 1.6 * push,
                normal_force_n: 220.0,
                ..still(KLANG_CONTINUOUS_FRICTION)
            },
            1 => KlangContinuousSynthParams {
                body_material: KLANG_MATERIAL_WOOD_HARD,
                surface_material: KLANG_MATERIAL_CLOTH_WOOL,
                slide_speed_mps: 0.5 * push,
                normal_force_n: 350.0,
                roughness: 0.35,
                tension: 0.4 + 0.5 * push,
                ..still(KLANG_CONTINUOUS_ROPE_CREAK)
            },
            2 => KlangContinuousSynthParams {
                flow_rate_lps: 9.0 * push,
                splash_litres: if t > 1.0 { 5.0 } else { 0.0 },
                ..still(KLANG_CONTINUOUS_WATER)
            },
            3 => KlangContinuousSynthParams {
                flow_rate_lps: 20.0 * push,
                nozzle_pressure_kpa: 90.0 * push,
                gain: 1.4,
                ..still(KLANG_CONTINUOUS_WIND)
            },
            _ => KlangContinuousSynthParams {
                flow_rate_lps: 14.0 * push,
                nozzle_pressure_kpa: 420.0 * push,
                ..still(KLANG_CONTINUOUS_AIR_JET)
            },
        }
    };
    let mut voice = 0;
    render(&engine, 28, |now| {
        for start in 0..5 {
            if at(now, 4.0 * start as f32) {
                if start > 0 {
                    let mut stop = play(0, 0);
                    (stop.kind, stop.voice) = (KLANG_VOICE_CMD_STOP, voice);
                    stop.fade_out_ms = 30.0;
                    engine.submit(&mut [stop]);
                }
                let command = play(KLANG_SOURCE_CONTINUOUS, 0);
                voice = engine.play_continuous(&command, None, &setting(now))?;
            }
        }
        if now < 20.0 {
            return engine.set_continuous(voice, &setting(now));
        }
        for index in 0..9 {
            if at(now, 20.0 + 0.85 * index as f32) {
                let params = KlangContinuousSynthParams {
                    phrase: index % 3,
                    emotion: index / 3,
                    pitch_hz: [180.0, 230.0, 130.0][(index / 3) as usize % 3],
                    syllable_rate_hz: 4.0,
                    breathiness: 0.12,
                    gain: 0.8,
                    ..still(KLANG_CONTINUOUS_GIBBERISH)
                };
                engine.play_continuous(&play(KLANG_SOURCE_CONTINUOUS, 0), None, &params)?;
            }
        }
        Ok(())
    })
}

fn state(probe: &KlangAcousticProbeData, preset: RoomPreset) -> KlangAcousticState {
    let room = preset.settings();
    KlangAcousticState {
        wall_distance_m: probe.distance_m,
        wall_absorption: probe.absorption_1k,
        room_volume_m3: probe.volume_m3,
        rt60_s: room.rt60_s,
        direct_occlusion: probe.occlusion,
        transmission_lpf_hz: probe.transmission_lpf_hz,
        tap_delay_ms: probe.taps.map(|tap| tap.delay_s * 1_000.0),
        tap_gain: probe.taps.map(|tap| tap.gain),
        tap_pan: probe.taps.map(|tap| tap.pan),
        early_gain: room.early_gain,
        late_gain: room.late_send,
        hf_ratio: (room.damping_hz / 10_000.0).clamp(0.1, 1.0),
        pre_delay_ms: room.predelay_s * 1_000.0,
        blend_ms: 100.0,
        reserved: 0,
    }
}

/// Things that hit each other in a yard, a living room, a bathroom and a garage. The last hits in
/// each place come through a plaster wall. One figure sounds eight times in every room.
pub fn rooms() -> Outcome<Vec<f32>> {
    /// Distance to each wall in the order of the ABI, and what they are made of.
    type Walls = ([f32; 6], Material);
    const PLACES: [(RoomPreset, Option<Walls>); 4] = [
        (RoomPreset::OutdoorYard, None),
        (
            RoomPreset::TimberLivingRoom,
            Some(([3.0, 2.5, 1.0, 1.6, 3.5, 2.0], Material::WoodSoft)),
        ),
        (
            RoomPreset::TiledBathroom,
            Some(([2.2, 1.0, 0.9, 1.6, 2.4, 0.8], Material::CeramicGlass)),
        ),
        (
            RoomPreset::ConcreteGarage,
            Some(([5.0, 4.0, 1.6, 1.6, 7.0, 6.0], Material::StoneConcrete)),
        ),
    ];
    // Offset from the listener, striker, target, m/s, kg.
    const FIGURE: [([f32; 3], u32, u32, f32, f32); 4] = [
        (
            [-1.4, 0.0, 1.2],
            KLANG_MATERIAL_WOOD_HARD,
            KLANG_MATERIAL_ENAMEL_POT,
            3.0,
            0.85,
        ),
        (
            [1.6, -0.6, 0.9],
            KLANG_MATERIAL_RUBBER,
            KLANG_MATERIAL_HOLLOW_PLANK,
            2.5,
            2.4,
        ),
        (
            [0.2, 0.2, 1.8],
            KLANG_MATERIAL_CLAY_SKIN_SLAP,
            KLANG_MATERIAL_CLAY_SKIN_SLAP,
            4.5,
            1.8,
        ),
        (
            [-0.6, -0.9, -0.7],
            KLANG_MATERIAL_HEAVY_STEEL,
            KLANG_MATERIAL_CERAMIC_GLASS,
            1.5,
            0.35,
        ),
    ];
    let engine = Engine::new(|_| {})?;
    engine.rack(KLANG_BUS_REVERB_SEND, 0, KLANG_DSP_REVERB, |reverb| {
        reverb.flags = KLANG_DSP_FLAG_FOLLOW_ACOUSTICS;
    })?;
    let clear = RayLoss {
        db_1k: 0.0,
        db_4k: 0.0,
    };
    let plaster = Material::PlasterWall.preset().transmission_loss_db;
    let through = RayLoss {
        db_1k: plaster[0] * 0.4, // a thin partition
        db_4k: plaster[1] * 0.4,
    };
    let probe = |place: usize, source_m: [f32; 3], blocked: bool| {
        let (preset, walls) = PLACES.get(place).unwrap_or(&PLACES[0]);
        let input = ProbeInput {
            walls: std::array::from_fn(|side| {
                walls.map(|(distance, material)| WallHit {
                    distance_m: distance[side],
                    absorption_1k: material.preset().absorption[0],
                    scattering: material.preset().scattering,
                })
            }),
            source_m,
            listener_right: [1.0, 0.0, 0.0],
            rays: [if blocked { through } else { clear }; 5],
        };
        input.estimate().map(|probe| state(&probe, *preset))
    };
    let mut next = 0usize;
    render(&engine, 4 * 7, |now| {
        for place in 0..PLACES.len() {
            if at(now, 7.0 * place as f32)
                && let Some(mut room) = probe(place, [0.0; 3], false)
            {
                room.transmission_lpf_hz = OPEN_LPF_HZ;
                engine.set_acoustics(0, &room)?;
            }
        }
        let (place, index) = (next / 12, next % 12);
        if place >= PLACES.len() || now < 7.0 * place as f32 + 0.45 * index as f32 {
            return Ok(());
        }
        next += 1;
        let Some((position, striker, target, speed, mass)) = FIGURE.get(index % 4) else {
            return Ok(());
        };
        let hit = KlangModalTrigger {
            striker_material: *striker,
            target_material: *target,
            velocity_mps: *speed,
            mass_kg: *mass,
            hardness: Material::from_id(*striker).map_or(0.5, |m| m.preset().hardness),
            strike_position: 0.3,
            size_scale: 1.0,
            damping_scale: 1.0,
            brightness: 1.0,
            gain: 2.5,
            seed: next as u32,
            ..Default::default()
        };
        let command = KlangVoiceCommand {
            flags: KLANG_VOICE_FLAG_SPATIAL,
            reverb_send: 1.0,
            ..play(KLANG_SOURCE_MODAL, 0)
        };
        let params = KlangSpatialParams {
            position: *position,
            ..defaults::spatial()
        };
        let voice = engine.play_modal(&command, Some(&params), &hit)?;
        match probe(place, *position, index >= 8) {
            Some(room) => engine.set_acoustics(voice, &room),
            None => Ok(()),
        }
    })
    .inspect(|audio| debug_assert_eq!(audio.len(), 2 * RATE * 28))
}
