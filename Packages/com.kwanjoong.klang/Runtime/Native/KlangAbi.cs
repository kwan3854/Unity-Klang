#nullable enable

// Constants of klang.h under their C names, so either side can be found with one search. KlangAbi.V11.cs has those of v1.1.
// KlangEngineLifecycleTests reads the header and fails when a name or value differs.

namespace Klang.Native
{
    internal static partial class KlangAbi
    {
        internal const uint KLANG_ABI_VERSION = 0x00010002; // major << 16 | minor
        internal const uint KLANG_INVALID_ID = 0;
        internal const uint KLANG_MAX_ENGINES = 8;
        internal const uint KLANG_MAX_VIRTUAL_VOICES = 512;
        internal const uint KLANG_MIN_REAL_VOICES = 64;
        internal const uint KLANG_MAX_REAL_VOICES = 128;
        internal const uint KLANG_MAX_BUSES = 32;
        internal const uint KLANG_MAX_SENDS_PER_BUS = 4;
        internal const uint KLANG_MAX_DSP_SLOTS = 8;
        internal const uint KLANG_DSP_PARAM_COUNT = 16;
        internal const uint KLANG_MAX_MODES = 16;
        internal const uint KLANG_MAX_MUSIC_STEMS = 8;
        internal const uint KLANG_MAX_SNAPSHOTS = 64;
        internal const uint KLANG_MAX_SNAPSHOT_PARAMS = 256;
        internal const uint KLANG_ROLLOFF_CURVES = 16;
        internal const uint KLANG_ROLLOFF_CURVE_POINTS = 32;
        internal const uint KLANG_COMMAND_RING_CAPACITY = 4096;
        internal const uint KLANG_COMMAND_RING_RESERVE = 256; // only stop/release traffic may use the last entries
        internal const uint KLANG_TELEMETRY_RING_CAPACITY = 2048;
        internal const uint KLANG_TELEMETRY_RING_RESERVE = 256; // only discrete events may use the last entries
        internal const uint KLANG_QUANTUM_FRAMES = 64;
        internal const uint KLANG_MAX_OUTPUT_CHANNELS = 8;
        internal const uint KLANG_SYNTH_BUILTIN_BASE = 0x100;

        internal const int KLANG_STATUS_OK = 0;
        internal const int KLANG_STATUS_INVALID_ENGINE = -1;
        internal const int KLANG_STATUS_INVALID_ARGUMENT = -2;
        internal const int KLANG_STATUS_NULL_POINTER = -3;
        internal const int KLANG_STATUS_INVALID_HANDLE = -4;
        internal const int KLANG_STATUS_COMMAND_RING_FULL = -5;
        internal const int KLANG_STATUS_VOICE_LIMIT = -6;
        internal const int KLANG_STATUS_CAPACITY_EXCEEDED = -7;
        internal const int KLANG_STATUS_UNSUPPORTED_FORMAT = -8;
        internal const int KLANG_STATUS_ABI_MISMATCH = -9;
        internal const int KLANG_STATUS_RENDER_BUSY = -10;
        internal const int KLANG_STATUS_OUT_OF_MEMORY = -11;
        internal const int KLANG_STATUS_INVALID_STATE = -12;
        internal const int KLANG_STATUS_NOT_IMPLEMENTED = -13;
        internal const int KLANG_STATUS_FORCE_I32 = 0x7FFFFFFF;

        // klang_capabilities() bits. A clear bit means the matching calls return NOT_IMPLEMENTED.
        internal const uint KLANG_CAP_RENDER = 1 << 0;
        internal const uint KLANG_CAP_TEST_TONE = 1 << 1;
        internal const uint KLANG_CAP_MUSIC_CLOCK = 1 << 2;
        internal const uint KLANG_CAP_MASTER_LIMITER = 1 << 3;
        internal const uint KLANG_CAP_MASTER_METER = 1 << 4;
        internal const uint KLANG_CAP_CLIP_VOICES = 1 << 5;
        internal const uint KLANG_CAP_PCM_STREAMS = 1 << 6;
        internal const uint KLANG_CAP_MODAL_SYNTH = 1 << 7;
        internal const uint KLANG_CAP_CONTINUOUS_SYNTH = 1 << 8;
        internal const uint KLANG_CAP_SPATIAL = 1 << 9;
        internal const uint KLANG_CAP_ACOUSTICS = 1 << 10;
        internal const uint KLANG_CAP_MIXER_GRAPH = 1 << 11;
        internal const uint KLANG_CAP_DSP_RACK = 1 << 12;
        internal const uint KLANG_CAP_SNAPSHOTS = 1 << 13;
        internal const uint KLANG_CAP_MUSIC_TRACKS = 1 << 14;
        internal const uint KLANG_CAP_VOICE_ENVELOPES = 1 << 15;

