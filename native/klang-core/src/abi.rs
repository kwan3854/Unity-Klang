//! Mirror of `klang.h`. The header documents each field; `klang-ffi` tests that both agree.

#![allow(missing_docs)]

macro_rules! abi_consts {
    ($($name:ident = $value:expr;)*) => {
        $(pub const $name: u32 = $value;)*
        /// Every constant by name, for the header parity test.
        pub const ABI_CONSTANTS: &[(&str, u32)] = &[$((stringify!($name), $name)),*];
    };
}

/// Name, offset and size of one struct field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbiField {
    pub name: &'static str,
    pub offset: usize,
    pub size: usize,
}

/// Name, size and fields of one ABI struct.
#[derive(Clone, Copy, Debug)]
pub struct AbiStruct {
    pub name: &'static str,
    pub size: usize,
    pub fields: &'static [AbiField],
}

macro_rules! abi_structs {
    ($($name:ident: $size:literal { $($field:ident: $ty:ty,)* })*) => {
        $(
            #[repr(C)]
            #[derive(Clone, Copy, Debug, Default, PartialEq)]
            pub struct $name { $(pub $field: $ty,)* }
            const _: () = {
                assert!(size_of::<$name>() == $size);
                // Field sizes add up to the struct size, so there is no implicit padding.
                assert!(0 $(+ size_of::<$ty>())* == $size);
            };
        )*
        /// Every ABI struct in header order, for the parity test and `klang_struct_size`.
        pub const ABI_STRUCTS: &[AbiStruct] = &[$(AbiStruct {
            name: stringify!($name),
            size: $size,
            fields: &[$(AbiField {
                name: stringify!($field),
                offset: core::mem::offset_of!($name, $field),
                size: size_of::<$ty>(),
            }),*],
        }),*];
    };
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KlangStatus {
    Ok = 0,
    InvalidEngine = -1,
    InvalidArgument = -2,
    NullPointer = -3,
    InvalidHandle = -4,
    CommandRingFull = -5,
    VoiceLimit = -6,
    CapacityExceeded = -7,
    UnsupportedFormat = -8,
    AbiMismatch = -9,
    RenderBusy = -10,
    OutOfMemory = -11,
    InvalidState = -12,
    NotImplemented = -13,
}

/// Rendering policy. The wire format stays a checked u32, so even a corrupt
/// config can never put an invalid Rust enum discriminant across the ABI.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KlangCapabilityTier {
    #[default]
    Full = KLANG_TIER_FULL,
    HandheldLite = KLANG_TIER_HANDHELD_LITE,
    UltraCompact = KLANG_TIER_ULTRA_COMPACT,
}

impl TryFrom<u32> for KlangCapabilityTier {
    type Error = KlangStatus;
    fn try_from(raw: u32) -> Result<Self, Self::Error> {
        match raw {
            KLANG_TIER_FULL => Ok(Self::Full),
            KLANG_TIER_HANDHELD_LITE => Ok(Self::HandheldLite),
            KLANG_TIER_ULTRA_COMPACT => Ok(Self::UltraCompact),
            _ => Err(KlangStatus::InvalidArgument),
        }
    }
}

pub type KlangEngineHandle = u64;
pub type KlangVoiceId = u64;
pub type KlangClipId = u64;
pub type KlangSynthId = u64;
pub type KlangPcmStreamId = u64;
pub type KlangMusicTrackId = u64;
pub type KlangBusId = u32;
/// Uses bits 0 to 47 only.
pub type KlangInstanceId = u64;

