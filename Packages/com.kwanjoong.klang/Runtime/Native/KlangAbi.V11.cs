#nullable enable

// Constants that ABI 1.1 adds, in header order. KlangAbi.cs has the frozen ones of v1.0.

namespace Klang.Native
{
    internal static partial class KlangAbi
    {
        internal const uint KLANG_MAX_REAL_VOICES_1_1 = 256; // accepted when KlangEngineConfig.abi_version has minor >= 1
        internal const uint KLANG_MAX_SOUNDFIELD_ORDER = 2;
        internal const uint KLANG_MAX_SOUNDFIELD_CHANNELS = 9;
        internal const uint KLANG_MAX_HRTF_TAPS = 256;
        internal const uint KLANG_MAX_EVENTS = 4096;
        internal const uint KLANG_MAX_INSTANCES = 1024;
        internal const uint KLANG_MAX_LAYERS = 32;
        internal const uint KLANG_MAX_ROUTES = 32; // per event
        internal const uint KLANG_MAX_RTPCS = 256;
        internal const uint KLANG_MAX_INSTANCE_RTPCS = 16; // distinct instance RTPCs one event may use
        internal const uint KLANG_MAX_MODULATORS = 256;
        internal const uint KLANG_MAX_INSTANCE_MODULATORS = 8; // distinct modulators one event may use
        internal const uint KLANG_MAX_CURVES = 256;
        internal const uint KLANG_CURVE_POINTS = 64;
        internal const uint KLANG_CURVE_LINEAR = 0x7FFFFFFF; // no curve: use the source value itself
        internal const uint KLANG_MAX_POLYPHONY_GROUPS = 64; // ids 1..63, 0 = none
        internal const uint KLANG_MAX_STREAMS = 32;
        internal const uint KLANG_MAX_PORTALS = 256;
        internal const uint KLANG_MAX_ROOMS = 128; // ids 1..127, 0 = outdoors
        internal const uint KLANG_MAX_PATH_PORTALS = 4;
        internal const uint KLANG_MAX_VOICE_PATHS = 2;

        internal const uint KLANG_CAP_SOUNDFIELD = 1 << 16;
        internal const uint KLANG_CAP_HRTF_TABLE = 1 << 17;
        internal const uint KLANG_CAP_EVENT_INSTANCES = 1 << 18;
        internal const uint KLANG_CAP_HDR = 1 << 19;
        internal const uint KLANG_CAP_ENCODED_CLIPS = 1 << 20; // ADPCM and the streaming worker
        internal const uint KLANG_CAP_CODEC_VORBIS = 1 << 21;
        internal const uint KLANG_CAP_CODEC_OPUS = 1 << 22;
        internal const uint KLANG_CAP_MODULATION = 1 << 23;
        internal const uint KLANG_CAP_PORTALS = 1 << 24;
        internal const uint KLANG_CAP_SIMD_BATCH = 1 << 25;
        internal const uint KLANG_CAP_LIVE_TELEMETRY = 1 << 26;

        internal const uint KLANG_VOICE_FLAG_INSTANCE = 1 << 7; // user_data is KLANG_INSTANCE_VOICE(...)

        internal const uint KLANG_SPATIAL_SOUNDFIELD = 3;
        internal const uint KLANG_SPATIAL_HRTF_DIRECT = 4;

        internal const uint KLANG_DECODE_MAGLS = 0;
        internal const uint KLANG_DECODE_DUAL_BAND = 1;

        internal const uint KLANG_HRTF_FLAG_SYMMETRIC = 1 << 0; // one FIR per channel, right ear mirrored

        internal const uint KLANG_STEAL_REJECT = 0;
        internal const uint KLANG_STEAL_OLDEST = 1;
        internal const uint KLANG_STEAL_QUIETEST = 2;
        internal const uint KLANG_STEAL_FURTHEST = 3;

        internal const uint KLANG_SCOPE_GLOBAL = 0;
        internal const uint KLANG_SCOPE_EMITTER = 1;

        internal const uint KLANG_RULE_FLAG_CULL_LOOPS = 1 << 0;
        internal const uint KLANG_RULE_FLAG_KEEP_OPEN = 1 << 1;

        internal const uint KLANG_ADMIT_OK = 0;
        internal const uint KLANG_ADMIT_STOLE = 1;
        internal const uint KLANG_ADMIT_CULLED_DISTANCE = 2;
        internal const uint KLANG_ADMIT_CULLED_AUDIBILITY = 3;
        internal const uint KLANG_ADMIT_COOLDOWN = 4;
        internal const uint KLANG_ADMIT_POLYPHONY = 5;
        internal const uint KLANG_ADMIT_GROUP = 6;
        internal const uint KLANG_ADMIT_CAPACITY = 7;

        internal const uint KLANG_INSTANCE_FLAG_LOOP = 1 << 0;

        internal const uint KLANG_HDR_FLAG_ENABLE = 1 << 0;

