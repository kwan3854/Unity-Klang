//! Default parameter blocks returned by the `klang_*_default` functions.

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
                100.0, 0.0, 0.707, 0.0, 500.0, 0.0, 1.0, 0.0, 3000.0, 0.0, 1.0, 0.0, 10_000.0, 0.0,
                0.707, 0.0,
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

// ---- v1.1 ---------------------------------------------------------------------------------------

pub fn soundfield() -> KlangSoundfieldConfig {
    KlangSoundfieldConfig {
        struct_size: size_of::<KlangSoundfieldConfig>() as u32,
        order: 2,
        decode_mode: KLANG_DECODE_MAGLS,
        taps: 128,
        direct_voices: 8,
        reflection_order: 1,
        reflection_voices: 64,
        reserved: 0,
    }
}

/// Switches the window on, as the default soundfield does with its feature.
pub fn hdr() -> KlangHdrConfig {
    KlangHdrConfig {
        struct_size: size_of::<KlangHdrConfig>() as u32,
        flags: KLANG_HDR_FLAG_ENABLE,
        bus_mask: 1 << KLANG_BUS_SFX | 1 << KLANG_BUS_FOLEY | 1 << KLANG_BUS_AMBIENCE,
        reserved: 0,
        window_top_db: -14.0,
        window_size_db: 40.0,
        max_top_db: 24.0,
        strength: 1.0,
        attack_ms: 10.0,
        hold_ms: 100.0,
        release_db_per_s: 20.0,
        knee_db: 6.0,
    }
}

/// How v0.1 starts sounds: nothing is refused.
pub fn event_rules() -> KlangEventRules {
    KlangEventRules {
        struct_size: size_of::<KlangEventRules>() as u32,
        steal_policy: KLANG_STEAL_QUIETEST,
        scope: KLANG_SCOPE_GLOBAL,
        priority: 128,
        audibility_cull_db: -144.0,
        content_rms_db: -20.0,
        steal_fade_ms: 5.0,
        ..Default::default()
    }
}

/// `None` for an unknown kind.
pub fn modulator(kind: u32) -> Option<KlangModulatorDesc> {
    matches!(
        kind,
        KLANG_MODULATOR_LFO | KLANG_MODULATOR_RANDOM | KLANG_MODULATOR_ENVELOPE
    )
    .then(|| KlangModulatorDesc {
        struct_size: size_of::<KlangModulatorDesc>() as u32,
        kind,
        waveform: KLANG_LFO_SINE,
        rate_hz: 1.0,
        depth: 1.0,
        pulse_width: 0.5,
        sustain: 1.0,
        ..Default::default()
    })
}

pub fn streaming() -> KlangStreamingConfig {
    KlangStreamingConfig {
        struct_size: size_of::<KlangStreamingConfig>() as u32,
        max_streams: 16,
        ring_frames: 1 << 14,
        refill_frames: 4096,
        head_ms: 200.0,
        ..Default::default()
    }
}