abi_consts! {
    KLANG_ABI_VERSION = 0x00010002;
    KLANG_INVALID_ID = 0;
    KLANG_MAX_ENGINES = 8;
    KLANG_MAX_VIRTUAL_VOICES = 512;
    KLANG_MIN_REAL_VOICES = 64;
    KLANG_MAX_REAL_VOICES = 128;
    KLANG_MAX_BUSES = 32;
    KLANG_MAX_SENDS_PER_BUS = 4;
    KLANG_MAX_DSP_SLOTS = 8;
    KLANG_DSP_PARAM_COUNT = 16;
    KLANG_MAX_MODES = 16;
    KLANG_MAX_MUSIC_STEMS = 8;
    KLANG_MAX_SNAPSHOTS = 64;
    KLANG_MAX_SNAPSHOT_PARAMS = 256;
    KLANG_ROLLOFF_CURVES = 16;
    KLANG_ROLLOFF_CURVE_POINTS = 32;
    KLANG_COMMAND_RING_CAPACITY = 4096;
    KLANG_COMMAND_RING_RESERVE = 256;
    KLANG_TELEMETRY_RING_CAPACITY = 2048;
    KLANG_TELEMETRY_RING_RESERVE = 256;
    KLANG_QUANTUM_FRAMES = 64;
    KLANG_MAX_OUTPUT_CHANNELS = 8;
    KLANG_SYNTH_BUILTIN_BASE = 0x100;
    KLANG_CAP_RENDER = 1 << 0;
    KLANG_CAP_TEST_TONE = 1 << 1;
    KLANG_CAP_MUSIC_CLOCK = 1 << 2;
    KLANG_CAP_MASTER_LIMITER = 1 << 3;
    KLANG_CAP_MASTER_METER = 1 << 4;
    KLANG_CAP_CLIP_VOICES = 1 << 5;
    KLANG_CAP_PCM_STREAMS = 1 << 6;
    KLANG_CAP_MODAL_SYNTH = 1 << 7;
    KLANG_CAP_CONTINUOUS_SYNTH = 1 << 8;
    KLANG_CAP_SPATIAL = 1 << 9;
    KLANG_CAP_ACOUSTICS = 1 << 10;
    KLANG_CAP_MIXER_GRAPH = 1 << 11;
    KLANG_CAP_DSP_RACK = 1 << 12;
    KLANG_CAP_SNAPSHOTS = 1 << 13;
    KLANG_CAP_MUSIC_TRACKS = 1 << 14;
    KLANG_CAP_VOICE_ENVELOPES = 1 << 15;
    KLANG_BUS_MASTER = 0;
    KLANG_BUS_MUSIC = 1;
    KLANG_BUS_SFX = 2;
    KLANG_BUS_FOLEY = 3;
    KLANG_BUS_VOICE = 4;
    KLANG_BUS_AMBIENCE = 5;
    KLANG_BUS_REVERB_SEND = 6;
    KLANG_BUS_DELAY_SEND = 7;
    KLANG_BUS_FIRST_CUSTOM = 8;
    KLANG_BUS_NONE = 0x7FFFFFFF;
    KLANG_ENGINE_FLAG_TEST_TONE = 1 << 0;
    KLANG_CAP_TIERS = 1 << 27;
    KLANG_CAP_CLIP_END_FADE = 1 << 28;
    KLANG_CAP_OUTPUT_RATE = 1 << 29;
    KLANG_TIER_FULL = 0;
    KLANG_TIER_HANDHELD_LITE = 1;
    KLANG_TIER_ULTRA_COMPACT = 2;
    KLANG_FORMAT_F32 = 1;
    KLANG_FORMAT_I16 = 2;
    KLANG_CLIP_FLAG_BORROW_PCM = 1 << 0;
    KLANG_CLIP_FLAG_HQ_2X = 1 << 1;
    KLANG_CLIP_FLAG_PITCH_MIPS = 1 << 2;
    KLANG_PCM_FLAG_VOICE_CHAT = 1 << 0;
    KLANG_SOURCE_CLIP = 1;
    KLANG_SOURCE_MODAL = 2;
    KLANG_SOURCE_CONTINUOUS = 3;
    KLANG_SOURCE_PCM_STREAM = 4;
    KLANG_VOICE_CMD_PLAY = 1;
    KLANG_VOICE_CMD_STOP = 2;
    KLANG_VOICE_CMD_SET_PARAMS = 3;
    KLANG_VOICE_CMD_PAUSE = 4;
    KLANG_VOICE_CMD_RESUME = 5;
    KLANG_VOICE_CMD_SEEK = 6;
    KLANG_VOICE_CMD_STOP_BUS = 7;
    KLANG_VOICE_FLAG_SPATIAL = 1 << 0;
    KLANG_VOICE_FLAG_EMIT_ENVELOPE = 1 << 1;
    KLANG_VOICE_FLAG_NEVER_VIRTUAL = 1 << 2;
    KLANG_VOICE_FLAG_END_WHEN_INAUDIBLE = 1 << 3;
    KLANG_VOICE_FLAG_CATCH_UP = 1 << 4;
    KLANG_VOICE_FLAG_HARD_CUT = 1 << 5;
    KLANG_VOICE_FLAG_START_PAUSED = 1 << 6;
    KLANG_VOICE_PARAM_GAIN = 1 << 0;
    KLANG_VOICE_PARAM_PITCH = 1 << 1;
    KLANG_VOICE_PARAM_PAN = 1 << 2;
    KLANG_VOICE_PARAM_WIDTH = 1 << 3;
    KLANG_VOICE_PARAM_LOWPASS = 1 << 4;
    KLANG_VOICE_PARAM_HIGHPASS = 1 << 5;
    KLANG_VOICE_PARAM_REVERB_SEND = 1 << 6;
    KLANG_VOICE_PARAM_DELAY_SEND = 1 << 7;
    KLANG_VOICE_PARAM_PRIORITY = 1 << 8;
    KLANG_VOICE_PARAM_BUS = 1 << 9;
    KLANG_VOICE_PARAM_LOOP_COUNT = 1 << 10;
    KLANG_VOICE_STATE_ENDED = 0;
    KLANG_VOICE_STATE_PENDING = 1;
    KLANG_VOICE_STATE_REAL = 2;
    KLANG_VOICE_STATE_VIRTUAL = 3;
    KLANG_VOICE_STATE_PAUSED = 4;
    KLANG_FADE_EQUAL_POWER = 0;
    KLANG_FADE_S_CURVE = 1;
    KLANG_FADE_LINEAR = 2;
    KLANG_QUANTIZE_IMMEDIATE = 0;
    KLANG_QUANTIZE_NEXT_BEAT = 1;
    KLANG_QUANTIZE_NEXT_BAR = 2;
    KLANG_QUANTIZE_NEXT_MARKER = 3;
    KLANG_SPATIAL_2D = 0;
    KLANG_SPATIAL_STEREO_PAN = 1;
    KLANG_SPATIAL_HRTF = 2;
    KLANG_ROLLOFF_INVERSE_SQUARE = 0;
    KLANG_ROLLOFF_LOG = 1;
    KLANG_ROLLOFF_LINEAR = 2;
    KLANG_ROLLOFF_CUSTOM = 3;
    KLANG_LISTENER_HEADPHONES = 0;
    KLANG_LISTENER_SPEAKERS = 1;
    KLANG_MATERIAL_WOOD_SOFT = 0;
    KLANG_MATERIAL_WOOD_HARD = 1;
    KLANG_MATERIAL_HOLLOW_PLANK = 2;
    KLANG_MATERIAL_ENAMEL_POT = 3;
    KLANG_MATERIAL_THIN_TIN = 4;
    KLANG_MATERIAL_HEAVY_STEEL = 5;
    KLANG_MATERIAL_PLASTIC_HARD = 6;
    KLANG_MATERIAL_RUBBER = 7;
    KLANG_MATERIAL_CLAY_SKIN_SLAP = 8;
    KLANG_MATERIAL_CLOTH_WOOL = 9;
    KLANG_MATERIAL_PLASTER_WALL = 10;
    KLANG_MATERIAL_STONE_CONCRETE = 11;
    KLANG_MATERIAL_CERAMIC_GLASS = 12;
    KLANG_MATERIAL_GRASS_FOLIAGE = 13;
    KLANG_MATERIAL_GRAVEL_DIRT = 14;
    KLANG_MATERIAL_WATER_SURFACE = 15;
    KLANG_MATERIAL_COUNT = 16;
    KLANG_CONTINUOUS_FRICTION = 0;
    KLANG_CONTINUOUS_ROPE_CREAK = 1;
    KLANG_CONTINUOUS_WATER = 2;
    KLANG_CONTINUOUS_WIND = 3;
    KLANG_CONTINUOUS_AIR_JET = 4;
    KLANG_CONTINUOUS_GIBBERISH = 5;
    KLANG_BUS_FLAG_MUTE = 1 << 0;
    KLANG_BUS_FLAG_SOLO = 1 << 1;
    KLANG_BUS_FLAG_BYPASS_RACK = 1 << 2;
    KLANG_SEND_FLAG_PRE_FADER = 1 << 0;
    KLANG_DSP_NONE = 0;
    KLANG_DSP_EQ4 = 1;
    KLANG_DSP_COMPRESSOR = 2;
    KLANG_DSP_GATE = 3;
    KLANG_DSP_DUCKER = 4;
    KLANG_DSP_REVERB = 5;
    KLANG_DSP_DELAY = 6;
    KLANG_DSP_SATURATOR = 7;
    KLANG_DSP_RADIO = 8;
    KLANG_DSP_CHORUS = 9;
    KLANG_DSP_FLAG_BYPASS = 1 << 0;
    KLANG_DSP_FLAG_FOLLOW_ACOUSTICS = 1 << 1;
    KLANG_EQ_BAND_OFF = 0;
    KLANG_EQ_BAND_LOWPASS = 1;
    KLANG_EQ_BAND_HIGHPASS = 2;
    KLANG_EQ_BAND_BANDPASS = 3;
    KLANG_EQ_BAND_PEAK = 4;
    KLANG_EQ_BAND_LOW_SHELF = 5;
    KLANG_EQ_BAND_HIGH_SHELF = 6;
    KLANG_EQ_P_FREQ_HZ = 0;
    KLANG_EQ_P_GAIN_DB = 1;
    KLANG_EQ_P_Q = 2;
    KLANG_EQ_P_STRIDE = 4;
    KLANG_COMP_MODE_RMS = 0;
    KLANG_COMP_MODE_PEAK = 1;
    KLANG_COMP_P_THRESHOLD_DB = 0;
    KLANG_COMP_P_RATIO = 1;
    KLANG_COMP_P_KNEE_DB = 2;
    KLANG_COMP_P_ATTACK_MS = 3;
    KLANG_COMP_P_HOLD_MS = 4;
    KLANG_COMP_P_RELEASE_MS = 5;
    KLANG_COMP_P_MAKEUP_DB = 6;
    KLANG_COMP_P_KEY_HPF_HZ = 7;
    KLANG_COMP_P_RMS_WINDOW_MS = 8;
    KLANG_GATE_P_THRESHOLD_DB = 0;
    KLANG_GATE_P_HYSTERESIS_DB = 1;
    KLANG_GATE_P_RANGE_DB = 2;
    KLANG_GATE_P_ATTACK_MS = 3;
    KLANG_GATE_P_HOLD_MS = 4;
    KLANG_GATE_P_RELEASE_MS = 5;
    KLANG_GATE_P_KEY_HPF_HZ = 6;
    KLANG_DUCK_P_THRESHOLD_DB = 0;
    KLANG_DUCK_P_DUCK_DB = 1;
    KLANG_DUCK_P_ATTACK_MS = 2;
    KLANG_DUCK_P_HOLD_MS = 3;
    KLANG_DUCK_P_RELEASE_MS = 4;
    KLANG_DUCK_P_KEY_HPF_HZ = 5;
    KLANG_REVERB_P_RT60_S = 0;
    KLANG_REVERB_P_PRE_DELAY_MS = 1;
    KLANG_REVERB_P_ROOM_SIZE = 2;
    KLANG_REVERB_P_HF_RATIO = 3;
    KLANG_REVERB_P_LOW_CUT_HZ = 4;
    KLANG_REVERB_P_EARLY_GAIN = 5;
    KLANG_REVERB_P_LATE_GAIN = 6;
    KLANG_REVERB_P_DIFFUSION = 7;
    KLANG_REVERB_P_WIDTH = 8;
    KLANG_REVERB_P_MOD_DEPTH = 9;
    KLANG_DELAY_MODE_STEREO = 0;
    KLANG_DELAY_MODE_PING_PONG = 1;
    KLANG_DELAY_MODE_TAPE = 2;
    KLANG_DELAY_P_TIME_L_MS = 0;
    KLANG_DELAY_P_TIME_R_MS = 1;
    KLANG_DELAY_P_FEEDBACK = 2;
    KLANG_DELAY_P_LOWPASS_HZ = 3;
    KLANG_DELAY_P_HIGHPASS_HZ = 4;
    KLANG_DELAY_P_DRIVE_DB = 5;
    KLANG_DELAY_P_WOW_DEPTH_MS = 6;
    KLANG_DELAY_P_WOW_RATE_HZ = 7;
    KLANG_DELAY_P_SYNC_BEATS = 8;
    KLANG_SAT_P_DRIVE_DB = 0;
    KLANG_SAT_P_BIAS = 1;
    KLANG_SAT_P_OUTPUT_DB = 2;
    KLANG_SAT_P_TONE_HZ = 3;
    KLANG_RADIO_P_LOW_HZ = 0;
    KLANG_RADIO_P_HIGH_HZ = 1;
    KLANG_RADIO_P_BITS = 2;
    KLANG_RADIO_P_HOLD_RATE_HZ = 3;
    KLANG_RADIO_P_NOISE_DB = 4;
    KLANG_RADIO_P_DRIVE_DB = 5;
    KLANG_CHORUS_P_RATE_HZ = 0;
    KLANG_CHORUS_P_DEPTH_MS = 1;
    KLANG_CHORUS_P_DELAY_MS = 2;
    KLANG_CHORUS_P_FEEDBACK = 3;
    KLANG_CHORUS_P_PHASE_DEG = 4;
    KLANG_TARGET_BUS = 1;
    KLANG_TARGET_DSP = 2;
    KLANG_TARGET_SEND = 3;
    KLANG_TARGET_ENGINE = 4;
    KLANG_BUS_P_GAIN = 0;
    KLANG_BUS_P_WIDTH = 1;
    KLANG_BUS_P_BALANCE = 2;
    KLANG_DSP_P_WET = 16;
    KLANG_ENGINE_P_MASTER_GAIN = 0;
    KLANG_ENGINE_P_LIMITER_CEILING_DB = 1;
    KLANG_ENGINE_P_LIMITER_RELEASE_MS = 2;
    KLANG_EVENT_VOICE_STARTED = 1;
    KLANG_EVENT_VOICE_ENDED = 2;
    KLANG_EVENT_VOICE_VIRTUALIZED = 3;
    KLANG_EVENT_VOICE_REALIZED = 4;
    KLANG_EVENT_VOICE_LATE_START = 5;
    KLANG_EVENT_CLIP_RELEASED = 6;
    KLANG_EVENT_MUSIC_SUBDIVISION = 7;
    KLANG_EVENT_MUSIC_BEAT = 8;
    KLANG_EVENT_MUSIC_BAR = 9;
    KLANG_EVENT_MUSIC_MARKER = 10;
    KLANG_EVENT_MUSIC_TRANSITION = 11;
    KLANG_EVENT_PCM_UNDERRUN = 12;
    KLANG_END_FINISHED = 0;
    KLANG_END_STOPPED = 1;
    KLANG_END_INAUDIBLE = 2;
    KLANG_END_REPLACED = 3;
    KLANG_END_SOURCE_DESTROYED = 4;
    // v1.1
    KLANG_MAX_REAL_VOICES_1_1 = 256;
    KLANG_MAX_SOUNDFIELD_ORDER = 2;
    KLANG_MAX_SOUNDFIELD_CHANNELS = 9;
    KLANG_MAX_HRTF_TAPS = 256;
    KLANG_MAX_EVENTS = 4096;
    KLANG_MAX_INSTANCES = 1024;
    KLANG_MAX_LAYERS = 32;
    KLANG_MAX_ROUTES = 32;
    KLANG_MAX_RTPCS = 256;
    KLANG_MAX_INSTANCE_RTPCS = 16;
    KLANG_MAX_MODULATORS = 256;
    KLANG_MAX_INSTANCE_MODULATORS = 8;
    KLANG_MAX_CURVES = 256;
    KLANG_CURVE_POINTS = 64;
    KLANG_CURVE_LINEAR = 0x7FFFFFFF;
    KLANG_MAX_POLYPHONY_GROUPS = 64;
    KLANG_MAX_STREAMS = 32;
    KLANG_MAX_PORTALS = 256;
    KLANG_MAX_ROOMS = 128;
    KLANG_MAX_PATH_PORTALS = 4;
    KLANG_MAX_VOICE_PATHS = 2;
    KLANG_CAP_SOUNDFIELD = 1 << 16;
    KLANG_CAP_HRTF_TABLE = 1 << 17;
    KLANG_CAP_EVENT_INSTANCES = 1 << 18;
    KLANG_CAP_HDR = 1 << 19;
    KLANG_CAP_ENCODED_CLIPS = 1 << 20;
    KLANG_CAP_CODEC_VORBIS = 1 << 21;
    KLANG_CAP_CODEC_OPUS = 1 << 22;
    KLANG_CAP_MODULATION = 1 << 23;
    KLANG_CAP_PORTALS = 1 << 24;
    KLANG_CAP_SIMD_BATCH = 1 << 25;
    KLANG_CAP_LIVE_TELEMETRY = 1 << 26;
    KLANG_VOICE_FLAG_INSTANCE = 1 << 7;
    KLANG_VOICE_FLAG_FADE_AT_END = 1 << 8;
    KLANG_SPATIAL_SOUNDFIELD = 3;
    KLANG_SPATIAL_HRTF_DIRECT = 4;
    KLANG_DECODE_MAGLS = 0;
    KLANG_DECODE_DUAL_BAND = 1;
    KLANG_HRTF_FLAG_SYMMETRIC = 1 << 0;
    KLANG_STEAL_REJECT = 0;
    KLANG_STEAL_OLDEST = 1;
    KLANG_STEAL_QUIETEST = 2;
    KLANG_STEAL_FURTHEST = 3;
    KLANG_SCOPE_GLOBAL = 0;
    KLANG_SCOPE_EMITTER = 1;
    KLANG_RULE_FLAG_CULL_LOOPS = 1 << 0;
    KLANG_RULE_FLAG_KEEP_OPEN = 1 << 1;
    KLANG_ADMIT_OK = 0;
    KLANG_ADMIT_STOLE = 1;
    KLANG_ADMIT_CULLED_DISTANCE = 2;
    KLANG_ADMIT_CULLED_AUDIBILITY = 3;
    KLANG_ADMIT_COOLDOWN = 4;
    KLANG_ADMIT_POLYPHONY = 5;
    KLANG_ADMIT_GROUP = 6;
    KLANG_ADMIT_CAPACITY = 7;
    KLANG_INSTANCE_FLAG_LOOP = 1 << 0;
    KLANG_HDR_FLAG_ENABLE = 1 << 0;
    KLANG_MOD_SOURCE_CONSTANT = 0;
    KLANG_MOD_SOURCE_RTPC = 1;
    KLANG_MOD_SOURCE_MODULATOR = 2;
    KLANG_MOD_SOURCE_BUILTIN = 3;
    KLANG_BUILTIN_DISTANCE_M = 0;
    KLANG_BUILTIN_AZIMUTH_DEG = 1;
    KLANG_BUILTIN_ELEVATION_DEG = 2;
    KLANG_BUILTIN_SPEED_MPS = 3;
    KLANG_BUILTIN_OCCLUSION = 4;
    KLANG_BUILTIN_AGE_S = 5;
    KLANG_MOD_GAIN_DB = 1;
    KLANG_MOD_PITCH_SEMITONES = 2;
    KLANG_MOD_LOWPASS_OCTAVES = 3;
    KLANG_MOD_HIGHPASS_OCTAVES = 4;
    KLANG_MOD_PAN = 5;
    KLANG_MOD_WIDTH = 6;
    KLANG_MOD_REVERB_SEND_DB = 7;
    KLANG_MOD_DELAY_SEND_DB = 8;
    KLANG_MOD_SPREAD_DEG = 9;
    KLANG_MOD_HDR_LEVEL_DB = 10;
    KLANG_MOD_WEIGHT = 11;
    KLANG_RTPC_FLAG_INSTANCE = 1 << 0;
    KLANG_MODULATOR_LFO = 1;
    KLANG_MODULATOR_RANDOM = 2;
    KLANG_MODULATOR_ENVELOPE = 3;
    KLANG_LFO_SINE = 0;
    KLANG_LFO_TRIANGLE = 1;
    KLANG_LFO_SQUARE = 2;
    KLANG_LFO_SAW = 3;
    KLANG_LFO_SAMPLE_HOLD = 4;
    KLANG_LFO_SMOOTH_RANDOM = 5;
    KLANG_MODULATOR_FLAG_FREE_RUN = 1 << 0;
    KLANG_MODULATOR_FLAG_AUDIO_RATE = 1 << 1;
    KLANG_STORAGE_PCM_RAM = 0;
    KLANG_STORAGE_ADPCM_RAM = 1;
    KLANG_STORAGE_VORBIS_STREAM = 2;
    KLANG_STORAGE_OPUS_STREAM = 3;
    KLANG_ENCODED_FLAG_BORROW = 1 << 0;
    KLANG_PATH_DIRECT = 0;
    KLANG_PATH_PORTAL = 1;
    KLANG_PATH_TRANSMISSION = 2;
    KLANG_LIVE_FLAG_VOICES = 1 << 0;
    KLANG_LIVE_FLAG_STAGES = 1 << 1;
    KLANG_LIVE_FLAG_PATHS = 1 << 2;
    KLANG_TARGET_RTPC = 5;
    KLANG_TARGET_HDR = 6;
    KLANG_HDR_P_WINDOW_TOP_DB = 0;
    KLANG_HDR_P_WINDOW_SIZE_DB = 1;
    KLANG_HDR_P_STRENGTH = 2;
    KLANG_EVENT_INSTANCE_ENDED = 13;
    KLANG_EVENT_CLIP_READY = 14;
    KLANG_EVENT_STREAM_UNDERRUN = 15;
    KLANG_END_STOLEN = 5;
}