        internal const uint KLANG_MOD_SOURCE_CONSTANT = 0;
        internal const uint KLANG_MOD_SOURCE_RTPC = 1;
        internal const uint KLANG_MOD_SOURCE_MODULATOR = 2;
        internal const uint KLANG_MOD_SOURCE_BUILTIN = 3;

        internal const uint KLANG_BUILTIN_DISTANCE_M = 0;
        internal const uint KLANG_BUILTIN_AZIMUTH_DEG = 1;
        internal const uint KLANG_BUILTIN_ELEVATION_DEG = 2;
        internal const uint KLANG_BUILTIN_SPEED_MPS = 3;
        internal const uint KLANG_BUILTIN_OCCLUSION = 4;
        internal const uint KLANG_BUILTIN_AGE_S = 5;

        internal const uint KLANG_MOD_GAIN_DB = 1;
        internal const uint KLANG_MOD_PITCH_SEMITONES = 2;
        internal const uint KLANG_MOD_LOWPASS_OCTAVES = 3;
        internal const uint KLANG_MOD_HIGHPASS_OCTAVES = 4;
        internal const uint KLANG_MOD_PAN = 5;
        internal const uint KLANG_MOD_WIDTH = 6;
        internal const uint KLANG_MOD_REVERB_SEND_DB = 7;
        internal const uint KLANG_MOD_DELAY_SEND_DB = 8;
        internal const uint KLANG_MOD_SPREAD_DEG = 9;
        internal const uint KLANG_MOD_HDR_LEVEL_DB = 10;
        internal const uint KLANG_MOD_WEIGHT = 11; // linear, multiplies; every other target adds

        internal const uint KLANG_RTPC_FLAG_INSTANCE = 1 << 0; // one value per instance; otherwise one value per engine

        internal const uint KLANG_MODULATOR_LFO = 1;
        internal const uint KLANG_MODULATOR_RANDOM = 2;
        internal const uint KLANG_MODULATOR_ENVELOPE = 3;

        internal const uint KLANG_LFO_SINE = 0;
        internal const uint KLANG_LFO_TRIANGLE = 1;
        internal const uint KLANG_LFO_SQUARE = 2;
        internal const uint KLANG_LFO_SAW = 3;
        internal const uint KLANG_LFO_SAMPLE_HOLD = 4;
        internal const uint KLANG_LFO_SMOOTH_RANDOM = 5;

        internal const uint KLANG_MODULATOR_FLAG_FREE_RUN = 1 << 0; // phase from the sample clock, not from the start
        internal const uint KLANG_MODULATOR_FLAG_AUDIO_RATE = 1 << 1; // sine or triangle, KLANG_MOD_GAIN_DB routes only

        internal const uint KLANG_STORAGE_PCM_RAM = 0;
        internal const uint KLANG_STORAGE_ADPCM_RAM = 1;
        internal const uint KLANG_STORAGE_VORBIS_STREAM = 2;
        internal const uint KLANG_STORAGE_OPUS_STREAM = 3;

        internal const uint KLANG_ENCODED_FLAG_BORROW = 1 << 0; // keep the bytes alive until KLANG_EVENT_CLIP_RELEASED

        internal const uint KLANG_PATH_DIRECT = 0;
        internal const uint KLANG_PATH_PORTAL = 1;
        internal const uint KLANG_PATH_TRANSMISSION = 2;

        internal const uint KLANG_LIVE_FLAG_VOICES = 1 << 0;
        internal const uint KLANG_LIVE_FLAG_STAGES = 1 << 1;
        internal const uint KLANG_LIVE_FLAG_PATHS = 1 << 2;

        // KLANG_PARAM(KLANG_TARGET_RTPC, 0, 0, rtpc) and KLANG_PARAM(KLANG_TARGET_HDR, 0, 0, KLANG_HDR_P_*)
        internal const uint KLANG_TARGET_RTPC = 5;
        internal const uint KLANG_TARGET_HDR = 6;

        internal const uint KLANG_HDR_P_WINDOW_TOP_DB = 0;
        internal const uint KLANG_HDR_P_WINDOW_SIZE_DB = 1;
        internal const uint KLANG_HDR_P_STRENGTH = 2;

        internal const uint KLANG_EVENT_INSTANCE_ENDED = 13; // detail = KLANG_END_*, user_data = KlangInstanceDesc.user_data
        internal const uint KLANG_EVENT_CLIP_READY = 14; // detail = 0, or the negated KlangStatus; user_data of the clip
        internal const uint KLANG_EVENT_STREAM_UNDERRUN = 15; // value = missing frames

        internal const uint KLANG_END_STOLEN = 5;

        /// <summary>KLANG_INSTANCE_VOICE: user_data of a voice that belongs to an instance; layer 0 to 31.</summary>
        internal static ulong InstanceVoice(ulong instance, uint layer) => instance | ((ulong)layer << 56);

        /// <summary>KLANG_MOD_SOURCE: where a modulation route reads its value.</summary>
        internal static uint ModSource(uint kind, uint index) => (kind << 24) | index;
    }
}
