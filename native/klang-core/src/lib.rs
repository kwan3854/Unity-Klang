//! Real-time core of Unity-Klang: ABI types, wait-free transport, reference DSP kernels and the
//! engine shell. `docs/SPEC_01_DSP_AND_ABI.md` is the contract; section numbers below refer to it.
//!
//! Everything reachable from [`engine::Renderer::render_interleaved`] is allocation-free, lock-free,
//! syscall-free and panic-free. Constructors run on the control thread and may allocate.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

/// Mirror of `klang.h`. The header documents each field; `klang-ffi` tests that both agree.
#[allow(missing_docs)]
pub mod abi {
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

    pub type KlangEngineHandle = u64;
    pub type KlangVoiceId = u64;
    pub type KlangClipId = u64;
    pub type KlangSynthId = u64;
    pub type KlangPcmStreamId = u64;
    pub type KlangMusicTrackId = u64;
    pub type KlangBusId = u32;

    abi_consts! {
        KLANG_ABI_VERSION = 0x00010000;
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
            reserved: [u32; 8],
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
    }
}

/// Real-time thread hygiene (section 1).
pub mod rt {
    use core::marker::PhantomData;

    /// Flushes denormals to zero on this thread until dropped, then restores the caller's mode.
    #[derive(Debug)]
    pub struct FpGuard {
        saved: u64,
        _not_send: PhantomData<*const ()>,
    }

    impl FpGuard {
        #[inline(always)]
        pub fn enter() -> Self {
            let saved = read_fp_control();
            write_fp_control(saved | FLUSH_BITS);
            Self {
                saved,
                _not_send: PhantomData,
            }
        }
    }

    impl Drop for FpGuard {
        #[inline(always)]
        fn drop(&mut self) {
            write_fp_control(self.saved);
        }
    }

    /// FPCR.FZ on AArch64; MXCSR FTZ and DAZ on x86-64; nothing elsewhere (wasm has no control).
    const FLUSH_BITS: u64 = if cfg!(target_arch = "aarch64") {
        1 << 24
    } else if cfg!(target_arch = "x86_64") {
        1 << 15 | 1 << 6
    } else {
        0
    };

    #[cfg(target_arch = "aarch64")]
    #[inline(always)]
    fn read_fp_control() -> u64 {
        let value: u64;
        // SAFETY: reading FPCR has no side effects and is allowed in user mode.
        unsafe { core::arch::asm!("mrs {}, fpcr", out(reg) value, options(nomem, nostack)) };
        value
    }

    #[cfg(target_arch = "aarch64")]
    #[inline(always)]
    fn write_fp_control(value: u64) {
        // SAFETY: only the flush-to-zero bit ever differs from the caller's value. The missing
        // `nomem` keeps the compiler from moving memory-visible float work across the switch.
        unsafe { core::arch::asm!("msr fpcr, {}", in(reg) value, options(nostack)) };
    }

    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn read_fp_control() -> u64 {
        let mut value = 0u32;
        // SAFETY: stores MXCSR into a live local.
        unsafe { core::arch::asm!("stmxcsr [{}]", in(reg) &mut value, options(nostack)) };
        u64::from(value)
    }

    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn write_fp_control(value: u64) {
        let value = value as u32;
        // SAFETY: only FTZ and DAZ ever differ from the caller's value; no exception is unmasked.
        unsafe { core::arch::asm!("ldmxcsr [{}]", in(reg) &value, options(nostack)) };
    }

    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    fn read_fp_control() -> u64 {
        0
    }

    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    fn write_fp_control(_: u64) {}

    /// Replaces NaN and infinity by silence and returns how many samples were bad. A non-zero
    /// count means the producing module must also reset its state (section 1.4).
    #[inline]
    pub fn sanitize(buffer: &mut [f32]) -> u32 {
        let mut bad = 0u32;
        for sample in buffer {
            let finite = sample.is_finite();
            bad += u32::from(!finite);
            *sample = if finite { *sample } else { 0.0 };
        }
        bad
    }

    /// Hardware tick counter, read with one user-mode instruction (0 where there is none).
    #[inline(always)]
    pub fn ticks() -> u64 {
        #[cfg(target_arch = "aarch64")]
        {
            let value: u64;
            // SAFETY: CNTVCT_EL0 is readable from user mode on every supported AArch64 OS.
            unsafe {
                core::arch::asm!("mrs {}, cntvct_el0", out(reg) value, options(nomem, nostack))
            };
            value
        }
        #[cfg(target_arch = "x86_64")]
        {
            // SAFETY: RDTSC is baseline on x86-64.
            unsafe { core::arch::x86_64::_rdtsc() }
        }
        #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
        0
    }

    /// Measures the [`ticks`] rate against the OS clock. Control thread only; takes about 2 ms.
    pub fn microseconds_per_tick() -> f64 {
        let clock = std::time::Instant::now();
        let start = ticks();
        while clock.elapsed().as_micros() < 2_000 {
            core::hint::spin_loop();
        }
        let elapsed = ticks().wrapping_sub(start);
        if elapsed == 0 {
            0.0
        } else {
            clock.elapsed().as_secs_f64() * 1e6 / elapsed as f64
        }
    }
}

/// Wait-free transport between the control and audio threads (section 2).
pub mod sync {
    use core::cell::UnsafeCell;
    use core::mem::MaybeUninit;
    use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
    use std::sync::Arc;

    /// Keeps the two ring indices off each other's cache line (128 bytes on Apple silicon).
    #[repr(align(128))]
    #[derive(Debug)]
    struct CacheLine<T>(T);

    struct Ring<T, const N: usize> {
        slots: Box<[UnsafeCell<MaybeUninit<T>>]>,
        head: CacheLine<AtomicUsize>,
        tail: CacheLine<AtomicUsize>,
    }

    // SAFETY: a slot is written only by the producer before it publishes `tail` and read only by
    // the consumer before it publishes `head`, so no slot is ever accessed from both sides at once.
    unsafe impl<T: Send, const N: usize> Sync for Ring<T, N> {}

    /// Writing end. Not cloneable: the ring has exactly one producer.
    pub struct Producer<T, const N: usize> {
        ring: Arc<Ring<T, N>>,
        tail: usize,
        cached_head: usize,
        high_water: usize,
    }

    /// Reading end. Not cloneable: the ring has exactly one consumer.
    pub struct Consumer<T, const N: usize> {
        ring: Arc<Ring<T, N>>,
        head: usize,
        cached_tail: usize,
    }

    impl<T, const N: usize> core::fmt::Debug for Producer<T, N> {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("Producer")
                .field("capacity", &N)
                .finish_non_exhaustive()
        }
    }

    impl<T, const N: usize> core::fmt::Debug for Consumer<T, N> {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("Consumer")
                .field("capacity", &N)
                .finish_non_exhaustive()
        }
    }

    /// Creates a ring of exactly `N` entries, `N` a power of two.
    pub fn ring<T: Copy + Send, const N: usize>() -> (Producer<T, N>, Consumer<T, N>) {
        const { assert!(N.is_power_of_two()) };
        let ring = Arc::new(Ring {
            slots: (0..N)
                .map(|_| UnsafeCell::new(MaybeUninit::uninit()))
                .collect(),
            head: CacheLine(AtomicUsize::new(0)),
            tail: CacheLine(AtomicUsize::new(0)),
        });
        (
            Producer {
                ring: Arc::clone(&ring),
                tail: 0,
                cached_head: 0,
                high_water: 0,
            },
            Consumer {
                ring,
                head: 0,
                cached_tail: 0,
            },
        )
    }

    impl<T: Copy + Send, const N: usize> Producer<T, N> {
        /// Pushes all of `items` or none. Refuses if fewer than `reserve` entries would stay free,
        /// which keeps headroom for traffic that must not be lost (it passes 0). The consumer sees
        /// the batch at once.
        #[inline]
        pub fn push_all(&mut self, items: &[T], reserve: usize) -> bool {
            let needed = items.len().saturating_add(reserve);
            if N - self.tail.wrapping_sub(self.cached_head) < needed {
                self.cached_head = self.ring.head.0.load(Ordering::Acquire);
                if N - self.tail.wrapping_sub(self.cached_head) < needed {
                    return false;
                }
            }
            for (offset, item) in items.iter().enumerate() {
                let index = self.tail.wrapping_add(offset) & (N - 1);
                // SAFETY: `index < N == slots.len()`, and the free-space check above proves the
                // consumer has finished with this slot.
                unsafe { (*self.ring.slots.get_unchecked(index).get()).write(*item) };
            }
            self.tail = self.tail.wrapping_add(items.len());
            self.high_water = self
                .high_water
                .max(self.tail.wrapping_sub(self.cached_head));
            self.ring.tail.0.store(self.tail, Ordering::Release);
            true
        }

        #[inline]
        pub fn push(&mut self, item: T, reserve: usize) -> bool {
            self.push_all(core::slice::from_ref(&item), reserve)
        }

        /// Largest fill level seen, an upper bound because the head is cached.
        pub fn high_water(&self) -> usize {
            self.high_water
        }
    }

    impl<T: Copy + Send, const N: usize> Consumer<T, N> {
        #[inline]
        pub fn pop(&mut self) -> Option<T> {
            if self.head == self.cached_tail {
                self.cached_tail = self.ring.tail.0.load(Ordering::Acquire);
                if self.head == self.cached_tail {
                    return None;
                }
            }
            let index = self.head & (N - 1);
            // SAFETY: `index < N == slots.len()`, and `head != tail` proves the producer has
            // initialised and published this slot.
            let item = unsafe { (*self.ring.slots.get_unchecked(index).get()).assume_init_read() };
            self.head = self.head.wrapping_add(1);
            self.ring.head.0.store(self.head, Ordering::Release);
            Some(item)
        }

        /// Entries published so far and not yet read.
        #[inline]
        pub fn len(&mut self) -> usize {
            self.cached_tail = self.ring.tail.0.load(Ordering::Acquire);
            self.cached_tail.wrapping_sub(self.head)
        }

        pub fn is_empty(&mut self) -> bool {
            self.len() == 0
        }
    }

    const FRESH: u32 = 4;

    struct Triple<T> {
        slots: [UnsafeCell<T>; 3],
        /// Index of the middle slot, plus `FRESH` when the writer has published since the last read.
        middle: CacheLine<AtomicU32>,
    }

    // SAFETY: writer, reader and `middle` always hold three different slot indices, and slots
    // change hands only through the atomic swap on `middle`.
    unsafe impl<T: Send> Sync for Triple<T> {}

    /// Writing end of a latest-value mailbox. Never waits and never fails.
    pub struct MailboxWriter<T> {
        shared: Arc<Triple<T>>,
        back: u32,
    }

    /// Reading end of a latest-value mailbox. Never waits and never sees a torn value.
    pub struct MailboxReader<T> {
        shared: Arc<Triple<T>>,
        front: u32,
    }

    impl<T> core::fmt::Debug for MailboxWriter<T> {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("MailboxWriter").finish_non_exhaustive()
        }
    }

    impl<T> core::fmt::Debug for MailboxReader<T> {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("MailboxReader").finish_non_exhaustive()
        }
    }

    /// Mailbox for continuous state, where only the newest value matters.
    pub fn mailbox<T: Copy + Send>(initial: T) -> (MailboxWriter<T>, MailboxReader<T>) {
        let shared = Arc::new(Triple {
            slots: [
                UnsafeCell::new(initial),
                UnsafeCell::new(initial),
                UnsafeCell::new(initial),
            ],
            middle: CacheLine(AtomicU32::new(1)),
        });
        (
            MailboxWriter {
                shared: Arc::clone(&shared),
                back: 0,
            },
            MailboxReader { shared, front: 2 },
        )
    }

    impl<T: Copy + Send> MailboxWriter<T> {
        #[inline]
        pub fn publish(&mut self, value: T) {
            // SAFETY: `back` is 0..=2 and owned by the writer until the swap below.
            unsafe { *self.shared.slots.get_unchecked(self.back as usize).get() = value };
            self.back = self
                .shared
                .middle
                .0
                .swap(self.back | FRESH, Ordering::AcqRel)
                & 3;
        }
    }

    impl<T: Copy + Send> MailboxReader<T> {
        /// Newest published value, or the previous one if nothing new arrived.
        #[inline]
        pub fn read(&mut self) -> T {
            if self.shared.middle.0.load(Ordering::Relaxed) & FRESH != 0 {
                self.front = self.shared.middle.0.swap(self.front, Ordering::AcqRel) & 3;
            }
            // SAFETY: `front` is 0..=2 and owned by the reader until its next swap.
            unsafe { *self.shared.slots.get_unchecked(self.front as usize).get() }
        }
    }
}

