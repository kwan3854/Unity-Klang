/*
 * klang.h - Unity-Klang native engine, C ABI v1.2, compatible with v1.0 and v1.1 hosts  (MIT)
 *
 * Rules that hold for the whole header (docs/SPEC_01_DSP_AND_ABI.md, section 8, and for v1.1
 * docs/SPEC_04_COMMERCIAL_UPGRADE.md, section 1):
 *  - Every struct is pointer-free, has no implicit padding, and has the same layout on every target.
 *  - Enum-valued fields and arguments are uint32_t. Unknown values are rejected, never undefined.
 *  - Reserved fields must be zero. Times are ms, frequencies Hz, gains linear unless named *_db.
 *  - Positions are metres in Unity space: left-handed, +Y up, +Z forward.
 *  - No function throws, unwinds or aborts on bad input. Failures come back as KlangStatus.
 *
 * Threads:
 *  [control] any non-audio thread; calls are serialised internally.
 *  [audio]   exactly one thread per engine; wait-free, no allocation, no lock, no syscall.
 *  [feeder]  one producer thread per PCM stream.
 *  Functions without a mark are [control].
 */
#ifndef KLANG_H
#define KLANG_H

#include <stdint.h>

#if defined(_WIN32) && !defined(KLANG_STATIC)
#define KLANG_API __declspec(dllimport)
#else
#define KLANG_API
#endif

