#nullable enable
using System.Runtime.InteropServices;

// Mirrors of the klang.h structs in header order: same field names, no padding. "Native" replaces the "Klang" prefix,
// because the public API has types with the same names. KlangEngineLifecycleTests compares every offset with the header.

namespace Klang.Native
{
    /// <summary>24 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeBusParams
    {
        public float gain;
        public float width; // 0 = mono, 1 = unchanged, 2 = wide
        public float balance; // -1..1
        public float ramp_ms;
        public uint flags; // KLANG_BUS_FLAG_*
        public uint reserved;
    }

    /// <summary>16 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeSendParams
    {
        public float gain; // 0 removes the send once the ramp ends
        public float ramp_ms;
        public uint flags; // KLANG_SEND_FLAG_*
        public uint reserved;
    }

    /// <summary>Start from klang_dsp_params_default(). 88 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeDspParams
    {
        public uint kind; // KLANG_DSP_*
        public uint flags;
        public uint mode; // kind-specific
        public uint key_bus; // sidechain key, KLANG_BUS_NONE = own input
        public float wet;
        public float ramp_ms;
        public fixed float p[16]; // KLANG_<KIND>_P_*
    }

    /// <summary>8 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeParamValue
    {
        public uint param; // KLANG_PARAM(...)
        public float value;
    }

    /// <summary>24 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeSnapshotTransition
    {
        public float weight; // target weight, 0..1
        public float duration_ms;
        public uint curve; // KLANG_FADE_S_CURVE or KLANG_FADE_LINEAR
        public uint quantize; // KLANG_QUANTIZE_*
        public ulong start_sample;
    }

    /// <summary>32 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeMusicClockDesc
    {
        public double bpm; // quarter notes per minute, 20..400
        public uint beats_per_bar; // 1..32
        public uint beat_unit; // 1, 2, 4, 8 or 16
        public uint subdivisions; // per beat, 1..16
        public uint flags; // must be 0
        public ulong origin_sample; // bar 0 beat 0, 0 = next rendered frame
    }

    /// <summary>16 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeMusicMarker
    {
        public ulong frame;
        public uint marker_id;
        public uint flags;
    }

    /// <summary>168 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeMusicTrackDesc
    {
        public uint struct_size;
        public uint stem_count; // 1..8, stems share length and sample rate
        public uint marker_count; // 0..256
        public uint bus;
        public double bpm;
        public uint beats_per_bar;
        public uint beat_unit;
        public uint subdivisions;
        public uint reserved;
        public ulong first_downbeat_frame;
        public ulong loop_start_frame;
        public ulong loop_end_frame; // 0 = no loop
        public fixed ulong stems[8];
        public fixed float stem_gain[8];
        public ulong user_data;
    }

    /// <summary>48 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeMusicTransition
    {
        public ulong track; // 0 = stop the music
        public uint quantize;
        public uint fade_curve;
        public float fade_in_ms;
        public float fade_out_ms;
        public ulong stinger; // 0 = none; starts at the transition point
        public float stinger_gain;
        public uint sync_position; // 1 = enter at the same bar and beat, 0 = at entry_marker
        public uint exit_marker; // for NEXT_MARKER, 0 = any
        public uint entry_marker; // 0 = track start
    }

    /// <summary>64 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeMusicPosition
    {
        public ulong track;
        public ulong sample_time; // all fields describe this instant
        public ulong next_beat_sample;
        public ulong next_bar_sample;
        public double bpm;
        public uint bar;
        public uint beat;
        public uint subdivision;
        public uint running;
        public float beat_phase; // 0..1
        public uint reserved;
    }

    /// <summary>64 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeEvent
    {
        public uint kind; // KLANG_EVENT_*
        public uint detail;
        public ulong sample_time;
        public ulong voice;
        public ulong user_data;
        public ulong track;
        public uint bar;
        public uint beat;
        public uint subdivision;
        public uint marker_id;
        public float value;
        public uint reserved;
    }

    /// <summary>-144 dB / LUFS means silence. 64 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeMeterFrame
    {
        public ulong sample_time;
        public uint bus;
        public uint reserved;
        public float rms_l; // linear
        public float rms_r;
        public float peak_l;
        public float peak_r;
        public float true_peak_l;
        public float true_peak_r;
        public float lufs_momentary;
        public float lufs_short_term;
        public float lufs_integrated;
        public float gain_reduction_db; // >= 0
        public fixed float reserved_f[2];
    }

    /// <summary>48 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeVoiceEnvelope
    {
        public ulong voice;
        public ulong sample_time;
        public ulong user_data;
        public float rms;
        public float peak;
        public float pitch_hz; // 0 = unvoiced
        public float pitch_confidence;
        public uint speaking; // voice-activity gate open
        public uint reserved;
    }

    /// <summary>144 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeTelemetrySnapshot
    {
        public ulong sample_clock;
        public ulong render_calls;
        public ulong sanitized_samples; // NaN or Inf replaced by silence; must stay 0
        public ulong voices_stolen;
        public ulong commands_processed;
        public ulong commands_rejected;
        public ulong telemetry_dropped;
        public ulong pcm_underruns;
        public uint real_voices;
        public uint virtual_voices;
        public uint active_pcm_streams;
        public uint active_buses;
        public uint command_ring_high_water;
        public uint telemetry_ring_high_water;
        public uint last_render_frames;
        public uint reserved;
        public float cpu_us_last;
        public float cpu_us_average;
        public float cpu_us_peak;
        public float cpu_load; // render time / block duration
        public float lufs_momentary;
        public float lufs_short_term;
        public float lufs_integrated;
        public float true_peak_db; // highest since creation
        public float limiter_reduction_db;
        public fixed float reserved_f[3];
    }
}