        internal const uint KLANG_BUS_MASTER = 0;
        internal const uint KLANG_BUS_MUSIC = 1;
        internal const uint KLANG_BUS_SFX = 2;
        internal const uint KLANG_BUS_FOLEY = 3;
        internal const uint KLANG_BUS_VOICE = 4;
        internal const uint KLANG_BUS_AMBIENCE = 5;
        internal const uint KLANG_BUS_REVERB_SEND = 6;
        internal const uint KLANG_BUS_DELAY_SEND = 7;
        internal const uint KLANG_BUS_FIRST_CUSTOM = 8;
        internal const uint KLANG_BUS_NONE = 0x7FFFFFFF;

        internal const uint KLANG_CAP_TIERS = 1 << 27;
        internal const uint KLANG_CAP_CLIP_END_FADE = 1 << 28;
        internal const uint KLANG_CAP_OUTPUT_RATE = 1 << 29;
        internal const uint KLANG_VOICE_FLAG_FADE_AT_END = 1 << 8;
        internal const uint KLANG_TIER_FULL = 0;
        internal const uint KLANG_TIER_HANDHELD_LITE = 1;
        internal const uint KLANG_TIER_ULTRA_COMPACT = 2;
        internal const uint KLANG_ENGINE_FLAG_TEST_TONE = 1 << 0;

        // 1 kHz, -20 dBFS peak sine into Master
        internal const uint KLANG_FORMAT_F32 = 1;
        internal const uint KLANG_FORMAT_I16 = 2;

        internal const uint KLANG_CLIP_FLAG_BORROW_PCM = 1 << 0; // caller keeps the PCM alive until KLANG_EVENT_CLIP_RELEASED
        internal const uint KLANG_CLIP_FLAG_HQ_2X = 1 << 1; // store a 2x prefiltered copy: far lower imaging, 2x memory
        internal const uint KLANG_CLIP_FLAG_PITCH_MIPS = 1 << 2; // octave mips, alias-free above 2x pitch, +87.5 % memory

        internal const uint KLANG_PCM_FLAG_VOICE_CHAT = 1 << 0;

        // jitter buffer with clock-drift compensation
        internal const uint KLANG_SOURCE_CLIP = 1;
        internal const uint KLANG_SOURCE_MODAL = 2;
        internal const uint KLANG_SOURCE_CONTINUOUS = 3;
        internal const uint KLANG_SOURCE_PCM_STREAM = 4;

        internal const uint KLANG_VOICE_CMD_PLAY = 1;
        internal const uint KLANG_VOICE_CMD_STOP = 2; // fade_out_ms, at stop_sample
        internal const uint KLANG_VOICE_CMD_SET_PARAMS = 3; // fields selected by param_mask, over ramp_ms
        internal const uint KLANG_VOICE_CMD_PAUSE = 4;
        internal const uint KLANG_VOICE_CMD_RESUME = 5;
        internal const uint KLANG_VOICE_CMD_SEEK = 6; // source_offset_frames
        internal const uint KLANG_VOICE_CMD_STOP_BUS = 7; // every voice routed to bus or below it

        internal const uint KLANG_VOICE_FLAG_SPATIAL = 1 << 0;
        internal const uint KLANG_VOICE_FLAG_EMIT_ENVELOPE = 1 << 1;
        internal const uint KLANG_VOICE_FLAG_NEVER_VIRTUAL = 1 << 2;
        internal const uint KLANG_VOICE_FLAG_END_WHEN_INAUDIBLE = 1 << 3;
        internal const uint KLANG_VOICE_FLAG_CATCH_UP = 1 << 4; // late start skips into the source to stay in sync
        internal const uint KLANG_VOICE_FLAG_HARD_CUT = 1 << 5; // disables the 1 ms minimum edge fade
        internal const uint KLANG_VOICE_FLAG_START_PAUSED = 1 << 6;

