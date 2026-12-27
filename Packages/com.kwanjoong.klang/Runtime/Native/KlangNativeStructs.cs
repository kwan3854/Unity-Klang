#nullable enable
using System.Runtime.InteropServices;

// Mirrors of the klang.h structs in header order: same field names, no padding. "Native" replaces the "Klang" prefix,
// because the public API has types with the same names. KlangEngineLifecycleTests compares every offset with the header.

namespace Klang.Native
{
    /// <summary>Start from klang_engine_config_default(). 96 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeEngineConfig
    {
        public uint struct_size;
        public uint abi_version;
        public uint sample_rate; // 22050..192000, default 48000
        public uint flags; // KLANG_ENGINE_FLAG_*
        public uint max_virtual_voices; // real..512, default 512
        public uint max_real_voices; // 64..128, or 256 when abi_version has minor >= 1; default 64
        public uint max_clips; // 1..4096, default 1024
        public uint max_pcm_streams; // 0..64, default 32
        public uint max_synth_patches; // 0..1024, default 128
        public uint max_music_tracks; // 0..64, default 16
        public uint telemetry_rate_hz; // 10..120, default 60
        public float limiter_ceiling_db; // -12..-0.3 dBTP, default -0.3
        public float limiter_release_ms; // 10..1000, default 80
        public float master_gain; // 0..4, default 1
        public ulong random_seed; // same seed and same commands give the same output
        public uint tier; // KlangCapabilityTier, previously reserved[0]
        public fixed uint reserved[7];
    }

    /// <summary>64 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeEngineInfo
    {
        public uint abi_version;
        public uint sample_rate;
        public uint latency_frames; // master lookahead: input to output
        public uint quantum_frames;
        public ulong capabilities;
        public ulong memory_bytes; // heap owned by the engine, excluding clip PCM
        public uint max_virtual_voices;
        public uint max_real_voices;
        public uint max_buses;
        public uint command_ring_capacity;
        public uint telemetry_ring_capacity;
        public fixed uint reserved[3];
    }

    /// <summary>56 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeClipDesc
    {
        public uint struct_size;
        public uint format; // KLANG_FORMAT_*
        public uint channels; // 1 or 2, interleaved
        public uint flags; // KLANG_CLIP_FLAG_*
        public uint sample_rate;
        public uint reserved;
        public ulong frame_count; // 1..2^32-1
        public ulong loop_start_frame; // inclusive
        public ulong loop_end_frame; // exclusive, 0 = frame_count
        public ulong user_data;
    }

    /// <summary>32 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativePcmStreamDesc
    {
        public uint struct_size;
        public uint sample_rate; // 8000..192000
        public uint channels; // 1 or 2, interleaved
        public uint flags; // KLANG_PCM_FLAG_*
        public uint capacity_frames; // rounded up to a power of two, at most 2^18
        public float target_latency_ms; // prefill before audio starts and after an underrun
        public ulong user_data;
    }

    /// <summary>Custom modal body. 224 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeSynthPatchDesc
    {
        public uint struct_size;
        public uint mode_count; // 1..16
        public uint base_material; // KLANG_MATERIAL_*
        public uint reserved;
        public fixed float freq_hz[16];
        public fixed float gain[16];
        public fixed float t60_s[16];
        public float contact_ms;
        public float noise_gain;
        public float reference_mass_kg; // mass at which freq_hz holds; pitch follows m^(-1/3)
        public float body_gain;
    }