/// Default parameter blocks returned by the `klang_*_default` functions.
pub mod defaults {
    use crate::abi::*;

    pub fn voice_command() -> KlangVoiceCommand {
        KlangVoiceCommand {
            kind: KLANG_VOICE_CMD_PLAY,
            source_kind: KLANG_SOURCE_CLIP,
            bus: KLANG_BUS_SFX,
            priority: 128,
            gain: 1.0,
            pitch: 1.0,
            width: 1.0,
            fade_out_ms: 5.0,
            lowpass_hz: 22_000.0,
            ramp_ms: 10.0,
            ..Default::default()
        }
    }

    pub fn spatial() -> KlangSpatialParams {
        KlangSpatialParams {
            forward: [0.0, 0.0, 1.0],
            min_distance_m: 1.0,
            max_distance_m: 50.0,
            rolloff_factor: 1.0,
            doppler_factor: 1.0,
            spatial_blend: 1.0,
            cone_inner_deg: 360.0,
            cone_outer_deg: 360.0,
            cone_outer_gain: 1.0,
            air_absorption: 1.0,
            mode: KLANG_SPATIAL_HRTF,
            ..Default::default()
        }
    }

    /// `None` for an unknown kind.
    pub fn dsp(kind: u32) -> Option<KlangDspParams> {
        let (mode, wet, values): (u32, f32, &[f32]) = match kind {
            KLANG_DSP_NONE => (0, 1.0, &[]),
            KLANG_DSP_EQ4 => (
                KLANG_EQ_BAND_LOW_SHELF
                    | KLANG_EQ_BAND_PEAK << 8
                    | KLANG_EQ_BAND_PEAK << 16
                    | KLANG_EQ_BAND_HIGH_SHELF << 24,
                1.0,
                &[
                    100.0, 0.0, 0.707, 0.0, 500.0, 0.0, 1.0, 0.0, 3000.0, 0.0, 1.0, 0.0, 10_000.0,
                    0.0, 0.707, 0.0,
                ],
            ),
            KLANG_DSP_COMPRESSOR => (
                KLANG_COMP_MODE_RMS,
                1.0,
                &[-18.0, 3.0, 6.0, 10.0, 0.0, 120.0, 0.0, 20.0, 10.0],
            ),
            KLANG_DSP_GATE => (0, 1.0, &[-50.0, 6.0, -60.0, 1.0, 50.0, 150.0, 20.0]),
            KLANG_DSP_DUCKER => (0, 1.0, &[-35.0, -9.0, 40.0, 150.0, 400.0, 80.0]),
            KLANG_DSP_REVERB => (
                0,
                1.0,
                &[1.2, 20.0, 1.0, 0.5, 120.0, 1.0, 1.0, 0.7, 1.0, 0.2],
            ),
            KLANG_DSP_DELAY => (
                KLANG_DELAY_MODE_PING_PONG,
                1.0,
                &[375.0, 375.0, 0.35, 6000.0, 120.0, 0.0, 0.0, 0.5, 0.0],
            ),
            KLANG_DSP_SATURATOR => (0, 1.0, &[6.0, 0.0, 0.0, 16_000.0]),
            KLANG_DSP_RADIO => (0, 1.0, &[300.0, 3400.0, 10.0, 11_025.0, -60.0, 6.0]),
            KLANG_DSP_CHORUS => (0, 0.5, &[0.6, 3.0, 12.0, 0.1, 90.0]),
            _ => return None,
        };
        let mut params = KlangDspParams {
            kind,
            mode,
            wet,
            ramp_ms: 20.0,
            key_bus: KLANG_BUS_NONE,
            ..Default::default()
        };
        for (slot, value) in params.p.iter_mut().zip(values) {
            *slot = *value;
        }
        Some(params)
    }
}

/// Reference kernels: the normative form of the formulas in sections 4 to 6.
pub mod dsp {
    use core::f32::consts::FRAC_PI_2;
    use core::f64::consts::PI;

    /// Level reported for silence.
    pub const SILENCE_DB: f32 = -144.0;

    #[inline]
    pub fn db_to_gain(db: f32) -> f32 {
        10f32.powf(db * 0.05)
    }

    #[inline]
    pub fn gain_to_db(gain: f32) -> f32 {
        if gain > 6.31e-8 {
            20.0 * gain.log10()
        } else {
            SILENCE_DB
        }
    }

    /// One-pole coefficient that closes 90 % of the distance to its target in `ms`.
    pub fn t90_coefficient(ms: f32, sample_rate: f32) -> f32 {
        1.0 - (-core::f32::consts::LN_10 / (ms.max(0.01) * 0.001 * sample_rate)).exp()
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Fade {
        EqualPower,
        SCurve,
        Linear,
    }

    impl Fade {
        pub fn from_abi(value: u32) -> Option<Self> {
            match value {
                0 => Some(Self::EqualPower),
                1 => Some(Self::SCurve),
                2 => Some(Self::Linear),
                _ => None,
            }
        }

        /// Fade-in gain at `t` in 0..=1. The matching fade-out is `gain(1.0 - t)`.
        #[inline]
        pub fn gain(self, t: f32) -> f32 {
            let t = t.clamp(0.0, 1.0);
            match self {
                Self::EqualPower => (t * FRAC_PI_2).sin(),
                Self::SCurve => t * t * (3.0 - 2.0 * t),
                Self::Linear => t,
            }
        }
    }

    /// Source position in unsigned Q32.32 frames. All arithmetic is integer, so a virtual voice
    /// advanced in closed form lands on exactly the position a real voice would have reached.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Playhead {
        pub position: u64,
        pub step: u64,
    }

    impl Playhead {
        /// Q32.32 step for a pitch ratio, including sample-rate conversion.
        pub fn step_for(pitch: f32, source_rate: u32, engine_rate: u32) -> u64 {
            let ratio = f64::from(pitch) * f64::from(source_rate) / f64::from(engine_rate.max(1));
            (ratio * 4_294_967_296.0).round() as u64
        }

        /// Advances `frames` samples while the step changes by `delta` after every sample.
        #[inline]
        pub fn advance(&mut self, frames: u64, delta: i64) {
            let pairs = (frames.wrapping_mul(frames.wrapping_sub(1)) / 2) as i64;
            self.position = self
                .position
                .wrapping_add(self.step.wrapping_mul(frames))
                .wrapping_add_signed(delta.wrapping_mul(pairs));
            self.step = self
                .step
                .wrapping_add_signed(delta.wrapping_mul(frames as i64));
        }

        /// Wraps into the loop `start..end` (whole frames) and returns the number of wraps.
        #[inline]
        pub fn wrap(&mut self, start: u32, end: u32) -> u64 {
            let (start, end) = (u64::from(start) << 32, u64::from(end) << 32);
            if self.position < end || end <= start {
                return 0;
            }
            let length = end - start;
            let past = self.position - start;
            self.position = start + past % length;
            past / length
        }

        #[inline]
        pub fn frame(self) -> u32 {
            (self.position >> 32) as u32
        }

        #[inline]
        pub fn fraction(self) -> f32 {
            (self.position as u32 >> 8) as f32 * (1.0 / 16_777_216.0)
        }
    }

    /// 4-point cubic Hermite (Catmull-Rom) between `x0` and `x1`; returns `x0` exactly at `t == 0`.
    #[inline(always)]
    pub fn hermite4(t: f32, xm1: f32, x0: f32, x1: f32, x2: f32) -> f32 {
        let c1 = 0.5 * (x1 - xm1);
        let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
        let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
        ((c3 * t + c2) * t + c1) * t + x0
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum SvfKind {
        LowPass,
        HighPass,
        BandPass,
        Peak,
        LowShelf,
        HighShelf,
    }

    /// Target of the trapezoidal (zero-delay-feedback) state-variable filter.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct SvfCoefficients {
        pub g: f32,
        pub k: f32,
        pub m0: f32,
        pub m1: f32,
        pub m2: f32,
    }

