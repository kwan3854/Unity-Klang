//! Klang as a Unity native audio plugin (Native Audio Plugin SDK, API 1.4.3).
//!
//! Unity calls [`UnityGetAudioEffectDefinitions`] when it loads the library and finds two effects:
//! **Klang Master Output** mixes the bound Klang engine into an AudioMixer group, and
//! **Klang Spatializer** is a transparent placeholder for per-AudioSource spatialization.
//!
//! The engine is linked in, so this one library also exports the whole C ABI (`klang.h`). A handle
//! from `klang_engine_create` goes to [`klang_unity_plugin_bind_engine`], and no managed code comes
//! near the mixer thread.
//!
//! The process callbacks run on Unity's native mixer thread. They never allocate, lock, make a
//! syscall or panic, and they never enter managed code. See `docs/NATIVE_PLUGIN_ABI.md` for
//! integration.

pub mod host_bridge;
pub mod unity_sdk;

use core::cell::UnsafeCell;
use core::ffi::{CStr, c_char, c_int, c_uint};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use host_bridge::{HostBridge, INVALID_TOKEN, KlangUnityRenderFn};
use unity_sdk::*;

/// -0.3 dBFS. A sample-peak safety net; the true-peak limiter lives in the engine.
pub const OUTPUT_CEILING: f32 = 0.966_050_86;

pub const PARAM_KLANG_WET_DB: usize = 0;
pub const PARAM_UNITY_DRY_DB: usize = 1;
const PARAM_COUNT: usize = 2;
/// Bottom of the faders. Like Unity's own faders it means silence, not -80 dB.
const SILENCE_DB: f32 = -80.0;
const MAX_DB: f32 = 20.0;

/// Matches `KLANG_MAX_OUTPUT_CHANNELS`. In wider layouts Klang plays in the first eight channels.
const MAX_KLANG_CHANNELS: usize = 8;
/// One engine call renders at most this many samples: 4096 stereo or 1024 7.1 frames.
const SCRATCH_SAMPLES: usize = 8192;
/// Per-frame decay of the last Klang sample after the engine stops: 2 ms time constant at 48 kHz.
const TAIL_DECAY: f32 = 0.99;

/// Longest wait for one engine render call to return before `bind` or `unbind` reports failure.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

static BRIDGE: HostBridge = HostBridge::new();

// ---- Definitions --------------------------------------------------------------------------------

/// Static data handed to Unity through non-const pointers. `UnsafeCell` keeps it in writable
/// memory.
#[repr(transparent)]
struct HostVisible<T>(UnsafeCell<T>);

// SAFETY: this crate never accesses the contents after initialisation; only Unity does.
unsafe impl<T> Sync for HostVisible<T> {}

const fn gain_param(name: &str, description: &'static CStr) -> UnityAudioParameterDefinition {
    UnityAudioParameterDefinition {
        name: c_chars(name),
        unit: c_chars("dB"),
        description: description.as_ptr(),
        min: SILENCE_DB,
        max: MAX_DB,
        defaultval: 0.0,
        displayscale: 1.0,
        displayexponent: 1.0,
    }
}

const fn definition(name: &str) -> UnityAudioEffectDefinition {
    UnityAudioEffectDefinition {
        structsize: size_of::<UnityAudioEffectDefinition>() as u32,
        paramstructsize: size_of::<UnityAudioParameterDefinition>() as u32,
        apiversion: UNITY_AUDIO_PLUGIN_API_VERSION,
        pluginversion: 0x01_00_00,
        // 0, not 2: a fixed channel count declares a pure generator, but both effects pass their
        // input on.
        channels: 0,
        numparameters: 0,
        flags: 0,
        name: c_chars(name),
        create: None,
        release: None,
        reset: None,
        process: None,
        setposition: None,
        paramdefs: null_mut(),
        setfloatparameter: None,
        getfloatparameter: None,
        getfloatbuffer: Some(get_float_buffer),
    }
}

static MASTER_PARAMS: HostVisible<[UnityAudioParameterDefinition; PARAM_COUNT]> =
    HostVisible(UnsafeCell::new([
        gain_param(
            "Klang Wet",
            c"Level of the Klang engine in this group. -80 dB is silent.",
        ),
        gain_param(
            "Unity Dry",
            c"Level of the Unity audio already in this group. 0 dB leaves it untouched.",
        ),
    ]));