abi_structs! {
    KlangEngineConfig: 96 {
        struct_size: u32,
        abi_version: u32,
        sample_rate: u32,
        flags: u32,
        max_virtual_voices: u32,
        max_real_voices: u32,
        max_clips: u32,
        max_pcm_streams: u32,
        max_synth_patches: u32,
        max_music_tracks: u32,
        telemetry_rate_hz: u32,
        limiter_ceiling_db: f32,
        limiter_release_ms: f32,
        master_gain: f32,
        random_seed: u64,
        tier: u32,
        reserved: [u32; 7],
    }
    KlangEngineInfo: 64 {
        abi_version: u32,
        sample_rate: u32,
        latency_frames: u32,
        quantum_frames: u32,
        capabilities: u64,
        memory_bytes: u64,
        max_virtual_voices: u32,
        max_real_voices: u32,
        max_buses: u32,
        command_ring_capacity: u32,
        telemetry_ring_capacity: u32,
        reserved: [u32; 3],
    }
    KlangClipDesc: 56 {
        struct_size: u32,
        format: u32,
        channels: u32,
        flags: u32,
        sample_rate: u32,
        reserved: u32,
        frame_count: u64,
        loop_start_frame: u64,
        loop_end_frame: u64,
        user_data: u64,
    }
    KlangPcmStreamDesc: 32 {
        struct_size: u32,
        sample_rate: u32,
        channels: u32,
        flags: u32,
        capacity_frames: u32,
        target_latency_ms: f32,
        user_data: u64,
    }
    KlangSynthPatchDesc: 224 {
        struct_size: u32,
        mode_count: u32,
        base_material: u32,
        reserved: u32,
        freq_hz: [f32; 16],
        gain: [f32; 16],
        t60_s: [f32; 16],
        contact_ms: f32,
        noise_gain: f32,
        reference_mass_kg: f32,
        body_gain: f32,
    }
    KlangVoiceCommand: 128 {
        kind: u32,
        flags: u32,
        voice: KlangVoiceId,
        source: u64,
        source_kind: u32,
        bus: KlangBusId,
        start_sample: u64,
        stop_sample: u64,
        source_offset_frames: u64,
        loop_count: i32,
        priority: u32,
        gain: f32,
        pitch: f32,
        pan: f32,
        width: f32,
        fade_in_ms: f32,
        fade_out_ms: f32,
        fade_curve: u32,
        lowpass_hz: f32,
        highpass_hz: f32,
        reverb_send: f32,
        delay_send: f32,
        ramp_ms: f32,
        user_data: u64,
        quantize: u32,
        param_mask: u32,
    }
    KlangVoiceState: 24 {
        state: u32,
        reserved: u32,
        playhead_q32: u64,
        audibility_db: f32,
        rms: f32,
    }
    KlangSpatialParams: 96 {
        position: [f32; 3],
        velocity: [f32; 3],
        forward: [f32; 3],
        min_distance_m: f32,
        max_distance_m: f32,
        rolloff_factor: f32,
        rolloff: u32,
        doppler_factor: f32,
        spread_deg: f32,
        spatial_blend: f32,
        cone_inner_deg: f32,
        cone_outer_deg: f32,
        cone_outer_gain: f32,
        air_absorption: f32,
        source_radius_m: f32,
        mode: u32,
        rolloff_curve: u32,
        reserved: u32,
    }
    KlangListenerParams: 64 {
        position: [f32; 3],
        velocity: [f32; 3],
        forward: [f32; 3],
        up: [f32; 3],
        head_radius_m: f32,
        output_mode: u32,
        reserved: [u32; 2],
    }
    KlangAcousticState: 160 {
        wall_distance_m: [f32; 6],
        wall_absorption: [f32; 6],
        room_volume_m3: f32,
        rt60_s: f32,
        direct_occlusion: f32,
        transmission_lpf_hz: f32,
        tap_delay_ms: [f32; 6],
        tap_gain: [f32; 6],
        tap_pan: [f32; 6],
        early_gain: f32,
        late_gain: f32,
        hf_ratio: f32,
        pre_delay_ms: f32,
        blend_ms: f32,
        reserved: u32,
    }
    KlangModalTrigger: 64 {
        striker_material: u32,
        target_material: u32,
        surface_modifier: u32,
        max_modes: u32,
        velocity_mps: f32,
        mass_kg: f32,
        hardness: f32,
        strike_position: f32,
        size_scale: f32,
        damping_scale: f32,
        brightness: f32,
        wetness: f32,
        strike_sample: u64,
        gain: f32,
        seed: u32,
    }
    KlangContinuousSynthParams: 80 {
        model: u32,
        body_material: u32,
        surface_material: u32,
        flags: u32,
        slide_speed_mps: f32,
        normal_force_n: f32,
        roughness: f32,
        tension: f32,
        flow_rate_lps: f32,
        splash_litres: f32,
        nozzle_pressure_kpa: f32,
        turbulence: f32,
        pitch_hz: f32,
        syllable_rate_hz: f32,
        formant_shift: f32,
        breathiness: f32,
        phrase: u32,
        emotion: u32,
        smoothing_ms: f32,
        gain: f32,
    }
    KlangBusParams: 24 {
        gain: f32,
        width: f32,
        balance: f32,
        ramp_ms: f32,
        flags: u32,
        reserved: u32,
    }
    KlangSendParams: 16 {
        gain: f32,
        ramp_ms: f32,
        flags: u32,
        reserved: u32,
    }
    KlangDspParams: 88 {
        kind: u32,
        flags: u32,
        mode: u32,
        key_bus: KlangBusId,
        wet: f32,
        ramp_ms: f32,
        p: [f32; 16],
    }
    KlangParamValue: 8 {
        param: u32,
        value: f32,
    }
    KlangSnapshotTransition: 24 {
        weight: f32,
        duration_ms: f32,
        curve: u32,
        quantize: u32,
        start_sample: u64,
    }
    KlangMusicClockDesc: 32 {
        bpm: f64,
        beats_per_bar: u32,
        beat_unit: u32,
        subdivisions: u32,
        flags: u32,
        origin_sample: u64,
    }
    KlangMusicMarker: 16 {
        frame: u64,
        marker_id: u32,
        flags: u32,
    }
    KlangMusicTrackDesc: 168 {
        struct_size: u32,
        stem_count: u32,
        marker_count: u32,
        bus: KlangBusId,
        bpm: f64,
        beats_per_bar: u32,
        beat_unit: u32,
        subdivisions: u32,
        reserved: u32,
        first_downbeat_frame: u64,
        loop_start_frame: u64,
        loop_end_frame: u64,
        stems: [KlangClipId; 8],
        stem_gain: [f32; 8],
        user_data: u64,
    }
    KlangMusicTransition: 48 {
        track: KlangMusicTrackId,
        quantize: u32,
        fade_curve: u32,
        fade_in_ms: f32,
        fade_out_ms: f32,
        stinger: KlangClipId,
        stinger_gain: f32,
        sync_position: u32,
        exit_marker: u32,
        entry_marker: u32,
    }
    KlangMusicPosition: 64 {
        track: KlangMusicTrackId,
        sample_time: u64,
        next_beat_sample: u64,
        next_bar_sample: u64,
        bpm: f64,
        bar: u32,
        beat: u32,
        subdivision: u32,
        running: u32,
        beat_phase: f32,
        reserved: u32,
    }
    KlangEvent: 64 {
        kind: u32,
        detail: u32,
        sample_time: u64,
        voice: KlangVoiceId,
        user_data: u64,
        track: KlangMusicTrackId,
        bar: u32,
        beat: u32,
        subdivision: u32,
        marker_id: u32,
        value: f32,
        reserved: u32,
    }
    KlangMeterFrame: 64 {
        sample_time: u64,
        bus: KlangBusId,
        reserved: u32,
        rms_l: f32,
        rms_r: f32,
        peak_l: f32,
        peak_r: f32,
        true_peak_l: f32,
        true_peak_r: f32,
        lufs_momentary: f32,
        lufs_short_term: f32,
        lufs_integrated: f32,
        gain_reduction_db: f32,
        reserved_f: [f32; 2],
    }
    KlangVoiceEnvelope: 48 {
        voice: KlangVoiceId,
        sample_time: u64,
        user_data: u64,
        rms: f32,
        peak: f32,
        pitch_hz: f32,
        pitch_confidence: f32,
        speaking: u32,
        reserved: u32,
    }
    KlangTelemetrySnapshot: 144 {
        sample_clock: u64,
        render_calls: u64,
        sanitized_samples: u64,
        voices_stolen: u64,
        commands_processed: u64,
        commands_rejected: u64,
        telemetry_dropped: u64,
        pcm_underruns: u64,
        real_voices: u32,
        virtual_voices: u32,
        active_pcm_streams: u32,
        active_buses: u32,
        command_ring_high_water: u32,
        telemetry_ring_high_water: u32,
        last_render_frames: u32,
        reserved: u32,
        cpu_us_last: f32,
        cpu_us_average: f32,
        cpu_us_peak: f32,
        cpu_load: f32,
        lufs_momentary: f32,
        lufs_short_term: f32,
        lufs_integrated: f32,
        true_peak_db: f32,
        limiter_reduction_db: f32,
        reserved_f: [f32; 3],
    }
    // v1.1
    KlangSoundfieldConfig: 32 {
        struct_size: u32,
        order: u32,
        decode_mode: u32,
        taps: u32,
        direct_voices: u32,
        reflection_order: u32,
        reflection_voices: u32,
        reserved: u32,
    }
    KlangHrtfTableDesc: 32 {
        struct_size: u32,
        sample_rate: u32,
        order: u32,
        taps: u32,
        flags: u32,
        latency_frames: f32,
        head_radius_m: f32,
        reserved: u32,
    }
    KlangHdrConfig: 48 {
        struct_size: u32,
        flags: u32,
        bus_mask: u32,
        reserved: u32,
        window_top_db: f32,
        window_size_db: f32,
        max_top_db: f32,
        strength: f32,
        attack_ms: f32,
        hold_ms: f32,
        release_db_per_s: f32,
        knee_db: f32,
    }
    KlangEventRules: 64 {
        struct_size: u32,
        flags: u32,
        max_polyphony: u32,
        steal_policy: u32,
        scope: u32,
        group: u32,
        priority: u32,
        cooldown_ms: f32,
        audibility_cull_db: f32,
        max_distance_m: f32,
        content_rms_db: f32,
        hdr_level_db: f32,
        steal_fade_ms: f32,
        reserved: [u32; 3],
    }
    KlangInstanceDesc: 64 {
        struct_size: u32,
        event: u32,
        emitter: u64,
        user_data: u64,
        source: u64,
        source_kind: u32,
        bus: KlangBusId,
        gain: f32,
        occlusion: f32,
        flags: u32,
        room: u32,
        seed: u32,
        reserved: u32,
    }
    KlangAdmission: 32 {
        result: u32,
        live: u32,
        stolen: KlangInstanceId,
        audibility_db: f32,
        cooldown_left_ms: f32,
        reserved: [u32; 2],
    }
    KlangModRoute: 32 {
        source: u32,
        target: u32,
        layer_mask: u32,
        curve: u32,
        curve_min: f32,
        curve_max: f32,
        scale: f32,
        offset: f32,
    }
    KlangRtpcDesc: 32 {
        struct_size: u32,
        flags: u32,
        min_value: f32,
        max_value: f32,
        default_value: f32,
        seek_up_per_s: f32,
        seek_down_per_s: f32,
        reserved: u32,
    }
    KlangModulatorDesc: 64 {
        struct_size: u32,
        kind: u32,
        waveform: u32,
        flags: u32,
        rate_hz: f32,
        depth: f32,
        phase: f32,
        pulse_width: f32,
        delay_ms: f32,
        attack_ms: f32,
        hold_ms: f32,
        decay_ms: f32,
        sustain: f32,
        release_ms: f32,
        seed: u32,
        reserved: u32,
    }
    KlangStreamingConfig: 32 {
        struct_size: u32,
        flags: u32,
        max_streams: u32,
        ring_frames: u32,
        refill_frames: u32,
        head_ms: f32,
        reserved: [u32; 2],
    }
    KlangEncodedClipDesc: 64 {
        struct_size: u32,
        storage: u32,
        flags: u32,
        channels: u32,
        sample_rate: u32,
        rms_db: f32,
        frame_count: u64,
        loop_start_frame: u64,
        loop_end_frame: u64,
        user_data: u64,
        reserved: [u32; 2],
    }
    KlangPortalDesc: 80 {
        id: u32,
        room_a: u32,
        room_b: u32,
        flags: u32,
        center: [f32; 3],
        right: [f32; 3],
        up: [f32; 3],
        half_width_m: f32,
        half_height_m: f32,
        openness: f32,
        loss_db: [f32; 3],
        reserved: u32,
    }
    KlangPathInfo: 104 {
        kind: u32,
        portal_count: u32,
        portals: [u32; 4],
        points: [f32; 12],
        apparent_position: [f32; 3],
        length_m: f32,
        bend_deg: f32,
        loss_db: [f32; 3],
    }
    KlangEngineStats: 136 {
        struct_size: u32,
        instances_live: u32,
        instances_started: u64,
        instances_culled: u64,
        instances_cooldown: u64,
        instances_rejected: u64,
        instances_stolen: u64,
        stream_underruns: u64,
        stream_bytes_read: u64,
        media_bytes: u64,
        streams_active: u32,
        direct_voices: u32,
        soundfield_voices: u32,
        soundfield_decodes: u32,
        stream_fill_min: f32,
        hdr_window_top_db: f32,
        stage_us: [f32; 8],
        portal_paths: u32,
        reserved: u32,
    }
    KlangVoiceRecord: 72 {
        voice: KlangVoiceId,
        user_data: u64,
        source: u64,
        state: u32,
        source_kind: u32,
        bus: KlangBusId,
        spatial: u32,
        position: [f32; 3],
        distance_m: f32,
        audibility_db: f32,
        hdr_gain_db: f32,
        score: f32,
        age_s: f32,
    }
}

/// `KLANG_INSTANCE_VOICE` of the header: the `user_data` of a voice that belongs to an instance.
pub const fn instance_voice(instance: KlangInstanceId, layer: u32) -> u64 {
    instance | (layer as u64) << 56
}

/// `KLANG_MOD_SOURCE` of the header.
pub const fn mod_source(kind: u32, index: u32) -> u32 {
    kind << 24 | index
}