        internal const uint KLANG_VOICE_PARAM_GAIN = 1 << 0;
        internal const uint KLANG_VOICE_PARAM_PITCH = 1 << 1;
        internal const uint KLANG_VOICE_PARAM_PAN = 1 << 2;
        internal const uint KLANG_VOICE_PARAM_WIDTH = 1 << 3;
        internal const uint KLANG_VOICE_PARAM_LOWPASS = 1 << 4;
        internal const uint KLANG_VOICE_PARAM_HIGHPASS = 1 << 5;
        internal const uint KLANG_VOICE_PARAM_REVERB_SEND = 1 << 6;
        internal const uint KLANG_VOICE_PARAM_DELAY_SEND = 1 << 7;
        internal const uint KLANG_VOICE_PARAM_PRIORITY = 1 << 8;
        internal const uint KLANG_VOICE_PARAM_BUS = 1 << 9;
        internal const uint KLANG_VOICE_PARAM_LOOP_COUNT = 1 << 10;

        internal const uint KLANG_VOICE_STATE_ENDED = 0;
        internal const uint KLANG_VOICE_STATE_PENDING = 1;
        internal const uint KLANG_VOICE_STATE_REAL = 2;
        internal const uint KLANG_VOICE_STATE_VIRTUAL = 3;
        internal const uint KLANG_VOICE_STATE_PAUSED = 4;

        internal const uint KLANG_FADE_EQUAL_POWER = 0;
        internal const uint KLANG_FADE_S_CURVE = 1;
        internal const uint KLANG_FADE_LINEAR = 2;

        internal const uint KLANG_QUANTIZE_IMMEDIATE = 0;
        internal const uint KLANG_QUANTIZE_NEXT_BEAT = 1;
        internal const uint KLANG_QUANTIZE_NEXT_BAR = 2;
        internal const uint KLANG_QUANTIZE_NEXT_MARKER = 3;

        internal const uint KLANG_SPATIAL_2D = 0;
        internal const uint KLANG_SPATIAL_STEREO_PAN = 1;
        internal const uint KLANG_SPATIAL_HRTF = 2;

        internal const uint KLANG_ROLLOFF_INVERSE_SQUARE = 0;
        internal const uint KLANG_ROLLOFF_LOG = 1;
        internal const uint KLANG_ROLLOFF_LINEAR = 2;
        internal const uint KLANG_ROLLOFF_CUSTOM = 3;

        internal const uint KLANG_LISTENER_HEADPHONES = 0;
        internal const uint KLANG_LISTENER_SPEAKERS = 1;

        internal const uint KLANG_MATERIAL_WOOD_SOFT = 0;
        internal const uint KLANG_MATERIAL_WOOD_HARD = 1;
        internal const uint KLANG_MATERIAL_HOLLOW_PLANK = 2;
        internal const uint KLANG_MATERIAL_ENAMEL_POT = 3;
        internal const uint KLANG_MATERIAL_THIN_TIN = 4;
        internal const uint KLANG_MATERIAL_HEAVY_STEEL = 5;
        internal const uint KLANG_MATERIAL_PLASTIC_HARD = 6;
        internal const uint KLANG_MATERIAL_RUBBER = 7;
        internal const uint KLANG_MATERIAL_CLAY_SKIN_SLAP = 8;
        internal const uint KLANG_MATERIAL_CLOTH_WOOL = 9;
        internal const uint KLANG_MATERIAL_PLASTER_WALL = 10;
        internal const uint KLANG_MATERIAL_STONE_CONCRETE = 11;
        internal const uint KLANG_MATERIAL_CERAMIC_GLASS = 12;
        internal const uint KLANG_MATERIAL_GRASS_FOLIAGE = 13;
        internal const uint KLANG_MATERIAL_GRAVEL_DIRT = 14;
        internal const uint KLANG_MATERIAL_WATER_SURFACE = 15;
        internal const uint KLANG_MATERIAL_COUNT = 16;

        internal const uint KLANG_CONTINUOUS_FRICTION = 0;
        internal const uint KLANG_CONTINUOUS_ROPE_CREAK = 1;
        internal const uint KLANG_CONTINUOUS_WATER = 2;
        internal const uint KLANG_CONTINUOUS_WIND = 3;
        internal const uint KLANG_CONTINUOUS_AIR_JET = 4;
        internal const uint KLANG_CONTINUOUS_GIBBERISH = 5;

        internal const uint KLANG_BUS_FLAG_MUTE = 1 << 0;
        internal const uint KLANG_BUS_FLAG_SOLO = 1 << 1;
        internal const uint KLANG_BUS_FLAG_BYPASS_RACK = 1 << 2;

        internal const uint KLANG_SEND_FLAG_PRE_FADER = 1 << 0;

