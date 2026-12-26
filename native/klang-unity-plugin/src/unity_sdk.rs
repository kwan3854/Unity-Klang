//! `#[repr(C)]` mirror of Unity's Native Audio Plugin SDK.
//!
//! Source: `NativeCode/AudioPluginInterface.h` from Unity-Technologies/NativeAudioPlugins at commit
//! `bc7893edbba4c8a592777e590e34f21a11d762b4` (MIT). Names are kept as Unity spells them so they
//! can be searched for in both places.

#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals)]

use core::ffi::{c_char, c_int, c_uint, c_void};
use core::fmt;
use core::mem::{align_of, offset_of, size_of};

pub const UNITY_AUDIO_PLUGIN_API_VERSION: u32 = 0x01_04_03;

pub const UNITY_AUDIODSP_OK: c_int = 0;
pub const UNITY_AUDIODSP_ERR_UNSUPPORTED: c_int = 1;

// UnityAudioEffectDefinitionFlags
pub const UnityAudioEffectDefinitionFlags_IsSideChainTarget: u64 = 1 << 0;
pub const UnityAudioEffectDefinitionFlags_IsSpatializer: u64 = 1 << 1;
pub const UnityAudioEffectDefinitionFlags_IsAmbisonicDecoder: u64 = 1 << 2;
pub const UnityAudioEffectDefinitionFlags_AppliesDistanceAttenuation: u64 = 1 << 3;
pub const UnityAudioEffectDefinitionFlags_NeedsSpatializerData: u64 = 1 << 4;
pub const UnityAudioEffectDefinitionFlags_UseOutputChannelCount: u64 = 1 << 5;

// UnityAudioEffectStateFlags
pub const UnityAudioEffectStateFlags_IsPlaying: u32 = 1 << 0;
pub const UnityAudioEffectStateFlags_IsPaused: u32 = 1 << 1;
pub const UnityAudioEffectStateFlags_IsMuted: u32 = 1 << 2;
pub const UnityAudioEffectStateFlags_IsSideChainTarget: u32 = 1 << 3;

// `UNITY_AUDIODSP_CALLBACK` is `__stdcall` on Windows and the C convention elsewhere, which is
// exactly what `extern "system"` means.
pub type UnityAudioEffect_CreateCallback =
    unsafe extern "system" fn(state: *mut UnityAudioEffectState) -> c_int;
pub type UnityAudioEffect_ReleaseCallback =
    unsafe extern "system" fn(state: *mut UnityAudioEffectState) -> c_int;
pub type UnityAudioEffect_ResetCallback =
    unsafe extern "system" fn(state: *mut UnityAudioEffectState) -> c_int;
pub type UnityAudioEffect_ProcessCallback = unsafe extern "system" fn(
    state: *mut UnityAudioEffectState,
    inbuffer: *mut f32,
    outbuffer: *mut f32,
    length: c_uint,
    inchannels: c_int,
    outchannels: c_int,
) -> c_int;
pub type UnityAudioEffect_SetPositionCallback =
    unsafe extern "system" fn(state: *mut UnityAudioEffectState, pos: c_uint) -> c_int;
pub type UnityAudioEffect_SetFloatParameterCallback =
    unsafe extern "system" fn(state: *mut UnityAudioEffectState, index: c_int, value: f32) -> c_int;
