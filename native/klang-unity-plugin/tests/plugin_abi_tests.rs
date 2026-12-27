//! Drives the plugin the way Unity does: through `UnityGetAudioEffectDefinitions` and the callbacks
//! it returns.

// Every unsafe block here is a call of the plugin ABI on the fake host's own live buffers.
#![allow(
    clippy::undocumented_unsafe_blocks,
    clippy::unwrap_used,
    clippy::expect_used
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, UnsafeCell};
use std::ffi::{CStr, c_char, c_int};
use std::mem::{align_of, offset_of, size_of};
use std::ptr::{null_mut, slice_from_raw_parts};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use audioplugin_klang::host_bridge::{HostBridge, INVALID_TOKEN, UnbindResult};
use audioplugin_klang::unity_sdk::*;
use audioplugin_klang::{
    OUTPUT_CEILING, PARAM_KLANG_WET_DB, PARAM_UNITY_DRY_DB, UnityGetAudioEffectDefinitions,
    klang_unity_plugin_bind_callback, klang_unity_plugin_bind_engine,
    klang_unity_plugin_take_longest_gap_us, klang_unity_plugin_unbind_callback,
};
use klang_ffi::abi::{KLANG_ENGINE_FLAG_TEST_TONE, KlangEngineConfig, KlangStatus};

// ---- Counting allocator -------------------------------------------------------------------------

struct CountingAllocator;