    impl SvfCoefficients {
        pub fn new(kind: SvfKind, hz: f32, gain_db: f32, q: f32, sample_rate: f32) -> Self {
            let hz = hz.clamp(10.0, sample_rate * 0.49);
            let g = (core::f32::consts::PI * hz / sample_rate).tan();
            let k = 1.0 / q.clamp(0.1, 40.0);
            let a = 10f32.powf(gain_db.clamp(-48.0, 48.0) / 40.0);
            let (g, k, m0, m1, m2) = match kind {
                SvfKind::LowPass => (g, k, 0.0, 0.0, 1.0),
                SvfKind::HighPass => (g, k, 1.0, -k, -1.0),
                SvfKind::BandPass => (g, k, 0.0, k, 0.0),
                SvfKind::Peak => (g, k / a, 1.0, k / a * (a * a - 1.0), 0.0),
                SvfKind::LowShelf => (g / a.sqrt(), k, 1.0, k * (a - 1.0), a * a - 1.0),
                SvfKind::HighShelf => (g * a.sqrt(), k, a * a, k * (1.0 - a) * a, 1.0 - a * a),
            };
            Self { g, k, m0, m1, m2 }
        }

        #[inline(always)]
        fn lerp(self, to: Self, t: f32) -> Self {
            let mix = |a: f32, b: f32| a + (b - a) * t;
            Self {
                g: mix(self.g, to.g),
                k: mix(self.k, to.k),
                m0: mix(self.m0, to.m0),
                m1: mix(self.m1, to.m1),
                m2: mix(self.m2, to.m2),
            }
        }
    }

    /// One filter channel. Coefficients glide per sample, so modulation neither zips nor blows up.
    #[derive(Clone, Copy, Debug)]
    pub struct Svf {
        current: SvfCoefficients,
        s1: f32,
        s2: f32,
    }

    impl Svf {
        pub fn new(initial: SvfCoefficients) -> Self {
            Self {
                current: initial,
                s1: 0.0,
                s2: 0.0,
            }
        }

        /// Filters `buffer` in place while gliding linearly to `target`.
        #[inline]
        pub fn process(&mut self, target: SvfCoefficients, buffer: &mut [f32]) {
            let from = self.current;
            let scale = 1.0 / buffer.len().max(1) as f32;
            for (index, sample) in buffer.iter_mut().enumerate() {
                let c = from.lerp(target, (index + 1) as f32 * scale);
                let a1 = 1.0 / (1.0 + c.g * (c.g + c.k));
                let a2 = c.g * a1;
                let a3 = c.g * a2;
                let v3 = *sample - self.s2;
                let v1 = a1 * self.s1 + a2 * v3;
                let v2 = self.s2 + a2 * self.s1 + a3 * v3;
                self.s1 = 2.0 * v1 - self.s1;
                self.s2 = 2.0 * v2 - self.s2;
                *sample = c.m0 * *sample + c.m1 * v1 + c.m2 * v2;
            }
            self.current = target;
        }
    }

    /// FDN-8 line lengths in samples at 48 kHz and room size 1. All prime.
    pub const FDN_DELAYS_48K: [u32; 8] = [1187, 1433, 1657, 1913, 2203, 2539, 2903, 3331];
    /// Frequency at which the reverb's `HF_RATIO` holds.
    pub const FDN_HF_REFERENCE_HZ: f32 = 5_000.0;

    /// Orthonormal 8-point fast Hadamard transform, the FDN feedback matrix.
    #[inline(always)]
    pub fn hadamard8(x: [f32; 8]) -> [f32; 8] {
        let [a, b, c, d, e, f, g, h] = x;
        let [a, b, c, d, e, f, g, h] = [a + e, b + f, c + g, d + h, a - e, b - f, c - g, d - h];
        let [a, b, c, d, e, f, g, h] = [a + c, b + d, a - c, b - d, e + g, f + h, e - g, f - h];
        [a + b, a - b, c + d, c - d, e + f, e - f, g + h, g - h].map(|v| v * 0.353_553_4)
    }

    /// Per-line decay filter `y = gain * (1 - pole) * x + pole * y1` for a line of `delay` samples.
    /// Decays 60 dB in `rt60` at DC and in `rt60 * hf_ratio` at [`FDN_HF_REFERENCE_HZ`].
    pub fn fdn_damping(delay: f32, rt60: f32, hf_ratio: f32, sample_rate: f32) -> (f32, f32) {
        let gain =
            |seconds: f32| 10f64.powf(-3.0 * f64::from(delay) / f64::from(seconds * sample_rate));
        let rt60 = rt60.clamp(0.2, 12.0);
        let dc = gain(rt60);
        let r2 = (gain(rt60 * hf_ratio.clamp(0.1, 1.0)) / dc).powi(2);
        if r2 > 0.999_999 {
            return (dc as f32, 0.0);
        }
        let cos = (2.0 * PI * f64::from(FDN_HF_REFERENCE_HZ) / f64::from(sample_rate)).cos();
        let b = 1.0 - r2 * cos;
        let pole = (b - (b * b - (1.0 - r2).powi(2)).sqrt()) / (1.0 - r2);
        (dc as f32, pole as f32)
    }

    /// Taps per phase of the 8x true-peak interpolator.
    pub const TRUE_PEAK_TAPS: usize = 32;
    const TRUE_PEAK_PHASES: usize = 8;
    /// Delay from a sample entering the detector to the peak interval that starts at it.
    pub const TRUE_PEAK_DELAY: usize = TRUE_PEAK_TAPS / 2;

    fn bessel_i0(x: f64) -> f64 {
        let mut term = 1.0;
        (1..32).fold(1.0, |sum, k| {
            term *= (x / (2.0 * f64::from(k))).powi(2);
            sum + term
        })
    }

    /// 8x oversampling peak detector (Kaiser-windowed sinc, BS.1770 Annex 2 method). A 4x, 16-tap
    /// version let full-band noise pass 1.2 dB over the ceiling.
    #[derive(Clone, Debug)]
    pub struct TruePeakDetector {
        /// Oldest sample first; lane `p` holds the phase at `p / 8` sample.
        taps: [[f32; TRUE_PEAK_PHASES]; TRUE_PEAK_TAPS],
        history: [f32; TRUE_PEAK_TAPS * 2],
        write: usize,
    }

    impl Default for TruePeakDetector {
        fn default() -> Self {
            let mut taps = [[0f32; TRUE_PEAK_PHASES]; TRUE_PEAK_TAPS];
            const BETA: f64 = 3.0;
            let half = TRUE_PEAK_DELAY as f64;
            for phase in 0..TRUE_PEAK_PHASES {
                let weight = |tap: usize| {
                    let t = tap as f64 - (half - 1.0) - phase as f64 / TRUE_PEAK_PHASES as f64;
                    let sinc = if t == 0.0 {
                        1.0
                    } else {
                        (PI * t).sin() / (PI * t)
                    };
                    sinc * bessel_i0(BETA * (1.0 - (t / half).powi(2)).max(0.0).sqrt())
                };
                let sum: f64 = (0..TRUE_PEAK_TAPS).map(weight).sum();
                for (tap, lanes) in taps.iter_mut().enumerate() {
                    lanes[phase] = (weight(tap) / sum) as f32;
                }
            }
            Self {
                taps,
                history: [0.0; TRUE_PEAK_TAPS * 2],
                write: 0,
            }
        }
    }

    impl TruePeakDetector {
        /// Pushes one sample; returns the absolute peak of the interval [`TRUE_PEAK_DELAY`] back.
        #[inline]
        pub fn push(&mut self, sample: f32) -> f32 {
            // Every sample is stored twice so the last TAPS samples are always contiguous.
            self.write = (self.write + 1) % TRUE_PEAK_TAPS;
            self.history[self.write] = sample;
            self.history[self.write + TRUE_PEAK_TAPS] = sample;
            // Four independent partial sums, so the additions do not wait for each other.
            let mut sums = [[0f32; TRUE_PEAK_PHASES]; 4];
            let window = self.history.get(self.write + 1..).unwrap_or_default();
            for (xs, taps) in window
                .as_chunks::<4>()
                .0
                .iter()
                .zip(self.taps.as_chunks::<4>().0)
            {
                for ((sum, x), lanes) in sums.iter_mut().zip(xs).zip(taps) {
                    for (total, tap) in sum.iter_mut().zip(lanes) {
                        *total += x * tap;
                    }
                }
            }
            let [a, b, c, d] = sums;
            let mut peak = 0f32;
            for phase in 0..TRUE_PEAK_PHASES {
                peak = peak.max((a[phase] + b[phase] + c[phase] + d[phase]).abs());
            }
            peak
        }
    }

    const LIMITER_RING: usize = 1024;
    const GAIN_ONE: f32 = 1_073_741_824.0;

    /// Stereo-linked lookahead true-peak limiter (section 5.9).
    ///
    /// Required gain, sliding minimum, release, then two box averages. Every averaged value is at
    /// most the gain the peak needs, so the ceiling holds by construction, not by tuning. The box
    /// sums are integers and cannot drift.
    #[derive(Clone, Debug)]
    pub struct Limiter {
        detectors: [TruePeakDetector; 2],
        audio: Box<[[f32; 2]; LIMITER_RING]>,
        /// Monotonic wedge of (time, gain) for the sliding minimum.
        wedge: Box<[(u32, f32); LIMITER_RING]>,
        wedge_head: usize,
        wedge_tail: usize,
        boxes: [Box<[u32; LIMITER_RING]>; 2],
        sums: [u64; 2],
        half: usize,
        hold: usize,
        clock: usize,
        target: f32,
        clamp: f32,
        release: f32,
        gain: f32,
        last_gain: f32,
    }

    impl Limiter {
        /// Margin between the promised ceiling and the detector target. Covers what an 8x detector
        /// under-reads and the ripple of the moving gain (measured in section 5.9).
        pub const GUARD_DB: f32 = 0.75;
        /// Extra samples the minimum is held, so the gain is flat across the interpolator's span.
        const HOLD: usize = 8;

        pub fn new(ceiling_db: f32, release_ms: f32, sample_rate: f32) -> Self {
            // 1.5 ms of lookahead, split over the two box averages.
            let half = ((sample_rate * 0.00075).round() as usize).clamp(8, 144);
            let one = GAIN_ONE as u32;
            let mut limiter = Self {
                detectors: Default::default(),
                audio: Box::new([[0.0; 2]; LIMITER_RING]),
                wedge: Box::new([(0, 1.0); LIMITER_RING]),
                wedge_head: 0,
                wedge_tail: 0,
                boxes: [Box::new([one; LIMITER_RING]), Box::new([one; LIMITER_RING])],
                sums: [u64::from(one) * half as u64; 2],
                half,
                hold: 2 * half - 1 + Self::HOLD,
                clock: 0,
                target: 1.0,
                clamp: 1.0,
                release: 1.0,
                gain: 1.0,
                last_gain: 1.0,
            };
            limiter.configure(ceiling_db, release_ms, sample_rate);
            limiter
        }