#ifdef __cplusplus
extern "C" {
#endif

/* ---- Handles ------------------------------------------------------------------------------- */

/* Generational tokens; 0 is never valid. A stale token returns an error, it is never dereferenced. */
typedef uint64_t KlangEngineHandle;
typedef uint64_t KlangVoiceId;
typedef uint64_t KlangClipId;
typedef uint64_t KlangSynthId; /* values 0x100..0x1FF are built-in: KLANG_SYNTH_BUILTIN_BASE + material */
typedef uint64_t KlangPcmStreamId;
typedef uint64_t KlangMusicTrackId;
typedef uint32_t KlangBusId; /* 0..KLANG_MAX_BUSES-1 */

/* ---- Constants ----------------------------------------------------------------------------- */

enum {
    KLANG_ABI_VERSION = 0x00010002, /* major << 16 | minor */
    KLANG_INVALID_ID = 0,
    KLANG_MAX_ENGINES = 8,
    KLANG_MAX_VIRTUAL_VOICES = 512,
    KLANG_MIN_REAL_VOICES = 64,
    KLANG_MAX_REAL_VOICES = 128,
    KLANG_MAX_BUSES = 32,
    KLANG_MAX_SENDS_PER_BUS = 4,
    KLANG_MAX_DSP_SLOTS = 8,
    KLANG_DSP_PARAM_COUNT = 16,
    KLANG_MAX_MODES = 16,
    KLANG_MAX_MUSIC_STEMS = 8,
    KLANG_MAX_SNAPSHOTS = 64,
    KLANG_MAX_SNAPSHOT_PARAMS = 256,
    KLANG_ROLLOFF_CURVES = 16,
    KLANG_ROLLOFF_CURVE_POINTS = 32,
    KLANG_COMMAND_RING_CAPACITY = 4096,
    KLANG_COMMAND_RING_RESERVE = 256, /* only stop/release traffic may use the last entries */
    KLANG_TELEMETRY_RING_CAPACITY = 2048,
    KLANG_TELEMETRY_RING_RESERVE = 256, /* only discrete events may use the last entries */
    KLANG_QUANTUM_FRAMES = 64,
    KLANG_MAX_OUTPUT_CHANNELS = 8,
    KLANG_SYNTH_BUILTIN_BASE = 0x100
};

typedef enum KlangStatus {
    KLANG_STATUS_OK = 0,
    KLANG_STATUS_INVALID_ENGINE = -1,
    KLANG_STATUS_INVALID_ARGUMENT = -2,
    KLANG_STATUS_NULL_POINTER = -3,
    KLANG_STATUS_INVALID_HANDLE = -4,
    KLANG_STATUS_COMMAND_RING_FULL = -5,
    KLANG_STATUS_VOICE_LIMIT = -6,
    KLANG_STATUS_CAPACITY_EXCEEDED = -7,
    KLANG_STATUS_UNSUPPORTED_FORMAT = -8,
    KLANG_STATUS_ABI_MISMATCH = -9,
    KLANG_STATUS_RENDER_BUSY = -10,
    KLANG_STATUS_OUT_OF_MEMORY = -11,
    KLANG_STATUS_INVALID_STATE = -12,
    KLANG_STATUS_NOT_IMPLEMENTED = -13,
    KLANG_STATUS_FORCE_I32 = 0x7FFFFFFF
} KlangStatus;

/* klang_capabilities() bits. A clear bit means the matching calls return NOT_IMPLEMENTED. */
enum {
    KLANG_CAP_RENDER = 1 << 0,
    KLANG_CAP_TEST_TONE = 1 << 1,
    KLANG_CAP_MUSIC_CLOCK = 1 << 2,
    KLANG_CAP_MASTER_LIMITER = 1 << 3,
    KLANG_CAP_MASTER_METER = 1 << 4,
    KLANG_CAP_CLIP_VOICES = 1 << 5,
    KLANG_CAP_PCM_STREAMS = 1 << 6,
    KLANG_CAP_MODAL_SYNTH = 1 << 7,
    KLANG_CAP_CONTINUOUS_SYNTH = 1 << 8,
    KLANG_CAP_SPATIAL = 1 << 9,
    KLANG_CAP_ACOUSTICS = 1 << 10,
    KLANG_CAP_MIXER_GRAPH = 1 << 11,
    KLANG_CAP_DSP_RACK = 1 << 12,
    KLANG_CAP_SNAPSHOTS = 1 << 13,
    KLANG_CAP_MUSIC_TRACKS = 1 << 14,
    KLANG_CAP_VOICE_ENVELOPES = 1 << 15
};

enum {
    KLANG_BUS_MASTER = 0,
    KLANG_BUS_MUSIC = 1,
    KLANG_BUS_SFX = 2,
    KLANG_BUS_FOLEY = 3,
    KLANG_BUS_VOICE = 4,
    KLANG_BUS_AMBIENCE = 5,
    KLANG_BUS_REVERB_SEND = 6,
    KLANG_BUS_DELAY_SEND = 7,
    KLANG_BUS_FIRST_CUSTOM = 8,
    KLANG_BUS_NONE = 0x7FFFFFFF
};

/* Optional capability. The config and setter use uint32_t on the wire so
   short-enum builds are compatible and invalid values can be rejected. */
enum { KLANG_CAP_TIERS = 1 << 27 };
enum { KLANG_CAP_CLIP_END_FADE = 1 << 28 };
enum { KLANG_CAP_OUTPUT_RATE = 1 << 29 };
typedef enum KlangCapabilityTier {
    KLANG_TIER_FULL = 0,          /* configured real voice count */
    KLANG_TIER_HANDHELD_LITE = 1, /* half, up to 40 */
    KLANG_TIER_ULTRA_COMPACT = 2  /* 24, direct mix */
} KlangCapabilityTier;

enum { KLANG_ENGINE_FLAG_TEST_TONE = 1 << 0 }; /* 1 kHz, -20 dBFS peak sine into Master */

enum { KLANG_FORMAT_F32 = 1, KLANG_FORMAT_I16 = 2 };

enum {
    KLANG_CLIP_FLAG_BORROW_PCM = 1 << 0, /* caller keeps the PCM alive until KLANG_EVENT_CLIP_RELEASED */
    KLANG_CLIP_FLAG_HQ_2X = 1 << 1,      /* store a 2x prefiltered copy: far lower imaging, 2x memory */
    KLANG_CLIP_FLAG_PITCH_MIPS = 1 << 2  /* octave mips, alias-free above 2x pitch, +87.5 % memory */
};

enum { KLANG_PCM_FLAG_VOICE_CHAT = 1 << 0 }; /* jitter buffer with clock-drift compensation */

enum { KLANG_SOURCE_CLIP = 1, KLANG_SOURCE_MODAL = 2, KLANG_SOURCE_CONTINUOUS = 3, KLANG_SOURCE_PCM_STREAM = 4 };

enum {
    KLANG_VOICE_CMD_PLAY = 1,
    KLANG_VOICE_CMD_STOP = 2,       /* fade_out_ms, at stop_sample */
    KLANG_VOICE_CMD_SET_PARAMS = 3, /* fields selected by param_mask, over ramp_ms */
    KLANG_VOICE_CMD_PAUSE = 4,
    KLANG_VOICE_CMD_RESUME = 5,
    KLANG_VOICE_CMD_SEEK = 6,    /* source_offset_frames */
    KLANG_VOICE_CMD_STOP_BUS = 7 /* every voice routed to bus or below it */
};

enum {
    KLANG_VOICE_FLAG_SPATIAL = 1 << 0,
    KLANG_VOICE_FLAG_EMIT_ENVELOPE = 1 << 1,
    KLANG_VOICE_FLAG_NEVER_VIRTUAL = 1 << 2,
    KLANG_VOICE_FLAG_END_WHEN_INAUDIBLE = 1 << 3,
    KLANG_VOICE_FLAG_CATCH_UP = 1 << 4, /* late start skips into the source to stay in sync */
    KLANG_VOICE_FLAG_HARD_CUT = 1 << 5, /* disables the 1 ms minimum edge fade */
    KLANG_VOICE_FLAG_START_PAUSED = 1 << 6
};

enum {
    KLANG_VOICE_PARAM_GAIN = 1 << 0,
    KLANG_VOICE_PARAM_PITCH = 1 << 1,
    KLANG_VOICE_PARAM_PAN = 1 << 2,
    KLANG_VOICE_PARAM_WIDTH = 1 << 3,
    KLANG_VOICE_PARAM_LOWPASS = 1 << 4,
    KLANG_VOICE_PARAM_HIGHPASS = 1 << 5,
    KLANG_VOICE_PARAM_REVERB_SEND = 1 << 6,
    KLANG_VOICE_PARAM_DELAY_SEND = 1 << 7,
    KLANG_VOICE_PARAM_PRIORITY = 1 << 8,
    KLANG_VOICE_PARAM_BUS = 1 << 9,
    KLANG_VOICE_PARAM_LOOP_COUNT = 1 << 10
};

enum { KLANG_VOICE_STATE_ENDED = 0, KLANG_VOICE_STATE_PENDING = 1, KLANG_VOICE_STATE_REAL = 2,
       KLANG_VOICE_STATE_VIRTUAL = 3, KLANG_VOICE_STATE_PAUSED = 4 };

enum { KLANG_FADE_EQUAL_POWER = 0, KLANG_FADE_S_CURVE = 1, KLANG_FADE_LINEAR = 2 };

enum { KLANG_QUANTIZE_IMMEDIATE = 0, KLANG_QUANTIZE_NEXT_BEAT = 1, KLANG_QUANTIZE_NEXT_BAR = 2,
       KLANG_QUANTIZE_NEXT_MARKER = 3 };

enum { KLANG_SPATIAL_2D = 0, KLANG_SPATIAL_STEREO_PAN = 1, KLANG_SPATIAL_HRTF = 2 };
enum { KLANG_ROLLOFF_INVERSE_SQUARE = 0, KLANG_ROLLOFF_LOG = 1, KLANG_ROLLOFF_LINEAR = 2,
       KLANG_ROLLOFF_CUSTOM = 3 };
enum { KLANG_LISTENER_HEADPHONES = 0, KLANG_LISTENER_SPEAKERS = 1 };

enum {
    KLANG_MATERIAL_WOOD_SOFT = 0, KLANG_MATERIAL_WOOD_HARD = 1, KLANG_MATERIAL_HOLLOW_PLANK = 2,
    KLANG_MATERIAL_ENAMEL_POT = 3, KLANG_MATERIAL_THIN_TIN = 4, KLANG_MATERIAL_HEAVY_STEEL = 5,
    KLANG_MATERIAL_PLASTIC_HARD = 6, KLANG_MATERIAL_RUBBER = 7, KLANG_MATERIAL_CLAY_SKIN_SLAP = 8,
    KLANG_MATERIAL_CLOTH_WOOL = 9, KLANG_MATERIAL_PLASTER_WALL = 10, KLANG_MATERIAL_STONE_CONCRETE = 11,
    KLANG_MATERIAL_CERAMIC_GLASS = 12, KLANG_MATERIAL_GRASS_FOLIAGE = 13, KLANG_MATERIAL_GRAVEL_DIRT = 14,
    KLANG_MATERIAL_WATER_SURFACE = 15, KLANG_MATERIAL_COUNT = 16
};

enum { KLANG_CONTINUOUS_FRICTION = 0, KLANG_CONTINUOUS_ROPE_CREAK = 1, KLANG_CONTINUOUS_WATER = 2,
       KLANG_CONTINUOUS_WIND = 3, KLANG_CONTINUOUS_AIR_JET = 4, KLANG_CONTINUOUS_GIBBERISH = 5 };

enum { KLANG_BUS_FLAG_MUTE = 1 << 0, KLANG_BUS_FLAG_SOLO = 1 << 1, KLANG_BUS_FLAG_BYPASS_RACK = 1 << 2 };
enum { KLANG_SEND_FLAG_PRE_FADER = 1 << 0 };

enum {
    KLANG_DSP_NONE = 0,
    KLANG_DSP_EQ4 = 1,
    KLANG_DSP_COMPRESSOR = 2,
    KLANG_DSP_GATE = 3,
    KLANG_DSP_DUCKER = 4,
    KLANG_DSP_REVERB = 5,
    KLANG_DSP_DELAY = 6,
    KLANG_DSP_SATURATOR = 7,
    KLANG_DSP_RADIO = 8,
    KLANG_DSP_CHORUS = 9
};

enum { KLANG_DSP_FLAG_BYPASS = 1 << 0, KLANG_DSP_FLAG_FOLLOW_ACOUSTICS = 1 << 1 };

/* EQ4: mode packs four 8-bit band types, band 0 in the low byte. Params are per band. */
enum { KLANG_EQ_BAND_OFF = 0, KLANG_EQ_BAND_LOWPASS = 1, KLANG_EQ_BAND_HIGHPASS = 2, KLANG_EQ_BAND_BANDPASS = 3,
       KLANG_EQ_BAND_PEAK = 4, KLANG_EQ_BAND_LOW_SHELF = 5, KLANG_EQ_BAND_HIGH_SHELF = 6 };
enum { KLANG_EQ_P_FREQ_HZ = 0, KLANG_EQ_P_GAIN_DB = 1, KLANG_EQ_P_Q = 2, KLANG_EQ_P_STRIDE = 4 };

enum { KLANG_COMP_MODE_RMS = 0, KLANG_COMP_MODE_PEAK = 1 };
enum { KLANG_COMP_P_THRESHOLD_DB = 0, KLANG_COMP_P_RATIO = 1, KLANG_COMP_P_KNEE_DB = 2, KLANG_COMP_P_ATTACK_MS = 3,
       KLANG_COMP_P_HOLD_MS = 4, KLANG_COMP_P_RELEASE_MS = 5, KLANG_COMP_P_MAKEUP_DB = 6,
       KLANG_COMP_P_KEY_HPF_HZ = 7, KLANG_COMP_P_RMS_WINDOW_MS = 8 };
enum { KLANG_GATE_P_THRESHOLD_DB = 0, KLANG_GATE_P_HYSTERESIS_DB = 1, KLANG_GATE_P_RANGE_DB = 2,
       KLANG_GATE_P_ATTACK_MS = 3, KLANG_GATE_P_HOLD_MS = 4, KLANG_GATE_P_RELEASE_MS = 5,
       KLANG_GATE_P_KEY_HPF_HZ = 6 };
enum { KLANG_DUCK_P_THRESHOLD_DB = 0, KLANG_DUCK_P_DUCK_DB = 1, KLANG_DUCK_P_ATTACK_MS = 2, KLANG_DUCK_P_HOLD_MS = 3,
       KLANG_DUCK_P_RELEASE_MS = 4, KLANG_DUCK_P_KEY_HPF_HZ = 5 };
enum { KLANG_REVERB_P_RT60_S = 0, KLANG_REVERB_P_PRE_DELAY_MS = 1, KLANG_REVERB_P_ROOM_SIZE = 2,
       KLANG_REVERB_P_HF_RATIO = 3, KLANG_REVERB_P_LOW_CUT_HZ = 4, KLANG_REVERB_P_EARLY_GAIN = 5,
       KLANG_REVERB_P_LATE_GAIN = 6, KLANG_REVERB_P_DIFFUSION = 7, KLANG_REVERB_P_WIDTH = 8,
       KLANG_REVERB_P_MOD_DEPTH = 9 };
enum { KLANG_DELAY_MODE_STEREO = 0, KLANG_DELAY_MODE_PING_PONG = 1, KLANG_DELAY_MODE_TAPE = 2 };
enum { KLANG_DELAY_P_TIME_L_MS = 0, KLANG_DELAY_P_TIME_R_MS = 1, KLANG_DELAY_P_FEEDBACK = 2,
       KLANG_DELAY_P_LOWPASS_HZ = 3, KLANG_DELAY_P_HIGHPASS_HZ = 4, KLANG_DELAY_P_DRIVE_DB = 5,
       KLANG_DELAY_P_WOW_DEPTH_MS = 6, KLANG_DELAY_P_WOW_RATE_HZ = 7, KLANG_DELAY_P_SYNC_BEATS = 8 };
enum { KLANG_SAT_P_DRIVE_DB = 0, KLANG_SAT_P_BIAS = 1, KLANG_SAT_P_OUTPUT_DB = 2, KLANG_SAT_P_TONE_HZ = 3 };
enum { KLANG_RADIO_P_LOW_HZ = 0, KLANG_RADIO_P_HIGH_HZ = 1, KLANG_RADIO_P_BITS = 2, KLANG_RADIO_P_HOLD_RATE_HZ = 3,
       KLANG_RADIO_P_NOISE_DB = 4, KLANG_RADIO_P_DRIVE_DB = 5 };
enum { KLANG_CHORUS_P_RATE_HZ = 0, KLANG_CHORUS_P_DEPTH_MS = 1, KLANG_CHORUS_P_DELAY_MS = 2,
       KLANG_CHORUS_P_FEEDBACK = 3, KLANG_CHORUS_P_PHASE_DEG = 4 };

/* Address of one automatable parameter, used by RTPC batches and snapshots. */
#define KLANG_PARAM(target, bus, slot, index) \
    (((uint32_t)(target) << 24) | ((uint32_t)(bus) << 16) | ((uint32_t)(slot) << 8) | (uint32_t)(index))
enum { KLANG_TARGET_BUS = 1, KLANG_TARGET_DSP = 2, KLANG_TARGET_SEND = 3, KLANG_TARGET_ENGINE = 4 };
enum { KLANG_BUS_P_GAIN = 0, KLANG_BUS_P_WIDTH = 1, KLANG_BUS_P_BALANCE = 2 };
enum { KLANG_DSP_P_WET = 16 }; /* DSP index 0..15 is p[index], 16 is wet */
enum { KLANG_ENGINE_P_MASTER_GAIN = 0, KLANG_ENGINE_P_LIMITER_CEILING_DB = 1, KLANG_ENGINE_P_LIMITER_RELEASE_MS = 2 };

enum {
    KLANG_EVENT_VOICE_STARTED = 1,
    KLANG_EVENT_VOICE_ENDED = 2, /* detail = KLANG_END_* */
    KLANG_EVENT_VOICE_VIRTUALIZED = 3,
    KLANG_EVENT_VOICE_REALIZED = 4,
    KLANG_EVENT_VOICE_LATE_START = 5, /* value = lateness in frames */
    KLANG_EVENT_CLIP_RELEASED = 6,    /* user_data = KlangClipDesc.user_data */
    KLANG_EVENT_MUSIC_SUBDIVISION = 7,
    KLANG_EVENT_MUSIC_BEAT = 8,
    KLANG_EVENT_MUSIC_BAR = 9,
    KLANG_EVENT_MUSIC_MARKER = 10,
    KLANG_EVENT_MUSIC_TRANSITION = 11,
    KLANG_EVENT_PCM_UNDERRUN = 12
};
enum { KLANG_END_FINISHED = 0, KLANG_END_STOPPED = 1, KLANG_END_INAUDIBLE = 2, KLANG_END_REPLACED = 3,
       KLANG_END_SOURCE_DESTROYED = 4 };

/* ---- Structs ------------------------------------------------------------------------------- */

#if defined(__cplusplus) && __cplusplus >= 201103L
#define KLANG_ASSERT_SIZE(T, n) static_assert(sizeof(T) == (n), "klang ABI: " #T)
#elif defined(__STDC_VERSION__) && __STDC_VERSION__ >= 201112L
#define KLANG_ASSERT_SIZE(T, n) _Static_assert(sizeof(T) == (n), "klang ABI: " #T)
#else
#define KLANG_ASSERT_SIZE(T, n) typedef char klang_abi_##T[(sizeof(T) == (n)) ? 1 : -1]
#endif

typedef struct KlangEngineConfig { /* start from klang_engine_config_default() */
    uint32_t struct_size;
    uint32_t abi_version;
    uint32_t sample_rate;        /* 22050..192000, default 48000 */
    uint32_t flags;              /* KLANG_ENGINE_FLAG_* */
    uint32_t max_virtual_voices; /* real..512, default 512 */
    uint32_t max_real_voices;    /* 64..128, default 64 */
    uint32_t max_clips;          /* 1..4096, default 1024 */
    uint32_t max_pcm_streams;    /* 0..64, default 32 */
    uint32_t max_synth_patches;  /* 0..1024, default 128 */
    uint32_t max_music_tracks;   /* 0..64, default 16 */
    uint32_t telemetry_rate_hz;  /* 10..120, default 60 */
    float limiter_ceiling_db;    /* -12..-0.3 dBTP, default -0.3 */
    float limiter_release_ms;    /* 10..1000, default 80 */
    float master_gain;           /* 0..4, default 1 */
    uint64_t random_seed;        /* same seed and same commands give the same output */
    uint32_t tier;               /* v1.2 KlangCapabilityTier, default Full. Older hosts must write 0 */
    uint32_t reserved[7];
} KlangEngineConfig;
KLANG_ASSERT_SIZE(KlangEngineConfig, 96);

typedef struct KlangEngineInfo {
    uint32_t abi_version;
    uint32_t sample_rate;
    uint32_t latency_frames; /* input to output in mix frames, including device conversion */
    uint32_t quantum_frames;
    uint64_t capabilities;
    uint64_t memory_bytes; /* heap owned by the engine, excluding clip PCM */
    uint32_t max_virtual_voices;
    uint32_t max_real_voices;
    uint32_t max_buses;
    uint32_t command_ring_capacity;
    uint32_t telemetry_ring_capacity;
    uint32_t reserved[3];
} KlangEngineInfo;
KLANG_ASSERT_SIZE(KlangEngineInfo, 64);

typedef struct KlangClipDesc {
    uint32_t struct_size;
    uint32_t format;   /* KLANG_FORMAT_* */
    uint32_t channels; /* 1 or 2, interleaved */
    uint32_t flags;    /* KLANG_CLIP_FLAG_* */
    uint32_t sample_rate;
    uint32_t reserved;
    uint64_t frame_count;      /* 1..2^32-1 */
    uint64_t loop_start_frame; /* inclusive */
    uint64_t loop_end_frame;   /* exclusive, 0 = frame_count */
    uint64_t user_data;
} KlangClipDesc;
KLANG_ASSERT_SIZE(KlangClipDesc, 56);

typedef struct KlangPcmStreamDesc {
    uint32_t struct_size;
    uint32_t sample_rate; /* 8000..192000 */
    uint32_t channels;    /* 1 or 2, interleaved */
    uint32_t flags;       /* KLANG_PCM_FLAG_* */
    uint32_t capacity_frames; /* rounded up to a power of two, at most 2^18 */
    float target_latency_ms;  /* prefill before audio starts and after an underrun */
    uint64_t user_data;
} KlangPcmStreamDesc;
KLANG_ASSERT_SIZE(KlangPcmStreamDesc, 32);

typedef struct KlangSynthPatchDesc { /* custom modal body */
    uint32_t struct_size;
    uint32_t mode_count; /* 1..16 */
    uint32_t base_material; /* KLANG_MATERIAL_* */
    uint32_t reserved;
    float freq_hz[16];
    float gain[16];
    float t60_s[16];
    float contact_ms; /* contact time at 1.5 m/s, shorter when hit harder; 0 = from the hardness */
    float noise_gain; /* contact noise on top of that of the base material */
    float reference_mass_kg; /* mass at which freq_hz holds; pitch follows m^(-1/3) */
    float body_gain;
} KlangSynthPatchDesc;
KLANG_ASSERT_SIZE(KlangSynthPatchDesc, 224);

typedef struct KlangVoiceCommand { /* start from klang_voice_command_default() */
    uint32_t kind;  /* KLANG_VOICE_CMD_* */
    uint32_t flags; /* KLANG_VOICE_FLAG_* */
    KlangVoiceId voice; /* PLAY writes the new id here */
    uint64_t source;    /* KlangClipId, KlangSynthId or KlangPcmStreamId, by source_kind */
    uint32_t source_kind; /* KLANG_SOURCE_* */
    KlangBusId bus;
    uint64_t start_sample; /* engine sample clock, 0 = as soon as possible */
    uint64_t stop_sample;  /* 0 = none */
    uint64_t source_offset_frames;
    int32_t loop_count; /* extra passes, -1 = forever */
    uint32_t priority;  /* 0..255, 255 = most important, default 128 */
    float gain;         /* 0..4 */
    float pitch;        /* 0.125..8 */
    float pan;          /* -1..1, 2D voices */
    float width;        /* 0..2, stereo sources */
    float fade_in_ms;
    float fade_out_ms;
    uint32_t fade_curve; /* KLANG_FADE_* */
    float lowpass_hz;    /* >= 20000 = off */
    float highpass_hz;   /* <= 10 = off */
    float reverb_send;   /* 0..4 to KLANG_BUS_REVERB_SEND, post-spatial */
    float delay_send;    /* 0..4 to KLANG_BUS_DELAY_SEND */
    float ramp_ms;       /* SET_PARAMS smoothing, default 10 */
    uint64_t user_data;  /* echoed in events and envelopes */
    uint32_t quantize;   /* KLANG_QUANTIZE_*, snaps start or stop to the music clock */
    uint32_t param_mask; /* KLANG_VOICE_PARAM_* */
} KlangVoiceCommand;
KLANG_ASSERT_SIZE(KlangVoiceCommand, 128);

typedef struct KlangVoiceState {
    uint32_t state; /* KLANG_VOICE_STATE_* */
    uint32_t reserved;
    uint64_t playhead_q32; /* source frames, unsigned Q32.32 */
    float audibility_db;
    float rms;
} KlangVoiceState;
KLANG_ASSERT_SIZE(KlangVoiceState, 24);

typedef struct KlangSpatialParams {
    float position[3];
    float velocity[3]; /* m/s, for Doppler */
    float forward[3];  /* emission axis */
    float min_distance_m;
    float max_distance_m;
    float rolloff_factor;
    uint32_t rolloff; /* KLANG_ROLLOFF_* */
    float doppler_factor;
    float spread_deg;
    float spatial_blend; /* 0 = 2D, 1 = 3D */
    float cone_inner_deg;
    float cone_outer_deg;
    float cone_outer_gain;
    float air_absorption;   /* 0 = off, 1 = physical */
    float source_radius_m;
    uint32_t mode;          /* KLANG_SPATIAL_* */
    uint32_t rolloff_curve; /* index for KLANG_ROLLOFF_CUSTOM */
    uint32_t reserved;
} KlangSpatialParams;
KLANG_ASSERT_SIZE(KlangSpatialParams, 96);

typedef struct KlangListenerParams {
    float position[3];
    float velocity[3];
    float forward[3];
    float up[3];
    float head_radius_m;  /* default 0.0875 */
    uint32_t output_mode; /* KLANG_LISTENER_* */
    uint32_t reserved[2];
} KlangListenerParams;
KLANG_ASSERT_SIZE(KlangListenerParams, 64);

/* One acoustic probe result. Six-element arrays are ordered +X, -X, +Y, -Y, +Z, -Z. */
typedef struct KlangAcousticState {
    float wall_distance_m[6];
    float wall_absorption[6]; /* 0..1 at 1 kHz */
    float room_volume_m3;
    float rt60_s;
    float direct_occlusion;    /* 0 = clear, 1 = blocked */
    float transmission_lpf_hz; /* of what gets through; fades out below an occlusion of 0.25 */
    float tap_delay_ms[6];
    float tap_gain[6];
    float tap_pan[6]; /* -1..1 */
    float early_gain;
    float late_gain;
    float hf_ratio; /* RT60 at 5 kHz / RT60 */
    float pre_delay_ms;
    float blend_ms; /* time to reach this state */
    uint32_t reserved;
} KlangAcousticState;
KLANG_ASSERT_SIZE(KlangAcousticState, 160);

typedef struct KlangModalTrigger {
    uint32_t striker_material;
    uint32_t target_material;
    uint32_t surface_modifier; /* defined by SPEC_02 */
    uint32_t max_modes;        /* 0 = patch default */
    float velocity_mps;
    float mass_kg;
    float hardness;        /* 0..1 */
    float strike_position; /* 0..1 */
    float size_scale;
    float damping_scale;
    float brightness;
    float wetness; /* 0..1 */
    uint64_t strike_sample; /* 0 = as soon as possible */
    float gain;
    uint32_t seed;
} KlangModalTrigger;
KLANG_ASSERT_SIZE(KlangModalTrigger, 64);

typedef struct KlangContinuousSynthParams { /* latest value wins */
    uint32_t model; /* KLANG_CONTINUOUS_* */
    uint32_t body_material;
    uint32_t surface_material;
    uint32_t flags;
    float slide_speed_mps;
    float normal_force_n;
    float roughness; /* 0..1 */
    float tension;   /* 0..1 */
    float flow_rate_lps;
    float splash_litres; /* a change to another positive value is one splash */
    float nozzle_pressure_kpa;
    float turbulence; /* 0..1 */
    float pitch_hz;
    float syllable_rate_hz;
    float formant_shift; /* ratio */
    float breathiness;   /* 0..1 */
    uint32_t phrase;     /* defined by SPEC_02 */
    uint32_t emotion;    /* defined by SPEC_02 */
    float smoothing_ms;
    float gain;
} KlangContinuousSynthParams;
KLANG_ASSERT_SIZE(KlangContinuousSynthParams, 80);

typedef struct KlangBusParams {
    float gain;
    float width;   /* 0 = mono, 1 = unchanged, 2 = wide */
    float balance; /* -1..1 */
    float ramp_ms;
    uint32_t flags; /* KLANG_BUS_FLAG_* */
    uint32_t reserved;
} KlangBusParams;
KLANG_ASSERT_SIZE(KlangBusParams, 24);

typedef struct KlangSendParams {
    float gain; /* 0 removes the send once the ramp ends */
    float ramp_ms;
    uint32_t flags; /* KLANG_SEND_FLAG_* */
    uint32_t reserved;
} KlangSendParams;
KLANG_ASSERT_SIZE(KlangSendParams, 16);

typedef struct KlangDspParams { /* start from klang_dsp_params_default() */
    uint32_t kind; /* KLANG_DSP_* */
    uint32_t flags;
    uint32_t mode;      /* kind-specific */
    KlangBusId key_bus; /* sidechain key, KLANG_BUS_NONE = own input */
    float wet;
    float ramp_ms;
    float p[16]; /* KLANG_<KIND>_P_* */
} KlangDspParams;
KLANG_ASSERT_SIZE(KlangDspParams, 88);

typedef struct KlangParamValue {
    uint32_t param; /* KLANG_PARAM(...) */
    float value;
} KlangParamValue;
KLANG_ASSERT_SIZE(KlangParamValue, 8);

typedef struct KlangSnapshotTransition {
    float weight; /* target weight, 0..1 */
    float duration_ms;
    uint32_t curve;    /* KLANG_FADE_S_CURVE or KLANG_FADE_LINEAR */
    uint32_t quantize; /* KLANG_QUANTIZE_* */
    uint64_t start_sample;
} KlangSnapshotTransition;
KLANG_ASSERT_SIZE(KlangSnapshotTransition, 24);

typedef struct KlangMusicClockDesc {
    double bpm; /* quarter notes per minute, 20..400 */
    uint32_t beats_per_bar; /* 1..32 */
    uint32_t beat_unit;     /* 1, 2, 4, 8 or 16 */
    uint32_t subdivisions;  /* per beat, 1..16 */
    uint32_t flags;         /* must be 0 */
    uint64_t origin_sample; /* bar 0 beat 0, 0 = next rendered frame */
} KlangMusicClockDesc;
KLANG_ASSERT_SIZE(KlangMusicClockDesc, 32);

typedef struct KlangMusicMarker {
    uint64_t frame;
    uint32_t marker_id;
    uint32_t flags;
} KlangMusicMarker;
KLANG_ASSERT_SIZE(KlangMusicMarker, 16);

typedef struct KlangMusicTrackDesc {
    uint32_t struct_size;
    uint32_t stem_count;   /* 1..8, stems share length and sample rate */
    uint32_t marker_count; /* 0..256 */
    KlangBusId bus;
    double bpm;
    uint32_t beats_per_bar;
    uint32_t beat_unit;
    uint32_t subdivisions;
    uint32_t reserved;
    uint64_t first_downbeat_frame;
    uint64_t loop_start_frame;
    uint64_t loop_end_frame; /* 0 = no loop */
    KlangClipId stems[8];
    float stem_gain[8];
    uint64_t user_data;
} KlangMusicTrackDesc;
KLANG_ASSERT_SIZE(KlangMusicTrackDesc, 168);

typedef struct KlangMusicTransition {
    KlangMusicTrackId track; /* 0 = stop the music */
    uint32_t quantize;
    uint32_t fade_curve;
    float fade_in_ms;
    float fade_out_ms;
    KlangClipId stinger; /* 0 = none; starts at the transition point */
    float stinger_gain;
    uint32_t sync_position; /* 1 = enter at the same bar and beat, 0 = at entry_marker */
    uint32_t exit_marker;   /* for NEXT_MARKER, 0 = any */
    uint32_t entry_marker;  /* 0 = track start */
} KlangMusicTransition;
KLANG_ASSERT_SIZE(KlangMusicTransition, 48);

typedef struct KlangMusicPosition {
    KlangMusicTrackId track;
    uint64_t sample_time; /* all fields describe this instant */
    uint64_t next_beat_sample;
    uint64_t next_bar_sample;
    double bpm;
    uint32_t bar;
    uint32_t beat;
    uint32_t subdivision;
    uint32_t running;
    float beat_phase; /* 0..1 */
    uint32_t reserved;
} KlangMusicPosition;
KLANG_ASSERT_SIZE(KlangMusicPosition, 64);

typedef struct KlangEvent {
    uint32_t kind; /* KLANG_EVENT_* */
    uint32_t detail;
    uint64_t sample_time;
    KlangVoiceId voice;
    uint64_t user_data;
    KlangMusicTrackId track;
    uint32_t bar;
    uint32_t beat;
    uint32_t subdivision;
    uint32_t marker_id;
    float value;
    uint32_t reserved;
} KlangEvent;
KLANG_ASSERT_SIZE(KlangEvent, 64);

typedef struct KlangMeterFrame { /* -144 dB / LUFS means silence */
    uint64_t sample_time;
    KlangBusId bus;
    uint32_t reserved;
    float rms_l; /* linear */
    float rms_r;
    float peak_l;
    float peak_r;
    float true_peak_l;
    float true_peak_r;
    float lufs_momentary;
    float lufs_short_term;
    float lufs_integrated;
    float gain_reduction_db; /* >= 0 */
    float reserved_f[2];
} KlangMeterFrame;
KLANG_ASSERT_SIZE(KlangMeterFrame, 64);

typedef struct KlangVoiceEnvelope {
    KlangVoiceId voice;
    uint64_t sample_time;
    uint64_t user_data;
    float rms;
    float peak;
    float pitch_hz; /* 0 = unvoiced */
    float pitch_confidence;
    uint32_t speaking; /* voice-activity gate open */
    uint32_t reserved;
} KlangVoiceEnvelope;
KLANG_ASSERT_SIZE(KlangVoiceEnvelope, 48);

typedef struct KlangTelemetrySnapshot {
    uint64_t sample_clock;
    uint64_t render_calls;
    uint64_t sanitized_samples; /* NaN or Inf replaced by silence; must stay 0 */
    uint64_t voices_stolen;
    uint64_t commands_processed;
    uint64_t commands_rejected;
    uint64_t telemetry_dropped;
    uint64_t pcm_underruns;
    uint32_t real_voices;
    uint32_t virtual_voices;
    uint32_t active_pcm_streams;
    uint32_t active_buses;
    uint32_t command_ring_high_water;
    uint32_t telemetry_ring_high_water;
    uint32_t last_render_frames;
    uint32_t reserved;
    float cpu_us_last;
    float cpu_us_average;
    float cpu_us_peak;
    float cpu_load; /* render time / block duration */
    float lufs_momentary;
    float lufs_short_term;
    float lufs_integrated;
    float true_peak_db; /* highest since creation */
    float limiter_reduction_db;
    float reserved_f[3];
} KlangTelemetrySnapshot;
KLANG_ASSERT_SIZE(KlangTelemetrySnapshot, 144);

/* ---- v1.1 handles and constants --------------------------------------------------------------- */

typedef uint64_t KlangInstanceId; /* 0 is never valid; uses bits 0..47 only */

/* user_data of a voice that belongs to an instance; layer 0..31 */
#define KLANG_INSTANCE_VOICE(instance, layer) ((uint64_t)(instance) | ((uint64_t)(layer) << 56))
/* Source of a modulation route */
#define KLANG_MOD_SOURCE(kind, index) (((uint32_t)(kind) << 24) | (uint32_t)(index))

enum {
    KLANG_MAX_REAL_VOICES_1_1 = 256, /* accepted when KlangEngineConfig.abi_version has minor >= 1 */
    KLANG_MAX_SOUNDFIELD_ORDER = 2,
    KLANG_MAX_SOUNDFIELD_CHANNELS = 9,
    KLANG_MAX_HRTF_TAPS = 256,
    KLANG_MAX_EVENTS = 4096,
    KLANG_MAX_INSTANCES = 1024,
    KLANG_MAX_LAYERS = 32,
    KLANG_MAX_ROUTES = 32, /* per event */
    KLANG_MAX_RTPCS = 256,
    KLANG_MAX_INSTANCE_RTPCS = 16, /* distinct instance RTPCs one event may use */
    KLANG_MAX_MODULATORS = 256,
    KLANG_MAX_INSTANCE_MODULATORS = 8, /* distinct modulators one event may use */
    KLANG_MAX_CURVES = 256,
    KLANG_CURVE_POINTS = 64,
    KLANG_CURVE_LINEAR = 0x7FFFFFFF, /* no curve: use the source value itself */
    KLANG_MAX_POLYPHONY_GROUPS = 64, /* ids 1..63, 0 = none */
    KLANG_MAX_STREAMS = 32,
    KLANG_MAX_PORTALS = 256,
    KLANG_MAX_ROOMS = 128, /* ids 1..127, 0 = outdoors */
    KLANG_MAX_PATH_PORTALS = 4,
    KLANG_MAX_VOICE_PATHS = 2
};

enum {
    KLANG_CAP_SOUNDFIELD = 1 << 16,
    KLANG_CAP_HRTF_TABLE = 1 << 17,
    KLANG_CAP_EVENT_INSTANCES = 1 << 18,
    KLANG_CAP_HDR = 1 << 19,
    KLANG_CAP_ENCODED_CLIPS = 1 << 20, /* ADPCM and the streaming worker */
    KLANG_CAP_CODEC_VORBIS = 1 << 21,
    KLANG_CAP_CODEC_OPUS = 1 << 22,
    KLANG_CAP_MODULATION = 1 << 23,
    KLANG_CAP_PORTALS = 1 << 24,
    KLANG_CAP_SIMD_BATCH = 1 << 25,
    KLANG_CAP_LIVE_TELEMETRY = 1 << 26
};

/* With CLIP_END_FADE, fade_out_ms tapers a one-shot as it approaches its natural
 * end. The authored span follows the source cursor through pitch changes and pauses. */
enum { KLANG_VOICE_FLAG_FADE_AT_END = 1 << 8 };
enum { KLANG_VOICE_FLAG_INSTANCE = 1 << 7 }; /* user_data is KLANG_INSTANCE_VOICE(...) */
enum { KLANG_SPATIAL_SOUNDFIELD = 3, KLANG_SPATIAL_HRTF_DIRECT = 4 };

enum { KLANG_DECODE_MAGLS = 0, KLANG_DECODE_DUAL_BAND = 1 };
enum { KLANG_HRTF_FLAG_SYMMETRIC = 1 << 0 }; /* one FIR per channel, right ear mirrored */

enum { KLANG_STEAL_REJECT = 0, KLANG_STEAL_OLDEST = 1, KLANG_STEAL_QUIETEST = 2, KLANG_STEAL_FURTHEST = 3 };
enum { KLANG_SCOPE_GLOBAL = 0, KLANG_SCOPE_EMITTER = 1 };
enum { KLANG_RULE_FLAG_CULL_LOOPS = 1 << 0, KLANG_RULE_FLAG_KEEP_OPEN = 1 << 1 };
enum { KLANG_ADMIT_OK = 0, KLANG_ADMIT_STOLE = 1, KLANG_ADMIT_CULLED_DISTANCE = 2, KLANG_ADMIT_CULLED_AUDIBILITY = 3,
       KLANG_ADMIT_COOLDOWN = 4, KLANG_ADMIT_POLYPHONY = 5, KLANG_ADMIT_GROUP = 6, KLANG_ADMIT_CAPACITY = 7 };
enum { KLANG_INSTANCE_FLAG_LOOP = 1 << 0 };
enum { KLANG_HDR_FLAG_ENABLE = 1 << 0 };

enum { KLANG_MOD_SOURCE_CONSTANT = 0, KLANG_MOD_SOURCE_RTPC = 1, KLANG_MOD_SOURCE_MODULATOR = 2,
       KLANG_MOD_SOURCE_BUILTIN = 3 };
enum { KLANG_BUILTIN_DISTANCE_M = 0, KLANG_BUILTIN_AZIMUTH_DEG = 1, KLANG_BUILTIN_ELEVATION_DEG = 2,
       KLANG_BUILTIN_SPEED_MPS = 3, KLANG_BUILTIN_OCCLUSION = 4, KLANG_BUILTIN_AGE_S = 5 };
enum { KLANG_MOD_GAIN_DB = 1, KLANG_MOD_PITCH_SEMITONES = 2, KLANG_MOD_LOWPASS_OCTAVES = 3,
       KLANG_MOD_HIGHPASS_OCTAVES = 4, KLANG_MOD_PAN = 5, KLANG_MOD_WIDTH = 6, KLANG_MOD_REVERB_SEND_DB = 7,
       KLANG_MOD_DELAY_SEND_DB = 8, KLANG_MOD_SPREAD_DEG = 9, KLANG_MOD_HDR_LEVEL_DB = 10,
       KLANG_MOD_WEIGHT = 11 }; /* linear, multiplies; every other target adds */
enum { KLANG_RTPC_FLAG_INSTANCE = 1 << 0 }; /* one value per instance; otherwise one value per engine */
enum { KLANG_MODULATOR_LFO = 1, KLANG_MODULATOR_RANDOM = 2, KLANG_MODULATOR_ENVELOPE = 3 };
enum { KLANG_LFO_SINE = 0, KLANG_LFO_TRIANGLE = 1, KLANG_LFO_SQUARE = 2, KLANG_LFO_SAW = 3,
       KLANG_LFO_SAMPLE_HOLD = 4, KLANG_LFO_SMOOTH_RANDOM = 5 };
enum { KLANG_MODULATOR_FLAG_FREE_RUN = 1 << 0,    /* phase from the sample clock, not from the start */
       KLANG_MODULATOR_FLAG_AUDIO_RATE = 1 << 1 }; /* sine or triangle, KLANG_MOD_GAIN_DB routes only */

enum { KLANG_STORAGE_PCM_RAM = 0, KLANG_STORAGE_ADPCM_RAM = 1, KLANG_STORAGE_VORBIS_STREAM = 2,
       KLANG_STORAGE_OPUS_STREAM = 3 };
enum { KLANG_ENCODED_FLAG_BORROW = 1 << 0 }; /* keep the bytes alive until KLANG_EVENT_CLIP_RELEASED */

enum { KLANG_PATH_DIRECT = 0, KLANG_PATH_PORTAL = 1, KLANG_PATH_TRANSMISSION = 2 };
enum { KLANG_LIVE_FLAG_VOICES = 1 << 0, KLANG_LIVE_FLAG_STAGES = 1 << 1, KLANG_LIVE_FLAG_PATHS = 1 << 2 };

/* KLANG_PARAM(KLANG_TARGET_RTPC, 0, 0, rtpc) and KLANG_PARAM(KLANG_TARGET_HDR, 0, 0, KLANG_HDR_P_*) */
enum { KLANG_TARGET_RTPC = 5, KLANG_TARGET_HDR = 6 };
enum { KLANG_HDR_P_WINDOW_TOP_DB = 0, KLANG_HDR_P_WINDOW_SIZE_DB = 1, KLANG_HDR_P_STRENGTH = 2 };

enum {
    KLANG_EVENT_INSTANCE_ENDED = 13, /* detail = KLANG_END_*, user_data = KlangInstanceDesc.user_data */
    KLANG_EVENT_CLIP_READY = 14,     /* detail = 0, or the negated KlangStatus; user_data of the clip */
    KLANG_EVENT_STREAM_UNDERRUN = 15 /* value = missing frames */
};
enum { KLANG_END_STOLEN = 5 };

/* ---- v1.1 structs ------------------------------------------------------------------------------ */

typedef struct KlangSoundfieldConfig { /* start from klang_soundfield_config_default() */
    uint32_t struct_size;
    uint32_t order;            /* 0 = off (as v1.0), 1 or 2; default 2 */
    uint32_t decode_mode;      /* KLANG_DECODE_*, for the built-in table */
    uint32_t taps;             /* 64, 128 or 256 at 48 kHz, scaled with the sample rate; default 128 */
    uint32_t direct_voices;    /* 0..32 loudest voices keep their own HRTF; default 8 */
    uint32_t reflection_order; /* 0 = stereo taps as v1.0, 1 = 3D taps; default 1 */
    uint32_t reflection_voices; /* 0..256 loudest voices with early reflections; default 64 */
    uint32_t reserved;
} KlangSoundfieldConfig;
KLANG_ASSERT_SIZE(KlangSoundfieldConfig, 32);

typedef struct KlangHrtfTableDesc { /* floats: ear, then ACN channel, then tap */
    uint32_t struct_size;
    uint32_t sample_rate; /* must equal the engine's */
    uint32_t order;       /* must equal the soundfield's */
    uint32_t taps;        /* 16..256, multiple of 16 */
    uint32_t flags;       /* KLANG_HRTF_FLAG_* */
    float latency_frames; /* common delay baked into the filters */
    float head_radius_m;  /* fitted radius, used by the direct voices */
    uint32_t reserved;
} KlangHrtfTableDesc;
KLANG_ASSERT_SIZE(KlangHrtfTableDesc, 32);

typedef struct KlangHdrConfig { /* start from klang_hdr_config_default() */
    uint32_t struct_size;
    uint32_t flags;    /* KLANG_HDR_FLAG_* */
    uint32_t bus_mask; /* bit n = bus n takes part; default SFX, Foley, Ambience */
    uint32_t reserved;
    float window_top_db;  /* -60..0, where the loudest voice lands; default -14 */
    float window_size_db; /* 12..96, default 40 */
    float max_top_db;     /* window_top_db..60, default 24 */
    float strength;       /* 0..1, default 1 */
    float attack_ms;      /* 90 % rise, 1..200, default 10 */
    float hold_ms;        /* 0..2000, default 100 */
    float release_db_per_s; /* 1..200, default 20 */
    float knee_db;        /* 1..24, default 6 */
} KlangHdrConfig;
KLANG_ASSERT_SIZE(KlangHdrConfig, 48);

typedef struct KlangEventRules { /* start from klang_event_rules_default() */
    uint32_t struct_size;
    uint32_t flags;          /* KLANG_RULE_FLAG_* */
    uint32_t max_polyphony;  /* 1..1024, 0 = no limit; default 0 */
    uint32_t steal_policy;   /* KLANG_STEAL_*, default QUIETEST */
    uint32_t scope;          /* KLANG_SCOPE_*, for polyphony and cooldown */
    uint32_t group;          /* polyphony group, 0 = none */
    uint32_t priority;       /* 0..255, added to KlangVoiceCommand.priority - 128 */
    float cooldown_ms;       /* 0..60000 */
    float audibility_cull_db; /* one-shots predicted below this are not started; <= -144 = off */
    float max_distance_m;    /* 0 = off */
    float content_rms_db;    /* level of sources without an RMS table, default -20 */
    float hdr_level_db;      /* -40..60, default 0 */
    float steal_fade_ms;     /* 1..100, default 5 */
    uint32_t reserved[3];
} KlangEventRules;
KLANG_ASSERT_SIZE(KlangEventRules, 64);

typedef struct KlangInstanceDesc {
    uint32_t struct_size;
    uint32_t event;       /* 0..KLANG_MAX_EVENTS-1 */
    uint64_t emitter;     /* key for KLANG_SCOPE_EMITTER, opaque */
    uint64_t user_data;   /* echoed in events of the instance and its voices */
    uint64_t source;      /* loudest source, for the level prediction; 0 = content_rms_db */
    uint32_t source_kind; /* KLANG_SOURCE_* */
    KlangBusId bus;
    float gain;           /* predicted linear gain of the loudest layer */
    float occlusion;      /* 0..1, last known */
    uint32_t flags;       /* KLANG_INSTANCE_FLAG_* */
    uint32_t room;        /* 0 = outdoors or unknown */
    uint32_t seed;        /* for its random modulators, 0 = from the engine seed */
    uint32_t reserved;
} KlangInstanceDesc;
KLANG_ASSERT_SIZE(KlangInstanceDesc, 64);

typedef struct KlangAdmission {
    uint32_t result;  /* KLANG_ADMIT_* */
    uint32_t live;    /* instances of the event in its scope, after this call */
    KlangInstanceId stolen; /* 0 = none */
    float audibility_db;
    float cooldown_left_ms;
    uint32_t reserved[2];
} KlangAdmission;
KLANG_ASSERT_SIZE(KlangAdmission, 32);

typedef struct KlangModRoute { /* target += scale * curve(source) + offset */
    uint32_t source;     /* KLANG_MOD_SOURCE(...) */
    uint32_t target;     /* KLANG_MOD_* */
    uint32_t layer_mask; /* bit n = layer n */
    uint32_t curve;      /* curve id or KLANG_CURVE_LINEAR */
    float curve_min;     /* source value at the first and last curve point */
    float curve_max;
    float scale;
    float offset;
} KlangModRoute;
KLANG_ASSERT_SIZE(KlangModRoute, 32);

typedef struct KlangRtpcDesc {
    uint32_t struct_size;
    uint32_t flags; /* KLANG_RTPC_FLAG_* */
    float min_value;
    float max_value;
    float default_value;
    float seek_up_per_s;   /* units per second, 0 = jump */
    float seek_down_per_s;
    uint32_t reserved;
} KlangRtpcDesc;
KLANG_ASSERT_SIZE(KlangRtpcDesc, 32);

typedef struct KlangModulatorDesc { /* start from klang_modulator_desc_default() */
    uint32_t struct_size;
    uint32_t kind;     /* KLANG_MODULATOR_* */
    uint32_t waveform; /* KLANG_LFO_* */
    uint32_t flags;    /* KLANG_MODULATOR_FLAG_* */
    float rate_hz;     /* 0.001..20, up to 200 with AUDIO_RATE */
    float depth;       /* output is depth * [-1, 1], envelope depth * [0, 1] */
    float phase;       /* 0..1 */
    float pulse_width; /* 0.01..0.99, square */
    float delay_ms;
    float attack_ms; /* LFO: fade-in */
    float hold_ms;
    float decay_ms;
    float sustain; /* 0..1 */
    float release_ms;
    uint32_t seed;
    uint32_t reserved;
} KlangModulatorDesc;
KLANG_ASSERT_SIZE(KlangModulatorDesc, 64);

typedef struct KlangStreamingConfig { /* start from klang_streaming_config_default() */
    uint32_t struct_size;
    uint32_t flags;         /* must be 0 */
    uint32_t max_streams;   /* 0..32 playing at once, default 16 */
    uint32_t ring_frames;   /* power of two, 2^13..2^18, default 2^14 */
    uint32_t refill_frames; /* 256..ring/4, default 4096 */
    float head_ms;          /* 50..1000 decoded start kept in memory, default 200 */
    uint32_t reserved[2];
} KlangStreamingConfig;
KLANG_ASSERT_SIZE(KlangStreamingConfig, 32);

typedef struct KlangEncodedClipDesc {
    uint32_t struct_size;
    uint32_t storage;     /* KLANG_STORAGE_*, not PCM_RAM: that is klang_clip_create */
    uint32_t flags;       /* KLANG_ENCODED_FLAG_* */
    uint32_t channels;    /* 1 or 2 */
    uint32_t sample_rate; /* 48000 for Opus */
    float rms_db;         /* average level, for voice scoring */
    uint64_t frame_count;      /* exact; codec delay and padding excluded */
    uint64_t loop_start_frame; /* inclusive */
    uint64_t loop_end_frame;   /* exclusive, 0 = frame_count */
    uint64_t user_data;
    uint32_t reserved[2];
} KlangEncodedClipDesc;
KLANG_ASSERT_SIZE(KlangEncodedClipDesc, 64);

typedef struct KlangPortalDesc {
    uint32_t id; /* 1..KLANG_MAX_PORTALS */
    uint32_t room_a;
    uint32_t room_b;
    uint32_t flags; /* must be 0 */
    float center[3];
    float right[3]; /* unit, along the width */
    float up[3];    /* unit, along the height */
    float half_width_m; /* 0 removes the portal */
    float half_height_m;
    float openness; /* 0..1 */
    float loss_db[3]; /* transmission loss when closed, at 125 Hz, 1 kHz and 8 kHz */
    uint32_t reserved;
} KlangPortalDesc;
KLANG_ASSERT_SIZE(KlangPortalDesc, 80);

typedef struct KlangPathInfo {
    uint32_t kind; /* KLANG_PATH_* */
    uint32_t portal_count;
    uint32_t portals[4]; /* listener first */
    float points[12];    /* crossing point in each portal */
    float apparent_position[3];
    float length_m;
    float bend_deg; /* sum of the turning angles */
    float loss_db[3]; /* at 125 Hz, 1 kHz and 8 kHz */
} KlangPathInfo;
KLANG_ASSERT_SIZE(KlangPathInfo, 104);

typedef struct KlangEngineStats {
    uint32_t struct_size;
    uint32_t instances_live;
    uint64_t instances_started;
    uint64_t instances_culled;
    uint64_t instances_cooldown;
    uint64_t instances_rejected; /* polyphony, group or capacity */
    uint64_t instances_stolen;
    uint64_t stream_underruns;
    uint64_t stream_bytes_read;
    uint64_t media_bytes; /* clips, heads and rings */
    uint32_t streams_active;
    uint32_t direct_voices;
    uint32_t soundfield_voices;
    uint32_t soundfield_decodes; /* per block */
    float stream_fill_min; /* emptiest active ring, 0..1 */
    float hdr_window_top_db;
    float stage_us[8]; /* sources, filters, spatial, reflections, decode, buses, master, control */
    uint32_t portal_paths;
    uint32_t reserved;
} KlangEngineStats;
KLANG_ASSERT_SIZE(KlangEngineStats, 136);

typedef struct KlangVoiceRecord {
    KlangVoiceId voice;
    uint64_t user_data; /* of the instance when the voice has one */
    uint64_t source;
    uint32_t state; /* KLANG_VOICE_STATE_* */
    uint32_t source_kind;
    KlangBusId bus;
    uint32_t spatial; /* KLANG_SPATIAL_* actually used */
    float position[3];
    float distance_m;
    float audibility_db; /* before HDR */
    float hdr_gain_db;
    float score;
    float age_s;
} KlangVoiceRecord;
KLANG_ASSERT_SIZE(KlangVoiceRecord, 72);

/* ---- Library ------------------------------------------------------------------------------- */

KLANG_API uint32_t klang_abi_version(void);
KLANG_API uint64_t klang_capabilities(void);
/* Static, null-terminated ASCII. */
KLANG_API const char* klang_status_message(int32_t status);
/* sizeof the struct at `index` in header order, 0 past the end. Bindings compare this at start-up. */
KLANG_API uint32_t klang_struct_size(uint32_t index);
/* Destroys every engine. Unity calls it before a domain reload. [control] */
KLANG_API void klang_shutdown(void);

/* ---- Engine -------------------------------------------------------------------------------- */

KLANG_API KlangStatus klang_engine_config_default(KlangEngineConfig* out_config);
KLANG_API KlangStatus klang_engine_create(const KlangEngineConfig* config, KlangEngineHandle* out_engine);
/* Waits for a render in progress, then frees. Later calls with the handle return INVALID_ENGINE. */
KLANG_API KlangStatus klang_engine_destroy(KlangEngineHandle engine);
KLANG_API KlangStatus klang_engine_get_info(KlangEngineHandle engine, KlangEngineInfo* out_info);
/* [audio] Overwrites frames * channels samples. Invalid shapes leave output untouched.
 * With a valid, aligned output buffer an invalid or busy engine produces silence.
 * Output is identical however a span is split into calls. Works in real time and offline. */
KLANG_API KlangStatus klang_engine_render_interleaved_f32(KlangEngineHandle engine, float* out, uint32_t frames, uint32_t channels);
/* Once per frame: drains telemetry and frees retired memory. */
KLANG_API KlangStatus klang_engine_update(KlangEngineHandle engine);
/* Next frame to be rendered. */
KLANG_API KlangStatus klang_engine_get_sample_clock(KlangEngineHandle engine, uint64_t* out_sample);
/* KLANG_CAP_OUTPUT_RATE. Control thread only, after detaching the output.
 * Convert render output to 8..192 kHz. Clock, latency and scheduled events stay
 * in engine samples. Pass the engine rate to remove conversion. */
KLANG_API KlangStatus klang_engine_set_output_rate(KlangEngineHandle engine, uint32_t sample_rate);
/* Control thread. Queues an in-place transition at the next render boundary.
   The sample clock, handles and allocated max_real_voices remain unchanged.
   VOICE_LIMIT leaves the current tier intact if too many voices are pinned. */
KLANG_API KlangStatus klang_engine_set_tier(KlangEngineHandle engine, uint32_t tier);
KLANG_API KlangStatus klang_engine_stop_all(KlangEngineHandle engine, float fade_ms);

/* ---- Assets and streams -------------------------------------------------------------------- */

/* pcm must cover frame_count * channels initialized samples in one allocation, disjoint
 * from out_clip. Borrowed PCM must be aligned and immutable until CLIP_RELEASED.
 * Borrowed floats must be finite, zero or normal, with absolute value <= 1000. */
KLANG_API KlangStatus klang_clip_create(KlangEngineHandle engine, const KlangClipDesc* desc, const void* pcm, KlangClipId* out_clip);
KLANG_API KlangStatus klang_clip_destroy(KlangEngineHandle engine, KlangClipId clip);
KLANG_API KlangStatus klang_synth_patch_create(KlangEngineHandle engine, const KlangSynthPatchDesc* desc, KlangSynthId* out_patch);
KLANG_API KlangStatus klang_synth_patch_destroy(KlangEngineHandle engine, KlangSynthId patch);
KLANG_API KlangStatus klang_pcm_stream_create(KlangEngineHandle engine, const KlangPcmStreamDesc* desc, KlangPcmStreamId* out_stream);
/* [feeder] Wait-free. Writes what fits and reports it. */
KLANG_API KlangStatus klang_pcm_stream_write_f32(KlangEngineHandle engine, KlangPcmStreamId stream, const float* pcm, uint32_t frames, uint32_t* out_written);
/* [feeder] No more data: the voice ends after the buffered audio. */
KLANG_API KlangStatus klang_pcm_stream_end(KlangEngineHandle engine, KlangPcmStreamId stream);
KLANG_API KlangStatus klang_pcm_stream_destroy(KlangEngineHandle engine, KlangPcmStreamId stream);

/* ---- Voices -------------------------------------------------------------------------------- */

KLANG_API KlangStatus klang_voice_command_default(KlangVoiceCommand* out_command);
KLANG_API KlangStatus klang_spatial_params_default(KlangSpatialParams* out_params);
/* Plays a clip or PCM stream. spatial may be NULL. */
KLANG_API KlangStatus klang_voice_play(KlangEngineHandle engine, const KlangVoiceCommand* command, const KlangSpatialParams* spatial, KlangVoiceId* out_voice);
KLANG_API KlangStatus klang_voice_play_modal(KlangEngineHandle engine, const KlangVoiceCommand* command, const KlangSpatialParams* spatial, const KlangModalTrigger* trigger, KlangVoiceId* out_voice);
KLANG_API KlangStatus klang_voice_play_continuous(KlangEngineHandle engine, const KlangVoiceCommand* command, const KlangSpatialParams* spatial, const KlangContinuousSynthParams* params, KlangVoiceId* out_voice);
/* Strikes a ringing modal voice again; the body keeps its energy. */
KLANG_API KlangStatus klang_voice_strike_modal(KlangEngineHandle engine, KlangVoiceId voice, const KlangModalTrigger* trigger);
KLANG_API KlangStatus klang_voice_set_continuous(KlangEngineHandle engine, KlangVoiceId voice, const KlangContinuousSynthParams* params);
/* One call per frame for all moving emitters. Stale ids are skipped. */
KLANG_API KlangStatus klang_voice_set_spatial(KlangEngineHandle engine, const KlangVoiceId* voices, const KlangSpatialParams* params, uint32_t count);
/* Commands are applied in order at one block boundary. Stops at the first refusal. */
KLANG_API KlangStatus klang_voice_submit(KlangEngineHandle engine, KlangVoiceCommand* commands, uint32_t count, uint32_t* out_accepted);
KLANG_API KlangStatus klang_voice_get_state(KlangEngineHandle engine, KlangVoiceId voice, KlangVoiceState* out_state);

/* ---- Listener and acoustics ---------------------------------------------------------------- */

KLANG_API KlangStatus klang_engine_set_listener(KlangEngineHandle engine, const KlangListenerParams* listener);
/* voice 0 = the listener's room: reverb, plus the default for voices without their own state. */
KLANG_API KlangStatus klang_engine_set_acoustic_state(KlangEngineHandle engine, KlangVoiceId voice, const KlangAcousticState* state);
/* KLANG_ROLLOFF_CURVE_POINTS gains, evenly spaced from min to max distance. */
KLANG_API KlangStatus klang_engine_set_rolloff_curve(KlangEngineHandle engine, uint32_t curve, const float* gains, uint32_t count);

/* ---- Mixer --------------------------------------------------------------------------------- */

/* Creates the bus if needed. Rejects cycles, including cycles through sends and sidechain keys. */
KLANG_API KlangStatus klang_bus_set_parent(KlangEngineHandle engine, KlangBusId bus, KlangBusId parent);
KLANG_API KlangStatus klang_bus_set_params(KlangEngineHandle engine, KlangBusId bus, const KlangBusParams* params);
KLANG_API KlangStatus klang_bus_set_send(KlangEngineHandle engine, KlangBusId source, KlangBusId destination, const KlangSendParams* params);
KLANG_API KlangStatus klang_dsp_params_default(uint32_t kind, KlangDspParams* out_params);
KLANG_API KlangStatus klang_bus_set_dsp(KlangEngineHandle engine, KlangBusId bus, uint32_t slot, const KlangDspParams* params);
/* RTPC batch. */
KLANG_API KlangStatus klang_engine_set_params(KlangEngineHandle engine, const KlangParamValue* values, uint32_t count, float ramp_ms);
KLANG_API KlangStatus klang_snapshot_define(KlangEngineHandle engine, uint32_t snapshot, const KlangParamValue* values, uint32_t count);
KLANG_API KlangStatus klang_snapshot_apply(KlangEngineHandle engine, uint32_t snapshot, const KlangSnapshotTransition* transition);

/* ---- Music --------------------------------------------------------------------------------- */

/* Free-running clock without a track. NULL stops it. */
KLANG_API KlangStatus klang_music_set_clock(KlangEngineHandle engine, const KlangMusicClockDesc* desc);
/* markers must be sorted by frame. */
KLANG_API KlangStatus klang_music_track_create(KlangEngineHandle engine, const KlangMusicTrackDesc* desc, const KlangMusicMarker* markers, KlangMusicTrackId* out_track);
KLANG_API KlangStatus klang_music_track_destroy(KlangEngineHandle engine, KlangMusicTrackId track);
KLANG_API KlangStatus klang_music_transition(KlangEngineHandle engine, const KlangMusicTransition* transition);
KLANG_API KlangStatus klang_music_set_stem_gain(KlangEngineHandle engine, KlangMusicTrackId track, uint32_t stem, float gain, float ramp_ms, uint32_t quantize);
KLANG_API KlangStatus klang_music_get_position(KlangEngineHandle engine, KlangMusicPosition* out_position);

/* ---- Telemetry (filled by klang_engine_update) ---------------------------------------------- */

KLANG_API KlangStatus klang_engine_get_telemetry(KlangEngineHandle engine, KlangTelemetrySnapshot* out_snapshot);
KLANG_API KlangStatus klang_engine_poll_events(KlangEngineHandle engine, KlangEvent* out_events, uint32_t capacity, uint32_t* out_count);
/* Latest frame of each active bus. */
KLANG_API KlangStatus klang_engine_read_meters(KlangEngineHandle engine, KlangMeterFrame* out_frames, uint32_t capacity, uint32_t* out_count);
/* Latest envelope of each voice played with KLANG_VOICE_FLAG_EMIT_ENVELOPE. */
KLANG_API KlangStatus klang_engine_read_voice_envelopes(KlangEngineHandle engine, KlangVoiceEnvelope* out_envelopes, uint32_t capacity, uint32_t* out_count);

/* ---- v1.1 functions ------------------------------------------------------------------------- */

/* Soundfield */
KLANG_API KlangStatus klang_soundfield_config_default(KlangSoundfieldConfig* out_config);
KLANG_API KlangStatus klang_engine_set_soundfield(KlangEngineHandle engine, const KlangSoundfieldConfig* config);
/* NULL desc returns to the built-in head. count = ears * channels * taps. */
KLANG_API KlangStatus klang_engine_set_hrtf_table(KlangEngineHandle engine, const KlangHrtfTableDesc* desc, const float* coefficients, uint32_t count);

/* Admission and HDR */
KLANG_API KlangStatus klang_hdr_config_default(KlangHdrConfig* out_config);
KLANG_API KlangStatus klang_engine_set_hdr(KlangEngineHandle engine, const KlangHdrConfig* config);
KLANG_API KlangStatus klang_event_rules_default(KlangEventRules* out_rules);
KLANG_API KlangStatus klang_event_define(KlangEngineHandle engine, uint32_t event, const KlangEventRules* rules, const KlangModRoute* routes, uint32_t route_count);
KLANG_API KlangStatus klang_polyphony_group_define(KlangEngineHandle engine, uint32_t group, uint32_t max_instances, uint32_t steal_policy);
/* A refusal is not an error: OK, *out_instance = 0 and the reason in out_admission. spatial may be NULL. */
KLANG_API KlangStatus klang_instance_begin(KlangEngineHandle engine, const KlangInstanceDesc* desc, const KlangSpatialParams* spatial, KlangInstanceId* out_instance, KlangAdmission* out_admission);
KLANG_API KlangStatus klang_instance_stop(KlangEngineHandle engine, KlangInstanceId instance, float fade_ms);

/* Modulation */
KLANG_API KlangStatus klang_instance_set_rtpcs(KlangEngineHandle engine, KlangInstanceId instance, const KlangParamValue* values, uint32_t count);
KLANG_API KlangStatus klang_curve_define(KlangEngineHandle engine, uint32_t curve, const float* points, uint32_t count);
KLANG_API KlangStatus klang_rtpc_define(KlangEngineHandle engine, uint32_t rtpc, const KlangRtpcDesc* desc);
KLANG_API KlangStatus klang_modulator_desc_default(uint32_t kind, KlangModulatorDesc* out_desc);
KLANG_API KlangStatus klang_modulator_define(KlangEngineHandle engine, uint32_t modulator, const KlangModulatorDesc* desc);

/* Encoded clips and streaming */
KLANG_API KlangStatus klang_streaming_config_default(KlangStreamingConfig* out_config);
KLANG_API KlangStatus klang_engine_set_streaming(KlangEngineHandle engine, const KlangStreamingConfig* config);
KLANG_API KlangStatus klang_clip_create_encoded(KlangEngineHandle engine, const KlangEncodedClipDesc* desc, const void* data, uint64_t bytes, KlangClipId* out_clip);
/* path is UTF-8. bytes 0 = to the end of the file. Opened by the worker: see KLANG_EVENT_CLIP_READY. */
KLANG_API KlangStatus klang_clip_create_file(KlangEngineHandle engine, const KlangEncodedClipDesc* desc, const char* path, uint64_t offset, uint64_t bytes, KlangClipId* out_clip);

/* Rooms and portals */
KLANG_API KlangStatus klang_portal_update(KlangEngineHandle engine, const KlangPortalDesc* portals, uint32_t count);
KLANG_API KlangStatus klang_portal_set_openness(KlangEngineHandle engine, const uint32_t* portals, const float* openness, uint32_t count);
KLANG_API KlangStatus klang_voice_set_room(KlangEngineHandle engine, const KlangVoiceId* voices, const uint32_t* rooms, uint32_t count);
KLANG_API KlangStatus klang_listener_set_room(KlangEngineHandle engine, uint32_t room);
KLANG_API KlangStatus klang_voice_get_paths(KlangEngineHandle engine, KlangVoiceId voice, KlangPathInfo* out_paths, uint32_t capacity, uint32_t* out_count);

/* Live telemetry */
KLANG_API KlangStatus klang_engine_set_live_telemetry(KlangEngineHandle engine, uint32_t flags);
KLANG_API KlangStatus klang_engine_get_stats(KlangEngineHandle engine, KlangEngineStats* out_stats);
/* Loudest first. */
KLANG_API KlangStatus klang_engine_read_voices(KlangEngineHandle engine, KlangVoiceRecord* out_records, uint32_t capacity, uint32_t* out_count);

#ifdef __cplusplus
}
#endif
#endif /* KLANG_H */