static MASTER_OUTPUT: HostVisible<UnityAudioEffectDefinition> =
    HostVisible(UnsafeCell::new(UnityAudioEffectDefinition {
        numparameters: PARAM_COUNT as u32,
        paramdefs: MASTER_PARAMS.0.get().cast(),
        create: Some(master_create),
        release: Some(master_release),
        reset: Some(master_reset),
        process: Some(master_process),
        setfloatparameter: Some(master_set_float),
        getfloatparameter: Some(master_get_float),
        ..definition("Klang Master Output")
    }));

static SPATIALIZER: HostVisible<UnityAudioEffectDefinition> =
    HostVisible(UnsafeCell::new(UnityAudioEffectDefinition {
        flags: UnityAudioEffectDefinitionFlags_IsSpatializer,
        process: Some(spatializer_process),
        ..definition("Klang Spatializer")
    }));

static DEFINITIONS: HostVisible<[*mut UnityAudioEffectDefinition; 2]> =
    HostVisible(UnsafeCell::new([
        MASTER_OUTPUT.0.get(),
        SPATIALIZER.0.get(),
    ]));

/// Unity's discovery entry point.
///
/// # Safety
/// `definitionptr` must be null or valid for writing one pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn UnityGetAudioEffectDefinitions(
    definitionptr: *mut *mut *mut UnityAudioEffectDefinition,
) -> c_int {
    if definitionptr.is_null() {
        return 0;
    }
    let table = DEFINITIONS.0.get();
    // SAFETY: checked for null above; the table is static.
    unsafe { definitionptr.write(table.cast()) };
    2
}

// ---- Engine binding -----------------------------------------------------------------------------

/// Attaches a native render callback to the "Klang Master Output" effect and returns a token for
/// [`klang_unity_plugin_unbind_callback`], or 0 on failure. Replaces an earlier binding.
///
/// For native callers: `klang_engine_render_interleaved_f32` fits as it is, with the engine handle
/// as `user_data`. Never pass a managed delegate. It would attach the mixer thread to the scripting
/// runtime, and garbage collections would interrupt the audio again. C# uses
/// [`klang_unity_plugin_bind_engine`].
///
/// # Safety
/// See [`HostBridge::bind`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_unity_plugin_bind_callback(
    render_fn: Option<KlangUnityRenderFn>,
    user_data: u64,
) -> u64 {
    match render_fn {
        // SAFETY: forwarded contract.
        Some(render_fn) => unsafe { BRIDGE.bind(render_fn, user_data, DRAIN_TIMEOUT) },
        None => INVALID_TOKEN,
    }
}

/// Renders the engine with this handle. It checks the handle on every call, so one that was
/// destroyed gives silence.
///
/// # Safety
/// `out` must hold `frames * channels` samples.
unsafe extern "C" fn render_linked_engine(
    engine: u64,
    out: *mut f32,
    frames: u32,
    channels: u32,
) -> i32 {
    let (frames, channels) = (frames as usize, channels as usize);
    // SAFETY: the caller's contract. The bridge never asks for more than its own buffer holds.
    let out = unsafe { core::slice::from_raw_parts_mut(out, frames * channels) };
    if klang_ffi::render_by_handle(engine, out, frames, channels) {
        0
    } else {
        -1
    }
}

/// Attaches a `KlangEngineHandle`. This is the entry point for C#: only an integer crosses the
/// boundary, so no delegate can end up on the mixer thread.
///
/// Returns a token for [`klang_unity_plugin_unbind_callback`], or 0 when there is no such engine, or
/// when an earlier one is still rendering.
#[unsafe(no_mangle)]
pub extern "C" fn klang_unity_plugin_bind_engine(engine: u64) -> u64 {
    let mut clock = 0;
    // SAFETY: a valid local. The call only asks whether the engine is there.
    let known = unsafe { klang_ffi::klang_engine_get_sample_clock(engine, &mut clock) };
    if known != klang_ffi::abi::KlangStatus::Ok {
        return INVALID_TOKEN;
    }
    // SAFETY: the function is part of this library, and a stale handle renders silence.
    unsafe { BRIDGE.bind(render_linked_engine, engine, DRAIN_TIMEOUT) }
}

/// Detaches the engine. When the result is 0 or positive, no audio thread uses the engine any more
/// and it may be freed. When it is negative a render call is still running: keep the engine alive
/// and call again.
#[unsafe(no_mangle)]
pub extern "C" fn klang_unity_plugin_unbind_callback(token: u64) -> i32 {
    BRIDGE.unbind(token, DRAIN_TIMEOUT) as i32
}

/// Longest time between two mixer callbacks that rendered the engine, in microseconds, since the
/// last call or the last binding. Reading it starts a new measurement. This is how a game, or a
/// test, sees a dropout: a steady mixer gives one buffer period.
#[unsafe(no_mangle)]
pub extern "C" fn klang_unity_plugin_take_longest_gap_us() -> f32 {
    BRIDGE.take_longest_gap().as_secs_f32() * 1e6
}

