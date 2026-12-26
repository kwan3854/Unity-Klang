#nullable enable
using System.Runtime.InteropServices;

// Mirrors of the structs that ABI 1.1 adds, in header order. The rules are those of KlangNativeStructs.cs.

namespace Klang.Native
{
    /// <summary>Start from klang_soundfield_config_default(). 32 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeSoundfieldConfig
    {
        public uint struct_size;
        public uint order; // 0 = off (as v1.0), 1 or 2; default 2
        public uint decode_mode; // KLANG_DECODE_*, for the built-in table
        public uint taps; // 64, 128 or 256 at 48 kHz, scaled with the sample rate; default 128
        public uint direct_voices; // 0..32 loudest voices keep their own HRTF; default 8
        public uint reflection_order; // 0 = stereo taps as v1.0, 1 = 3D taps; default 1
        public uint reflection_voices; // 0..256 loudest voices with early reflections; default 64
        public uint reserved;
    }

    /// <summary>Floats: ear, then ACN channel, then tap. 32 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeHrtfTableDesc
    {
        public uint struct_size;
        public uint sample_rate; // must equal the engine's
        public uint order; // must equal the soundfield's
        public uint taps; // 16..256, multiple of 16
        public uint flags; // KLANG_HRTF_FLAG_*
        public float latency_frames; // common delay baked into the filters
        public float head_radius_m; // fitted radius, used by the direct voices
        public uint reserved;
    }

    /// <summary>Start from klang_hdr_config_default(). 48 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeHdrConfig
    {
        public uint struct_size;
        public uint flags; // KLANG_HDR_FLAG_*
        public uint bus_mask; // bit n = bus n takes part; default SFX, Foley, Ambience
        public uint reserved;
        public float window_top_db; // -60..0, where the loudest voice lands; default -14
        public float window_size_db; // 12..96, default 40
        public float max_top_db; // window_top_db..60, default 24
        public float strength; // 0..1, default 1
        public float attack_ms; // 90 % rise, 1..200, default 10
        public float hold_ms; // 0..2000, default 100
        public float release_db_per_s; // 1..200, default 20
        public float knee_db; // 1..24, default 6
    }

    /// <summary>Start from klang_event_rules_default(). 64 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeEventRules
    {
        public uint struct_size;
        public uint flags; // KLANG_RULE_FLAG_*
        public uint max_polyphony; // 1..1024, 0 = no limit; default 0
        public uint steal_policy; // KLANG_STEAL_*, default QUIETEST
        public uint scope; // KLANG_SCOPE_*, for polyphony and cooldown
        public uint group; // polyphony group, 0 = none
        public uint priority; // 0..255, added to KlangVoiceCommand.priority - 128
        public float cooldown_ms; // 0..60000
        public float audibility_cull_db; // one-shots predicted below this are not started; <= -144 = off
        public float max_distance_m; // 0 = off
        public float content_rms_db; // level of sources without an RMS table, default -20
        public float hdr_level_db; // -40..60, default 0
        public float steal_fade_ms; // 1..100, default 5
        public fixed uint reserved[3];
    }

    /// <summary>64 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeInstanceDesc
    {
        public uint struct_size;
        public uint @event; // 0..KLANG_MAX_EVENTS-1
        public ulong emitter; // key for KLANG_SCOPE_EMITTER, opaque
        public ulong user_data; // echoed in events of the instance and its voices
        public ulong source; // loudest source, for the level prediction; 0 = content_rms_db
        public uint source_kind; // KLANG_SOURCE_*
        public uint bus;
        public float gain; // predicted linear gain of the loudest layer
        public float occlusion; // 0..1, last known
        public uint flags; // KLANG_INSTANCE_FLAG_*
        public uint room; // 0 = outdoors or unknown
        public uint seed; // for its random modulators, 0 = from the engine seed
        public uint reserved;
    }

    /// <summary>32 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeAdmission
    {
        public uint result; // KLANG_ADMIT_*
        public uint live; // instances of the event in its scope, after this call
        public ulong stolen; // 0 = none
        public float audibility_db;
        public float cooldown_left_ms;
        public fixed uint reserved[2];
    }

    /// <summary>Target += scale * curve(source) + offset. 32 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeModRoute
    {
        public uint source; // KLANG_MOD_SOURCE(...)
        public uint target; // KLANG_MOD_*
        public uint layer_mask; // bit n = layer n
        public uint curve; // curve id or KLANG_CURVE_LINEAR
        public float curve_min; // source value at the first and last curve point
        public float curve_max;
        public float scale;
        public float offset;
    }