thread_local! {
    /// Allocator calls and bytes requested by this thread. Per thread, so parallel tests do not
    /// interfere.
    static HEAP: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

fn count(bytes: usize) {
    let (calls, total) = HEAP.get();
    HEAP.set((calls + 1, total + bytes as u64));
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count(0);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

// ---- Fake Unity host ----------------------------------------------------------------------------

/// The engine slot is process-wide, so tests that use it take turns.
fn exclusive_bridge() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn definitions() -> Vec<UnityAudioEffectDefinition> {
    let mut table: *mut *mut UnityAudioEffectDefinition = null_mut();
    let count = unsafe { UnityGetAudioEffectDefinitions(&mut table) };
    unsafe { (0..count as usize).map(|i| **table.add(i)).collect() }
}

fn text(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars.iter().map(|&c| c as u8).collect();
    CStr::from_bytes_until_nul(&bytes)
        .expect("NUL-terminated")
        .to_str()
        .unwrap()
        .to_owned()
}

struct Effect {
    definition: UnityAudioEffectDefinition,
    state: Box<UnityAudioEffectState>,
}

impl Effect {
    fn new(index: usize) -> Self {
        let definition = definitions()[index];
        let mut state = Box::new(UnityAudioEffectState { pad: [0; 80] });
        state.fields.structsize = size_of::<UnityAudioEffectState>() as u32;
        state.fields.samplerate = 48_000;
        state.fields.dspbuffersize = 256;
        state.fields.hostapiversion = UNITY_AUDIO_PLUGIN_API_VERSION;
        state.fields.flags = UnityAudioEffectStateFlags_IsPlaying;
        if let Some(create) = definition.create {
            assert_eq!(unsafe { create(&mut *state) }, UNITY_AUDIODSP_OK);
        }
        Self { definition, state }
    }

    fn master() -> Self {
        Self::new(0)
    }

    fn set(&mut self, param: usize, db: f32) {
        let set = self.definition.setfloatparameter.unwrap();
        assert_eq!(
            unsafe { set(&mut *self.state, param as c_int, db) },
            UNITY_AUDIODSP_OK
        );
    }

    fn get(&mut self, param: usize) -> f32 {
        let (mut value, mut label) = (f32::NAN, [b'?' as c_char; 32]);
        let get = self.definition.getfloatparameter.unwrap();
        let result = unsafe {
            get(
                &mut *self.state,
                param as c_int,
                &mut value,
                label.as_mut_ptr(),
            )
        };
        assert_eq!((result, label[0]), (UNITY_AUDIODSP_OK, 0));
        value
    }

    /// One mixer block into `output`, without touching the heap.
    fn process_into(&mut self, input: &mut [f32], output: &mut [f32], channels: usize) {
        let frames = output.len() / channels;
        let process = self.definition.process.unwrap();
        let result = unsafe {
            process(
                &mut *self.state,
                input.as_mut_ptr(),
                output.as_mut_ptr(),
                frames as u32,
                channels as c_int,
                channels as c_int,
            )
        };
        assert_eq!(result, UNITY_AUDIODSP_OK);
        unsafe {
            self.state.fields.prevdsptick = self.state.fields.currdsptick;
            self.state.fields.currdsptick += frames as u64;
        }
    }

    fn process(&mut self, input: &[f32], channels: usize) -> Vec<f32> {
        let mut output = vec![f32::NAN; input.len()];
        self.process_into(&mut input.to_vec(), &mut output, channels);
        output
    }

    fn silence(&mut self) -> Vec<f32> {
        self.process(&[0.0; 512], 2)
    }
}

impl Drop for Effect {
    fn drop(&mut self) {
        if let Some(release) = self.definition.release {
            assert_eq!(unsafe { release(&mut *self.state) }, UNITY_AUDIODSP_OK);
            assert!(unsafe { self.state.fields.effectdata }.is_null());
        }
    }
}

// ---- Mock engine --------------------------------------------------------------------------------

/// Renders a constant. Its state is deliberately not atomic, like a real engine's: any overlap
/// between a render and another thread is a data race that Miri and ThreadSanitizer report.
struct Engine {
    state: UnsafeCell<EngineState>,
    entered: AtomicU32,
    token: Cell<u64>,
}

struct EngineState {
    value: f32,
    alive: bool,
    frames: u64,
}

static VIOLATIONS: AtomicU32 = AtomicU32::new(0);

impl Engine {
    fn new(value: f32) -> Box<Self> {
        let state = UnsafeCell::new(EngineState {
            value,
            alive: true,
            frames: 0,
        });
        Box::new(Self {
            state,
            entered: AtomicU32::new(0),
            token: Cell::new(INVALID_TOKEN),
        })
    }

    fn handle(&self) -> u64 {
        std::ptr::from_ref(self).expose_provenance() as u64
    }

    fn bind(&self) -> u64 {
        let token =
            unsafe { klang_unity_plugin_bind_callback(Some(render_constant), self.handle()) };
        assert_ne!(token, INVALID_TOKEN);
        self.token.set(token);
        token
    }

    fn frames(&self) -> u64 {
        unsafe { (*self.state.get()).frames }
    }
}

/// Keeps one failing test from leaving a dangling engine to the next.
impl Drop for Engine {
    fn drop(&mut self) {
        klang_unity_plugin_unbind_callback(self.token.get());
    }
}

unsafe extern "C" fn render_constant(
    engine: u64,
    out: *mut f32,
    frames: u32,
    channels: u32,
) -> i32 {
    let engine = unsafe { &*std::ptr::with_exposed_provenance::<Engine>(engine as usize) };
    if engine.entered.fetch_add(1, Ordering::Relaxed) != 0 {
        VIOLATIONS.fetch_add(1, Ordering::Relaxed);
    }
    let state = unsafe { &mut *engine.state.get() };
    if !state.alive {
        VIOLATIONS.fetch_add(1, Ordering::Relaxed);
    }
    state.frames += u64::from(frames);
    unsafe { std::slice::from_raw_parts_mut(out, (frames * channels) as usize) }.fill(state.value);
    engine.entered.fetch_sub(1, Ordering::Relaxed);
    0
}

fn unbind(token: u64) {
    assert_eq!(
        klang_unity_plugin_unbind_callback(token),
        UnbindResult::Detached as i32
    );
}

fn sine(frames: usize, channels: usize, amplitude: f32) -> Vec<f32> {
    (0..frames * channels)
        .map(|i| amplitude * ((i / channels) as f32 * 0.13 + (i % channels) as f32).sin())
        .collect()
}

// ---- ABI ----------------------------------------------------------------------------------------

/// Expected numbers were printed by a C++ program that includes the official
/// `AudioPluginInterface.h`.
#[test]
#[cfg(target_pointer_width = "64")]
fn struct_layouts_match_the_official_header() {
    type Def = UnityAudioEffectDefinition;
    type Param = UnityAudioParameterDefinition;
    type State = UnityAudioEffectStateFields;
    type Spatial = UnityAudioSpatializerData;
    type Ambisonic = UnityAudioAmbisonicData;

    assert_eq!((size_of::<Def>(), align_of::<Def>()), (136, 8));
    assert_eq!(
        [
            offset_of!(Def, structsize),
            offset_of!(Def, paramstructsize),
            offset_of!(Def, apiversion),
            offset_of!(Def, pluginversion),
            offset_of!(Def, channels),
            offset_of!(Def, numparameters),
            offset_of!(Def, flags),
            offset_of!(Def, name),
            offset_of!(Def, create),
            offset_of!(Def, release),
            offset_of!(Def, reset),
            offset_of!(Def, process),
            offset_of!(Def, setposition),
            offset_of!(Def, paramdefs),
            offset_of!(Def, setfloatparameter),
            offset_of!(Def, getfloatparameter),
            offset_of!(Def, getfloatbuffer),
        ],
        [
            0, 4, 8, 12, 16, 20, 24, 32, 64, 72, 80, 88, 96, 104, 112, 120, 128
        ]
    );

    assert_eq!((size_of::<Param>(), align_of::<Param>()), (64, 8));
    assert_eq!(
        [
            offset_of!(Param, name),
            offset_of!(Param, unit),
            offset_of!(Param, description),
            offset_of!(Param, min),
            offset_of!(Param, max),
            offset_of!(Param, defaultval),
            offset_of!(Param, displayscale),
            offset_of!(Param, displayexponent),
        ],
        [0, 16, 32, 40, 44, 48, 52, 56]
    );

    assert_eq!(
        (
            size_of::<UnityAudioEffectState>(),
            align_of::<UnityAudioEffectState>()
        ),
        (80, 8)
    );
    assert_eq!(
        [
            offset_of!(State, structsize),
            offset_of!(State, samplerate),
            offset_of!(State, currdsptick),
            offset_of!(State, prevdsptick),
            offset_of!(State, sidechainbuffer),
            offset_of!(State, effectdata),
            offset_of!(State, flags),
            offset_of!(State, internal),
            offset_of!(State, spatializerdata),
            offset_of!(State, dspbuffersize),
            offset_of!(State, hostapiversion),
            offset_of!(State, ambisonicdata),
        ],
        [0, 4, 8, 16, 24, 32, 40, 48, 56, 64, 68, 72]
    );

    assert_eq!((size_of::<Spatial>(), align_of::<Spatial>()), (160, 8));
    assert_eq!(
        [
            offset_of!(Spatial, listenermatrix),
            offset_of!(Spatial, sourcematrix),
            offset_of!(Spatial, spatialblend),
            offset_of!(Spatial, reverbzonemix),
            offset_of!(Spatial, spread),
            offset_of!(Spatial, stereopan),
            offset_of!(Spatial, distanceattenuationcallback),
            offset_of!(Spatial, minDistance),
            offset_of!(Spatial, maxDistance),
        ],
        [0, 64, 128, 132, 136, 140, 144, 152, 156]
    );

    assert_eq!((size_of::<Ambisonic>(), align_of::<Ambisonic>()), (160, 8));
    assert_eq!(
        [
            offset_of!(Ambisonic, distanceattenuationcallback),
            offset_of!(Ambisonic, ambisonicOutChannels),
            offset_of!(Ambisonic, volume),
        ],
        [144, 152, 156]
    );
}

#[test]
fn unity_discovers_both_effects() {
    assert_eq!(unsafe { UnityGetAudioEffectDefinitions(null_mut()) }, 0);

    let definitions = definitions();
    assert_eq!(definitions.len(), 2);
    for definition in &definitions {
        assert_eq!(
            definition.structsize as usize,
            size_of::<UnityAudioEffectDefinition>()
        );
        assert_eq!(
            definition.paramstructsize as usize,
            size_of::<UnityAudioParameterDefinition>()
        );
        assert_eq!(definition.apiversion, 0x010403);
        assert_eq!(
            definition.channels, 0,
            "pass-through effects must accept any channel count"
        );
        assert!(definition.process.is_some());
    }

    let master = &definitions[0];
    assert_eq!(text(&master.name), "Klang Master Output");
    assert_eq!(master.flags, 0);
    let params = unsafe { &*slice_from_raw_parts(master.paramdefs, master.numparameters as usize) };
    let names: Vec<_> = params
        .iter()
        .map(|p| (text(&p.name), text(&p.unit)))
        .collect();
    assert_eq!(
        names,
        [
            ("Klang Wet".into(), "dB".into()),
            ("Unity Dry".into(), "dB".into())
        ]
    );
    for param in params {
        assert_eq!((param.min, param.max, param.defaultval), (-80.0, 20.0, 0.0));
        assert_eq!((param.displayscale, param.displayexponent), (1.0, 1.0));
        assert!(!unsafe { CStr::from_ptr(param.description) }.is_empty());
    }

    let spatializer = &definitions[1];
    assert_eq!(text(&spatializer.name), "Klang Spatializer");
    assert_eq!(
        spatializer.flags,
        UnityAudioEffectDefinitionFlags_IsSpatializer
    );
    assert_eq!(spatializer.numparameters, 0);
}

// ---- Lifecycle and parameters -------------------------------------------------------------------

#[test]
fn parameters_are_clamped_and_bad_requests_rejected() {
    let mut effect = Effect::master();
    assert_eq!(
        (
            effect.get(PARAM_KLANG_WET_DB),
            effect.get(PARAM_UNITY_DRY_DB)
        ),
        (0.0, 0.0)
    );
    effect.set(PARAM_KLANG_WET_DB, -6.0);
    effect.set(PARAM_UNITY_DRY_DB, 1000.0);
    assert_eq!(
        (
            effect.get(PARAM_KLANG_WET_DB),
            effect.get(PARAM_UNITY_DRY_DB)
        ),
        (-6.0, 20.0)
    );

    let (set, get) = (
        effect.definition.setfloatparameter.unwrap(),
        effect.definition.getfloatparameter.unwrap(),
    );
    let state: *mut _ = &mut *effect.state;
    unsafe {
        assert_eq!(set(state, 0, f32::NAN), UNITY_AUDIODSP_ERR_UNSUPPORTED);
        for index in [-1, 2, c_int::MAX, c_int::MIN] {
            assert_eq!(set(state, index, 0.0), UNITY_AUDIODSP_ERR_UNSUPPORTED);
            assert_eq!(
                get(state, index, null_mut(), null_mut()),
                UNITY_AUDIODSP_ERR_UNSUPPORTED
            );
        }
        assert_eq!(get(state, 0, null_mut(), null_mut()), UNITY_AUDIODSP_OK);
    }
    assert_eq!(effect.get(PARAM_KLANG_WET_DB), -6.0);
}

#[test]
fn callbacks_survive_missing_state_and_buffers() {
    let mut effect = Effect::master();
    let definition = effect.definition;
    let state: *mut _ = &mut *effect.state;
    let (create, release, reset, process) = (
        definition.create.unwrap(),
        definition.release.unwrap(),
        definition.reset.unwrap(),
        definition.process.unwrap(),
    );
    let (mut input, mut output) = ([0.25f32; 4], [f32::NAN; 4]);
    unsafe {
        for callback in [create, release, reset] {
            assert_eq!(callback(null_mut()), UNITY_AUDIODSP_ERR_UNSUPPORTED);
        }
        assert_eq!(
            process(state, null_mut(), output.as_mut_ptr(), 2, 2, 2),
            UNITY_AUDIODSP_ERR_UNSUPPORTED
        );
        assert_eq!(
            process(state, input.as_mut_ptr(), null_mut(), 2, 2, 2),
            UNITY_AUDIODSP_ERR_UNSUPPORTED
        );
        assert_eq!(
            process(state, input.as_mut_ptr(), output.as_mut_ptr(), 2, 2, 0),
            UNITY_AUDIODSP_ERR_UNSUPPORTED
        );
        assert_eq!(
            process(state, input.as_mut_ptr(), output.as_mut_ptr(), 0, 2, 2),
            UNITY_AUDIODSP_OK
        );
        let shared = input.as_mut_ptr();
        assert_eq!(
            process(state, shared, shared, 2, 1, 2),
            UNITY_AUDIODSP_ERR_UNSUPPORTED
        );
        assert_eq!(
            process(state, shared, output.as_mut_ptr(), u32::MAX, i32::MAX, 2),
            UNITY_AUDIODSP_ERR_UNSUPPORTED
        );
        assert_eq!(
            process(state, shared.byte_add(1), output.as_mut_ptr(), 1, 1, 1),
            UNITY_AUDIODSP_ERR_UNSUPPORTED
        );
        assert!(output.iter().all(|x| x.is_nan()));
        // Without an instance the effect still passes audio through.
        assert_eq!(
            process(null_mut(), input.as_mut_ptr(), output.as_mut_ptr(), 2, 2, 2),
            UNITY_AUDIODSP_OK
        );
    }
    assert_eq!(output, input);
}

#[test]
fn an_unbound_plugin_does_not_change_unity_audio() {
    let _bridge = exclusive_bridge();
    let input = sine(256, 2, 0.9);
    assert_eq!(Effect::master().process(&input, 2), input);
    assert_eq!(Effect::new(1).process(&input, 2), input);
}

#[test]
fn in_place_processing_is_supported() {
    let _bridge = exclusive_bridge();
    let mut effect = Effect::master();
    let mut buffer = sine(64, 2, 0.5);
    let expected = buffer.clone();
    let shared = buffer.as_mut_ptr();
    let process = effect.definition.process.unwrap();
    assert_eq!(
        unsafe { process(&mut *effect.state, shared, shared, 64, 2, 2) },
        UNITY_AUDIODSP_OK
    );
    assert_eq!(buffer, expected);
}

// ---- Mixing -------------------------------------------------------------------------------------

#[test]
fn klang_is_added_to_unity_audio_with_independent_gains() {
    let _bridge = exclusive_bridge();
    let engine = Engine::new(0.25);
    let token = engine.bind();
    let mut effect = Effect::master();
    let input = [0.5; 512];

    effect.process(&input, 2);
    assert!(
        effect.process(&input, 2).iter().all(|&s| s == 0.75),
        "both at 0 dB"
    );

    effect.set(PARAM_UNITY_DRY_DB, -80.0);
    effect.process(&input, 2);
    assert!(
        effect.process(&input, 2).iter().all(|&s| s == 0.25),
        "Klang only"
    );

    effect.set(PARAM_UNITY_DRY_DB, 0.0);
    effect.set(PARAM_KLANG_WET_DB, -80.0);
    effect.process(&input, 2);
    assert!(
        effect.process(&input, 2).iter().all(|&s| s == 0.5),
        "Unity only"
    );

    effect.set(PARAM_KLANG_WET_DB, -6.0);
    effect.process(&input, 2);
    let expected = 0.5 + 0.25 * 10f32.powf(-6.0 / 20.0);
    assert!(
        effect
            .process(&input, 2)
            .iter()
            .all(|&s| (s - expected).abs() < 1e-6)
    );
    unbind(token);
}

#[test]
fn attaching_detaching_and_fader_jumps_do_not_click() {
    let _bridge = exclusive_bridge();
    let engine = Engine::new(0.8);
    let mut effect = Effect::master();
    let mut output = effect.silence();
    let token = engine.bind();
    (0..3).for_each(|_| output.extend(effect.silence()));
    effect.set(PARAM_KLANG_WET_DB, -80.0);
    (0..2).for_each(|_| output.extend(effect.silence()));
    effect.set(PARAM_KLANG_WET_DB, 0.0);
    (0..2).for_each(|_| output.extend(effect.silence()));
    unbind(token);
    (0..12).for_each(|_| output.extend(effect.silence()));

    // An instant switch would step by 0.8. The steepest allowed slope is the 2 ms fade-out.
    let left: Vec<f32> = output.iter().step_by(2).copied().collect();
    let steepest = left
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max);
    assert!(
        steepest <= 0.8 * 0.0101,
        "largest step between samples: {steepest}"
    );
    assert!(left.contains(&0.8), "reached full level");
    assert!(
        left[left.len() - 256..].iter().all(|s| s.abs() < 1e-6),
        "faded to silence"
    );
}

#[test]
fn pause_freezes_the_engine_and_mute_keeps_it_running() {
    let _bridge = exclusive_bridge();
    let engine = Engine::new(0.5);
    let token = engine.bind();
    let mut effect = Effect::master();
    effect.silence();
    assert_eq!(engine.frames(), 256);

    effect.state.fields.flags =
        UnityAudioEffectStateFlags_IsPlaying | UnityAudioEffectStateFlags_IsPaused;
    let paused: Vec<f32> = (0..8).flat_map(|_| effect.silence()).collect();
    assert_eq!(engine.frames(), 256);
    assert!(paused[paused.len() - 1].abs() < 1e-6);

    effect.state.fields.flags =
        UnityAudioEffectStateFlags_IsPlaying | UnityAudioEffectStateFlags_IsMuted;
    assert!(effect.silence().iter().all(|s| s.abs() < 1e-6));
    assert_eq!(engine.frames(), 512);

    effect.state.fields.flags = 0; // Edit Mode: Studio auditioning must be audible.
    effect.silence();
    assert!(effect.silence().iter().all(|&s| s == 0.5));
    unbind(token);
}

#[test]
fn reset_returns_to_silence() {
    let _bridge = exclusive_bridge();
    let engine = Engine::new(0.5);
    let token = engine.bind();
    let mut effect = Effect::master();
    effect.silence();
    unbind(token);
    let reset = effect.definition.reset.unwrap();
    assert_eq!(unsafe { reset(&mut *effect.state) }, UNITY_AUDIODSP_OK);
    assert!(effect.silence().iter().all(|&s| s == 0.0));
}

#[test]
fn every_speaker_layout_and_block_size_works() {
    let _bridge = exclusive_bridge();
    let engine = Engine::new(0.25);
    let token = engine.bind();
    let mut rendered = 0;
    // 4097 and 10_000 stereo frames, or 1025 frames of 7.1, do not fit into one engine call.
    let sizes: &[usize] = if cfg!(miri) {
        &[7, 1025]
    } else {
        &[1, 7, 256, 1024, 1025, 4097, 10_000]
    };
    for channels in [1, 2, 4, 5, 6, 8, 12] {
        for &frames in sizes {
            let mut effect = Effect::master();
            let input = vec![0.5; frames * channels];
            effect.process(&input, channels);
            let output = effect.process(&input, channels);
            for (i, &sample) in output.iter().enumerate() {
                let expected = if i % channels < 8 { 0.75 } else { 0.5 };
                assert_eq!(
                    sample, expected,
                    "{channels} channels, {frames} frames, sample {i}"
                );
            }
            rendered += 2 * frames as u64;
        }
    }
    assert_eq!(
        engine.frames(),
        rendered,
        "every frame is rendered exactly once"
    );
    unbind(token);
}

#[test]
fn differing_input_and_output_channel_counts_stay_in_bounds() {
    let _bridge = exclusive_bridge();
    let mut effect = Effect::master();
    let process = effect.definition.process.unwrap();
    for (inch, outch) in [(2usize, 6usize), (6, 2), (0, 2)] {
        let mut input = vec![0.5; 16 * inch + 1];
        let mut output = vec![9.0; 16 * outch + 1];
        let result = unsafe {
            process(
                &mut *effect.state,
                input.as_mut_ptr(),
                output.as_mut_ptr(),
                16,
                inch as c_int,
                outch as c_int,
            )
        };
        assert_eq!(result, UNITY_AUDIODSP_OK);
        assert_eq!(output.pop(), Some(9.0), "wrote past the end");
        for (i, &sample) in output.iter().enumerate() {
            assert_eq!(sample, if i % outch < inch { 0.5 } else { 0.0 });
        }
    }
}

#[test]
fn two_master_outputs_never_render_the_engine_twice() {
    let _bridge = exclusive_bridge();
    let engine = Engine::new(0.25);
    let token = engine.bind();
    let (mut first, mut second) = (Effect::master(), Effect::master());
    for _ in 0..8 {
        first.silence();
        assert!(second.silence().iter().all(|&s| s == 0.0));
    }
    assert_eq!(engine.frames(), 8 * 256);

    // When the first group stops being processed, the other one takes over with the next tick.
    drop(first);
    second.silence();
    second.silence();
    assert_eq!(engine.frames(), 10 * 256);
    assert!(second.silence().iter().all(|&s| s == 0.25));
    unbind(token);
}

#[test]
fn a_new_binding_renders_even_when_the_mixer_clock_restarts() {
    let _bridge = exclusive_bridge();
    let (mut before, mut after) = (Effect::master(), Effect::master());
    let first = Engine::new(0.25);
    unbind({
        let token = first.bind();
        before.silence();
        token
    });
    // Another instance, a new engine, and the same tick value as the last block.
    let second = Engine::new(0.25);
    let token = second.bind();
    after.silence();
    assert_eq!((first.frames(), second.frames()), (256, 256));
    unbind(token);
}

// ---- Output safety ------------------------------------------------------------------------------

#[test]
fn output_is_always_finite_and_below_the_ceiling() {
    assert!((OUTPUT_CEILING - 10f32.powf(-0.3 / 20.0)).abs() < 1e-7);
    let _bridge = exclusive_bridge();
    let hostile = [
        f32::NAN,
        -f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
        1e-40,
        -1e-45,
        1.0,
        -7.5,
        0.0,
    ];
    for klang in hostile {
        let engine = Engine::new(klang);
        let token = engine.bind();
        let mut effect = Effect::master();
        effect.set(PARAM_KLANG_WET_DB, 20.0);
        effect.set(PARAM_UNITY_DRY_DB, 20.0);
        let input: Vec<f32> = hostile.iter().copied().cycle().take(512).collect();
        let mut output = effect.process(&input, 2);
        output.extend(effect.process(&input, 2));
        unbind(token);
        output.extend(effect.process(&input, 2));
        for sample in output {
            assert!(
                sample == 0.0 || sample.is_normal(),
                "{sample:e} with Klang at {klang:e}"
            );
            assert!(sample.abs() <= OUTPUT_CEILING);
        }
    }
    // The spatializer runs before Unity's faders, so it repairs samples but does not clip them.
    assert_eq!(
        Effect::new(1).process(&[f32::NAN, 1.5, f32::INFINITY, 1e-40], 2),
        [0.0, 1.5, 0.0, 0.0]
    );
}

#[test]
fn a_failing_engine_is_replaced_by_silence() {
    unsafe extern "C" fn fail(_: u64, out: *mut f32, frames: u32, channels: u32) -> i32 {
        unsafe { std::slice::from_raw_parts_mut(out, (frames * channels) as usize) }.fill(0.9);
        -1 // KLANG_STATUS_INVALID_ENGINE
    }
    let _bridge = exclusive_bridge();
    let token = unsafe { klang_unity_plugin_bind_callback(Some(fail), 0) };
    let input = sine(256, 2, 0.5);
    assert_eq!(Effect::master().process(&input, 2), input);
    unbind(token);
}

#[test]
fn the_audio_thread_allocates_zero_bytes() {
    let _bridge = exclusive_bridge();
    let engine = Engine::new(0.25);
    let mut token = engine.bind();
    let mut effect = Effect::master();
    let mut spatializer = Effect::new(1);
    let (mut input, mut output) = (sine(256, 2, 0.5), vec![0.0; 512]);

    let probe = HEAP.get();
    drop(std::hint::black_box(vec![0u8; 100]));
    assert_eq!(
        HEAP.get(),
        (probe.0 + 2, probe.1 + 100),
        "the counter sees allocations and frees"
    );

    let blocks = if cfg!(miri) { 100 } else { 10_000 };
    let before = HEAP.get();
    for block in 0..blocks {
        // Include the rare paths: fader moves, detaching and attaching.
        match block % 100 {
            10 => effect.set(PARAM_KLANG_WET_DB, -(block as f32 % 90.0)),
            20 => unbind(token),
            30 => token = engine.bind(),
            _ => {}
        }
        effect.process_into(&mut input, &mut output, 2);
        spatializer.process_into(&mut input, &mut output, 2);
    }
    let after = HEAP.get();
    assert_eq!(
        (after.0 - before.0, after.1 - before.1),
        (0, 0),
        "(heap calls, bytes) in {blocks} blocks"
    );
    assert!(
        engine.frames() >= blocks * 256 * 85 / 100,
        "the engine was really rendering"
    );
    unbind(token);
}

// ---- Attach and detach --------------------------------------------------------------------------

#[test]
fn tokens_identify_one_binding() {
    let _bridge = exclusive_bridge();
    assert_eq!(
        unsafe { klang_unity_plugin_bind_callback(None, 1) },
        INVALID_TOKEN
    );
    assert_eq!(
        klang_unity_plugin_unbind_callback(INVALID_TOKEN),
        UnbindResult::StaleToken as i32
    );

    // A second bind replaces the first, which is how a domain reload recovers from a lost token.
    let (old, new) = (Engine::new(0.1), Engine::new(0.2));
    let (old_token, new_token) = (old.bind(), new.bind());
    assert_ne!(old_token, new_token);
    let mut effect = Effect::master();
    effect.silence();
    assert_eq!((old.frames(), new.frames()), (0, 256));

    // The replaced owner must not be able to detach its successor.
    assert_eq!(
        klang_unity_plugin_unbind_callback(old_token),
        UnbindResult::StaleToken as i32
    );
    effect.silence();
    assert_eq!(new.frames(), 512);

    unbind(new_token);
    assert_eq!(
        klang_unity_plugin_unbind_callback(new_token),
        UnbindResult::StaleToken as i32
    );
    effect.silence();
    assert_eq!(new.frames(), 512);
}

/// An engine of this library, as C# makes one.
fn linked_engine(flags: u32) -> u64 {
    let mut config = KlangEngineConfig::default();
    let mut engine = 0;
    let created = unsafe {
        klang_ffi::klang_engine_config_default(&mut config);
        config.flags = flags;
        klang_ffi::klang_engine_create(&config, &mut engine)
    };
    assert_eq!(created, KlangStatus::Ok);
    engine
}

#[test]
fn the_linked_engine_plays_through_the_mixer_effect() {
    let _bridge = exclusive_bridge();
    let engine = linked_engine(KLANG_ENGINE_FLAG_TEST_TONE);
    let token = klang_unity_plugin_bind_engine(engine);
    assert_ne!(token, INVALID_TOKEN);

    let mut effect = Effect::master();
    let (mut input, mut output) = (vec![0.0; 2_048], vec![0.0; 2_048]);
    effect.process_into(&mut input, &mut output, 2);
    let before = HEAP.get();
    let mut peak = 0.0_f32;
    for _ in 0..200 {
        effect.process_into(&mut input, &mut output, 2);
        peak = output.iter().fold(peak, |peak, x| peak.max(x.abs()));
    }
    assert_eq!(HEAP.get(), before, "rendering touched the heap");
    assert!((0.05..=OUTPUT_CEILING).contains(&peak), "peak {peak}");

    // Its clock counts what the mixer asked for: 201 blocks of 1,024 frames.
    let mut clock = 0;
    let read = unsafe { klang_ffi::klang_engine_get_sample_clock(engine, &mut clock) };
    assert_eq!((read, clock), (KlangStatus::Ok, 201 * 1_024));

    // Destroyed while attached, as after a crash in managed code: it fades out, and no pointer
    // dangles.
    assert_eq!(klang_ffi::klang_engine_destroy(engine), KlangStatus::Ok);
    effect.process_into(&mut input, &mut output, 2);
    effect.process_into(&mut input, &mut output, 2);
    assert!(output.iter().all(|x| x.abs() < 1e-5)); // -100 dBFS
    unbind(token);
}

#[test]
fn the_longest_gap_between_two_ticks_is_measured() {
    let _bridge = exclusive_bridge();
    let engine = Engine::new(0.1);
    engine.bind();
    let mut effect = Effect::master();
    let (mut input, mut output) = (vec![0.0; 512], vec![0.0; 512]);
    effect.process_into(&mut input, &mut output, 2);
    assert_eq!(
        klang_unity_plugin_take_longest_gap_us(),
        0.0,
        "one tick has no gap"
    );

    let pause = std::time::Duration::from_millis(30);
    std::thread::sleep(pause);
    effect.process_into(&mut input, &mut output, 2);
    effect.process_into(&mut input, &mut output, 2);
    let gap = klang_unity_plugin_take_longest_gap_us();
    assert!((30_000.0..2_000_000.0).contains(&gap), "gap {gap}");
    effect.process_into(&mut input, &mut output, 2);
    let next = klang_unity_plugin_take_longest_gap_us();
    assert!(next > 0.0 && next < gap, "reading starts over: {next}");

    // Another binding does not inherit the time in between.
    std::thread::sleep(pause);
    engine.bind();
    effect.process_into(&mut input, &mut output, 2);
    assert_eq!(klang_unity_plugin_take_longest_gap_us(), 0.0);
}

#[test]
fn a_handle_of_no_engine_leaves_the_binding_alone() {
    let _bridge = exclusive_bridge();
    let gone = linked_engine(0);
    assert_eq!(klang_ffi::klang_engine_destroy(gone), KlangStatus::Ok);
    let engine = Engine::new(0.5);
    let token = engine.bind();
    for handle in [0, 1, gone, u64::MAX] {
        assert_eq!(klang_unity_plugin_bind_engine(handle), INVALID_TOKEN);
    }
    Effect::master().silence();
    assert_eq!(engine.frames(), 256);
    unbind(token);
}

#[test]
fn unbind_waits_for_a_running_render() {
    static ENTERED: AtomicBool = AtomicBool::new(false);
    static LET_GO: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn stuck(_: u64, _: *mut f32, _: u32, _: u32) -> i32 {
        ENTERED.store(true, Ordering::SeqCst);
        while !LET_GO.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        0
    }
    const SHORT: Duration = Duration::from_millis(20);
    const LONG: Duration = Duration::from_secs(20);

    let bridge = HostBridge::new();
    let token = unsafe { bridge.bind(stuck, 0, LONG) };
    std::thread::scope(|scope| {
        scope.spawn(|| bridge.render(1, 0, &mut [0.0; 8], 2));
        while !ENTERED.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        assert_eq!(bridge.unbind(token, SHORT), UnbindResult::StillRendering);
        assert_eq!(
            unsafe { bridge.bind(stuck, 0, SHORT) },
            INVALID_TOKEN,
            "no new engine before the old one left"
        );
        assert!(
            !bridge.render(2, 1, &mut [0.0; 8], 2),
            "no new render after unbind started"
        );

        // Two threads detach the same engine. Neither may return before the render does.
        let waiters = [(); 2]
            .map(|()| scope.spawn(|| (bridge.unbind(token, LONG), LET_GO.load(Ordering::SeqCst))));
        std::thread::sleep(SHORT);
        LET_GO.store(true, Ordering::SeqCst);
        for waiter in waiters {
            let (result, was_released) = waiter.join().unwrap();
            assert_ne!(result, UnbindResult::StillRendering);
            assert!(
                was_released,
                "unbind returned while the engine was rendering"
            );
        }
    });
    assert_eq!(bridge.unbind(token, SHORT), UnbindResult::StaleToken);
}

#[test]
fn engines_come_and_go_while_the_mixer_runs() {
    let _bridge = exclusive_bridge();
    let deadline = Instant::now() + Duration::from_millis(1500);
    let running = |round: u64| {
        if cfg!(miri) {
            round < 40
        } else {
            Instant::now() < deadline
        }
    };
    let (attached, rendered) = (AtomicU64::new(0), AtomicU64::new(0));
    let mixing = AtomicBool::new(true);

    std::thread::scope(|scope| {
        let mixers = [(); 2].map(|()| {
            scope.spawn(|| {
                let mut effect = Effect::master();
                let (mut input, mut output) = ([0.0; 64], [0.0; 64]);
                while mixing.load(Ordering::Relaxed) {
                    effect.process_into(&mut input, &mut output, 2);
                    assert!(
                        output
                            .iter()
                            .all(|s| s.is_finite() && s.abs() <= OUTPUT_CEILING)
                    );
                }
            })
        });
        let owners = [(); 3].map(|()| {
            scope.spawn(|| {
                let mut round = 0;
                while running(round) {
                    round += 1;
                    let engine = Engine::new(0.5);
                    let token = engine.bind();
                    if round % 4 != 0 {
                        std::thread::yield_now();
                    }
                    assert!(klang_unity_plugin_unbind_callback(token) >= 0);
                    // From here on the engine is ours alone. Plain writes, then a real free.
                    let state = unsafe { &mut *engine.state.get() };
                    state.alive = false;
                    state.value = f32::NAN;
                    rendered.fetch_add(state.frames, Ordering::Relaxed);
                    attached.fetch_add(1, Ordering::Relaxed);
                }
            })
        });
        owners.into_iter().for_each(|owner| owner.join().unwrap());
        mixing.store(false, Ordering::Relaxed);
        mixers.into_iter().for_each(|mixer| mixer.join().unwrap());
    });

    let (attached, rendered) = (attached.into_inner(), rendered.into_inner());
    println!("{attached} engines attached and freed, {rendered} frames rendered");
    assert_eq!(
        VIOLATIONS.load(Ordering::Relaxed),
        0,
        "concurrent render or render after unbind"
    );
    assert!(attached >= if cfg!(miri) { 120 } else { 1000 });
    assert!(cfg!(miri) || rendered > 0);
}