// ---- Klang Master Output ------------------------------------------------------------------------

struct MasterOutput {
    /// f32 bits, written by whichever thread Unity uses for parameters.
    params_db: [AtomicU32; PARAM_COUNT],
    reset: AtomicBool,
    /// Touched only by the process callback.
    mix: UnsafeCell<MasterMix>,
}

struct MasterMix {
    /// Linear gains reached at the end of the previous block.
    wet: f32,
    dry: f32,
    /// Fades out the last Klang sample after the engine stops, so that detaching does not click.
    tail: [f32; MAX_KLANG_CHANNELS],
    scratch: [f32; SCRATCH_SAMPLES],
}

impl MasterMix {
    const fn new() -> Self {
        Self {
            wet: 0.0,
            dry: 1.0,
            tail: [0.0; MAX_KLANG_CHANNELS],
            scratch: [0.0; SCRATCH_SAMPLES],
        }
    }
}

/// Reads the instance pointer that `master_create` stored.
///
/// # Safety
/// `state` must be null or a state Unity passed to one of this effect's callbacks.
unsafe fn master_instance<'a>(state: *mut UnityAudioEffectState) -> Option<&'a MasterOutput> {
    if state.is_null() {
        return None;
    }
    // SAFETY: `effectdata` is null or the box from `master_create`, which lives until
    // `master_release`.
    unsafe { (*state).fields.effectdata.cast::<MasterOutput>().as_ref() }
}

unsafe extern "system" fn master_create(state: *mut UnityAudioEffectState) -> c_int {
    if state.is_null() {
        return UNITY_AUDIODSP_ERR_UNSUPPORTED;
    }
    let instance = Box::new(MasterOutput {
        params_db: [const { AtomicU32::new(0) }; PARAM_COUNT], // 0 dB
        reset: AtomicBool::new(false),
        mix: UnsafeCell::new(MasterMix::new()),
    });
    // SAFETY: `state` is valid for the duration of the callback.
    unsafe { (*state).fields.effectdata = Box::into_raw(instance).cast() };
    UNITY_AUDIODSP_OK
}

unsafe extern "system" fn master_release(state: *mut UnityAudioEffectState) -> c_int {
    if state.is_null() {
        return UNITY_AUDIODSP_ERR_UNSUPPORTED;
    }
    // SAFETY: Unity makes no further callbacks for this instance. Clearing the pointer makes a
    // repeated release harmless.
    unsafe {
        let instance = (*state).fields.effectdata.cast::<MasterOutput>();
        (*state).fields.effectdata = null_mut();
        if !instance.is_null() {
            drop(Box::from_raw(instance));
        }
    }
    UNITY_AUDIODSP_OK
}

unsafe extern "system" fn master_reset(state: *mut UnityAudioEffectState) -> c_int {
    // SAFETY: called by Unity with this effect's state.
    match unsafe { master_instance(state) } {
        // The mixer thread may be processing right now, so it applies the reset itself.
        Some(instance) => instance.reset.store(true, Ordering::Release),
        None => return UNITY_AUDIODSP_ERR_UNSUPPORTED,
    }
    UNITY_AUDIODSP_OK
}

unsafe extern "system" fn master_set_float(
    state: *mut UnityAudioEffectState,
    index: c_int,
    value: f32,
) -> c_int {
    // SAFETY: called by Unity with this effect's state.
    let Some(instance) = (unsafe { master_instance(state) }) else {
        return UNITY_AUDIODSP_ERR_UNSUPPORTED;
    };
    match usize::try_from(index)
        .ok()
        .and_then(|i| instance.params_db.get(i))
    {
        Some(param) if !value.is_nan() => {
            param.store(value.clamp(SILENCE_DB, MAX_DB).to_bits(), Ordering::Relaxed);
            UNITY_AUDIODSP_OK
        }
        _ => UNITY_AUDIODSP_ERR_UNSUPPORTED,
    }
}

unsafe extern "system" fn master_get_float(
    state: *mut UnityAudioEffectState,
    index: c_int,
    value: *mut f32,
    valuestr: *mut c_char,
) -> c_int {
    // SAFETY: called by Unity with this effect's state.
    let Some(instance) = (unsafe { master_instance(state) }) else {
        return UNITY_AUDIODSP_ERR_UNSUPPORTED;
    };
    let Some(param) = usize::try_from(index)
        .ok()
        .and_then(|i| instance.params_db.get(i))
    else {
        return UNITY_AUDIODSP_ERR_UNSUPPORTED;
    };
    // SAFETY: non-null out-pointers are valid for writing one value. An empty string asks Unity to
    // format the number itself.
    unsafe {
        if !value.is_null() {
            value.write(f32::from_bits(param.load(Ordering::Relaxed)));
        }
        if !valuestr.is_null() {
            valuestr.write(0);
        }
    }
    UNITY_AUDIODSP_OK
}