        internal const uint KLANG_DSP_NONE = 0;
        internal const uint KLANG_DSP_EQ4 = 1;
        internal const uint KLANG_DSP_COMPRESSOR = 2;
        internal const uint KLANG_DSP_GATE = 3;
        internal const uint KLANG_DSP_DUCKER = 4;
        internal const uint KLANG_DSP_REVERB = 5;
        internal const uint KLANG_DSP_DELAY = 6;
        internal const uint KLANG_DSP_SATURATOR = 7;
        internal const uint KLANG_DSP_RADIO = 8;
        internal const uint KLANG_DSP_CHORUS = 9;

        internal const uint KLANG_DSP_FLAG_BYPASS = 1 << 0;
        internal const uint KLANG_DSP_FLAG_FOLLOW_ACOUSTICS = 1 << 1;

        // EQ4: mode packs four 8-bit band types, band 0 in the low byte. Params are per band.
        internal const uint KLANG_EQ_BAND_OFF = 0;
        internal const uint KLANG_EQ_BAND_LOWPASS = 1;
        internal const uint KLANG_EQ_BAND_HIGHPASS = 2;
        internal const uint KLANG_EQ_BAND_BANDPASS = 3;
        internal const uint KLANG_EQ_BAND_PEAK = 4;
        internal const uint KLANG_EQ_BAND_LOW_SHELF = 5;
        internal const uint KLANG_EQ_BAND_HIGH_SHELF = 6;

        internal const uint KLANG_EQ_P_FREQ_HZ = 0;
        internal const uint KLANG_EQ_P_GAIN_DB = 1;
        internal const uint KLANG_EQ_P_Q = 2;
        internal const uint KLANG_EQ_P_STRIDE = 4;

        internal const uint KLANG_COMP_MODE_RMS = 0;
        internal const uint KLANG_COMP_MODE_PEAK = 1;

        internal const uint KLANG_COMP_P_THRESHOLD_DB = 0;
        internal const uint KLANG_COMP_P_RATIO = 1;
        internal const uint KLANG_COMP_P_KNEE_DB = 2;
        internal const uint KLANG_COMP_P_ATTACK_MS = 3;
        internal const uint KLANG_COMP_P_HOLD_MS = 4;
        internal const uint KLANG_COMP_P_RELEASE_MS = 5;
        internal const uint KLANG_COMP_P_MAKEUP_DB = 6;
        internal const uint KLANG_COMP_P_KEY_HPF_HZ = 7;
        internal const uint KLANG_COMP_P_RMS_WINDOW_MS = 8;

        internal const uint KLANG_GATE_P_THRESHOLD_DB = 0;
        internal const uint KLANG_GATE_P_HYSTERESIS_DB = 1;
        internal const uint KLANG_GATE_P_RANGE_DB = 2;
        internal const uint KLANG_GATE_P_ATTACK_MS = 3;
        internal const uint KLANG_GATE_P_HOLD_MS = 4;
        internal const uint KLANG_GATE_P_RELEASE_MS = 5;
        internal const uint KLANG_GATE_P_KEY_HPF_HZ = 6;

        internal const uint KLANG_DUCK_P_THRESHOLD_DB = 0;
        internal const uint KLANG_DUCK_P_DUCK_DB = 1;
        internal const uint KLANG_DUCK_P_ATTACK_MS = 2;
        internal const uint KLANG_DUCK_P_HOLD_MS = 3;
        internal const uint KLANG_DUCK_P_RELEASE_MS = 4;
        internal const uint KLANG_DUCK_P_KEY_HPF_HZ = 5;

        internal const uint KLANG_REVERB_P_RT60_S = 0;
        internal const uint KLANG_REVERB_P_PRE_DELAY_MS = 1;
        internal const uint KLANG_REVERB_P_ROOM_SIZE = 2;
        internal const uint KLANG_REVERB_P_HF_RATIO = 3;
        internal const uint KLANG_REVERB_P_LOW_CUT_HZ = 4;
        internal const uint KLANG_REVERB_P_EARLY_GAIN = 5;
        internal const uint KLANG_REVERB_P_LATE_GAIN = 6;
        internal const uint KLANG_REVERB_P_DIFFUSION = 7;
        internal const uint KLANG_REVERB_P_WIDTH = 8;
        internal const uint KLANG_REVERB_P_MOD_DEPTH = 9;