        pub fn configure(&mut self, ceiling_db: f32, release_ms: f32, sample_rate: f32) {
            let ceiling = ceiling_db.clamp(-12.0, -0.3);
            self.target = db_to_gain(ceiling - Self::GUARD_DB);
            self.clamp = db_to_gain(ceiling);
            self.release = t90_coefficient(release_ms.clamp(10.0, 1000.0), sample_rate);
        }

        pub const HEAP_BYTES: usize = LIMITER_RING * (8 + 8 + 4 + 4);

        /// Frames from input to output.
        pub fn latency(&self) -> usize {
            TRUE_PEAK_DELAY + 2 * self.half - 2 + Self::HOLD / 2
        }

        /// Gain reduction of the last frame in dB, 0 or more.
        pub fn reduction_db(&self) -> f32 {
            -gain_to_db(self.last_gain)
        }

        #[inline]
        pub fn process(&mut self, frame: [f32; 2]) -> [f32; 2] {
            const MASK: usize = LIMITER_RING - 1;
            let [left, right] = &mut self.detectors;
            let peak = left.push(frame[0]).max(right.push(frame[1]));
            let needed = if peak > self.target {
                self.target / peak
            } else {
                1.0
            };

            // Sliding minimum over the last `hold` samples.
            let now = self.clock as u32;
            while self.wedge_tail != self.wedge_head
                && self.wedge[self.wedge_tail.wrapping_sub(1) & MASK].1 >= needed
            {
                self.wedge_tail = self.wedge_tail.wrapping_sub(1);
            }
            self.wedge[self.wedge_tail & MASK] = (now, needed);
            self.wedge_tail = self.wedge_tail.wrapping_add(1);
            while now.wrapping_sub(self.wedge[self.wedge_head & MASK].0) >= self.hold as u32 {
                self.wedge_head = self.wedge_head.wrapping_add(1);
            }
            let minimum = self.wedge[self.wedge_head & MASK].1;

            // Fall at once, recover exponentially.
            self.gain = minimum.min(self.gain + (1.0 - self.gain) * self.release);

            let mut value = (self.gain * GAIN_ONE) as u32;
            for (ring, sum) in self.boxes.iter_mut().zip(&mut self.sums) {
                let leaving = ring[self.clock.wrapping_sub(self.half) & MASK];
                ring[self.clock & MASK] = value;
                *sum = sum
                    .wrapping_add(u64::from(value))
                    .wrapping_sub(u64::from(leaving));
                value = (*sum / self.half.max(1) as u64) as u32;
            }
            self.last_gain = value as f32 * (1.0 / GAIN_ONE);

            self.audio[self.clock & MASK] = frame;
            let delayed = self.audio[self.clock.wrapping_sub(self.latency()) & MASK];
            self.clock = self.clock.wrapping_add(1);
            // `max`/`min` because `f32::clamp` panics on bad bounds. NaN becomes -clamp, never output.
            delayed.map(|x| (x * self.last_gain).max(-self.clamp).min(self.clamp))
        }
    }

    #[derive(Clone, Copy, Debug, Default)]
    struct Biquad {
        b: [f64; 3],
        a: [f64; 2],
        s: [f64; 2],
    }

    impl Biquad {
        #[inline(always)]
        fn process(&mut self, x: f64) -> f64 {
            let y = self.b[0] * x + self.s[0];
            self.s[0] = self.b[1] * x - self.a[0] * y + self.s[1];
            self.s[1] = self.b[2] * x - self.a[1] * y;
            y
        }
    }

    /// BS.1770 K-weighting as `[shelf, high-pass]`, each `(b, a)`, for any sample rate.
    pub fn k_weighting(sample_rate: f64) -> [([f64; 3], [f64; 2]); 2] {
        let k = (PI * 1681.974450955533 / sample_rate).tan();
        let q = 0.7071752369554196;
        let vh = 10f64.powf(3.999843853973347 / 20.0);
        let vb = vh.powf(0.4996667741545416);
        let a0 = 1.0 + k / q + k * k;
        let shelf = (
            [
                (vh + vb * k / q + k * k) / a0,
                2.0 * (k * k - vh) / a0,
                (vh - vb * k / q + k * k) / a0,
            ],
            [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        );
        let k = (PI * 38.13547087602444 / sample_rate).tan();
        let q = 0.5003270373238773;
        let a0 = 1.0 + k / q + k * k;
        let high_pass = (
            [1.0, -2.0, 1.0],
            [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        );
        [shelf, high_pass]
    }

    const LUFS_FLOOR: f64 = -70.0;
    const LUFS_BINS: usize = 1000;

    fn to_lufs(energy: f64) -> f64 {
        if energy > 1e-14 {
            -0.691 + 10.0 * energy.log10()
        } else {
            f64::from(SILENCE_DB)
        }
    }

    /// Stereo ITU-R BS.1770 / EBU R 128 loudness with fixed memory.
    #[derive(Clone, Debug)]
    pub struct LoudnessMeter {
        filters: [[Biquad; 2]; 2],
        /// Mean square of each of the last thirty 100 ms steps.
        steps: [f64; 30],
        step: usize,
        steps_seen: u64,
        step_frames: u32,
        frame: u32,
        sum: f64,
        /// Gated 400 ms blocks in 0.1 LU bins from -70 LUFS: count and energy sum.
        bins: Box<[(u32, f64)]>,
        momentary: f64,
        short_term: f64,
        integrated: f64,
    }

    impl LoudnessMeter {
        pub const HEAP_BYTES: usize = LUFS_BINS * 16;

        pub fn new(sample_rate: f32) -> Self {
            let filters =
                k_weighting(f64::from(sample_rate)).map(|(b, a)| Biquad { b, a, s: [0.0; 2] });
            Self {
                filters: [filters; 2],
                steps: [0.0; 30],
                step: 0,
                steps_seen: 0,
                step_frames: ((sample_rate * 0.1).round() as u32).max(1),
                frame: 0,
                sum: 0.0,
                bins: vec![(0, 0.0); LUFS_BINS].into_boxed_slice(),
                momentary: f64::from(SILENCE_DB),
                short_term: f64::from(SILENCE_DB),
                integrated: f64::from(SILENCE_DB),
            }
        }

        #[inline]
        pub fn push(&mut self, frame: [f32; 2]) {
            for (x, [shelf, high_pass]) in frame.into_iter().zip(&mut self.filters) {
                let y = high_pass.process(shelf.process(f64::from(x)));
                self.sum += y * y;
            }
            self.frame += 1;
            if self.frame >= self.step_frames {
                self.finish_step();
            }
        }

        fn finish_step(&mut self) {
            self.steps[self.step % 30] = self.sum / f64::from(self.step_frames);
            self.step = (self.step + 1) % 30;
            self.steps_seen = self.steps_seen.saturating_add(1);
            self.sum = 0.0;
            self.frame = 0;

            let recent = (1..=4)
                .map(|back| self.steps[(self.step + 30 - back) % 30])
                .sum::<f64>()
                / 4.0;
            self.short_term = to_lufs(self.steps.iter().sum::<f64>() / 30.0);
            self.momentary = to_lufs(recent);
            if self.steps_seen < 4 || self.momentary < LUFS_FLOOR {
                return;
            }
            let bin = ((self.momentary - LUFS_FLOOR) * 10.0) as usize;
            if let Some((count, energy)) = self.bins.get_mut(bin.min(LUFS_BINS - 1)) {
                *count = count.saturating_add(1);
                *energy += recent;
            }
            let mean_above = |first: usize| {
                let (count, energy) = self
                    .bins
                    .iter()
                    .skip(first)
                    .fold((0u64, 0.0), |(c, e), bin| (c + u64::from(bin.0), e + bin.1));
                if count == 0 {
                    0.0
                } else {
                    energy / count as f64
                }
            };
            let gate = to_lufs(mean_above(0)) - 10.0;
            self.integrated = to_lufs(mean_above(((gate - LUFS_FLOOR) * 10.0).max(0.0) as usize));
        }

        /// 400 ms loudness.
        pub fn momentary(&self) -> f32 {
            self.momentary as f32
        }

        /// 3 s loudness.
        pub fn short_term(&self) -> f32 {
            self.short_term as f32
        }

        /// Gated loudness since creation.
        pub fn integrated(&self) -> f32 {
            self.integrated as f32
        }
    }
}

/// Sample-accurate musical time (section 7).
pub mod music {
    use crate::abi::{
        KLANG_QUANTIZE_NEXT_BAR, KLANG_QUANTIZE_NEXT_BEAT, KlangMusicClockDesc, KlangMusicPosition,
    };

    /// Tempo grid. A tick is one subdivision; positions are computed from the tick index, never
    /// accumulated, so the grid cannot drift.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct MusicClock {
        pub origin: u64,
        pub bpm: f64,
        pub samples_per_tick: f64,
        pub ticks_per_beat: u32,
        pub beats_per_bar: u32,
    }

    impl MusicClock {
        /// Returns `None` if any field is outside the range documented in `klang.h`.
        pub fn new(desc: &KlangMusicClockDesc, sample_rate: u32) -> Option<Self> {
            let valid = (20.0..=400.0).contains(&desc.bpm)
                && (1..=32).contains(&desc.beats_per_bar)
                && matches!(desc.beat_unit, 1 | 2 | 4 | 8 | 16)
                && (1..=16).contains(&desc.subdivisions)
                && desc.flags == 0;
            valid.then(|| Self {
                origin: desc.origin_sample,
                bpm: desc.bpm,
                samples_per_tick: f64::from(sample_rate) * 60.0 / desc.bpm * 4.0
                    / f64::from(desc.beat_unit)
                    / f64::from(desc.subdivisions),
                ticks_per_beat: desc.subdivisions,
                beats_per_bar: desc.beats_per_bar,
            })
        }

        /// First sample of a tick.
        #[inline]
        pub fn sample_of(&self, tick: u64) -> u64 {
            self.origin
                .saturating_add((tick as f64 * self.samples_per_tick).round() as u64)
        }

        /// First multiple of `every` ticks that starts at or after `sample`.
        #[inline]
        pub fn next_tick(&self, sample: u64, every: u32) -> u64 {
            let every = u64::from(every.max(1));
            let elapsed = sample.saturating_sub(self.origin) as f64;
            // The estimate can be one step low or high because ticks are rounded to samples.
            let mut step =
                ((elapsed / (self.samples_per_tick * every as f64)) as u64).saturating_sub(1);
            while self.sample_of(step.saturating_mul(every)) < sample {
                step += 1;
            }
            step.saturating_mul(every)
        }

        fn ticks_per_bar(&self) -> u32 {
            self.ticks_per_beat.saturating_mul(self.beats_per_bar)
        }

        /// Sample at which a request made at `sample` takes effect. A request that lands exactly on
        /// a boundary uses it. Markers belong to tracks and are resolved by the music player.
        pub fn quantize(&self, sample: u64, quantize: u32) -> u64 {
            match quantize {
                KLANG_QUANTIZE_NEXT_BEAT => {
                    self.sample_of(self.next_tick(sample, self.ticks_per_beat))
                }
                KLANG_QUANTIZE_NEXT_BAR => {
                    self.sample_of(self.next_tick(sample, self.ticks_per_bar()))
                }
                _ => sample,
            }
        }

        /// Splits a tick into (bar, beat, subdivision), all zero-based.
        #[inline]
        pub fn split(&self, tick: u64) -> (u32, u32, u32) {
            let per_beat = u64::from(self.ticks_per_beat.max(1));
            let per_bar = u64::from(self.beats_per_bar.max(1));
            let beat = tick / per_beat;
            (
                (beat / per_bar) as u32,
                (beat % per_bar) as u32,
                (tick % per_beat) as u32,
            )
        }

        pub fn position(&self, sample: u64) -> KlangMusicPosition {
            let next = self.next_tick(sample.saturating_add(1), 1);
            let tick = next.saturating_sub(1);
            let (bar, beat, subdivision) = self.split(tick);
            let beat_start = self.sample_of(tick - u64::from(subdivision));
            let beat_length = self.samples_per_tick * f64::from(self.ticks_per_beat);
            KlangMusicPosition {
                sample_time: sample,
                next_beat_sample: self
                    .sample_of(self.next_tick(sample.saturating_add(1), self.ticks_per_beat)),
                next_bar_sample: self
                    .sample_of(self.next_tick(sample.saturating_add(1), self.ticks_per_bar())),
                bpm: self.bpm,
                bar,
                beat,
                subdivision,
                running: 1,
                beat_phase: (sample.saturating_sub(beat_start) as f64 / beat_length).min(1.0)
                    as f32,
                ..Default::default()
            }
        }
    }
}

/// Engine shell: both ends of the transport, the sample clock and the master stage.
pub mod engine {
    use crate::abi::*;
    use crate::dsp::{Limiter, LoudnessMeter, SILENCE_DB, TruePeakDetector, gain_to_db};
    use crate::music::MusicClock;
    use crate::rt::{FpGuard, microseconds_per_tick, sanitize, ticks};
    use crate::sync::{Consumer, MailboxReader, MailboxWriter, Producer, mailbox, ring};
    use core::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    const COMMANDS: usize = KLANG_COMMAND_RING_CAPACITY as usize;
    const TELEMETRY: usize = KLANG_TELEMETRY_RING_CAPACITY as usize;
    const QUANTUM: usize = KLANG_QUANTUM_FRAMES as usize;