    /// <summary>32 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeRtpcDesc
    {
        public uint struct_size;
        public uint flags; // KLANG_RTPC_FLAG_*
        public float min_value;
        public float max_value;
        public float default_value;
        public float seek_up_per_s; // units per second, 0 = jump
        public float seek_down_per_s;
        public uint reserved;
    }

    /// <summary>Start from klang_modulator_desc_default(). 64 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeModulatorDesc
    {
        public uint struct_size;
        public uint kind; // KLANG_MODULATOR_*
        public uint waveform; // KLANG_LFO_*
        public uint flags; // KLANG_MODULATOR_FLAG_*
        public float rate_hz; // 0.001..20, up to 200 with AUDIO_RATE
        public float depth; // output is depth * [-1, 1], envelope depth * [0, 1]
        public float phase; // 0..1
        public float pulse_width; // 0.01..0.99, square
        public float delay_ms;
        public float attack_ms; // LFO: fade-in
        public float hold_ms;
        public float decay_ms;
        public float sustain; // 0..1
        public float release_ms;
        public uint seed;
        public uint reserved;
    }

    /// <summary>Start from klang_streaming_config_default(). 32 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeStreamingConfig
    {
        public uint struct_size;
        public uint flags; // must be 0
        public uint max_streams; // 0..32 playing at once, default 16
        public uint ring_frames; // power of two, 2^13..2^18, default 2^15
        public uint refill_frames; // 256..ring/4, default 4096
        public float head_ms; // 50..1000 decoded start kept in memory, default 200
        public fixed uint reserved[2];
    }

    /// <summary>64 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeEncodedClipDesc
    {
        public uint struct_size;
        public uint storage; // KLANG_STORAGE_*, not PCM_RAM: that is klang_clip_create
        public uint flags; // KLANG_ENCODED_FLAG_*
        public uint channels; // 1 or 2
        public uint sample_rate; // 48000 for Opus
        public float rms_db; // average level, for voice scoring
        public ulong frame_count; // exact; codec delay and padding excluded
        public ulong loop_start_frame; // inclusive
        public ulong loop_end_frame; // exclusive, 0 = frame_count
        public ulong user_data;
        public fixed uint reserved[2];
    }

    /// <summary>80 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativePortalDesc
    {
        public uint id; // 1..KLANG_MAX_PORTALS
        public uint room_a;
        public uint room_b;
        public uint flags; // must be 0
        public fixed float center[3];
        public fixed float right[3]; // unit, along the width
        public fixed float up[3]; // unit, along the height
        public float half_width_m; // 0 removes the portal
        public float half_height_m;
        public float openness; // 0..1
        public fixed float loss_db[3]; // transmission loss when closed, at 125 Hz, 1 kHz and 8 kHz
        public uint reserved;
    }

    /// <summary>104 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativePathInfo
    {
        public uint kind; // KLANG_PATH_*
        public uint portal_count;
        public fixed uint portals[4]; // listener first
        public fixed float points[12]; // crossing point in each portal
        public fixed float apparent_position[3];
        public float length_m;
        public float bend_deg; // sum of the turning angles
        public fixed float loss_db[3]; // at 125 Hz, 1 kHz and 8 kHz
    }

    /// <summary>136 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeEngineStats
    {
        public uint struct_size;
        public uint instances_live;
        public ulong instances_started;
        public ulong instances_culled;
        public ulong instances_cooldown;
        public ulong instances_rejected; // polyphony, group or capacity
        public ulong instances_stolen;
        public ulong stream_underruns;
        public ulong stream_bytes_read;
        public ulong media_bytes; // clips, heads and rings
        public uint streams_active;
        public uint direct_voices;
        public uint soundfield_voices;
        public uint soundfield_decodes; // per block
        public float stream_fill_min; // emptiest active ring, 0..1
        public float hdr_window_top_db;
        public fixed float stage_us[8]; // sources, filters, spatial, reflections, decode, buses, master, control
        public uint portal_paths;
        public uint reserved;
    }

    /// <summary>72 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeVoiceRecord
    {
        public ulong voice;
        public ulong user_data; // of the instance when the voice has one
        public ulong source;
        public uint state; // KLANG_VOICE_STATE_*
        public uint source_kind;
        public uint bus;
        public uint spatial; // KLANG_SPATIAL_* actually used
        public fixed float position[3];
        public float distance_m;
        public float audibility_db; // before HDR
        public float hdr_gain_db;
        public float score;
        public float age_s;
    }
}
