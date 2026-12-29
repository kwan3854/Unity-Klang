# SPEC 04: Commercial upgrade (v0.2)

Status: **v0.2 design and acceptance criteria.** Sections 10 and 11 record the G7 budget and corpus decisions. See [benchmarks.json](benchmarks.json) for measured values and exceptions. It extends `SPEC_01` to `SPEC_03` and changes none of them. Work packages and file ownership are in [ROADMAP_V02_SWARM.md](ROADMAP_V02_SWARM.md).

How sure each number is:
- *measured*: a throwaway prototype or the committed v0.1 kernels, on 2026-12-27. Conditions are in [section 14](#14-measurements-behind-this-document).
- *model*: arithmetic on measured parts. These estimates predate the integrated engine.
- *target*: a gate must confirm it.
- `~` and `†` mark vendor facts as in [COMPETITIVE_MATRIX.md](COMPETITIVE_MATRIX.md): from a search excerpt, and general knowledge that was not checked.

## 0. What changes

| # | Upgrade | Section | Gates | Effect |
|---|---|---|---|---|
| 1 | Soundfield bus: encode every 3D voice into one Ambisonic field, decode it to the ears once | [2](#2-soundfield-bus) | N7 | 64 voices: 495 → 63 µs, **7.9× less** (*measured parts*) |
| 2 | Event admission: polyphony, cooldown, culling, HDR window | [3](#3-admission-polyphony-and-hdr) | N8, U8 | 50 bricks in 0.6 s: at most 8 voices at once instead of 50 (*simulated*) |
| 3 | ADPCM in memory, Vorbis and Opus streams, worker thread | [4](#4-encoded-clips-and-streaming) | N10, U9 | 3 minutes of stereo: 34.56 MB → 0.44 MB resident |
| 4 | Shuffle and other containers, seek speeds, LFO, random, envelopes | [5](#5-containers-and-modulation) | N11, U8 | modulation runs on the audio clock, not on frames |
| 5 | Rooms, portals, diffraction | [6](#6-rooms-portals-and-diffraction) | N12, U10 | sound bends through doors; 60 doors and 64 sources take about 60 µs per update (*measured parts*) |
| 6 | Voice batches in eight SIMD lanes; asynchronous bank loading | [7](#7-simd-voice-batches), [8](#8-unity-bank-loading-and-components) | N9, U9 | filters 7.9× cheaper with packing (*measured*); 128 real voices fit the budget (*model*) |
| 7 | KlangLiveLink: inspect and tune a running development build | [9](#9-klanglivelink) | U11 | a fader moved in Studio is heard in the game within 100 ms (*target*); absent from release builds |

### 0.1 Where the numbers differ from the brief

| Brief | Finding |
|---|---|
| Soundfield 5–10× cheaper per voice | Confirmed in parts. 14.6× per voice, 7.9× for 64 voices with rotation and decode, 5.8× with six reflections per voice. The price is less exact localisation (2.6), so the 8 loudest voices keep their own HRTF. |
| 2–3× more real voices in 0.8 ms | **2× is the target.** 128 voices come to 677 µs, 192 to 842 µs (*model*, 10.1). 256 is allowed by the ABI but is not promised in the budget. |
| 8–12× less RAM with codecs | That is the compression ratio at 192 and 128 kbit/s. Streaming saves more, about 78× against 16-bit PCM, because the compressed file stays on disk. ADPCM saves 3.9×. |
| NEON and AVX2 through `std::arch` | On the M4 Max explicit NEON was no faster than `[f32; 8]` code that LLVM vectorises. Rust arrays are the kernel language. `core::arch` is only used to select AVX2. AVX2 speed is **not measured**: no x86 machine was available. |
| Pure-Rust Opus | `opus-decoder` 0.1.1 decodes at 4–5× real time, which is too slow. `unsafe-libopus` 0.2.0 reaches 390× and is specified instead. |

---

## 1. Compatibility and ABI v1.1

### 1.1 Rules

1. Product v0.2 ships ABI **1.1**: `KLANG_ABI_VERSION = 0x00010001`. This is the only existing line of `klang.h` whose value changes.
2. No v1.0 struct, enum value, signature, reserved field or default changes. A v1.0 host that calls none of the new functions gets **the same samples within −120 dBFS** and exactly the same events (gate N7.6).
3. All new behaviour is off until its `klang_engine_set_*`, `_define` or `_update` call.
4. New structs are appended after `KlangTelemetrySnapshot`, so `klang_struct_size` keeps indices 0 to 25 and adds 26 to 40.
5. No new `KlangStatus`. A refusal by the event rules is not an error; it is reported in `KlangAdmission`.
6. v1.0 functions never return new enum values, except in fields that v1.1 calls switched on (`KlangEvent.kind` 13 to 15 and `detail` 5 appear only when instances or encoded clips are used).
7. The library accepts `KlangEngineConfig.abi_version` with the same major and any minor up to its own. `max_real_voices` above 128 needs minor ≥ 1.
8. A binding accepts a library with the same major and **a minor at least as high as its own**. An older library lacks the exports, and the first call would throw `EntryPointNotFoundException`, so the binding must check the version and the capability bit first.
9. Bumps from here on: new function, enum value, or use of a reserved field → minor. Anything else → major. A documented limit is raised by a new constant, never by editing the old one.
10. Signatures stay on one line and use only the types of v1.0, because the header test in `klang-ffi` parses them. The test's expected count goes from 52 to **79**.

### 1.2 Header additions (normative)

Insert the first two parts after `KlangTelemetrySnapshot` and the functions after `klang_engine_read_voice_envelopes`, where the second `extern "C"` can go. *Checked:* this block compiles behind today's `klang.h` with `-Wall -Wextra -Wpedantic -Wpadded -Werror` as C11 on the host and as C++17 for macOS arm64 and x86-64, Windows x64, Android ARMv7 and wasm32.

```c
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

/* ---- v1.1 functions ---------------------------------------------------------------------------- */

#ifdef __cplusplus
extern "C" {
#endif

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
```

### 1.3 Call contracts

All calls are `[control]`. Memory is allocated there and installed through the existing `Install` and `Retire` commands (`SPEC_01` 2.2, 2.5).

| Call | Contract |
|---|---|
| `klang_engine_set_soundfield` | Any time. Builds the decoder table on the caller's thread (*target* < 50 ms), then crossfades over 20 ms. `order = 0` returns to v1.0 behaviour. |
| `klang_engine_set_hrtf_table` | Needs a soundfield of the same order and an equal sample rate, else `INVALID_STATE` or `UNSUPPORTED_FORMAT`. Coefficients are copied. |
| `klang_engine_set_hdr` | Window values ramp over 100 ms. Clearing `ENABLE` releases the window at `release_db_per_s`, then stops it. |
| `klang_event_rules_default` | v0.1 behaviour: no polyphony limit, `QUIETEST`, `GLOBAL`, no group, priority 128, no cooldown, culling and distance limit off, content −20 dB, HDR level 0, steal fade 5 ms. |
| `klang_event_define` | Replaces the rules. Live instances keep the routes they started with. `rules = NULL` removes the event; its live instances finish. |
| `klang_instance_begin` | Applies section 3.2. The caller then plays 1 to 32 voices with `KLANG_VOICE_FLAG_INSTANCE` and `user_data = KLANG_INSTANCE_VOICE(id, layer)`. |
| `klang_instance_stop` | Fades all voices of the instance. Stale ids return `INVALID_HANDLE`. |
| `klang_instance_set_rtpcs` | `KlangParamValue.param` is the RTPC id. An id the event does not use is skipped. |
| `klang_curve_define` | `count` must be 64. Points are evenly spaced; values between them are linear. |
| `klang_engine_set_streaming` | Allowed only while no stream plays, else `INVALID_STATE`. Allocates all rings at once and starts the worker. Without this call, creating a stream clip returns `INVALID_STATE`. |
| `klang_clip_create_encoded` | ADPCM and stream clips from memory. The id works wherever a `KlangClipId` works, music stems and stingers included. |
| `klang_clip_create_file` | Stream clips only. Returns at once; the worker opens the file and then reports `CLIP_READY`. A voice started earlier stays silent, keeps its playhead and fades in when the data is there. |
| `klang_portal_update` | Insert or replace by `id`. Rooms need no declaration. |
| `klang_voice_get_paths` | State of the last `klang_engine_update`. |
| `klang_engine_set_live_telemetry` | Without `STAGES` the audio thread reads no extra timers. |

**Instance lifetime.** An instance ends with its last voice. With `KEEP_OPEN` it ends only on `klang_instance_stop`. An instance that received no voice before the next `klang_engine_update` ends there. Each end emits `INSTANCE_ENDED` once.

**Voice link.** With `KLANG_VOICE_FLAG_INSTANCE` the engine reads the instance and the layer from `user_data`. Events, envelopes and records of that voice then carry `KlangInstanceDesc.user_data` instead.

---

## 2. Soundfield bus

### 2.1 Conventions

ambiX: **ACN order, SN3D normalisation**, real harmonics without Condon–Shortley phase. The field is encoded in **world axes** and rotated at decode time, so a still source under a turning head has constant encoder gains and head movement reaches the output in the same quantum.

Axis map from Unity (left-handed, +X right, +Y up, +Z ahead) to ambiX (+X ahead, +Y left, +Z up), for a unit direction `(x, y, z)`:

```
a_x = z      a_y = −x      a_z = y            P = [[0,0,1],[−1,0,0],[0,1,0]]
```

| ACN | n | Y(a), with x y z = a_x a_y a_z | Left–right mirror |
|---|---|---|---|
| 0 W | 0 | 1 | + |
| 1 Y | 1 | y | − |
| 2 Z | 1 | z | + |
| 3 X | 1 | x | + |
| 4 V | 2 | √3 x y | − |
| 5 T | 2 | √3 y z | − |
| 6 R | 2 | (3 z² − 1) / 2 | + |
| 7 S | 2 | √3 x z | + |
| 8 U | 2 | (√3 / 2)(x² − y²) | + |

### 2.2 Encoder

Voice i with mono signal s after filters and fades, direction **a** from the listener to its apparent position, and gain g (voice × distance × occlusion × HDR × `spatial_blend`):

```
b_c[k] += g · ρ_n(c)(α) · Y_c(a) · s[k]          c = 0 … (N+1)² − 1
ρ_0 = 1     ρ_1 = (1 + cos α) / 2     ρ_2 = cos α (1 + cos α) / 2
α   = max(spread_deg / 2, asin(min(1, source_radius_m / distance)))
```

ρ is the exact response of a uniform spherical cap with half angle α. A voice within its own radius has α = 90° or more and becomes enveloping instead of jumping from side to side. Each coefficient ramps linearly over the 64-frame quantum: `gain[k] = g0 + (g1 − g0)(k + 1)/64`. Use a constant ramp table and one multiply-add per sample. That kernel is 3.2× faster than computing the ramp inside the loop (*measured*, 0.531 against 1.677 µs).

The part `1 − spatial_blend` goes to the bus as stereo, as in v0.1. Stereo sources are summed to mono for the 3D part.

### 2.3 Rotation

Listener basis in Unity axes: `B = [right | up | forward]` as columns. In ambiX axes the world-to-head rotation is `R = P Bᵀ Pᵀ`. Then `b_head = D(R) · b_world` in blocks:

```
D⁰ = 1
D¹_ij = R[p(i)][p(j)]                     p = (y, z, x), the ACN order of degree 1
D²_ij = (2/3) · trace(Rᵀ M_i R M_j)       i, j = ACN 4 … 8
```

`M_i` is the symmetric traceless matrix with `Y_i(a) = aᵀ M_i a`: for example `M_V` has √3/2 at (x,y) and (y,x), and `M_R = diag(−½, −½, 1)`. *Checked* against direct evaluation: largest error 6 × 10⁻¹⁶ in double precision, `D²` orthogonal.

Compute D once per quantum on the audio thread from the listener mailbox. Interpolate the 1 + 9 + 25 entries linearly across the quantum. At 720 °/s the head turns 0.96° per quantum, so the interpolated matrix loses less than 0.002 dB.

### 2.4 Decoder

One FIR per channel and ear. All perceptual decisions live in the table; the audio thread only convolves:

```
y_c = h_c ∗ b_head,c
symmetric head:   S = Σ y_c over mirror +     A = Σ y_c over mirror −     L = S + A     R = S − A
other tables:     L = Σ h_c,left ∗ b_c        R = Σ h_c,right ∗ b_c       (twice the cost)
```

Table rules for both modes, at 48 kHz (lengths scale with the sample rate):

1. Source HRTF: the v0.1 parametric head (`SPEC_02` 3) or an imported set (2.7), sampled with 512-point responses.
2. Time alignment: each ear gets **±ITD/2 around a constant delay `D₀` = 40 frames (0.83 ms)**. v0.1 delays only the far ear, which would make the field's delay depend on direction.
3. Truncate to `taps` (default 128) and fade the last 16 with a half cosine.

**Mode `MAGLS` (default).** 400 Fibonacci directions, `Y` their K × C matrix, `Y⁺` its pseudo-inverse, `H` the target for one ear and bin k:

```
B_LS(k)  = Y⁺ H(k)
φ(k)     = arg( (Y B(k−1)) · e^(−j 2π D₀ / 512) )
B_M(k)   = Y⁺ ( |H(k)| · e^(jφ(k)) )
β(f)     = clamp(log2(f / 2000 Hz) + ½, 0, 1)
B(k)     = (1 − β) B_LS(k) + β B_M(k)
B(k)    *= sqrt( mean|H(k)|² / mean|Y B(k)|² )        over directions and both ears
```

Below about 2 kHz this keeps the phase, which carries the time difference between the ears. Above, it keeps the magnitude, which carries level differences and spectral cues.

**Mode `DUAL_BAND`.** Virtual loudspeakers and shelf filters, for comparison and as a fallback without linear algebra. Octahedron (L = 6) at order 1, icosahedron (L = 12) at order 2:

```
B_c(f)  = (1/L) Σ_l (2n+1) · W_n(f) · Y_c(a_l) · H(a_l, f)
W_n(f)  = E(f) + (1 − E(f)) · g_n           E(f) = 1 / (1 + (f / f_c)⁴)     zero phase
g_n     = r_n · sqrt( (N+1)² / Σ_m (2m+1) r_m² )
f_c     = c N / (4 r (N+1) sin(π / (2N+2)))        c = 343 m/s, r = 0.0875 m
```

| Order | r_n (max-rE) | g_n | f_c |
|---|---|---|---|
| 1 | 1, 0.57735 | 1.4142, 0.8165 (+3.01, −1.76 dB) | 693 Hz |
| 2 | 1, 0.774597, 0.4 | 1.5811, 1.2247, 0.6325 (+3.98, +1.76, −3.98 dB) | 1,307 Hz |

### 2.5 Routing

| `KlangSpatialParams.mode` | Soundfield off | Soundfield on |
|---|---|---|
| `2D`, `STEREO_PAN` | v1.0 | v1.0 |
| `HRTF` | own HRTF | the `direct_voices` loudest use their own HRTF, the rest the soundfield |
| `SOUNDFIELD` (3) | own HRTF | soundfield |
| `HRTF_DIRECT` (4) | own HRTF | own HRTF; counts against `direct_voices`, first by score |

- **Switching** between the two paths: 20 ms linear crossfade. A voice must lead the last direct voice by 3 dB for 250 ms before it takes the place.
- Direct voices get the same delay: near ear `D₀ − |ITD|/2`, far ear `D₀ + |ITD|/2`. Without it the crossfade would comb.
- **Speakers** (`KLANG_LISTENER_SPEAKERS`): the soundfield is bypassed. Voices pan to stereo as in v0.1, which costs less than an encode. Switching between headphones and speakers crossfades over 20 ms.
- **Early reflections** (`reflection_order = 1`): `SPEC_02` already computes each image position `i = s + 2·gap·n̂` and reduces it to a pan. v0.2 keeps the direction `i/|i|` and encodes the tap into channels 0 to 3 with the same delay and gain. Six taps cost 0.93 µs instead of 3.34 µs, because delays are read in blocks (*measured*). Only the `reflection_voices` loudest voices get them; a voice that drops out fades its taps over 20 ms.
- **Late reverb** stays a stereo FDN fed by the mono send. Ambisonic bed clips are out of scope.

**Where the decode happens: as late as possible.** Each bus owns a 9 × 64 accumulator, used only when a voice wrote to it. In topological order a bus adds its field to its parent's, scaled by its fader, when it has no active rack slot, no post-fader send, no sidechain listener, `width = 1` and `balance = 0`. Otherwise it decodes into its own stereo input. So a mix without bus effects decodes **once, at Master**, and an SFX bus with an EQ decodes once there. Filtering nine channels would cost more: one stereo EQ4 is about 8 µs, nine channels about 37 µs, a decode 27 µs, and only the decoded signal can feed compressors and meters.

Pre-fader sends of a forwarded bus take the W channel, which is the plain sum of its voices. Its meter shows the RMS of W on both sides and no peak (−144); the first active rack slot brings the full stereo meter back.

### 2.6 Accuracy

Compared with v0.1's own HRTF over 300 directions, 128 taps (*measured*). Level error is the mean absolute difference per ear and band.

| | 0.1–0.7 kHz | 0.7–1.5 | 1.5–4 | 4–8 | 8–16 | ILD error 1.5–8 kHz | ITD error mean / p95 |
|---|---:|---:|---:|---:|---:|---:|---:|
| Order 1, dual band | 0.7 dB | 2.9 | 1.7 | 1.8 | 3.2 | 2.3 dB | 125 / 286 µs |
| Order 1, MagLS | 0.7 | 2.8 | 1.6 | 0.8 | 1.1 | 0.6 | 74 / 266 |
| Order 2, dual band | 0.1 | 0.8 | 4.1 | 1.9 | 1.7 | 1.6 | 39 / 99 |
| **Order 2, MagLS** | **0.1** | **1.0** | **1.1** | **0.3** | **0.5** | **0.5** | **31 / 65** |

- The largest ITD is 632 µs, so 65 µs is about a tenth of the way from centre to side. Order 1 is clearly blurrier and is meant for mobile.
- 64 taps at order 2 are nearly as good above 700 Hz, lose 0.7 dB below, and halve the decode.
- Halfway through a crossfade the level dips by 0.1 dB below 1.5 kHz and by 2.7 to 3.7 dB above, for a few milliseconds.
- These are signal differences from a generic head model. **Nobody has listened yet.** The listening part of N7 decides whether order 2 is good enough as the default.

### 2.7 Custom HRTF files

SOFA (AES69) is read **offline only**, by the editor tool `klang-bake hrtf in.sofa out.klhr --order 2 --rate 48000 --taps 128`, with the pure-Rust reader `sofar` (MIT or Apache-2.0). Steps:

1. Accept `SimpleFreeFieldHRIR` with two receivers; resample to the target rate.
2. Onset per ear at −20 dB of its peak on an 8× upsampled response; ITD is the difference. Shift both ears to `D₀ ± ITD/2`.
3. Diffuse-field equalise with weights from the Voronoi areas of the measurement grid. Limit the correction to ±12 dB.
4. Run the MagLS steps above. Regularise `Y⁺` with 10⁻³ of its largest singular value, because grids often lack directions below.
5. Fit `head_radius_m` to the ITDs with the Woodworth formula by least squares, for the direct voices.

File: 64-byte header (`"KLHR"`, format 1, the fields of `KlangHrtfTableDesc`, SHA-256 of the source file), then little-endian `f32` in the order the header states. Data sets have their own licences; Klang ships none.

---

## 3. Admission, polyphony and HDR

### 3.1 Where it runs

Rules are checked **before any voice exists**, on the control thread, inside `klang_instance_begin`. The HDR window runs on the audio thread, because it follows the actual mix.

v0.1's C# engine already has cooldown, instance limits, stealing and weighted random. They move behind this call, so the CLI, other hosts and Unity share one implementation. The C# versions remain the fallback for a library without `KLANG_CAP_EVENT_INSTANCES`.

### 3.2 Decision

```
A = 20 log10(gain · bus chain · distance law · occlusion gain · content RMS)      floor −144 dB
L = A + hdr_level_db − strength · (W − window_top_db)                             HDR off, or bus not in the mask: L = A
```

`content RMS` is the loudest 4,096-frame block of the clip's RMS table, `rms_db` for encoded clips, `strike_level` for modal hits, else `content_rms_db`. W is the window from the last telemetry update.

| Step | Refuse with | When |
|---|---|---|
| 1 | `CULLED_DISTANCE` | `max_distance_m > 0` and distance is larger |
| 2 | `CULLED_AUDIBILITY` | L < `audibility_cull_db` |
| 3 | `COOLDOWN` | `now − last_start < cooldown_ms`, on the sample clock |
| 4 | `POLYPHONY` | the event is full in its scope and the steal policy finds no victim |
| 5 | `GROUP` | the same for the polyphony group |
| 6 | `CAPACITY` | all 1,024 instance slots are taken |

- Steps 1 and 2 skip loops (`KLANG_INSTANCE_FLAG_LOOP`): a loop that starts far away must be there when the player arrives. It becomes a virtual voice instead. `CULL_LOOPS` turns this off.
- Culled starts do not touch the cooldown. A refusal has no side effect.
- `last_start` is one value per event, or per (event, emitter) in a fixed 4,096-entry table with 8 probes. When all 8 are in use, the oldest is overwritten.

**Victim**, among live instances in scope, ties to the older one:

| Policy | Victim | Refuse the newcomer when |
|---|---|---|
| `REJECT` | none | always |
| `OLDEST` | earliest start | never |
| `QUIETEST` | lowest L | its L ≤ the victim's L |
| `FURTHEST` | largest distance | it is at least as far as the victim |

The victim's voices fade over `steal_fade_ms` in tail slots and end with `KLANG_END_STOLEN`. The values equal those of the C# enum `KlangEventSO.Steal`.

### 3.3 Example: 50 bricks

50 impacts in 0.6 s, 3 to 40 m away, −18 to 0 dB, content −14 dBFS RMS, 0.9 s long, inverse distance law, `QUIETEST` (*simulated*, mean of 400 seeds):

| Rules | Voices started | Most at once | Culled | Cooldown | Stolen | Refused |
|---|---:|---:|---:|---:|---:|---:|
| none (v0.1 native) | 50 | 50 | 0 | 0 | 0 | 0 |
| polyphony 8 | 22.3 | 8 | 0 | 0 | 14.3 | 27.7 |
| + cooldown 20 ms | 16.1 | 8 | 0 | 26.6 | 8.1 | 7.2 |
| + cull below −45 dB | 10.2 | 8 | 34.1 | 5.2 | 2.2 | 0.6 |

### 3.4 HDR window

`hdr_level_db` H says how loud a sound is **in the world**, beyond what the speakers can play. The window decides what part of the world fits. Per quantum of `dt = 64 / fs`, over the voices i on buses in `bus_mask` (levels `A_i` from the last scoring, at most 256 frames old):

```
L_i = A_i + H_i
T   = min(max(max_i L_i, window_top_db), max_top_db)
if T > W:                  W += (T − W) · (1 − 10^(−dt / attack));   hold timer = hold
else if hold timer > 0:    hold timer −= dt
else:                      W  = max(T, W − release_db_per_s · dt)

G_i = H_i − strength · (W − window_top_db)                          dB, added to the voice gain
u   = clamp((L_i − (W − window_size_db) + knee_db) / knee_db, 0, 1)
knee gain = u² (3 − 2u)                                             linear, multiplies
```

- At rest `W = window_top_db`, so a voice with H = 0 is untouched.
- A voice more than `knee_db` below the bottom `W − window_size_db` becomes virtual, except `NEVER_VIRTUAL`. This frees its real slot **before mixing**.
- Voice scoring uses `score = A_i + G_i + 0.5 · priority + 3 (if real)`. The −70 dB rule of v0.1 applies to `A_i + G_i`.
- Music and voice buses are outside the mask by default. `window_top_db`, `window_size_db` and `strength` are parameters (`KLANG_TARGET_HDR`), so snapshots can change them.

**Example.** Ambience A = −30, H = 0. Explosion A = −14, H = +24, 0.8 s. Defaults. Then `L = +10`, so W goes from −14 to +10. The explosion plays at −14 + 24 − 24 = **−14 dBFS**, its natural level, and the ambience drops by 24 dB:

| Time after the start | 10 ms | 20 ms | 0.8 s | 0.9 s (hold ends) | 1.2 s | 1.5 s | 2.1 s |
|---|---:|---:|---:|---:|---:|---:|---:|
| W, dB | 8.5 | 9.8 | 10 | 10 | 4 | −2 | −14 |
| Ambience gain, dB | −22.5 | −23.8 | −24 | −24 | −18 | −12 | 0 |

HDR replaces no limiter. The master ceiling stays at −0.3 dBTP. One web search found no patent on this scheme. That is not a legal clearance.

---

## 4. Encoded clips and streaming

### 4.1 Storage

| `KlangClipStorage` | ABI | Decoded by | 3 min stereo at 48 kHz, in RAM |
|---|---|---|---:|
| `PcmInRam` | `klang_clip_create` | nothing | 34.56 MB as I16, 69.12 MB as F32 (what v0.1 uploads) |
| `AdpcmInRam` | `ADPCM_RAM` | audio thread, 0.85 µs per 505 samples (*measured*) | 8.76 MB |
| `VorbisStream` | `VORBIS_STREAM` | worker, 0.26 ms per 4,096 stereo frames | 0.44 MB while playing |
| `OpusStream` | `OPUS_STREAM` | worker, 0.22 ms per 4,096 stereo frames | 0.44 MB while playing |

`Auto`: up to 0.5 s PCM, up to 10 s ADPCM with PCM fallback below 25 dB SNR, longer Vorbis at 128 kbit/s. Clips with `PITCH_MIPS` or `HQ_2X` stay PCM. Opus is best at low bit rates but always runs at 48 kHz.

### 4.2 IMA ADPCM block

256 bytes per channel: `int16 predictor`, `uint8 step index (0…88)`, `uint8 0`, then 504 four-bit codes, low nibble first. **505 samples per block**, the predictor being the first. Stereo stores the left block, then the right. Ratio 1,010 / 256 = 3.945 against I16.

```
d  = step >> 3;  if c & 4: d += step;  if c & 2: d += step >> 1;  if c & 1: d += step >> 2
p  = clamp(p ± d, −32768, 32767)       minus when c & 8
ix = clamp(ix + T[c & 7], 0, 88)       T = −1 −1 −1 −1 2 4 6 8,  step = the standard IMA table
```

Frame n is sample `n mod 505` of block `n div 505`. A voice keeps the current decoded block and the last 3 frames of the previous one for the resampler. A seek or loop decodes at most one extra block. The audio thread decodes ADPCM itself: integer, bounded, no table larger than 89 entries.

G7 measured all 57 recordings at 48 kHz. For forced ADPCM on the first three seconds of the left channel, SNR ranged from 19.872 to 60.266 dB with a 32.561 dB median. Fourteen scores fell below 25 dB. Auto used all channels and the full duration. It selected 28 PCM clips by duration, kept 22 ADPCM clips and fell back to PCM with a warning on seven. The minimum effective SNR was 25.958 dB. See N10.1a–c.

### 4.3 Threads and rings

```
control ── requests (SPSC) ──► worker ── file or memory ── decoder ──► ring k (SPSC) ──► audio
audio   ── read position, seek generation (atomics per slot) ──► worker
```

- **One worker thread** per engine. It alone reads files, runs codecs and may allocate. The audio thread reads rings and writes atomics. It never signals, waits or frees.
- The worker sleeps in `park_timeout(4 ms)` when no ring needs data. The control thread unparks it for new work. Polling costs 250 wake-ups per second, and only while streams play. While stream clips are loaded but none plays, it looks in every quarter of `head_ms` (50 ms), so a first start does not depend on a control thread that is busy with a scene load.
- Order: earliest deadline first, `deadline = buffered frames / playback rate`. One refill is `refill_frames` (4,096), so a long decode cannot starve another stream. Rings that are filled ahead of a music transition come after all rings that are heard, and open and index their file in steps of at most 8 page headers. The old deck plays on until the new one can take over at a later boundary, however long the disk takes. Only a lack of free rings drops the transition, after one second: `max_streams` must cover both decks and every other stream.
- Default ring size is 2¹⁴ frames of stereo `f32` = 131,072 bytes. Positions count **unrolled** frames modulo 2³², loops included, exactly like the PCM streams of v0.1.

**Ring size.** It must cover the slowest refill at the highest pitch:

```
C ≥ r · fs · (t_seek + N · t_decode + t_wake) + 2 · refill
  = 2 · 48,000 · (0.050 + 32 · 0.00026 + 0.014) + 8,192 = 15,135 frames
```

2¹⁴ frames cover 341 ms at pitch 1 and 171 ms at pitch 2 at the source rate above. Above pitch 2 a stream may underrun; the baker warns when an event can reach that.

### 4.4 Start, loop, seek

- **Head cache.** The first `head_ms` (200 ms) of each stream clip stay decoded in RAM. A voice starts from them in the next block, with no disk access in between. The worker has 200 ms to fill the ring from there.
- **Loops are made by the worker.** It writes up to `loop_end`, then the cached head of the loop (another 200 ms), and seeks behind it meanwhile. The ring holds a continuous signal, so the seam is sample-exact and the audio thread knows nothing of it. The byte offset of the seek target is remembered after the first pass.
- **Codec delay.** Opus: skip `pre_skip` from the header, and after a seek decode **80 ms (3,840 frames) of pre-roll** and discard it. Vorbis: decode one packet more before the target. `frame_count` is exact; the baker verifies it by decoding the result once.
- **Seek**: bisection over Ogg page granule positions.
- **Virtual voices** keep their playhead in closed form and release their decoder and ring. On return, the worker seeks to `playhead + 100 ms`; the voice fades in over 5 ms when the ring holds 50 ms.
- **Underrun**: 5 ms fade out, `STREAM_UNDERRUN`, keep the playhead moving, fade in once 50 ms are buffered. Music stems of one track fade together, so they stay aligned.

### 4.5 Codecs

| Codec | Crate | Licence | Measured | Note |
|---|---|---|---|---|
| Vorbis | `lewton` 0.10.2 + `ogg` 0.8 | MIT or Apache-2.0; BSD-3-Clause | 324–410× real time, slowest packet 0.74 ms, header 0.8 ms | `forbid(unsafe_code)`. Last release in 2021 |
| Opus | `unsafe-libopus` 0.2.0 | BSD-3-Clause | 390× real time, slowest packet 4.7 ms, 27 KB state | libopus translated to Rust: no C compiler per platform, but `unsafe` inside |
| Opus, rejected | `opus-decoder` 0.1.1 | MIT or Apache-2.0 | 4–5× real time | also contains leftover debug code that writes log files, disabled at compile time |

Decoders live in a new crate `klang-codec` behind the features `codec-vorbis` and `codec-opus`. File data is untrusted: every decoder is fuzzed (N10), runs only on the worker, and a decode error ends only that stream, with `CLIP_READY` or `VOICE_ENDED`. The panic proof covers the audio thread, not the worker: a decoder that panics in a release build (`panic = "abort"`) would still end the process. That is what the fuzzing is for. Builds that unwind also wrap each decode in `catch_unwind`. Add the notices to `Third-Party Notices.txt`.

**Encoding is editor-only.** Unity does not expose the compressed bytes of an `AudioClip`. The baker reads the samples through `AudioClip.GetData`, writes a WAV into `Library/`, and calls `klang-bake encode`. libopus encodes Opus. Vorbis needs `vorbis_rs` (C sources, BSD-3-Clause) in the tool only. Neither is part of a player.

---

## 5. Containers and modulation

### 5.1 Split

**Which** sound plays is decided once, on the control thread: Shuffle, Random, Sequence, Switch. **How** it sounds moves with audio time, on the audio thread: Blend weights, RTPC seeking, LFO, random offsets, envelopes. This keeps modulation independent of the frame rate and adds nothing to the per-frame cost in C#.

### 5.2 Containers

| Node | State | Rule |
|---|---|---|
| `Shuffle` (new) | `uint64 bag`, ring of the last w picks | 5.3 |
| `Random` (v0.1) | last w picks | weighted, without the last `avoidRepeats` |
| `Sequence` (v0.1) | next index | per play, or continuous with 0.25 s look-ahead on the sample clock |
| `Switch` (v0.1) | current value | material or game state; crossfade over `crossfadeSeconds` |
| `Blend` (v0.1, now native) | none | 5.4 |

### 5.3 Shuffle

n ≤ 64 children, `w = min(noRepeat, n − 1)`:

```
if bag == 0: bag = (1 << n) − 1
eligible = bag & ~mask(last w picks)
k        = uniform integer in [0, popcount(eligible))
pick     = index of the k-th set bit;   bag &= ~(1 << pick);   push pick
```

`eligible` is never empty: after j picks in a round at most w − j of the remembered picks are still in the bag, which holds n − j > w − j. *Checked:* 200,000 draws each for (n, w) = (2,1), (3,2), (5,2), (8,7), (64,8). No violation, and counts per child differ by at most 1. The generator is `splitmix64(seed + draw index)`, so a seed replays a session.

### 5.4 Blend

Children at positions `p_0 < p_1 < …` on parameter x. Between neighbours, `t = (x − p_i) / (p_(i+1) − p_i)`:

```
w_i = cos(t π/2)      w_(i+1) = sin(t π/2)      optional linear mode for correlated loops: 1 − t, t
```

Each child gets a `KLANG_MOD_WEIGHT` route with its own 64-point curve over `[p_(i−1), p_(i+1)]`, never over the whole parameter range. The power error of the interpolated curve is then 0.001 dB at most; a crossfade squeezed into a tenth of a curve would reach 0.07 dB (*checked*). All children play in phase, silent ones virtually.

### 5.5 RTPC

Per value and quantum, with target v* and `dt = 64 / fs`:

```
v += clamp(v* − v, −seek_down · dt, seek_up · dt)          a speed of 0 jumps
```

Global values live once per engine, are addressed as `KLANG_PARAM(KLANG_TARGET_RTPC, 0, 0, id)` and can be driven by snapshots. Instance values start at `klang_instance_set_rtpcs` if that came before the first voice, else at the default; the first value never seeks.

### 5.6 Modulators

Output m = depth × shape, evaluated at quantum edges, interpolated linearly inside. Phase `φ = frac(phase + rate · (n − n₀) / fs)` from the 64-bit clock, so it never drifts. `n₀` is the start of the instance, or 0 with `FREE_RUN`.

| Shape | Value in [−1, 1] |
|---|---|
| Sine | sin 2πφ |
| Triangle | 4 · abs(frac(φ − ¼) − ½) − 1 |
| Square | +1 if φ < pulse_width, else −1 |
| Saw | 2φ − 1 |
| Sample and hold | h(⌊cycles⌋), h(j) = `splitmix64(seed + j)` mapped to [−1, 1) |
| Smooth random | h(j) + (h(j+1) − h(j)) · φ²(3 − 2φ) |
| `RANDOM` | h(0), fixed for the life of the instance |
| `ENVELOPE` | delay, attack, hold, decay, sustain, release; linear segments in [0, 1]; release starts with `klang_instance_stop` or the voice's fade out |

Block rate is 750 Hz at 48 kHz. Linear interpolation costs 0.02 dB at 20 Hz (*checked*). Square and saw edges become 1.33 ms ramps, which also keeps them free of clicks. `AUDIO_RATE` computes sine or triangle per sample and applies only to gain (tremolo and ring-like effects up to 200 Hz).

### 5.7 Routes

`y = curve((source − curve_min) / (curve_max − curve_min))`, clamped to the ends; `KLANG_CURVE_LINEAR` uses the source itself. Then `value = scale · y + offset`, applied to every layer in `layer_mask`.

| Target | Combines | Applied as | Range after combining |
|---|---|---|---|
| Gain, sends, HDR level, dB | sum | × 10^(x/20) on the voice's own value | −144 … +24 |
| Pitch, semitones | sum | × 2^(x/12) | ratio 0.125 … 8 |
| Low-pass, high-pass, octaves | sum | corner × 2^x | 20 … 20,000 Hz |
| Pan, width, spread | sum | added | the range of the parameter |
| Weight | product | linear gain | 0 … 1 |

Real voices evaluate all routes per quantum. Virtual voices evaluate only pitch routes per quantum, because their playhead must stay exact, and the others every 256 frames. `Playhead::advance` takes the pitch of each quantum as one ramp, as it does today.

---

## 6. Rooms, portals and diffraction

### 6.1 Model

Rooms are ids. Portals are rectangles between two rooms. A source in the listener's room behaves as in v0.1. For a source in another room, sound arrives on up to two paths: through portals, bent around their edges, and through the wall. Everything here runs on the control thread in `klang_engine_update`; the audio thread receives gain, filter, direction and distance per path through the mailbox and smooths them as any other spatial change.

### 6.2 Path search

1. One Dijkstra run from the listener per update, over portals (distances between centres, start edges from the listener), at most 4 portals deep. Portals with `openness = 0` are included at full length, so an opening door does not switch paths.
2. For each source, the two portals of its room with the smallest `dist[p] + |source − centre(p)|` give two sequences, listener first.
3. **Taut string.** Start with `q_i = centre_i`. Eight sweeps of: `q_i` = the point where the line from `q_(i−1)` to `q_(i+1)` crosses the plane of portal i, clamped to the rectangle. When both neighbours are on the same side, mirror the second at the plane first. `q_0` is the listener and `q_(n+1)` the source.
4. The half width used for clamping is `half_width · max(openness, 0.02)`.

*Measured* on 36 rooms with 60 doors: the path is at most 23 mm longer than the converged one after 4 sweeps and 3 mm after 8.

### 6.3 Diffraction

Per portal, with neighbours `q_(i−1)`, `q_(i+1)`:

```
δ = |q_i − q_(i−1)| + |q_(i+1) − q_i| − |q_(i+1) − q_(i−1)|      in the shadow
δ = −min over the four frame edges of the detour to that edge     when the straight line passes
N(f) = 2 δ f / c

A(N) = min(25, 5 + 20 log10(√(2πN) / tanh √(2πN)))      N > 0       Kurze–Anderson fit of Maekawa's curve
A(0) = 5
A(N) = max(0, 5 + 20 log10(√(2π|N|) / tan √(2π|N|)))    −0.1916 < N < 0
A(N) = 0                                                N ≤ −0.1916
```

The curve is continuous at the shadow boundary and reaches 25 dB at N = 15.9. Several portals add their losses in dB. This is an engineering approximation: exact UTD would also model the phase, the wedge angle and the interference between edges.

**Openness and leaking doors.** At the seven octave bands from 125 Hz to 8 kHz, with the closed door's loss `TL(f)` interpolated over log f from `loss_db`:

```
P(f) = o · 10^(−ΣA(f)/10) + (1 − o) · 10^(−TL(f)/10)
```

### 6.4 One filter per path

Diffraction rises by 3 dB per octave. A one-pole low-pass falls by 6, so v0.1's rule for transmission would miss the curve by up to 9.9 dB (*measured*). Each path gets a first-order shelf in closed form instead:

```
lo = P(125) · (P(125) / P(250))^0.25        hi = P(8k)        ρ = min(hi / lo, 1)
ρ > 0.999:  flat gain sqrt(P(1k))
for f_k in 250, 500, 1k, 2k, 4k:
    q = clamp(P(f_k) / lo, ρ + ε, 1 − ε)     ε = 10⁻⁴ (1 − ρ)
    u = (1 − q) / (q − ρ)
    |H(f)|² = lo (1 + ρ u (f/f_k)²) / (1 + u (f/f_k)²)
keep the k with the smallest maximum error in dB over the seven bands

g = √lo     f_p = f_k / √u     out = g · (LP + √ρ · (x − LP)),  LP = TPT one-pole at f_p
```

Largest error from 100 Hz to 10 kHz (*measured*): one edge 2.9 dB, two edges 4.0 dB, a partly open door 2.7 dB. Three edges reach 8.1 dB and four 14.5 dB; there, errors above 3 dB occur only in bands that have already lost more than 17 dB.

### 6.5 Apparent source

```
D   = Σ |q_(i+1) − q_i|                            path length, used by the distance law, delay and air absorption
w   = smoothstep(0, 0.5 m, |q_1 − listener|)
t   = q_2 + w (q_1 − q_2)                          q_2 is the source when there is one portal
A_1 → w · A_1        o_1 → 1 − w (1 − o_1)         the portal you stand in stops filtering
v   = listener + D · unit(t − listener)            position given to the spatializer
```

The voice seems to come from the opening, at its true distance. Doppler uses the rate of change of D, limited to ±40 m/s.

**Transmission path**: the straight line with v0.1's occlusion, or with the wall's loss when no ray result exists. It is dropped when it is more than 30 dB below the portal path. A voice encodes at most two paths; the loudest two of {portal 1, portal 2, transmission} win. Each extra path costs one filter and one encode, about 0.67 µs.

**Changing rooms.** At the plane of the door `w` is 0, so the solutions of both rooms agree there, and only there. The solver therefore switches the room itself: when the segment between two listener positions crosses the rectangle of an open portal, the listener is in the other room at once. The same holds for sources. The host's `klang_listener_set_room` and `klang_voice_set_room` may then lag behind without harm:

- A value counts only when it differs from the host's previous value, so repeating the old room every frame changes nothing.
- Within 0.5 m of the portal just crossed, a new value waits until that distance is left. The latest one wins, so turning back in the doorway is safe.
- After a jump of more than 2 m between two positions nothing is inferred, and the host's value counts at once.

*Simulated*, 400 random walks per row in 1 cm steps, one or two doors between listener and source. Largest change in one step, over 125 Hz, 1 kHz and 8 kHz:

| Walk | Direction | Level |
|---|---:|---:|
| Past the door | 1.7° | 1.7 dB |
| Through the door | 2.9° | 1.6 dB |
| Through, without the blend `w` | 90° | 4.2 dB |
| Through, room switched 0.2 m too late | 21° | 19 dB |

The steps of the first two rows are smoothed over 20 to 80 ms like every occlusion change in `SPEC_02`.

### 6.6 Limits

One late reverb follows the listener's room. Wwise renders a reverb per room and lets it spread through portals `~`; Klang does not. Portals are rectangles. Diffraction around objects inside a room is not modelled: rays see them as occlusion. Rooms are placed by the level designer; nothing is derived from geometry.

---

## 7. SIMD voice batches

### 7.1 Layout

Real voices are packed into groups of **eight lanes**: two NEON registers of four, or one AVX register. A group is rebuilt only when a voice starts, ends or changes between real and virtual.

```rust
pub const LANES: usize = 8;
#[repr(C, align(32))] pub struct Lane8(pub [f32; LANES]);

/// One group: 64 frames × 8 voices = 2,048 bytes. Frame first, so recursive filters run across voices.
#[repr(C, align(64))] pub struct Block8 { pub x: [Lane8; 64] }

#[repr(C, align(64))]
pub struct FilterState8 {              // both SVFs and the path shelf
    pub lp: [Lane8; 2], pub hp: [Lane8; 2], pub shelf: Lane8,
    pub g:  [Lane8; 2], pub g_step: [Lane8; 2],      // LP and HP, linear ramp per quantum
    pub shelf_a: Lane8, pub shelf_g: Lane8, pub shelf_r: Lane8,
}
pub struct Group { pub block: Block8, pub filters: FilterState8, pub voice: [u16; LANES], pub live: u8 }
```

| Stage | Order | Why |
|---|---|---|
| Source and resampler | per voice, planar | table reads do not vectorise; Hermite gains only 10 % |
| Pack 8 × 64 | transpose | 0.02 µs per voice |
| LP, HP, shelf, fade, gain | across 8 lanes | recursive: this is where SoA wins |
| Unpack | transpose | 0.04 µs per voice |
| Encode, direct HRTF, stereo | per voice, planar | no recursion: vectorises along time |

Unused lanes hold zeros and a zero state. The whole group is always computed; with fewer than three live lanes the scalar path runs.

### 7.2 Dispatch

```rust
#[inline(always)] fn filters_body(g: &mut Group) { /* arrays only */ }
fn filters_portable(g: &mut Group) { filters_body(g) }                    // NEON on arm64, SSE on x86-64-v2
#[cfg(target_arch = "x86_64")] #[target_feature(enable = "avx2")]
unsafe fn filters_avx2(g: &mut Group) { filters_body(g) }
```

- `Kernels` holds which version to use, chosen once in `klang_engine_create` with `is_x86_feature_detected!("avx2")` and matched per group. Not function pointers: the panic proof cannot look through them.
- **No fused multiply-add**, so scalar, NEON, SSE and AVX2 builds give bit-identical filter output and recordings compare across machines. FMA brought nothing in the prototype anyway.
- The environment variable `KLANG_SIMD=scalar|portable|avx2` overrides the choice in tests. `KLANG_CAP_SIMD_BATCH` reports that batching is on.
- `core::arch` intrinsics need a benchmark in the pull request that shows at least 20 % over the array code.

---

## 8. Unity: bank loading and components

### 8.1 Contracts (normative)

Step 0 of the roadmap extracts these files. *Checked:* they compile together with today's `KlangContracts.cs` as C# 9.0 against Unity 6000.3.30f1, warnings as errors.

```csharp
// file: Runtime/Core/KlangMedia.cs
#nullable enable
using System;

namespace Klang
{
    /// <summary>How a clip is stored in a build. Auto: up to 0.5 s PCM, up to 10 s ADPCM, longer Vorbis.</summary>
    public enum KlangClipStorage : byte { Auto = 0, PcmInRam = 1, AdpcmInRam = 2, VorbisStream = 3, OpusStream = 4 }

    public enum KlangLoadState : byte { None = 0, Loading = 1, Ready = 2, Failed = 3, Released = 4 }

    /// <summary>One load request. Stale tickets are refused, never dereferenced.</summary>
    public readonly struct KlangBankTicket : IEquatable<KlangBankTicket>
    {
        public readonly int Slot, Generation;
        public KlangBankTicket(int slot, int generation) { Slot = slot; Generation = generation; }
        public bool IsValid => Generation != 0;
        public bool Equals(KlangBankTicket other) => Slot == other.Slot && Generation == other.Generation;
        public override bool Equals(object? obj) => obj is KlangBankTicket other && Equals(other);
        public override int GetHashCode() => (Slot * 397) ^ Generation;
    }

    /// <summary>
    /// Asynchronous bank loading. Main thread only, polled once per frame, no allocation after <see cref="Begin"/>.
    /// The runtime ships a direct-reference loader; the Addressables loader lives in its own assembly.
    /// </summary>
    public interface IKlangBankLoader
    {
        KlangResult<KlangBankTicket> Begin(KlangId bank);
        KlangLoadState Poll(KlangBankTicket ticket, out float progress, out KlangError error);
        /// <summary>Stops its voices with a 20 ms fade, then frees the media once the audio thread has let go of it.</summary>
        KlangResult Release(KlangBankTicket ticket);
    }
}
```

```csharp
// file: Runtime/Core/KlangHdr.cs
#nullable enable
using System;

namespace Klang
{
    /// <summary>The HDR window. All levels in dB; the rule is SPEC_04 section 3.4.</summary>
    [Serializable]
    public struct KlangHdrSettings
    {
        public bool Enabled;
        public float WindowTopDb, WindowSizeDb, MaxTopDb, Strength, AttackMs, HoldMs, ReleaseDbPerSecond, KneeDb;

        public static KlangHdrSettings Default => new KlangHdrSettings
        {
            Enabled = false, WindowTopDb = -14f, WindowSizeDb = 40f, MaxTopDb = 24f, Strength = 1f,
            AttackMs = 10f, HoldMs = 100f, ReleaseDbPerSecond = 20f, KneeDb = 6f
        };
    }

    public interface IKlangHdr
    {
        KlangResult SetHdr(in KlangHdrSettings settings);
        /// <summary>Where the window is now, for meters.</summary>
        bool TryReadHdr(out float windowTopDb, out float windowBottomDb);
    }
}
```

```csharp
// file: Runtime/Core/KlangPortals.cs
#nullable enable
using System;
using UnityEngine;

namespace Klang
{
    /// <summary>A rectangular opening between two rooms. Rooms are 1 to 127; 0 is outdoors.</summary>
    [Serializable]
    public struct KlangPortalState
    {
        public int Id, RoomA, RoomB;
        public Vector3 Center, Right, Up;
        public float HalfWidth, HalfHeight;
        /// <summary>0 = closed, 1 = open.</summary>
        public float Openness;
        /// <summary>Transmission loss of the closed door in dB at 125 Hz, 1 kHz and 8 kHz.</summary>
        public Vector3 LossDb;
    }

    public interface IKlangPortals
    {
        KlangResult SetPortal(in KlangPortalState portal);
        KlangResult SetPortalOpenness(int portal, float openness);
        KlangResult RemovePortal(int portal);
        KlangResult SetRoom(KlangHandle handle, int room);
        KlangResult SetListenerRoom(int room);
        /// <summary>Points from the listener to the source, for overlays. Returns how many it wrote, at most 6.</summary>
        int CopyPath(KlangHandle handle, int path, Span<Vector3> points);
    }
}
```

```csharp
// file: Runtime/Authoring/KlangShuffleNode.cs
#nullable enable
using System;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>Plays every child once before any repeats, and never one of the last <see cref="noRepeat"/> picks.</summary>
    [Serializable] public sealed class KlangShuffleNode : KlangNode
    {
        [Range(0, 8), Tooltip("Also applies across the end of a round. Limited to the number of children minus one")] public int noRepeat = 1;
        [Tooltip("One bag for all emitters, or one per emitter")] public bool sharedByAllEmitters = true;
    }
}
```

```csharp
// file: Runtime/Authoring/KlangModulation.cs
#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>LFO, random offset or envelope, shared by any number of events.</summary>
    [CreateAssetMenu(menuName = "Klang/Modulator", fileName = "KlangModulator")]
    public sealed class KlangModulatorSO : KlangAssetSO
    {
        /// <summary>The values of KLANG_MODULATOR_*.</summary>
        public enum Kind : byte { Lfo = 1, Random = 2, Envelope = 3 }
        /// <summary>The values of KLANG_LFO_*.</summary>
        public enum Wave : byte { Sine = 0, Triangle = 1, Square = 2, Saw = 3, SampleHold = 4, SmoothRandom = 5 }
        public Kind kind = Kind.Lfo;
        public Wave wave;
        [Range(0.001f, 200f)] public float rateHz = 1f;
        public float depth = 1f;
        [Range(0f, 1f)] public float phase;
        [Range(0.01f, 0.99f)] public float pulseWidth = 0.5f;
        [Min(0f)] public float delayMs, attackMs, holdMs, decayMs, releaseMs;
        [Range(0f, 1f)] public float sustain = 1f;
        [Tooltip("Phase follows the engine clock instead of the start of the sound")] public bool freeRun;
        [Tooltip("Tremolo above 20 Hz. Gain only")] public bool audioRate;
    }

    /// <summary>One game parameter: range, default and how fast it may move.</summary>
    [Serializable] public sealed class KlangParameterDef
    {
        public string name = "Velocity";
        public float min, max = 1f, defaultValue;
        [Min(0f), Tooltip("Units per second; 0 jumps")] public float seekUpPerSecond, seekDownPerSecond;
        [Tooltip("Each sound has its own value")] public bool perInstance = true;
    }

    [CreateAssetMenu(menuName = "Klang/Parameters", fileName = "KlangParameters")]
    public sealed class KlangParametersSO : KlangAssetSO
    {
        public List<KlangParameterDef> parameters = new List<KlangParameterDef>();
    }

    /// <summary>Modulator to target, on an event or on one of its nodes.</summary>
    [Serializable] public sealed class KlangModulatorRoute
    {
        public KlangModulatorSO? modulator;
        public KlangRtpcCurve.Target target;
        [Tooltip("Node id, or 0 for the whole event")] public int nodeId;
        public float amount = 1f;
    }
}
```

```csharp
// file: Runtime/Authoring/KlangMediaSettings.cs
#nullable enable
using System;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>Storage of one clip in a bank. Clips without a rule use <see cref="KlangClipStorage.Auto"/>.</summary>
    [Serializable] public sealed class KlangMediaRule
    {
        public AudioClip? clip;
        public KlangClipStorage storage;
        [Range(32, 320), Tooltip("Vorbis and Opus, for the whole stream")] public int kilobitsPerSecond = 128;
    }
}
```

```csharp
// file: Runtime/LiveLink/KlangLiveLinkProtocol.cs
#nullable enable
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
using System.Runtime.InteropServices;

namespace Klang.LiveLink
{
    public enum KlangLinkMessage : byte
    {
        Hello = 0x01, Auth = 0x02, AuthOk = 0x03, Ping = 0x04, Pong = 0x05, Bye = 0x06,
        Stats = 0x10, Meters = 0x11, Voices = 0x12, Events = 0x13, Paths = 0x14, Portals = 0x15, Names = 0x16,
        Subscribe = 0x20, SetParams = 0x21, ApplySnapshot = 0x22, SetBusFlags = 0x23, SetDsp = 0x24, SetHdr = 0x25,
        SetPortalOpenness = 0x26, RevertAll = 0x2E, Result = 0x2F
    }

    /// <summary>24 bytes, little-endian, in front of every payload.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangLinkHeader
    {
        public const uint MagicValue = 0x4B4E4C4B; // "KLNK" as bytes
        public const byte ProtocolVersion = 1;
        public const int Size = 24, MaxPayload = 262_144;
        public uint Magic;
        public byte Version;
        public KlangLinkMessage Type;
        public ushort Flags;
        /// <summary>Counts up by one per direction.</summary>
        public uint Sequence;
        /// <summary>Bytes after the header.</summary>
        public uint Length;
        /// <summary>CRC-32 (ISO-HDLC) of the payload.</summary>
        public uint Crc32;
        /// <summary>Milliseconds since the sender started.</summary>
        public uint TimeMs;
    }
}
#endif
```

Changes to existing C# types, all additive:

| Type | Addition |
|---|---|
| `KlangError` | `Culled = 55`, for the two `CULLED_*` results. `COOLDOWN` → `CooldownActive`, `POLYPHONY` and `GROUP` → `PolyphonyLimitReached`, `CAPACITY` → `CapacityExceeded` |
| `KlangEventSO` | `audibilityCullDb = −144`, `maxDistance = 0`, `hdrLevelDb = 0`, `limitPerEmitter = false`, `polyphonyGroup = 0`, `modulators : List<KlangModulatorRoute>` |
| `KlangBlendNode` | `linear = false` |
| `KlangMixerSO` | `hdr : KlangHdrSettings` and `polyphonyGroups : List<PolyphonyGroup>` with `id` 1 to 63, `name`, `maxInstances`, `steal` |
| `KlangBankSO` | `media : List<KlangMediaRule>`, `parameters : KlangParametersSO?` |
| `KlangCompiledBank` | `FormatVersion` + 1, new tables for shuffles, routes, modulators, parameters, HDR, polyphony groups, media. Old banks are rebaked: they are never committed |
| `KlangEngineConfig` | `soundfieldOrder = 0` (0 is v0.1), `maxMediaStreams = 16` |
| `KlangSettings` | `liveLink : KlangLiveLinkMode` = `Off`, `Local` or `Network` (9.2) |

The defaults reproduce v0.1, so an existing asset opens and plays as before. Unity writes every serialized field, so the new lines appear once, when the asset is next saved.

### 8.2 Media in a build

Encoded media go into one `KlangMedia` blob per bank, next to the compiled bank. The blob is a table (clip id, storage, offset, bytes, frame counts, loop, RMS) followed by the raw data, 16-byte aligned.

| Where | How it reaches the engine | RAM |
|---|---|---|
| Desktop, iOS: file in `StreamingAssets` | `klang_clip_create_file` with offset and length | heads and rings only |
| Android: inside the APK, no plain path | copied once to `persistentDataPath`, keyed by content hash, then as above | heads and rings only |
| Addressables or AssetBundle: `TextAsset` | `GetData<byte>()` without a managed copy, `klang_clip_create_encoded` with `BORROW` | the compressed bytes stay loaded |
| Web | `TextAsset`; no worker thread, so streams are decoded in `klang_engine_update` with a 2 ms budget per frame | compressed bytes |

With `BORROW` the asset must stay loaded until `CLIP_RELEASED` arrives. The loader owns that rule, not the game.

### 8.3 Asynchronous loading

`IKlangBankLoader` is polled, so it needs neither coroutines nor `Task`. States: `Loading → Ready → Released`, or `Failed` with a `KlangError`.

Per frame the loader does at most **1 ms** of main-thread work: it creates clips until the budget is spent and continues in the next frame. `Play` on an event of a bank that is still loading returns `BankNotLoaded`.

| Assembly | Condition | Content |
|---|---|---|
| `Klang.Runtime` | always | interface, `KlangDirectBankLoader` for direct references |
| `Klang.Addressables` | `versionDefines`: `com.unity.addressables` ≥ 2.0 → `KLANG_ADDRESSABLES` | `KlangAddressablesBankLoader`; keeps the `AsyncOperationHandle` and releases it after the last `CLIP_RELEASED` |
| `Klang.UniTask` | `versionDefines`: `com.cysharp.unitask` ≥ 2.5 → `KLANG_UNITASK` | `LoadAsync(this IKlangBankLoader, KlangId, IProgress<float>?, CancellationToken)` |

Both optional assemblies use `defineConstraints`, so the package compiles without either dependency. Cancelling releases the ticket. UniTask installed as source files has no package entry; such projects set `KLANG_UNITASK` themselves.

### 8.4 Components

| Component | Fields | Work per frame |
|---|---|---|
| `KlangRoomZone` (existing) | new: read-only `RoomId`, 1 to 127, given on registration | none |
| `KlangPortal` | two zones, size, `openness`, loss preset (wood, steel, glass, curtain, custom), optional `Transform` whose hinge angle sets `openness` | sends changes only: 0.5 % openness or 1 mm |
| `KlangRoomTracker` | internal, one per scene | assigns rooms to the listener and to moving emitters by zone priority, 16 emitters per frame in turn, at once after a jump of more than 2 m. Doors are handled by the solver (6.5) |
| `KlangEmitter`, `KlangSpatialSource` (existing) | `room` override | as today |

Loss presets, dB at 125 Hz, 1 kHz, 8 kHz: wood 15, 24, 33; steel 25, 38, 45; glass 18, 30, 36; curtain 1, 4, 10. They are typical values chosen for plausible sound, not measurements of a product.

---

## 9. KlangLiveLink

### 9.1 Shape

A development build runs a small TCP server. Klang Studio connects, receives telemetry and sends parameter overrides. v0.1's read-only `PlayerConnection` profiler stays as the fallback for platforms without sockets (Web).

- The assembly `Klang.LiveLink` has `defineConstraints: ["DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR"]`; Unity 7 has only the second symbol. A release build does not contain it (gate U11.4). Every file is also wrapped in the same `#if`, as a second guard, after `#pragma warning disable UAC0009`: Unity 7 warns about the old symbol.
- Off by default. It starts from the project setting *Live link in development builds*, or with the command line `-klang-livelink`.
- One client at a time. A second one gets `Bye(busy)`.

### 9.2 Reach and safety

| Setting | Binds to | Access |
|---|---|---|
| **Local** (default) | `127.0.0.1:19276` | same machine, or a phone over USB: `adb forward tcp:19276 tcp:19276`, `iproxy 19276 19276` |
| **Network** | all interfaces | needs a shared secret of at least 16 characters, stored in `UserSettings/`, never in an asset. Without one the server does not start |

Handshake: `Hello{protocol, ABI, build id, engine rate, nonce_s[16]}` → `Auth{nonce_c[16], HMAC-SHA256(secret, "klang-link-1 client" ‖ nonce_s ‖ nonce_c)}` → `AuthOk{HMAC-SHA256(secret, "klang-link-1 server" ‖ nonce_c ‖ nonce_s)}`. In local mode the secret may be empty; any program on that machine or phone can then connect, so set one on shared devices. Comparison is constant-time; three failures close the port for 30 s.

The link is authenticated but **not encrypted**, and messages after the handshake carry no signature. It is a tool for a trusted network. Discovery is a UDP broadcast on port 19277 once per second, only in network mode and only when enabled; it contains project name, device name and port.

No message can read or write files, run code or load assets. Payloads are at most 256 KiB, lengths are checked before reading, and unknown types are skipped.

### 9.3 Frames

`KlangLinkHeader` (8.1), then the payload: arrays of ABI structs as they are in memory, little-endian. Client and server compare `klang_struct_size` of every struct in `Hello`; a mismatch ends the session with a readable reason.

| Message | Payload | Rate |
|---|---|---|
| `Stats` | `KlangTelemetrySnapshot` + `KlangEngineStats` | 30 Hz |
| `Meters` | n × `KlangMeterFrame` | 30 Hz |
| `Voices` | n × `KlangVoiceRecord`, loudest first, at most 512 | 30 Hz, 64 by default |
| `Events` | n × `KlangEvent`, for the steal and cull log | as they come, batched per frame |
| `Paths`, `Portals` | voice id + `KlangPathInfo`; `KlangPortalDesc` | 10 Hz, for the selected voices |
| `Names` | id → UTF-8 name, in chunks | once |
| `Subscribe` | bit mask and rates | client |
| `SetParams` | ramp, n × `KlangParamValue`: bus, DSP, send, RTPC, HDR | client, latest wins, at most 60 Hz |
| `SetDsp`, `SetBusFlags`, `ApplySnapshot`, `SetHdr`, `SetPortalOpenness` | the ABI structs | client |
| `RevertAll`, `Result` | none; request sequence and `KlangStatus` | |

With 64 voices, 8 buses, 16 events and 4 paths a tick is 7,016 bytes: 210 kB/s, 1.7 Mbit/s at 30 Hz. When the send buffer is full, the player drops whole telemetry frames and counts them. It never blocks the game.

### 9.4 Threads and memory

The socket thread owns the sockets. The main thread copies telemetry once per frame into one of three preallocated 64 KiB buffers and applies queued overrides before `klang_engine_update`. The audio thread is not involved. After the handshake neither thread allocates managed memory.

### 9.5 Studio

- The device picker in the top bar lists Editor, USB and network targets. The connected target replaces the engine of the profiler, mixer and events tabs; everything edited is marked as an override.
- **Voices**: table with audibility, HDR gain, score, path; a log says why each voice was stolen or refused.
- **CPU**: the eight stages of `stage_us` as a stacked graph over the last 20 s, with the 0.8 ms line. **Loudness**: momentary, short-term, integrated, true peak.
- **Rays**: portal paths and openness in the Scene view, when the same scene is open in the Editor. Positions are world coordinates; a floating-origin game must send its offset.
- **Overrides**: listed with old and new value. *Write to assets* applies them through the normal undo path. Nothing is written without that click. On disconnect the player keeps the overrides for 5 s, then reverts.

---

## 10. Budgets

### 10.1 CPU: 256 frames at 48 kHz, one M4 Max core

G7 measured elapsed time on an Apple M4 Max, macOS arm64, Rust 1.100.1, portable SIMD, load 9.64 / 10.44 / 11.49. Each row uses 1,000 warm-up blocks followed by 20,000 release blocks in N9.3. The scene has 512 total voice slots, an order-2 soundfield, eight direct HRTFs and reflections on 64 voices.

| Real voices | Median (µs) | p95 (µs) | p99 (µs) |
|---:|---:|---:|---:|
| 64 | 323 | 351 | 364 |
| 128 | 445 | 477 | 490 |
| 192 | 583 | 634 | 675 |
| 256 | 725 | 785 | 816 |

The 128-voice threshold is p99 below 800 µs. The default stays at 64 until more than one machine passes. N9.2 measured 5.23× for fixed filters, 5.57× for a moving low-pass and 4.65× with both cutoffs moving. The last case missed the 5× design target. Its executable regression floor is 4×.

### 10.2 Control thread, per update

| Work | Measurement | Target |
|---|---|---|
| Portal search, 36 rooms, 60 portals | 5 µs (prototype) | |
| 64 sources × 2 paths, 8 sweeps and filter fit | 58.333 µs p95 (G7) | p95 < 150 µs |
| `klang_instance_begin`, 1,024 live instances | 0.62 µs p99 at capacity (G7) | p99 < 5 µs |

### 10.3 Memory at 48 kHz

The [combined memory test](../native/klang-bench/tests/g7_memory.rs) enables the order-2 field, event rules, LFO route, HDR, streaming, a portal, SIMD and live voice, stage and path telemetry together. It runs 64 blocks with 64 real voices and 512 total slots available. Stream heads and clip payloads are excluded.

| Measurement | Bytes |
|---|---:|
| Base engine, reported | 12,373,780 |
| Sixteen 16,384-frame stereo rings, included below | 2,097,152 |
| All features, reported by engine | 16,495,364 |
| Net live Rust heap requested from the allocator | 16,495,391 |
| Controller and renderer inline storage | 19,840 |
| **Heap plus inline storage** | **16,515,231** |
| Limit | 16,777,216 |
| Remaining | 261,985 |

The allocator measurement excludes thread stacks, allocator overhead and Unity memory. The engine estimate and measured heap are alternative views of the same allocations.

### 10.4 Latency

| Path | Value |
|---|---|
| Soundfield and direct voices while it is on | + 40 frames = 0.83 ms, reported in `KlangEngineInfo.latency_frames` |
| Head rotation → output | next quantum, 1.33 ms, plus the above |
| Start of a stream clip | next block, from the head cache |
| Return of a virtual stream voice | 100 ms planned, silent until then |
| LiveLink change → audible | ≤ 100 ms (target) |

---

## 11. Acceptance gates

Same rules as `SPEC_03` section 9: command output attached, and a gate that was not run is reported as **"not run"**. All v0.1 gates (N1 to N6, U1 to U7) must still pass with every v0.2 feature switched on. Timings: release build, at least 20,000 blocks after warm-up, CPU model and load average in the report.

### 11.1 Native

| Gate | Test | Pass |
|---|---|---|
| **N7 soundfield** | | |
| N7.1 | Encode then rotate, against encoding the rotated direction; 1,000 random poses, orders 1 and 2 | largest error ≤ 10⁻⁵ |
| N7.2 | Order 2 MagLS, 128 taps, against the direct HRTF on 300 Fibonacci directions, bands as in 2.6 | mean level error ≤ 0.5, 1.5, 1.5, 1.0, 1.0 dB; ILD ≤ 1.0 dB; ITD mean ≤ 40 µs, p95 ≤ 80 µs |
| N7.3 | 64 voices, encode + rotate + decode against 64 direct HRTFs, interleaved in one run | ≥ 5× less time; ≥ 4× with six reflections each |
| N7.4 | Voice changes path (direct ↔ field), listener changes output mode, order changes | dip ≤ 1 dB below 1.5 kHz and ≤ 4 dB above; click rule N6 |
| N7.5 | SFX bus without rack, then with EQ | `soundfield_decodes` = 1 in both; output equal within 0.1 dB with a flat EQ |
| N7.6 | v1.0 session (voices, rack, music, streams) recorded with v0.1 and replayed on v0.2 | difference ≤ −120 dBFS; identical event list |
| **N8 admission and HDR** | | |
| N8.1 | 3.3 with polyphony 8, cooldown 20 ms, cull −45 dB, 400 seeds | never more than 8 live instances; mean voices started 10.2 ± 1.0; no loop culled |
| N8.2 | Table test: each policy × scope × group, ties, stale ids | the victim of 3.2 in every case; one `INSTANCE_ENDED` per instance |
| N8.3 | Trace of the example in 3.4 | W within ±0.5 dB of the closed form at every quantum; explosion at −14 ± 0.5 dBFS RMS; ambience −24 ± 0.5 dB |
| N8.4 | `klang_instance_begin` with 1,024 live instances | p99 < 5 µs, 0 allocations |
| **N9 SIMD batches** | | |
| N9.1 | Random filters, ramps and lane counts 1 to 8: scalar, portable, AVX2 | bit-identical |
| N9.2 | LP + HP including packing against v0.1 scalar | ≥ 5× less time per voice |
| N9.3 | N2 scene with 512 virtual and **128 real** voices, soundfield order 2, 8 direct, 64 with reflections | p99 < 800 µs; also report 64 and 192 |
| N9.4 | N9.3 on a physical x86-64 machine with AVX2 | reported; no threshold yet. Emulation counts for N9.1 only |
| **N10 codecs and streams** | | |
| N10.1a | Independent IMA reference, 89 initial indices × 16 codes, both nibble positions, saturation boundaries, mono and stereo | Bit-exact on valid frames. Reject invalid lengths, reserved bytes and indices. |
| N10.1b | Force ADPCM on all 57 manifest WAVs, left channel at source rate for up to 3 s each | Unweighted median ≥ 30 dB. Publish min, median, max and every score below 25 dB. The former raw minimum gate failed at 19.872 dB on `foot_grass_02.wav`. |
| N10.1c | Auto bake all frames and channels of the same clips. Score decoded payloads against baker input using 10 log₁₀(Σx²/Σ(x−ŷ)²), no alignment or gain changes | Minimum ≥ 25 dB. Exact PCM scores +∞. Reject nonfinite samples and zero-energy mismatches. Below 25 dB, warn with clip and score and store identical PCM. Count direct PCM, fallbacks and retained ADPCM separately. Keep eligible passing clips and forced ADPCM encoded. |
| N10.2 | 8 Vorbis + 8 Opus stereo streams for 60 s in real time, each read delayed by up to 50 ms, pitch 0.5 to 2 | 0 underruns; worker ≤ 10 % of one core |
| N10.3 | Loops at arbitrary points, 1,000 passes; decoded output against the decoded file | sample-aligned; ADPCM and Vorbis bit-equal; Opus ≤ −60 dB difference after the 80 ms pre-roll |
| N10.4 | N1 with 16 streams; system-call trace of the audio thread | 0 allocations, 0 system calls |
| N10.5 | `media_bytes` for 10 stereo streams of 3 minutes, `max_streams = 10` | ≤ 5 MB (as 16-bit PCM: 345.6 MB) |
| N10.6 | Fuzz every decoder and the ADPCM reader, 10 minutes each | no crash, no hang above 100 ms |
| **N11 modulation** | | |
| N11.1 | Seek speed up and down, retarget halfway | value within one quantum step of the ideal line |
| N11.2 | LFO over one hour; droop at 20 Hz | phase error < 10⁻⁶ cycles; ≤ 0.03 dB |
| N11.3 | Blend sweep | power sum within 0.1 dB |
| N11.4 | Shuffle, 10⁶ draws, n = 2 to 64, w = 0 to 8 | no repeat inside the window; counts differ by ≤ 1 |
| N11.5 | Pitch LFO on a voice that is virtual for 10 s, against one that stays real | same sample and fraction |
| N11.6 | 128 voices × 8 routes | ≤ 40 µs per block; click rule N6 at every target |
| **N12 portals** | | |
| N12.1 | 400 random walks each past and through doors in 1 cm steps, rooms set by the host up to 0.2 m late | per step ≤ 2.5 dB in each of three bands, ≤ 4°, path length ≤ 10.5 mm |
| N12.2 | Filter fit, 100 Hz to 10 kHz, δ from −0.05 to 8 m, five openness values | ≤ 3.0 dB for one edge and for leaking doors; ≤ 4.5 dB for two |
| N12.3 | Path length after 8 sweeps against 400, random grids | ≤ 1 cm longer |
| N12.4 | Openness 0 → 1 → 0 in 1 s | level never moves against the door; click rule N6 |
| N12.5 | 10.2 scene | p95 < 150 µs on the control thread, 0 allocations after the first update |

### 11.2 Unity

Host project, 6000.3; U9 and U11 also in a development player.

| Gate | Test | Pass |
|---|---|---|
| **U8 authoring** | (1) Open and save every v0.1 sample asset. (2) JSON round trip of all new fields. (3) 50 bricks through `KlangPhysicsImpact` with the limits of 3.3. (4) U1 scene with 32 modulated events | (1) no diff; (2) identical; (3) ≤ 8 voices at once, refusals return `Culled`, `CooldownActive` or `PolyphonyLimitReached`; (4) 0 B per frame |
| **U9 media and loading** | (1) Bank with 40 minutes of stereo music in 14 clips at 128 kbit/s and 200 short clips. (2) Load and release it 50 times while music plays. (3) Compile with neither, one and both of Addressables and UniTask | (1) native media ≤ 8 MB plus the short clips; (2) ≤ 1 ms main-thread work per frame, no underrun, no leak, no use after release; (3) 0 errors in all four |
| **U10 portals** | Five rooms, six doors, 64 emitters, 32 of them moving, doors animated | main thread p95 < 0.1 ms, 0 B per frame; closing a door lowers a 1 kHz source behind it by the loss of the preset ± 3 dB |
| **U11 LiveLink** | (1) Connect to a development player. (2) Move a bus fader and an EQ band. (3) 10⁵ malformed frames, wrong secrets, dropped connections. (4) Search a release build for `Klang.LiveLink`. (5) 10 minutes connected at 30 Hz | (1) ≤ 2 s; (2) audible in ≤ 100 ms; (3) no crash, game keeps running; (4) not found; (5) 0 B per frame in the player, audio p99 at most 5 % higher |
| **U12 whole system** | (1) v0.1 C# binding with the v0.2 library, and the reverse. (2) 30-minute soak with everything on, U4 collections, scene loads, domain reloads. (3) `KlangCli` validate, bake, render | (1) works; the reverse reports `AbiVersionMismatch`; (2) 0 underruns, `sanitized_samples` = 0, memory flat within 1 MB after the first 5 minutes; (3) same hash twice on one machine |

### 11.3 Listening

Meters find errors. They do not tell whether it sounds right. A person listens, on headphones; an agent reports "metrics only, not listened to" and must not fill in these rows. Files come from `klang-bench` and are loudness-matched within 0.5 LU. At least five listeners, blind, random order:

| Question | Test | Target |
|---|---|---|
| Is the soundfield as good as direct HRTF? | Point at 24 directions, both methods | mean angular error at most 5° larger; front–back confusions at most 10 percentage points more |
| Does a voice audibly switch paths? | Two-interval choice, 40 trials | not told apart: ≤ 25 of 40 correct per listener |
| Are the codecs clean? | MUSHRA with hidden reference: music, water, metal, voice | mean ≥ 80 for Vorbis and Opus at 128 kbit/s and for ADPCM |
| Do doors sound like doors? | Walks with doors opening and closing, comments per file | no jump reported by more than one listener; "comes from the opening" from at least four of five |
| Does HDR help? | Street scene with and without HDR | no pumping reported by more than one listener |

(Guessing gives 26 or more of 40 in only 4 % of cases.) Until this has happened, v0.2 is announced with the sentence "not yet confirmed by listening tests".

---

## 12. Comparison

What v0.2 **would** offer when all gates pass, on Unity desktop projects. No performance claim against any product: no equal test exists (`COMPETITIVE_MATRIX` section 4). *Parity* means the feature covers the common use, not that every option exists.

| Area | Klang v0.2 (target) | FMOD Studio | Wwise | Steam Audio | Verdict |
|---|---|---|---|---|---|
| Many 3D voices, one HRTF decode | Order 1 and 2, plus own HRTF for the loudest | through plug-ins `~` | Ambisonic buses with binaural plug-ins † | [Ambisonics binaural effect](https://valvesoftware.github.io/steam-audio/doc/capi/ambisonics-binaural-effect.html) with a chosen maximum order `~` | Parity in kind. Others go to higher orders |
| Custom HRTF | SOFA, baked offline | depends on the plug-in † | depends on the plug-in † | [SOFA at run time](https://valvesoftware.github.io/steam-audio/doc/capi/guide.html) `~` | Parity in result, behind in convenience |
| Polyphony, cooldown, stealing | Per event, emitter and group; distance and level culling before a voice exists | [Max instances, stealing by age, level or distance, virtualising, cooldown](https://javier-zumer.squarespace.com/blog/2022/2/26/fmod-event-macros) `~` | Playback limits, priorities, virtual voices † | none | Parity |
| HDR mix window | Yes | none found † | [HDR buses with threshold, ratio and release](https://www.audiokinetic.com/en/blog/wwise-hdr-overview-and-best-practices-for-game-mixing) `~` | none | Parity with Wwise in the basic function, without ratio curves; ahead of FMOD's built-in set |
| Codecs and streaming | ADPCM, Vorbis, Opus; sample-exact loops | FADPCM, Vorbis, more; streaming † | ADPCM, Vorbis, Opus; streaming manager † | none | Parity on desktop. No hardware decoders |
| Containers and modulators | Shuffle, sequence, switch, blend, LFO, random, envelope, seek speed | Multi instruments, modulators, seek speed † | Random, sequence, switch, blend containers, modulators † | none | Parity |
| Rooms and portals | One diffracted path per portal, two paths per voice, wall transmission | none built in † | [Rooms, portals, diffraction, transmission, a reverb per room](https://www.audiokinetic.com/en/blog/rooms-and-portals-with-wwise-spatial-audio) `~` | Baked pathing, reflections from geometry † | Ahead of FMOD's built-in set; **behind** Wwise and Steam Audio |
| Live tuning of a build | Mixer, RTPC, HDR, snapshots, voice log, rays; write back to assets | Live update † | Profiler and remote connection, consoles included † | none | Parity on desktop and phones |
| Physical Foley: modal impacts, friction, 16 × 16 material matrix | Built in | build it yourself † | [SoundSeed Impact, Impacter](https://www.audiokinetic.com/products/plugins/impacter/) `~` | none | Ahead as one integrated tool |
| Proximity voice as a source: occlusion, portals, radio, lip-sync levels | Built in | through the API † | through a plug-in † | spatializes the source it is on | Ahead in integration; no network transport |
| Assets in Git, batch CLI, agents | One text asset per event, bake and render from the command line | Project folder, scripting `~` | XML work units, WAAPI `~` | not applicable | Ahead inside Unity |
| Source code and price | MIT, everything | commercial | commercial | Apache-2.0 | Ahead of FMOD and Wwise, equal to Steam Audio |
| Consoles, Unreal, support, track record | **none** | yes † | yes † | no consoles listed | **Behind** |

`COMPETITIVE_MATRIX.md` section 5 stays as it is until the gates pass. The track that closes a gate reports which of its lines may change; the coordinator edits the file.

## 13. Out of scope and known limits

- **Consoles.** PlayStation, Xbox and Switch need licensed SDKs under NDA. Their audio APIs, hardware codecs (ATRAC9, XMA) and 3D audio outputs cannot appear in an open repository. The ABI is plain C and the kernels are plain Rust, so a licensee can port them privately. Nothing here has been tried on a console.
- Object output to Dolby Atmos or Windows Sonic, and speaker layouts above stereo.
- Ambisonic beds, order 3 and above, near-field compensation, head tracking sensors.
- A reverb per room, geometric reflections above order 1, diffraction around objects, baked pathing.
- More than one listener.
- Import from FMOD or Wwise projects.
- An encrypted LiveLink, more than one client, writing assets on the device.
- Streaming on the Web without threads is limited to what fits 2 ms per frame. How many streams that is has not been measured.

## 14. Measurements behind this document

**Machine**: Apple M4 Max, macOS, rustc 1.100.1, release, fat LTO, one codegen unit, 256 frames at 48 kHz. **The machine was busy** (load average 57 to 69 from parallel builds), so times are pessimistic: the v0.1 panner took 6.7 µs in the best round and 7.7 µs in the median. Ratios are safer than absolute values, because all kernels ran interleaved in one process, 700 to 1,500 rounds. Nothing was measured on x86, phones or in Unity. The prototypes are not in the repository; the gates replace them.

| Kernel, 256 frames | Median µs |
|---|---:|
| v0.1 `BinauralPanner`, still / moving | 7.74 / 7.88 |
| v0.1 six reflections to stereo | 3.34 |
| v0.1 LP + HP, scalar, gliding | 3.74 |
| LP + HP in 8 lanes, per voice, gliding / fixed | 0.41 / 0.33 |
| the same with NEON intrinsics and FMA, fixed | 0.43 |
| Pack and unpack, per voice | 0.06 |
| Shelf in 8 lanes, per voice | 0.14 |
| Encode, order 2 / order 1, moving | 0.53 / 0.18 |
| Encode, order 2, still | 0.26 |
| Six reflections to order 1 | 0.93 |
| Rotation, order 2 | 1.59 |
| Decode, 9 channels, 64 / 128 / 256 taps | 12.5 / 27.2 / 56.0 |
| Hermite, scalar / gathered | 0.72 / 0.65 |
| IMA ADPCM, 505 samples | 0.85 |

Codecs: 30 s of two music stems, encoded by ffmpeg (Opus 96 kbit/s target; its own Vorbis encoder), best of 8 passes. Diffraction, portals, admission and HDR: small offline programs with fixed seeds, results quoted where they are used. Vendor facts come from search excerpts of 2026-12-27 and are marked.
