//! What the gates N8 and N11 have in common: turns, tones, and the v1.1 calls of an engine.

use klang_bench::engine::{Engine, Outcome, clip_desc, play};
use klang_core::abi::*;
use klang_core::defaults;
use klang_ffi::*;
use std::f64::consts::TAU;
use std::sync::{Mutex, MutexGuard, PoisonError};

pub const RATE: f64 = 48_000.0;
pub const QUANTUM: usize = KLANG_QUANTUM_FRAMES as usize;

/// The process has eight engine slots and one stopwatch, so tests take turns.
pub fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    klang_shutdown();
    turn
}

pub fn ok(status: KlangStatus) -> Outcome {
    match status {
        KlangStatus::Ok => Ok(()),
        error => Err(error),
    }
}

pub fn db(x: f64) -> f64 {
    20.0 * x.max(1e-12).log10()
}

pub fn sine(hz: f64, amplitude: f64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| (amplitude * (TAU * hz * i as f64 / RATE).sin()) as f32)
        .collect()
}

pub fn clip(engine: &Engine, pcm: &[f32]) -> KlangClipId {
    engine.clip(clip_desc(1, 0), pcm).unwrap()
}

pub fn define(engine: &Engine, event: u32, rules: &KlangEventRules, routes: &[KlangModRoute]) {
    let count = routes.len() as u32;
    // SAFETY: pointers and length come from live references.
    let status =
        unsafe { klang_event_define(engine.handle(), event, rules, routes.as_ptr(), count) };
    ok(status).unwrap();
}

/// A start of `clip` on the effects bus.
pub fn start(event: u32, clip: KlangClipId) -> KlangInstanceDesc {
    KlangInstanceDesc {
        struct_size: size_of::<KlangInstanceDesc>() as u32,
        event,
        bus: KLANG_BUS_SFX,
        source_kind: KLANG_SOURCE_CLIP,
        source: clip,
        gain: 1.0,
        ..Default::default()
    }
}

pub fn begin(
    engine: &Engine,
    desc: &KlangInstanceDesc,
    spatial: Option<&KlangSpatialParams>,
) -> (KlangInstanceId, KlangAdmission) {
    let (mut id, mut admission) = (0, KlangAdmission::default());
    let spatial = spatial.map_or(std::ptr::null(), |spatial| spatial);
    // SAFETY: pointers come from live references or are null where that is allowed.
    let status =
        unsafe { klang_instance_begin(engine.handle(), desc, spatial, &mut id, &mut admission) };
    ok(status).unwrap();
    (id, admission)
}

/// A voice of `instance`, otherwise with default values.
pub fn layer(instance: KlangInstanceId, layer: u32, clip: KlangClipId) -> KlangVoiceCommand {
    KlangVoiceCommand {
        flags: KLANG_VOICE_FLAG_INSTANCE,
        user_data: instance_voice(instance, layer),
        ..play(KLANG_SOURCE_CLIP, clip)
    }
}

/// `distance` metres to the right, without air and early echoes.
pub fn at(distance: f32) -> KlangSpatialParams {
    KlangSpatialParams {
        position: [distance, 0.0, 0.0],
        max_distance_m: 2_000.0,
        air_absorption: 0.0,
        mode: KLANG_SPATIAL_STEREO_PAN,
        ..defaults::spatial()
    }
}

/// Renders whole blocks of `frames` with an update after each, and hands over the events.
pub fn run(
    engine: &Engine,
    blocks: usize,
    frames: usize,
    mut heard: impl FnMut(&[f32]),
    mut event: impl FnMut(&KlangEvent),
) {
    let mut audio = vec![0f32; 2 * frames];
    let mut events = [KlangEvent::default(); 256];
    for _ in 0..blocks {
        engine.render(&mut audio).unwrap();
        heard(&audio);
        engine.update().unwrap();
        loop {
            let new = engine.poll(&mut events).unwrap();
            new.iter().for_each(&mut event);
            if new.len() < 256 {
                break;
            }
        }
    }
}