        internal const uint KLANG_DELAY_MODE_STEREO = 0;
        internal const uint KLANG_DELAY_MODE_PING_PONG = 1;
        internal const uint KLANG_DELAY_MODE_TAPE = 2;

        internal const uint KLANG_DELAY_P_TIME_L_MS = 0;
        internal const uint KLANG_DELAY_P_TIME_R_MS = 1;
        internal const uint KLANG_DELAY_P_FEEDBACK = 2;
        internal const uint KLANG_DELAY_P_LOWPASS_HZ = 3;
        internal const uint KLANG_DELAY_P_HIGHPASS_HZ = 4;
        internal const uint KLANG_DELAY_P_DRIVE_DB = 5;
        internal const uint KLANG_DELAY_P_WOW_DEPTH_MS = 6;
        internal const uint KLANG_DELAY_P_WOW_RATE_HZ = 7;
        internal const uint KLANG_DELAY_P_SYNC_BEATS = 8;

        internal const uint KLANG_SAT_P_DRIVE_DB = 0;
        internal const uint KLANG_SAT_P_BIAS = 1;
        internal const uint KLANG_SAT_P_OUTPUT_DB = 2;
        internal const uint KLANG_SAT_P_TONE_HZ = 3;

        internal const uint KLANG_RADIO_P_LOW_HZ = 0;
        internal const uint KLANG_RADIO_P_HIGH_HZ = 1;
        internal const uint KLANG_RADIO_P_BITS = 2;
        internal const uint KLANG_RADIO_P_HOLD_RATE_HZ = 3;
        internal const uint KLANG_RADIO_P_NOISE_DB = 4;
        internal const uint KLANG_RADIO_P_DRIVE_DB = 5;

        internal const uint KLANG_CHORUS_P_RATE_HZ = 0;
        internal const uint KLANG_CHORUS_P_DEPTH_MS = 1;
        internal const uint KLANG_CHORUS_P_DELAY_MS = 2;
        internal const uint KLANG_CHORUS_P_FEEDBACK = 3;
        internal const uint KLANG_CHORUS_P_PHASE_DEG = 4;

        internal const uint KLANG_TARGET_BUS = 1;
        internal const uint KLANG_TARGET_DSP = 2;
        internal const uint KLANG_TARGET_SEND = 3;
        internal const uint KLANG_TARGET_ENGINE = 4;

        internal const uint KLANG_BUS_P_GAIN = 0;
        internal const uint KLANG_BUS_P_WIDTH = 1;
        internal const uint KLANG_BUS_P_BALANCE = 2;

        internal const uint KLANG_DSP_P_WET = 16;

        // DSP index 0..15 is p[index], 16 is wet
        internal const uint KLANG_ENGINE_P_MASTER_GAIN = 0;
        internal const uint KLANG_ENGINE_P_LIMITER_CEILING_DB = 1;
        internal const uint KLANG_ENGINE_P_LIMITER_RELEASE_MS = 2;

        internal const uint KLANG_EVENT_VOICE_STARTED = 1;
        internal const uint KLANG_EVENT_VOICE_ENDED = 2; // detail = KLANG_END_*
        internal const uint KLANG_EVENT_VOICE_VIRTUALIZED = 3;
        internal const uint KLANG_EVENT_VOICE_REALIZED = 4;
        internal const uint KLANG_EVENT_VOICE_LATE_START = 5; // value = lateness in frames
        internal const uint KLANG_EVENT_CLIP_RELEASED = 6; // user_data = KlangClipDesc.user_data
        internal const uint KLANG_EVENT_MUSIC_SUBDIVISION = 7;
        internal const uint KLANG_EVENT_MUSIC_BEAT = 8;
        internal const uint KLANG_EVENT_MUSIC_BAR = 9;
        internal const uint KLANG_EVENT_MUSIC_MARKER = 10;
        internal const uint KLANG_EVENT_MUSIC_TRANSITION = 11;
        internal const uint KLANG_EVENT_PCM_UNDERRUN = 12;

        internal const uint KLANG_END_FINISHED = 0;
        internal const uint KLANG_END_STOPPED = 1;
        internal const uint KLANG_END_INAUDIBLE = 2;
        internal const uint KLANG_END_REPLACED = 3;
        internal const uint KLANG_END_SOURCE_DESTROYED = 4;

        /// <summary>KLANG_PARAM: the address of one automatable value.</summary>
        internal static uint Param(uint target, uint bus, uint slot, uint index) => (target << 24) | (bus << 16) | (slot << 8) | index;
    }
}