pub type UnityAudioEffect_GetFloatParameterCallback = unsafe extern "system" fn(
    state: *mut UnityAudioEffectState,
    index: c_int,
    value: *mut f32,
    valuestr: *mut c_char,
) -> c_int;
pub type UnityAudioEffect_GetFloatBufferCallback = unsafe extern "system" fn(
    state: *mut UnityAudioEffectState,
    name: *const c_char,
    buffer: *mut f32,
    numsamples: c_int,
) -> c_int;
pub type UnityAudioEffect_DistanceAttenuationCallback = unsafe extern "system" fn(
    state: *mut UnityAudioEffectState,
    distance_in: f32,
    attenuation_in: f32,
    attenuation_out: *mut f32,
) -> c_int;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct UnityAudioSpatializerData {
    pub listenermatrix: [f32; 16],
    pub sourcematrix: [f32; 16],
    pub spatialblend: f32,
    pub reverbzonemix: f32,
    pub spread: f32,
    pub stereopan: f32,
    pub distanceattenuationcallback: Option<UnityAudioEffect_DistanceAttenuationCallback>,
    pub minDistance: f32,
    pub maxDistance: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct UnityAudioAmbisonicData {
    pub listenermatrix: [f32; 16],
    pub sourcematrix: [f32; 16],
    pub spatialblend: f32,
    pub reverbzonemix: f32,
    pub spread: f32,
    pub stereopan: f32,
    pub distanceattenuationcallback: Option<UnityAudioEffect_DistanceAttenuationCallback>,
    pub ambisonicOutChannels: c_int,
    pub volume: f32,
}

/// The anonymous struct inside `UnityAudioEffectState`.
///
/// Everything up to `internal` exists in every API version. Later fields are only valid when
/// `structsize >= size_of::<UnityAudioEffectState>()`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct UnityAudioEffectStateFields {
    pub structsize: u32,
    pub samplerate: u32,
    pub currdsptick: u64,
    pub prevdsptick: u64,
    pub sidechainbuffer: *mut f32,
    pub effectdata: *mut c_void,
    pub flags: u32,
    pub internal: *mut c_void,
    pub spatializerdata: *mut UnityAudioSpatializerData,
    pub dspbuffersize: u32,
    pub hostapiversion: u32,
    pub ambisonicdata: *mut UnityAudioAmbisonicData,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union UnityAudioEffectState {
    pub fields: UnityAudioEffectStateFields,
    pub pad: [u8; 80],
}

impl fmt::Debug for UnityAudioEffectState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnityAudioEffectState")
            .finish_non_exhaustive()
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct UnityAudioParameterDefinition {
    pub name: [c_char; 16],
    pub unit: [c_char; 16],
    pub description: *const c_char,
    pub min: f32,
    pub max: f32,
    pub defaultval: f32,
    pub displayscale: f32,
    pub displayexponent: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct UnityAudioEffectDefinition {
    pub structsize: u32,
    pub paramstructsize: u32,
    pub apiversion: u32,
    pub pluginversion: u32,
    /// 0 = effect: processes whatever channel count the mixer uses. Above 0 = pure generator.
    pub channels: u32,
    pub numparameters: u32,
    pub flags: u64,
    pub name: [c_char; 32],
    pub create: Option<UnityAudioEffect_CreateCallback>,
    pub release: Option<UnityAudioEffect_ReleaseCallback>,
    pub reset: Option<UnityAudioEffect_ResetCallback>,
    pub process: Option<UnityAudioEffect_ProcessCallback>,
    pub setposition: Option<UnityAudioEffect_SetPositionCallback>,
    pub paramdefs: *mut UnityAudioParameterDefinition,
    pub setfloatparameter: Option<UnityAudioEffect_SetFloatParameterCallback>,
    pub getfloatparameter: Option<UnityAudioEffect_GetFloatParameterCallback>,
    pub getfloatbuffer: Option<UnityAudioEffect_GetFloatBufferCallback>,
}

// A build for a target where the layout drifts must fail here, not inside Unity. The numbers were
// printed by a C++ program that includes the official header; every 64-bit desktop and mobile
// target agrees.
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<UnityAudioEffectDefinition>() == 136);
    assert!(size_of::<UnityAudioParameterDefinition>() == 64);
    assert!(size_of::<UnityAudioSpatializerData>() == 160);
    assert!(size_of::<UnityAudioAmbisonicData>() == 160);
    assert!(offset_of!(UnityAudioEffectStateFields, ambisonicdata) == 72);
};
#[cfg(all(target_pointer_width = "32", any(target_arch = "arm", windows)))]
const _: () = {
    assert!(size_of::<UnityAudioEffectDefinition>() == 104);
    assert!(size_of::<UnityAudioParameterDefinition>() == 56);
    assert!(offset_of!(UnityAudioEffectStateFields, ambisonicdata) == 52);
};
const _: () =
    assert!(size_of::<UnityAudioEffectState>() == 80 && align_of::<UnityAudioEffectState>() == 8);

/// Fixed-size, NUL-terminated name. Fails the build when the text does not fit.
pub(crate) const fn c_chars<const N: usize>(text: &str) -> [c_char; N] {
    let bytes = text.as_bytes();
    assert!(bytes.len() < N, "name does not fit with its NUL terminator");
    let mut chars = [0 as c_char; N];
    let mut i = 0;
    while i < bytes.len() {
        chars[i] = bytes[i] as c_char;
        i += 1;
    }
    chars
}