    /// Bits of `klang_capabilities()` that this build implements.
    pub const CAPABILITIES: u32 = KLANG_CAP_RENDER
        | KLANG_CAP_TEST_TONE
        | KLANG_CAP_MUSIC_CLOCK
        | KLANG_CAP_MASTER_LIMITER
        | KLANG_CAP_MASTER_METER;

    /// Control-to-audio message. Phase 2 adds the variants listed in section 2.2.
    #[derive(Clone, Copy, Debug)]
    pub enum Command {
        SetClock(Option<MusicClock>),
    }

    /// Audio-to-control message.
    #[derive(Clone, Copy, Debug)]
    pub enum Telemetry {
        Event(KlangEvent),
        Meter(KlangMeterFrame),
        Envelope(KlangVoiceEnvelope),
    }

    // The slab sizes promised in section 2: a whole voice command, or 64 bytes of telemetry, + tag.
    const _: () = assert!(size_of::<Command>() <= size_of::<KlangVoiceCommand>() + 8);
    const _: () = assert!(size_of::<Telemetry>() == 72);

    #[derive(Clone, Copy, Debug, Default)]
    struct Published {
        snapshot: KlangTelemetrySnapshot,
        clock: Option<MusicClock>,
    }

    pub fn default_config() -> KlangEngineConfig {
        KlangEngineConfig {
            struct_size: size_of::<KlangEngineConfig>() as u32,
            abi_version: KLANG_ABI_VERSION,
            sample_rate: 48_000,
            max_virtual_voices: KLANG_MAX_VIRTUAL_VOICES,
            max_real_voices: KLANG_MIN_REAL_VOICES,
            max_clips: 1024,
            max_pcm_streams: 32,
            max_synth_patches: 128,
            max_music_tracks: 16,
            telemetry_rate_hz: 60,
            limiter_ceiling_db: -0.3,
            limiter_release_ms: 80.0,
            master_gain: 1.0,
            random_seed: 0x4B4C_414E_4721,
            ..Default::default()
        }
    }

    pub fn validate(config: &KlangEngineConfig) -> KlangStatus {
        if config.struct_size as usize != size_of::<KlangEngineConfig>()
            || config.abi_version >> 16 != KLANG_ABI_VERSION >> 16
        {
            return KlangStatus::AbiMismatch;
        }
        let valid = (22_050..=192_000).contains(&config.sample_rate)
            && config.flags & !KLANG_ENGINE_FLAG_TEST_TONE == 0
            && (KLANG_MIN_REAL_VOICES..=KLANG_MAX_REAL_VOICES).contains(&config.max_real_voices)
            && (config.max_real_voices..=KLANG_MAX_VIRTUAL_VOICES)
                .contains(&config.max_virtual_voices)
            && (1..=4096).contains(&config.max_clips)
            && config.max_pcm_streams <= 64
            && config.max_synth_patches <= 1024
            && config.max_music_tracks <= 64
            && (10..=120).contains(&config.telemetry_rate_hz)
            && (-12.0..=-0.3).contains(&config.limiter_ceiling_db)
            && (10.0..=1000.0).contains(&config.limiter_release_ms)
            && (0.0..=4.0).contains(&config.master_gain)
            && config.reserved == [0; 8];
        if valid {
            KlangStatus::Ok
        } else {
            KlangStatus::InvalidArgument
        }
    }

    /// Builds both halves of an engine. Allocates; control thread only.
    pub fn create(config: &KlangEngineConfig) -> Result<(Controller, Renderer), KlangStatus> {
        match validate(config) {
            KlangStatus::Ok => {}
            error => return Err(error),
        }
        let sample_rate = config.sample_rate as f32;
        let (command_tx, command_rx) = ring();
        let (telemetry_tx, telemetry_rx) = ring();
        let (status_tx, status_rx) = mailbox(Published::default());
        let clock = Arc::new(AtomicU64::new(0));
        let limiter = Limiter::new(
            config.limiter_ceiling_db,
            config.limiter_release_ms,
            sample_rate,
        );
        let controller = Controller {
            config: *config,
            latency_frames: limiter.latency() as u32,
            commands: command_tx,
            telemetry: telemetry_rx,
            status: status_rx,
            sample_clock: Arc::clone(&clock),
            published: Published::default(),
            events: vec![KlangEvent::default(); TELEMETRY].into_boxed_slice(),
            event_head: 0,
            event_count: 0,
            events_dropped: 0,
            commands_rejected: 0,
            master_meter: None,
        };
        let renderer = Renderer {
            sample_rate: config.sample_rate,
            master_gain: config.master_gain,
            test_tone: config.flags & KLANG_ENGINE_FLAG_TEST_TONE != 0,
            us_per_tick: microseconds_per_tick() as f32,
            meter_interval: u64::from((config.sample_rate / config.telemetry_rate_hz).max(1)),
            commands: command_rx,
            telemetry: telemetry_tx,
            status: status_tx,
            sample_clock: clock,
            now: 0,
            music: None,
            next_tick: 0,
            next_meter: 0,
            limiter,
            loudness: LoudnessMeter::new(sample_rate),
            true_peak: Default::default(),
            meter: MeterWindow::default(),
            snapshot: KlangTelemetrySnapshot {
                true_peak_db: SILENCE_DB,
                ..Default::default()
            },
        };
        Ok((controller, renderer))
    }

    /// Control-thread half.
    #[derive(Debug)]
    pub struct Controller {
        config: KlangEngineConfig,
        latency_frames: u32,
        commands: Producer<Command, COMMANDS>,
        telemetry: Consumer<Telemetry, TELEMETRY>,
        status: MailboxReader<Published>,
        sample_clock: Arc<AtomicU64>,
        published: Published,
        events: Box<[KlangEvent]>,
        event_head: usize,
        event_count: usize,
        events_dropped: u64,
        commands_rejected: u64,
        master_meter: Option<KlangMeterFrame>,
    }

    impl Controller {
        pub fn info(&self) -> KlangEngineInfo {
            let master = Limiter::HEAP_BYTES + LoudnessMeter::HEAP_BYTES;
            let rings = COMMANDS * size_of::<Command>()
                + TELEMETRY * (size_of::<Telemetry>() + size_of::<KlangEvent>());
            KlangEngineInfo {
                abi_version: KLANG_ABI_VERSION,
                sample_rate: self.config.sample_rate,
                latency_frames: self.latency_frames,
                quantum_frames: KLANG_QUANTUM_FRAMES,
                capabilities: u64::from(CAPABILITIES),
                memory_bytes: (rings + master + size_of::<Self>() + size_of::<Renderer>()) as u64,
                max_virtual_voices: self.config.max_virtual_voices,
                max_real_voices: self.config.max_real_voices,
                max_buses: KLANG_MAX_BUSES,
                command_ring_capacity: KLANG_COMMAND_RING_CAPACITY,
                telemetry_ring_capacity: KLANG_TELEMETRY_RING_CAPACITY,
                reserved: [0; 3],
            }
        }

        fn send(&mut self, command: Command) -> KlangStatus {
            if self
                .commands
                .push(command, KLANG_COMMAND_RING_RESERVE as usize)
            {
                KlangStatus::Ok
            } else {
                self.commands_rejected += 1;
                KlangStatus::CommandRingFull
            }
        }