/// Neither effect publishes named buffers. Unity may show the buffer anyway, so it is cleared.
unsafe extern "system" fn get_float_buffer(
    _state: *mut UnityAudioEffectState,
    _name: *const c_char,
    buffer: *mut f32,
    numsamples: c_int,
) -> c_int {
    if !buffer.is_null()
        && buffer.is_aligned()
        && numsamples > 0
        && numsamples as usize <= isize::MAX as usize / size_of::<f32>()
    {
        // SAFETY: Unity provides `numsamples` writable samples.
        unsafe { buffer.write_bytes(0, numsamples as usize) };
    }
    UNITY_AUDIODSP_ERR_UNSUPPORTED
}

unsafe extern "system" fn master_process(
    state: *mut UnityAudioEffectState,
    inbuffer: *mut f32,
    outbuffer: *mut f32,
    length: c_uint,
    inchannels: c_int,
    outchannels: c_int,
) -> c_int {
    // SAFETY: Unity passes this effect's state and buffers of `length` frames.
    unsafe {
        let Some(io) = Block::new(inbuffer, outbuffer, length, inchannels, outchannels) else {
            return UNITY_AUDIODSP_ERR_UNSUPPORTED;
        };
        let Some(instance) = master_instance(state) else {
            io.pass_through();
            return UNITY_AUDIODSP_OK;
        };
        let host = HostClock {
            flags: (*state).fields.flags,
            tick: (*state).fields.currdsptick,
        };
        // SAFETY: Unity never runs one instance's process callback concurrently with itself, and
        // nothing else touches `mix`.
        instance.process(&mut *instance.mix.get(), &io, host);
    }
    UNITY_AUDIODSP_OK
}

#[derive(Clone, Copy)]
struct HostClock {
    flags: u32,
    tick: u64,
}

impl MasterOutput {
    fn target_gain(&self, param: usize) -> f32 {
        let db = self
            .params_db
            .get(param)
            .map_or(0.0, |p| f32::from_bits(p.load(Ordering::Relaxed)));
        if db <= SILENCE_DB {
            0.0
        } else {
            10f32.powf(db * 0.05)
        }
    }

    /// # Safety
    /// `io` must describe the buffers of the current process callback.
    unsafe fn process(&self, mix: &mut MasterMix, io: &Block, host: HostClock) {
        if io.frames == 0 {
            return;
        }
        if self.reset.swap(false, Ordering::Acquire) {
            mix.wet = 0.0;
            mix.tail = [0.0; MAX_KLANG_CHANNELS];
        }
        // Pausing freezes the engine clock. Muting keeps it running, as Unity does with
        // AudioSources.
        let paused = host.flags & UnityAudioEffectStateFlags_IsPaused != 0;
        let muted = host.flags & UnityAudioEffectStateFlags_IsMuted != 0;
        let wet_target = if muted {
            0.0
        } else {
            self.target_gain(PARAM_KLANG_WET_DB)
        };
        let dry_target = self.target_gain(PARAM_UNITY_DRY_DB);
        let dry_step = (dry_target - mix.dry) / io.frames as f32;
        let mut wet_step = (wet_target - mix.wet) / io.frames as f32;

        let caller = core::ptr::from_ref(self) as u64;
        let channels = io.out_channels.min(MAX_KLANG_CHANNELS);
        let span_capacity = SCRATCH_SAMPLES / channels.max(1);
        let mut rendered = false;
        let mut start = 0;
        while start < io.frames {
            let frames = span_capacity.min(io.frames - start);
            rendered = false;
            if !paused && let Some(scratch) = mix.scratch.get_mut(..frames * channels) {
                scratch.fill(0.0);
                rendered = BRIDGE.render(caller, host.tick, scratch, channels as u32);
            }
            if !rendered {
                // `tail` fades out what was audible; when the engine returns it fades in from
                // silence.
                mix.wet = 0.0;
                wet_step = wet_target / io.frames as f32;
            }
            for frame in 0..frames {
                mix.dry += dry_step;
                mix.wet += if rendered { wet_step } else { 0.0 };
                for channel in 0..io.out_channels {
                    // SAFETY: `start + frame < io.frames` and `channel < io.out_channels`.
                    let mut sample = unsafe { io.read(start + frame, channel) } * mix.dry;
                    if let Some(tail) = mix.tail.get_mut(channel) {
                        *tail = if rendered {
                            let klang = mix
                                .scratch
                                .get(frame * channels + channel)
                                .copied()
                                .unwrap_or(0.0);
                            limit(klang * mix.wet)
                        } else {
                            finite(*tail * TAIL_DECAY)
                        };
                        sample += *tail;
                    }
                    // SAFETY: as above.
                    unsafe { io.write(start + frame, channel, limit(sample)) };
                }
            }
            start += frames;
        }
        // Land exactly on the targets, so that 0 dB passes Unity's audio through bit for bit.
        mix.dry = dry_target;
        if rendered {
            mix.wet = wet_target;
        }
    }
}