    /// <summary>Start from klang_voice_command_default(). 128 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeVoiceCommand
    {
        public uint kind; // KLANG_VOICE_CMD_*
        public uint flags; // KLANG_VOICE_FLAG_*
        public ulong voice; // PLAY writes the new id here
        public ulong source; // KlangClipId, KlangSynthId or KlangPcmStreamId, by source_kind
        public uint source_kind; // KLANG_SOURCE_*
        public uint bus;
        public ulong start_sample; // engine sample clock, 0 = as soon as possible
        public ulong stop_sample; // 0 = none
        public ulong source_offset_frames;
        public int loop_count; // extra passes, -1 = forever
        public uint priority; // 0..255, 255 = most important, default 128
        public float gain; // 0..4
        public float pitch; // 0.125..8
        public float pan; // -1..1, 2D voices
        public float width; // 0..2, stereo sources
        public float fade_in_ms;
        public float fade_out_ms;
        public uint fade_curve; // KLANG_FADE_*
        public float lowpass_hz; // >= 20000 = off
        public float highpass_hz; // <= 10 = off
        public float reverb_send; // 0..4 to KLANG_BUS_REVERB_SEND, post-spatial
        public float delay_send; // 0..4 to KLANG_BUS_DELAY_SEND
        public float ramp_ms; // SET_PARAMS smoothing, default 10
        public ulong user_data; // echoed in events and envelopes
        public uint quantize; // KLANG_QUANTIZE_*, snaps start or stop to the music clock
        public uint param_mask; // KLANG_VOICE_PARAM_*
    }

    /// <summary>24 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeVoiceState
    {
        public uint state; // KLANG_VOICE_STATE_*
        public uint reserved;
        public ulong playhead_q32; // source frames, unsigned Q32.32
        public float audibility_db;
        public float rms;
    }

    /// <summary>96 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeSpatialParams
    {
        public fixed float position[3];
        public fixed float velocity[3]; // m/s, for Doppler
        public fixed float forward[3]; // emission axis
        public float min_distance_m;
        public float max_distance_m;
        public float rolloff_factor;
        public uint rolloff; // KLANG_ROLLOFF_*
        public float doppler_factor;
        public float spread_deg;
        public float spatial_blend; // 0 = 2D, 1 = 3D
        public float cone_inner_deg;
        public float cone_outer_deg;
        public float cone_outer_gain;
        public float air_absorption; // 0 = off, 1 = physical
        public float source_radius_m;
        public uint mode; // KLANG_SPATIAL_*
        public uint rolloff_curve; // index for KLANG_ROLLOFF_CUSTOM
        public uint reserved;
    }

    /// <summary>64 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeListenerParams
    {
        public fixed float position[3];
        public fixed float velocity[3];
        public fixed float forward[3];
        public fixed float up[3];
        public float head_radius_m; // default 0.0875
        public uint output_mode; // KLANG_LISTENER_*
        public fixed uint reserved[2];
    }

    /// <summary>160 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct NativeAcousticState
    {
        public fixed float wall_distance_m[6];
        public fixed float wall_absorption[6]; // 0..1 at 1 kHz
        public float room_volume_m3;
        public float rt60_s;
        public float direct_occlusion; // 0 = clear, 1 = blocked
        public float transmission_lpf_hz; // of what gets through; fades out below an occlusion of 0.25
        public fixed float tap_delay_ms[6];
        public fixed float tap_gain[6];
        public fixed float tap_pan[6]; // -1..1
        public float early_gain;
        public float late_gain;
        public float hf_ratio; // RT60 at 5 kHz / RT60
        public float pre_delay_ms;
        public float blend_ms; // time to reach this state
        public uint reserved;
    }

    /// <summary>64 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeModalTrigger
    {
        public uint striker_material;
        public uint target_material;
        public uint surface_modifier; // defined by SPEC_02
        public uint max_modes; // 0 = patch default
        public float velocity_mps;
        public float mass_kg;
        public float hardness; // 0..1
        public float strike_position; // 0..1
        public float size_scale;
        public float damping_scale;
        public float brightness;
        public float wetness; // 0..1
        public ulong strike_sample; // 0 = as soon as possible
        public float gain;
        public uint seed;
    }

    /// <summary>Latest value wins. 80 bytes.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NativeContinuousSynthParams
    {
        public uint model; // KLANG_CONTINUOUS_*
        public uint body_material;
        public uint surface_material;
        public uint flags;
        public float slide_speed_mps;
        public float normal_force_n;
        public float roughness; // 0..1
        public float tension; // 0..1
        public float flow_rate_lps;
        public float splash_litres;
        public float nozzle_pressure_kpa;
        public float turbulence; // 0..1
        public float pitch_hz;
        public float syllable_rate_hz;
        public float formant_shift; // ratio
        public float breathiness; // 0..1
        public uint phrase; // defined by SPEC_02
        public uint emotion; // defined by SPEC_02
        public float smoothing_ms;
        public float gain;
    }
}