        pub fn set_clock(&mut self, desc: Option<&KlangMusicClockDesc>) -> KlangStatus {
            let clock = match desc.map(|desc| MusicClock::new(desc, self.config.sample_rate)) {
                Some(None) => return KlangStatus::InvalidArgument,
                Some(clock) => clock,
                None => None,
            };
            self.send(Command::SetClock(clock))
        }

        /// Drains the telemetry ring into the control-side caches. Call once per frame.
        pub fn update(&mut self) {
            // Bounded, so a fast renderer cannot keep this loop alive.
            for _ in 0..TELEMETRY {
                match self.telemetry.pop() {
                    Some(Telemetry::Event(event)) => self.store_event(event),
                    Some(Telemetry::Meter(frame)) => self.master_meter = Some(frame),
                    Some(Telemetry::Envelope(_)) => {}
                    None => break,
                }
            }
            self.published = self.status.read();
        }

        fn store_event(&mut self, event: KlangEvent) {
            if self.event_count == TELEMETRY {
                self.events_dropped += 1; // the application stopped polling: keep the oldest
                return;
            }
            let index = (self.event_head + self.event_count) % TELEMETRY;
            self.events[index] = event;
            self.event_count += 1;
        }

        /// Moves queued events into `out`, oldest first, and returns how many.
        pub fn poll_events(&mut self, out: &mut [KlangEvent]) -> usize {
            let count = self.event_count.min(out.len());
            for slot in out.iter_mut().take(count) {
                *slot = self.events[self.event_head];
                self.event_head = (self.event_head + 1) % TELEMETRY;
            }
            self.event_count -= count;
            count
        }

        pub fn master_meter(&self) -> Option<KlangMeterFrame> {
            self.master_meter
        }

        pub fn telemetry(&self) -> KlangTelemetrySnapshot {
            let mut snapshot = self.published.snapshot;
            snapshot.commands_rejected = self.commands_rejected;
            snapshot.telemetry_dropped += self.events_dropped;
            snapshot.command_ring_high_water = self.commands.high_water() as u32;
            snapshot
        }

        pub fn sample_clock(&self) -> u64 {
            self.sample_clock.load(Ordering::Acquire)
        }

        /// Musical position at the start of the next block; `running == 0` without a clock.
        pub fn music_position(&self) -> KlangMusicPosition {
            let sample = self.published.snapshot.sample_clock;
            match self.published.clock {
                Some(clock) => clock.position(sample),
                None => KlangMusicPosition {
                    sample_time: sample,
                    ..Default::default()
                },
            }
        }
    }

    #[derive(Clone, Copy, Debug, Default)]
    struct MeterWindow {
        energy: [f64; 2],
        peak: [f32; 2],
        true_peak: [f32; 2],
        frames: u32,
        reduction_db: f32,
    }

    /// Audio-thread half.
    #[derive(Debug)]
    pub struct Renderer {
        sample_rate: u32,
        master_gain: f32,
        test_tone: bool,
        us_per_tick: f32,
        meter_interval: u64,
        commands: Consumer<Command, COMMANDS>,
        telemetry: Producer<Telemetry, TELEMETRY>,
        status: MailboxWriter<Published>,
        sample_clock: Arc<AtomicU64>,
        now: u64,
        music: Option<MusicClock>,
        next_tick: u64,
        next_meter: u64,
        limiter: Limiter,
        loudness: LoudnessMeter,
        true_peak: [TruePeakDetector; 2],
        meter: MeterWindow,
        snapshot: KlangTelemetrySnapshot,
    }

    impl Renderer {
        /// Overwrites `out` with interleaved audio. One channel gets the mid signal; channels past
        /// the second are silent. A trailing partial frame is silent.
        pub fn render_interleaved(&mut self, out: &mut [f32], channels: usize) {
            let started = ticks();
            let _fp = FpGuard::enter();
            let channels = channels.max(1);
            let frames = out.len() / channels;
            self.apply_commands();

            let mut rest = out;
            while rest.len() >= channels {
                // Quanta are anchored to the sample clock, so results do not depend on call sizes.
                let until_edge = QUANTUM - (self.now % QUANTUM as u64) as usize;
                let count = until_edge.min(rest.len() / channels);
                let Some((block, tail)) =
                    core::mem::take(&mut rest).split_at_mut_checked(count * channels)
                else {
                    break;
                };
                self.render_quantum(block, channels, count);
                rest = tail;
            }
            rest.fill(0.0);
            self.publish(frames, started);
        }

        fn apply_commands(&mut self) {
            // Read the length once, so a busy producer cannot extend this block's work.
            for _ in 0..self.commands.len() {
                match self.commands.pop() {
                    Some(Command::SetClock(clock)) => {
                        self.music = clock.map(|mut clock| {
                            if clock.origin == 0 {
                                clock.origin = self.now;
                            }
                            clock
                        });
                        self.next_tick = self.music.map_or(0, |clock| clock.next_tick(self.now, 1));
                    }
                    None => break,
                }
                self.snapshot.commands_processed += 1;
            }
        }

        fn render_quantum(&mut self, block: &mut [f32], channels: usize, count: usize) {
            let mut mix = [[0f32; 2]; QUANTUM];
            if self.test_tone {
                for (offset, frame) in mix.iter_mut().take(count).enumerate() {
                    // Integer phase: the tone is exact at any clock value.
                    let phase =
                        (self.now + offset as u64) * 1000 % u64::from(self.sample_rate.max(1));
                    let turns = phase as f64 / f64::from(self.sample_rate);
                    *frame = [(0.1 * (turns * core::f64::consts::TAU).sin()) as f32; 2];
                }
            }
            let bad = sanitize(mix.as_flattened_mut());
            self.snapshot.sanitized_samples += u64::from(bad);

            for (input, frame) in mix.iter().take(count).zip(block.chunks_exact_mut(channels)) {
                let output = self.limiter.process(input.map(|x| x * self.master_gain));
                self.measure(output);
                frame.fill(0.0);
                match frame {
                    [mono] => *mono = 0.5 * (output[0] + output[1]),
                    [left, right, ..] => [*left, *right] = output,
                    [] => {}
                }
            }
            let end = self.now + count as u64;
            self.emit_ticks(end);
            self.now = end;
            if self.now >= self.next_meter {
                self.emit_meter();
            }
        }

        #[inline]
        fn measure(&mut self, frame: [f32; 2]) {
            self.loudness.push(frame);
            let meter = &mut self.meter;
            for (channel, x) in frame.into_iter().enumerate() {
                meter.energy[channel] += f64::from(x) * f64::from(x);
                meter.peak[channel] = meter.peak[channel].max(x.abs());
                meter.true_peak[channel] =
                    meter.true_peak[channel].max(self.true_peak[channel].push(x));
            }
            meter.frames += 1;
            meter.reduction_db = meter.reduction_db.max(self.limiter.reduction_db());
        }

        fn emit(&mut self, record: Telemetry, reserve: usize) {
            if !self.telemetry.push(record, reserve) {
                self.snapshot.telemetry_dropped += 1;
            }
        }

        /// Reports every musical tick in `now..end` with its exact sample time.
        fn emit_ticks(&mut self, end: u64) {
            let Some(clock) = self.music else { return };
            // At most one tick per sample, whatever the tempo.
            for _ in 0..QUANTUM {
                let sample_time = clock.sample_of(self.next_tick);
                if sample_time >= end {
                    return;
                }
                let (bar, beat, subdivision) = clock.split(self.next_tick);
                let kind = match (beat, subdivision) {
                    (0, 0) => KLANG_EVENT_MUSIC_BAR,
                    (_, 0) => KLANG_EVENT_MUSIC_BEAT,
                    _ => KLANG_EVENT_MUSIC_SUBDIVISION,
                };
                let event = KlangEvent {
                    kind,
                    sample_time,
                    bar,
                    beat,
                    subdivision,
                    ..Default::default()
                };
                self.emit(Telemetry::Event(event), 0);
                self.next_tick += 1;
            }
        }

        fn emit_meter(&mut self) {
            let meter = core::mem::take(&mut self.meter);
            let rms = meter
                .energy
                .map(|sum| (sum / f64::from(meter.frames.max(1))).sqrt() as f32);
            let highest = gain_to_db(meter.true_peak[0].max(meter.true_peak[1]));
            self.snapshot.true_peak_db = self.snapshot.true_peak_db.max(highest);
            self.snapshot.limiter_reduction_db = meter.reduction_db;
            let frame = KlangMeterFrame {
                sample_time: self.now,
                bus: KLANG_BUS_MASTER,
                rms_l: rms[0],
                rms_r: rms[1],
                peak_l: meter.peak[0],
                peak_r: meter.peak[1],
                true_peak_l: meter.true_peak[0],
                true_peak_r: meter.true_peak[1],
                lufs_momentary: self.loudness.momentary(),
                lufs_short_term: self.loudness.short_term(),
                lufs_integrated: self.loudness.integrated(),
                gain_reduction_db: meter.reduction_db,
                ..Default::default()
            };
            self.emit(
                Telemetry::Meter(frame),
                KLANG_TELEMETRY_RING_RESERVE as usize,
            );
            self.next_meter = self.now + self.meter_interval;
        }

        fn publish(&mut self, frames: usize, started: u64) {
            let us = ticks().wrapping_sub(started) as f32 * self.us_per_tick;
            let block_us = frames as f32 * 1e6 / self.sample_rate as f32;
            let snapshot = &mut self.snapshot;
            snapshot.sample_clock = self.now;
            snapshot.render_calls += 1;
            snapshot.active_buses = 1;
            snapshot.telemetry_ring_high_water = self.telemetry.high_water() as u32;
            snapshot.last_render_frames = frames as u32;
            snapshot.cpu_us_last = us;
            snapshot.cpu_us_average += (us - snapshot.cpu_us_average) * 0.05;
            snapshot.cpu_us_peak = snapshot.cpu_us_peak.max(us);
            snapshot.cpu_load = if frames == 0 { 0.0 } else { us / block_us };
            snapshot.lufs_momentary = self.loudness.momentary();
            snapshot.lufs_short_term = self.loudness.short_term();
            snapshot.lufs_integrated = self.loudness.integrated();
            self.status.publish(Published {
                snapshot: *snapshot,
                clock: self.music,
            });
            self.sample_clock.store(self.now, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::abi::*;
    use super::dsp::*;
    use super::engine::{Controller, Renderer, create, default_config, validate};
    use super::music::MusicClock;
    use super::{rt, sync};
    use std::f64::consts::{PI, TAU};

    const SR: f32 = 48_000.0;

    /// Small deterministic noise source in -1..1.
    struct Noise(u64);

    impl Noise {
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 40) as f32 / 8_388_608.0 - 1.0
        }
    }