// ---- Klang Spatializer --------------------------------------------------------------------------

/// Passes the source through unchanged: Klang places its own voices in space inside the engine.
/// Unity still applies the AudioSource's distance attenuation, because
/// `AppliesDistanceAttenuation` is not set.
unsafe extern "system" fn spatializer_process(
    _state: *mut UnityAudioEffectState,
    inbuffer: *mut f32,
    outbuffer: *mut f32,
    length: c_uint,
    inchannels: c_int,
    outchannels: c_int,
) -> c_int {
    // SAFETY: Unity passes buffers of `length` frames.
    unsafe {
        let Some(io) = Block::new(inbuffer, outbuffer, length, inchannels, outchannels) else {
            return UNITY_AUDIODSP_ERR_UNSUPPORTED;
        };
        io.pass_through();
    }
    UNITY_AUDIODSP_OK
}

// ---- Samples ------------------------------------------------------------------------------------

/// The buffers of one process callback. Raw pointers, because a host may pass the same buffer
/// twice.
struct Block {
    input: *const f32,
    output: *mut f32,
    frames: usize,
    in_channels: usize,
    out_channels: usize,
}

impl Block {
    /// # Safety
    /// Non-null buffers must hold `length` frames of the given channel counts while the block is in
    /// use. Input must be initialized. Buffers must be disjoint or start at the same address.
    unsafe fn new(
        input: *const f32,
        output: *mut f32,
        length: c_uint,
        inch: c_int,
        outch: c_int,
    ) -> Option<Self> {
        if input.is_null() || output.is_null() || inch < 0 || outch <= 0 {
            return None;
        }
        // Unity may pass more speakers than Klang mixes. Preserve those channels
        // but reject impossible byte strides and destructive in-place expansion.
        let samples = (length as usize).checked_mul(inch.max(outch) as usize)?;
        if samples > isize::MAX as usize / size_of::<f32>()
            || !input.is_aligned()
            || !output.is_aligned()
            || (core::ptr::eq(input, output) && outch > inch)
        {
            return None;
        }
        Some(Self {
            input,
            output,
            frames: length as usize,
            in_channels: inch as usize,
            out_channels: outch as usize,
        })
    }

    /// Finite input sample; silence for output channels without an input.
    ///
    /// # Safety
    /// `frame < self.frames`.
    unsafe fn read(&self, frame: usize, channel: usize) -> f32 {
        if channel >= self.in_channels {
            return 0.0;
        }
        // SAFETY: in bounds by the check above and the caller's contract.
        finite(unsafe { self.input.add(frame * self.in_channels + channel).read() })
    }

    /// # Safety
    /// `frame < self.frames` and `channel < self.out_channels`.
    unsafe fn write(&self, frame: usize, channel: usize, sample: f32) {
        // SAFETY: in bounds by the caller's contract.
        unsafe {
            self.output
                .add(frame * self.out_channels + channel)
                .write(sample)
        };
    }

    /// Copies the input, replacing only NaN, infinities and denormals.
    ///
    /// # Safety
    /// The buffers must still be valid.
    unsafe fn pass_through(&self) {
        for frame in 0..self.frames {
            for channel in 0..self.out_channels {
                // SAFETY: both indices are in range.
                unsafe { self.write(frame, channel, self.read(frame, channel)) };
            }
        }
    }
}

/// Replaces NaN, infinities and denormals with silence.
fn finite(sample: f32) -> f32 {
    if sample.is_normal() { sample } else { 0.0 }
}

/// Last stage before Unity: always finite and never above [`OUTPUT_CEILING`].
fn limit(sample: f32) -> f32 {
    finite(sample).clamp(-OUTPUT_CEILING, OUTPUT_CEILING)
}