    fn sine(hz: f64, amplitude: f64, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|i| (amplitude * (TAU * hz * i as f64 / f64::from(SR)).sin()) as f32)
            .collect()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    #[test]
    fn ring_keeps_order_across_threads() {
        const COUNT: u64 = 400_000;
        let (mut tx, mut rx) = sync::ring::<[u64; 9], 4096>();
        let writer = std::thread::spawn(move || {
            for i in 0..COUNT {
                while !tx.push([i; 9], 0) {
                    std::hint::spin_loop();
                }
            }
        });
        for expected in 0..COUNT {
            let item = loop {
                if let Some(item) = rx.pop() {
                    break item;
                }
                std::hint::spin_loop();
            };
            assert_eq!(item, [expected; 9]);
        }
        writer.join().unwrap();
        assert!(rx.is_empty());
    }

    #[test]
    fn ring_batches_are_all_or_nothing_and_respect_the_reserve() {
        let (mut tx, mut rx) = sync::ring::<u32, 8>();
        assert!(tx.push_all(&[1, 2, 3, 4, 5], 2));
        assert!(!tx.push_all(&[6, 7], 2), "would eat into the reserve");
        assert!(tx.push_all(&[6, 7, 8], 0), "critical traffic may use it");
        assert!(!tx.push(9, 0));
        assert_eq!((rx.len(), tx.high_water()), (8, 8));
        assert_eq!(
            std::iter::from_fn(|| rx.pop()).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5, 6, 7, 8]
        );
        assert!(tx.push_all(&[0; 8], 0));
    }

    #[test]
    fn mailbox_never_tears_or_goes_back() {
        let (mut tx, mut rx) = sync::mailbox([0u64; 20]);
        let writer = std::thread::spawn(move || (1..=200_000).for_each(|i| tx.publish([i; 20])));
        let mut last = 0;
        while last < 200_000 {
            let value = rx.read();
            assert!(value.iter().all(|v| *v == value[0]) && value[0] >= last);
            last = value[0];
        }
        writer.join().unwrap();
    }

    #[test]
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    fn fp_guard_flushes_denormals_and_restores() {
        let halve = || std::hint::black_box(f32::MIN_POSITIVE) * std::hint::black_box(0.5);
        assert!(halve() > 0.0);
        {
            let _fp = rt::FpGuard::enter();
            assert_eq!(halve(), 0.0);
        }
        assert!(halve() > 0.0);
    }

    #[test]
    fn sanitize_replaces_only_non_finite_samples() {
        let mut x = [1.0, f32::NAN, -0.5, f32::INFINITY, f32::NEG_INFINITY];
        assert_eq!(rt::sanitize(&mut x), 3);
        assert_eq!(x, [1.0, 0.0, -0.5, 0.0, 0.0]);
    }

    #[test]
    fn virtual_playhead_matches_a_real_voice_exactly() {
        let start = Playhead {
            position: 7 << 32,
            step: Playhead::step_for(1.337, 44_100, 48_000),
        };
        for delta in [0, 12_345, -9_876] {
            let (mut real, mut virt) = (start, start);
            (0..100_003).for_each(|_| real.advance(1, delta));
            virt.advance(100_003, delta);
            assert_eq!(real, virt);
        }
        // Looping: wrapping every sample equals wrapping once at the end.
        let (mut real, mut virt) = (start, start);
        let mut wraps = 0;
        for _ in 0..50_000 {
            real.advance(1, 0);
            wraps += real.wrap(100, 1_357);
        }
        virt.advance(50_000, 0);
        assert_eq!(virt.wrap(100, 1_357), wraps);
        assert_eq!(real, virt);
    }

    #[test]
    fn hermite_passes_through_samples_and_reproduces_quadratics() {
        assert_eq!(hermite4(0.0, 0.3, 0.7, -0.2, 0.9), 0.7);
        let f = |t: f32| 0.5 - 0.25 * t + 0.125 * t * t;
        for i in 0..=16 {
            let t = i as f32 / 16.0;
            assert!((hermite4(t, f(-1.0), f(0.0), f(1.0), f(2.0)) - f(t)).abs() < 1e-6);
        }
    }

    #[test]
    fn fades_hit_their_end_points_and_equal_power_holds() {
        for fade in [Fade::EqualPower, Fade::SCurve, Fade::Linear] {
            assert_eq!(fade.gain(0.0), 0.0);
            assert!((fade.gain(1.0) - 1.0).abs() < 1e-6);
        }
        for i in 0..=100 {
            let t = i as f32 / 100.0;
            let power = Fade::EqualPower.gain(t).powi(2) + Fade::EqualPower.gain(1.0 - t).powi(2);
            assert!((power - 1.0).abs() < 1e-6);
        }
    }

    fn svf_gain_db(coefficients: SvfCoefficients, hz: f64) -> f64 {
        let mut x = sine(hz, 0.5, 48_000);
        Svf::new(coefficients).process(coefficients, &mut x);
        20.0 * (rms(&x[24_000..]) / (0.5 / 2f64.sqrt())).log10()
    }

    #[test]
    fn svf_responses_match_their_design() {
        let q = std::f32::consts::FRAC_1_SQRT_2;
        let cases = [
            (SvfKind::LowPass, 0.0, q, 1000.0, -3.01),
            (SvfKind::LowPass, 0.0, q, 100.0, 0.0),
            (SvfKind::HighPass, 0.0, q, 1000.0, -3.01),
            (SvfKind::BandPass, 0.0, 2.0, 1000.0, 0.0),
            (SvfKind::Peak, 9.0, 1.4, 1000.0, 9.0),
            (SvfKind::Peak, -12.0, 1.4, 1000.0, -12.0),
            (SvfKind::LowShelf, 6.0, q, 30.0, 6.0),
            (SvfKind::LowShelf, 6.0, q, 15_000.0, 0.0),
            (SvfKind::HighShelf, -6.0, q, 20_000.0, -6.0),
            (SvfKind::HighShelf, -6.0, q, 30.0, 0.0),
        ];
        for (kind, gain, q, hz, expected) in cases {
            let measured = svf_gain_db(SvfCoefficients::new(kind, 1000.0, gain, q, SR), hz);
            assert!(
                (measured - expected).abs() < 0.05,
                "{kind:?} at {hz}: {measured} vs {expected}"
            );
        }
    }

    #[test]
    fn svf_stays_bounded_under_violent_modulation() {
        let mut noise = Noise(42);
        let mut random = |q: f32| {
            let hz = 20.0 * 1000f32.powf(noise.next() * 0.5 + 0.5);
            SvfCoefficients::new(SvfKind::LowPass, hz, 0.0, q, SR)
        };
        let mut filter = Svf::new(random(1.0));
        let input = sine(440.0, 1.0, 64 * 4000);
        let peak = input.chunks(64).fold(0f32, |peak, chunk| {
            let mut block = chunk.to_vec();
            filter.process(random(1.0), &mut block);
            block.iter().fold(peak, |p, v| p.max(v.abs()))
        });
        assert!(peak < 4.0, "peak {peak}");
    }

    #[test]
    fn k_weighting_matches_the_bs1770_table() {
        let [(b1, a1), (b2, a2)] = k_weighting(48_000.0);
        let expected = [
            (b1[0], 1.53512485958697),
            (b1[1], -2.69169618940638),
            (b1[2], 1.19839281085285),
            (a1[0], -1.69065929318241),
            (a1[1], 0.73248077421585),
            (b2[1], -2.0),
            (a2[0], -1.99004745483398),
            (a2[1], 0.99007225036621),
        ];
        for (actual, table) in expected {
            assert!((actual - table).abs() < 1e-8, "{actual} vs {table}");
        }
    }

    #[test]
    fn loudness_follows_ebu_tech_3341() {
        // Case 1: a stereo 1 kHz sine at -23 dBFS reads -23.0 +/- 0.1 LUFS.
        let tone =
            |db: f32, seconds: usize| sine(1000.0, f64::from(db_to_gain(db)), 48_000 * seconds);
        let mut meter = LoudnessMeter::new(SR);
        tone(-23.0, 5).iter().for_each(|x| meter.push([*x; 2]));
        for value in [meter.momentary(), meter.short_term(), meter.integrated()] {
            assert!((value + 23.0).abs() < 0.1, "{value}");
        }
        // Relative gate: quiet passages 13 LU below do not pull the integrated value down.
        let mut meter = LoudnessMeter::new(SR);
        for (db, seconds) in [(-36.0, 4), (-23.0, 20), (-36.0, 4)] {
            tone(db, seconds).iter().for_each(|x| meter.push([*x; 2]));
        }
        assert!(
            (meter.integrated() + 23.0).abs() < 0.1,
            "{}",
            meter.integrated()
        );
    }

    /// Independent 32x meter with a 128-tap Kaiser sinc, far stricter than BS.1770 requires.
    fn true_peak_db(x: &[f32]) -> f64 {
        const HALF: usize = 64;
        let bessel = |x: f64| {
            let mut term = 1.0;
            (1..50).fold(1.0, |sum, k| {
                term *= (x / 2.0 / f64::from(k)).powi(2);
                sum + term
            })
        };
        (0..32)
            .fold(0f64, |peak, phase| {
                let taps: Vec<f32> = (0..2 * HALF)
                    .map(|tap| {
                        let t = tap as f64 - (HALF as f64 - 1.0) - f64::from(phase) / 32.0;
                        let sinc = if t == 0.0 {
                            1.0
                        } else {
                            (PI * t).sin() / (PI * t)
                        };
                        let window = 1.0 - (t / HALF as f64).powi(2);
                        (sinc * bessel(9.0 * window.max(0.0).sqrt()) / bessel(9.0)) as f32
                    })
                    .collect();
                x.windows(2 * HALF).fold(peak, |peak, window| {
                    let value: f32 = window.iter().zip(&taps).map(|(a, b)| a * b).sum();
                    peak.max(f64::from(value.abs()))
                })
            })
            .log10()
            * 20.0
    }

    #[test]
    fn limiter_holds_the_true_peak_ceiling_on_hostile_input() {
        let mut noise = Noise(88_172_645_463_325_252);
        let n = 9_600;
        let wave = |cycles: f64, phase: f64, gain: f64| -> Vec<f32> {
            (0..n)
                .map(|i| (gain * (TAU * cycles * f64::from(i) + phase).sin()) as f32)
                .collect()
        };
        let signals = [
            (
                "white noise +12 dB",
                (0..n).map(|_| 4.0 * noise.next()).collect(),
            ),
            ("fs/4 at 45 degrees", wave(0.25, PI / 4.0, 4.0)),
            ("0.4 fs", wave(0.4, 0.2, 4.0)),
            ("0.45 fs", wave(0.45, 0.1, 4.0)),
            (
                "997 Hz square",
                (0..n)
                    .map(|i| if i % 48 < 24 { 2.0 } else { -2.0 })
                    .collect(),
            ),
            (
                "impulses",
                (0..n)
                    .map(|i| if i % 777 == 0 { 10.0 } else { 0.05 })
                    .collect(),
            ),
        ];
        for sample_rate in [48_000.0, 96_000.0] {
            for (name, signal) in &signals {
                let mut limiter = Limiter::new(-0.3, 10.0, sample_rate);
                let output: Vec<f32> = signal
                    .iter()
                    .map(|x| limiter.process([*x, -*x])[0])
                    .collect();
                let peak = true_peak_db(&output);
                println!("{name} @ {sample_rate}: {peak:.3} dBTP");
                assert!(peak <= -0.3, "{name} @ {sample_rate}: {peak} dBTP");
            }
        }
    }

    #[test]
    fn limiter_is_transparent_below_the_ceiling() {
        let mut limiter = Limiter::new(-0.3, 80.0, SR);
        let latency = limiter.latency();
        let input = sine(997.0, 0.8, 4_800);
        let output: Vec<f32> = input.iter().map(|x| limiter.process([*x; 2])[0]).collect();
        assert_eq!(output[latency..], input[..input.len() - latency]);
    }

    #[test]
    fn fdn_decays_at_the_requested_rate() {
        let is_prime = |n: u32| {
            (2..n)
                .take_while(|d| d * d <= n)
                .all(|d| !n.is_multiple_of(d))
        };
        assert!(FDN_DELAYS_48K.iter().all(|d| is_prime(*d)));
        let unit = hadamard8([0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        assert!((unit.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 1e-6);

        let (rt60, frames) = (0.8f32, 48_000);
        let filters = FDN_DELAYS_48K.map(|d| fdn_damping(d as f32, rt60, 1.0, SR));
        let mut lines = FDN_DELAYS_48K.map(|d| vec![0f32; d as usize]);
        let mut energy = vec![0f64; frames];
        for (i, slot) in energy.iter_mut().enumerate() {
            let read = std::array::from_fn(|k| filters[k].0 * lines[k][i % lines[k].len()]);
            *slot = read.iter().map(|v| f64::from(*v).powi(2)).sum();
            for (line, fed) in lines.iter_mut().zip(hadamard8(read)) {
                let index = i % line.len();
                line[index] = fed + if i == 0 { 1.0 } else { 0.0 };
            }
        }
        // Schroeder integration, T30 extrapolated to 60 dB.
        for i in (1..frames).rev() {
            energy[i - 1] += energy[i];
        }
        let time = |db: f64| {
            energy
                .iter()
                .position(|e| 10.0 * (e / energy[0]).log10() < db)
                .unwrap()
        };
        let measured = 2.0 * (time(-35.0) - time(-5.0)) as f32 / SR;
        assert!((measured / rt60 - 1.0).abs() < 0.05, "{measured}");
    }

    #[test]
    fn fdn_damping_hits_the_reference_frequency() {
        let (gain, pole) = fdn_damping(2_000.0, 2.0, 0.5, SR);
        let w = TAU * f64::from(FDN_HF_REFERENCE_HZ / SR);
        let (g, p) = (f64::from(gain), f64::from(pole));
        let response = g * (1.0 - p) / (1.0 - 2.0 * p * w.cos() + p * p).sqrt();
        let expected = 10f64.powf(-3.0 * 2_000.0 / 48_000.0);
        assert!(
            (response - expected).abs() < 1e-5,
            "{response} vs {expected}"
        );
    }

    fn clock(
        bpm: f64,
        beats_per_bar: u32,
        beat_unit: u32,
        subdivisions: u32,
    ) -> KlangMusicClockDesc {
        KlangMusicClockDesc {
            bpm,
            beats_per_bar,
            beat_unit,
            subdivisions,
            flags: 0,
            origin_sample: 1_000,
        }
    }

    #[test]
    fn music_clock_does_not_drift_and_quantizes_exactly() {
        let grid = MusicClock::new(&clock(120.0, 4, 4, 4), 48_000).unwrap();
        // 120 bpm at 48 kHz: 24 000 samples per beat, 96 000 per bar.
        assert_eq!(grid.sample_of(16 * 1_000_000), 1_000 + 96_000 * 1_000_000);
        assert_eq!(
            grid.quantize(1_000, KLANG_QUANTIZE_NEXT_BAR),
            1_000,
            "on the boundary is on time"
        );
        assert_eq!(grid.quantize(1_001, KLANG_QUANTIZE_NEXT_BEAT), 25_000);
        assert_eq!(grid.quantize(1_001, KLANG_QUANTIZE_NEXT_BAR), 97_000);
        assert_eq!(grid.quantize(5, KLANG_QUANTIZE_IMMEDIATE), 5);
        // 6/8 counts eighths, so a beat at 120 quarter notes per minute is 12 000 samples.
        let compound = MusicClock::new(&clock(120.0, 6, 8, 1), 48_000).unwrap();
        assert_eq!(compound.sample_of(1), 13_000);

        let odd = MusicClock::new(&clock(133.7, 7, 8, 3), 44_100).unwrap();
        for tick in (0..2_000_000).step_by(977) {
            let sample = odd.sample_of(tick);
            assert_eq!(odd.next_tick(sample, 1), tick);
            assert_eq!(odd.next_tick(sample + 1, 1), tick + 1);
            let position = odd.position(sample);
            assert_eq!(
                (position.bar, position.beat, position.subdivision),
                odd.split(tick)
            );
        }
        assert!(MusicClock::new(&clock(f64::NAN, 4, 4, 1), 48_000).is_none());
        assert!(MusicClock::new(&clock(120.0, 4, 3, 1), 48_000).is_none());
    }

    fn engine(flags: u32) -> (Controller, Renderer) {
        create(&KlangEngineConfig {
            flags,
            ..default_config()
        })
        .unwrap()
    }

    #[test]
    fn config_is_validated() {
        assert_eq!(validate(&default_config()), KlangStatus::Ok);
        let bad = |edit: fn(&mut KlangEngineConfig)| {
            let mut config = default_config();
            edit(&mut config);
            validate(&config)
        };
        assert_eq!(bad(|c| c.struct_size = 12), KlangStatus::AbiMismatch);
        assert_eq!(
            bad(|c| c.max_real_voices = 32),
            KlangStatus::InvalidArgument
        );
        assert_eq!(
            bad(|c| c.limiter_ceiling_db = f32::NAN),
            KlangStatus::InvalidArgument
        );
        assert_eq!(bad(|c| c.reserved[3] = 1), KlangStatus::InvalidArgument);
    }

    #[test]
    fn output_and_events_do_not_depend_on_call_sizes() {
        let run = |sizes: &[usize]| {
            let (mut control, mut renderer) = engine(KLANG_ENGINE_FLAG_TEST_TONE);
            let desc = KlangMusicClockDesc {
                origin_sample: 0,
                ..clock(171.3, 3, 4, 2)
            };
            assert_eq!(control.set_clock(Some(&desc)), KlangStatus::Ok);
            let mut audio = Vec::new();
            let mut events = Vec::new();
            for size in sizes.iter().cycle() {
                let mut block = vec![f32::NAN; size.min(&(48_000 - audio.len() / 2)) * 2];
                if block.is_empty() {
                    break;
                }
                renderer.render_interleaved(&mut block, 2);
                audio.extend(block);
                control.update();
                let mut out = [KlangEvent::default(); 16];
                let count = control.poll_events(&mut out);
                events.extend_from_slice(&out[..count]);
            }
            (audio, events)
        };
        let reference = run(&[64]);
        assert_eq!(
            reference.1.first().map(|e| (e.kind, e.sample_time)),
            Some((KLANG_EVENT_MUSIC_BAR, 0))
        );
        // 171.3 bpm in half beats over one second: ticks 0..=5.
        assert_eq!(reference.1.len(), 6);
        for sizes in [&[256][..], &[1024], &[1, 63, 7, 500, 129], &[333]] {
            assert!(run(sizes) == reference, "partition {sizes:?}");
        }
    }

    #[test]
    fn channel_layouts_and_partial_frames_are_defined() {
        let (_control, mut renderer) = engine(KLANG_ENGINE_FLAG_TEST_TONE);
        renderer.render_interleaved(&mut [0.0; 512], 2);
        let mut surround = [f32::NAN; 6 * 100 + 5];
        renderer.render_interleaved(&mut surround, 6);
        assert!(
            surround
                .chunks(6)
                .all(|f| f.get(2..).is_none_or(|rest| rest.iter().all(|x| *x == 0.0)))
        );
        assert!(surround[..600].chunks(6).any(|f| f[0] != 0.0));
        let mut mono = [f32::NAN; 64];
        renderer.render_interleaved(&mut mono, 1);
        assert!(mono.iter().all(|x| x.is_finite()));
    }

    #[test]
    fn full_command_ring_is_reported_and_recovers() {
        let (mut control, mut renderer) = engine(0);
        let accepted = (0..5_000)
            .filter(|_| control.set_clock(None) == KlangStatus::Ok)
            .count();
        assert_eq!(
            accepted as u32,
            KLANG_COMMAND_RING_CAPACITY - KLANG_COMMAND_RING_RESERVE
        );
        renderer.render_interleaved(&mut [0.0; 128], 2);
        control.update();
        assert_eq!(control.set_clock(None), KlangStatus::Ok);
        let telemetry = control.telemetry();
        assert_eq!(telemetry.commands_processed, accepted as u64);
        assert_eq!(telemetry.commands_rejected, 5_000 - accepted as u64);
    }

    #[test]
    fn tick_counter_tracks_the_os_clock() {
        let scale = rt::microseconds_per_tick();
        let (clock, start) = (std::time::Instant::now(), rt::ticks());
        while clock.elapsed().as_millis() < 20 {}
        let measured = rt::ticks().wrapping_sub(start) as f64 * scale;
        let actual = clock.elapsed().as_secs_f64() * 1e6;
        assert!(
            (measured / actual - 1.0).abs() < 0.02,
            "{measured} us vs {actual} us"
        );
    }
}
