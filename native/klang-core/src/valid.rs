//! Checks of everything that crosses the ABI (section 8, rule 3): a value outside its documented
//! range is refused, never clamped.

use crate::abi::*;
use crate::dsp::Fade;
use crate::snapshots::range;

const COORDINATE: f32 = 1e7;

/// Every requested time is brought down to this one, so that arithmetic with it cannot overflow.
/// At 48 kHz it is three million years away.
pub const LATEST: u64 = 1 << 62;
/// One hour.
const LONGEST_MS: f32 = 3.6e6;

fn within(x: f32, low: f32, high: f32) -> bool {
    (low..=high).contains(&x) // false for NaN
}

pub fn gain(x: f32) -> bool {
    within(x, 0.0, 4.0)
}

pub fn time_ms(x: f32) -> bool {
    within(x, 0.0, LONGEST_MS)
}

pub fn quantize(x: u32) -> bool {
    x <= KLANG_QUANTIZE_NEXT_MARKER
}

pub fn curve(x: u32) -> bool {
    Fade::from_abi(x).is_some()
}

fn hertz(x: f32) -> bool {
    within(x, 0.0, 192_000.0)
}

fn point(v: [f32; 3]) -> bool {
    v.iter().all(|x| within(*x, -COORDINATE, COORDINATE))
}

/// PLAY, without what depends on the engine: source, bus and capacity.
pub fn play(c: &KlangVoiceCommand) -> bool {
    // Whether the instance exists is for `instances` to say.
    const FLAGS: u32 = ((KLANG_VOICE_FLAG_START_PAUSED << 1) - 1)
        | KLANG_VOICE_FLAG_INSTANCE
        | KLANG_VOICE_FLAG_FADE_AT_END;
    c.flags & !FLAGS == 0
        && c.loop_count >= -1
        && c.priority <= 255
        && gain(c.gain)
        && within(c.pitch, 0.125, 8.0)
        && within(c.pan, -1.0, 1.0)
        && within(c.width, 0.0, 2.0)
        && time_ms(c.fade_in_ms)
        && time_ms(c.fade_out_ms)
        && curve(c.fade_curve)
        && hertz(c.lowpass_hz)
        && hertz(c.highpass_hz)
        && gain(c.reverb_send)
        && gain(c.delay_send)
        && time_ms(c.ramp_ms)
        && quantize(c.quantize)
}

/// The fields of SET_PARAMS that the mask names.
pub fn set_params(c: &KlangVoiceCommand) -> bool {
    const ALL: u32 = (KLANG_VOICE_PARAM_LOOP_COUNT << 1) - 1;
    let fields = [
        (KLANG_VOICE_PARAM_GAIN, gain(c.gain)),
        (KLANG_VOICE_PARAM_PITCH, within(c.pitch, 0.125, 8.0)),
        (KLANG_VOICE_PARAM_PAN, within(c.pan, -1.0, 1.0)),
        (KLANG_VOICE_PARAM_WIDTH, within(c.width, 0.0, 2.0)),
        (KLANG_VOICE_PARAM_LOWPASS, hertz(c.lowpass_hz)),
        (KLANG_VOICE_PARAM_HIGHPASS, hertz(c.highpass_hz)),
        (KLANG_VOICE_PARAM_REVERB_SEND, gain(c.reverb_send)),
        (KLANG_VOICE_PARAM_DELAY_SEND, gain(c.delay_send)),
        (KLANG_VOICE_PARAM_PRIORITY, c.priority <= 255),
        (KLANG_VOICE_PARAM_LOOP_COUNT, c.loop_count >= -1),
    ];
    c.param_mask & !ALL == 0
        && time_ms(c.ramp_ms)
        && fields
            .iter()
            .all(|(bit, valid)| c.param_mask & bit == 0 || *valid)
}

pub fn spatial(p: &KlangSpatialParams) -> bool {
    point(p.position)
        && point(p.velocity)
        && point(p.forward)
        && within(p.min_distance_m, 0.0, COORDINATE)
        && within(p.max_distance_m, 0.0, COORDINATE)
        && within(p.rolloff_factor, 0.0, 100.0)
        && p.rolloff <= KLANG_ROLLOFF_CUSTOM
        && within(p.doppler_factor, 0.0, 10.0)
        && within(p.spread_deg, 0.0, 360.0)
        && within(p.spatial_blend, 0.0, 1.0)
        && within(p.cone_inner_deg, 0.0, 360.0)
        && within(p.cone_outer_deg, 0.0, 360.0)
        && within(p.cone_outer_gain, 0.0, 1.0)
        && within(p.air_absorption, 0.0, 10.0)
        && within(p.source_radius_m, 0.0, COORDINATE)
        && p.mode <= KLANG_SPATIAL_HRTF_DIRECT
        && p.rolloff_curve < KLANG_ROLLOFF_CURVES
        && p.reserved == 0
}

pub fn listener(p: &KlangListenerParams) -> bool {
    point(p.position)
        && point(p.velocity)
        && point(p.forward)
        && point(p.up)
        && within(p.head_radius_m, 0.0, 1.0)
        && p.output_mode <= KLANG_LISTENER_SPEAKERS
        && p.reserved == [0; 2]
}

pub fn acoustic(p: &KlangAcousticState) -> bool {
    let all = |values: &[f32; 6], low, high| values.iter().all(|x| within(*x, low, high));
    all(&p.wall_distance_m, 0.0, COORDINATE)
        && all(&p.wall_absorption, 0.0, 1.0)
        && within(p.room_volume_m3, 0.0, 1e12)
        && within(p.rt60_s, 0.0, 60.0)
        && within(p.direct_occlusion, 0.0, 1.0)
        && hertz(p.transmission_lpf_hz)
        && all(&p.tap_delay_ms, 0.0, 10_000.0)
        && all(&p.tap_gain, 0.0, 4.0)
        && all(&p.tap_pan, -1.0, 1.0)
        && gain(p.early_gain)
        && gain(p.late_gain)
        && within(p.hf_ratio, 0.0, 1.0)
        && within(p.pre_delay_ms, 0.0, 10_000.0)
        && time_ms(p.blend_ms)
        && p.reserved == 0
}

pub fn bus(p: &KlangBusParams) -> bool {
    const FLAGS: u32 = KLANG_BUS_FLAG_MUTE | KLANG_BUS_FLAG_SOLO | KLANG_BUS_FLAG_BYPASS_RACK;
    gain(p.gain)
        && within(p.width, 0.0, 2.0)
        && within(p.balance, -1.0, 1.0)
        && time_ms(p.ramp_ms)
        && p.flags & !FLAGS == 0
        && p.reserved == 0
}

pub fn send(p: &KlangSendParams) -> bool {
    gain(p.gain)
        && time_ms(p.ramp_ms)
        && p.flags & !KLANG_SEND_FLAG_PRE_FADER == 0
        && p.reserved == 0
}

/// Everything but the key bus.
pub fn dsp(p: &KlangDspParams) -> bool {
    const FLAGS: u32 = KLANG_DSP_FLAG_BYPASS | KLANG_DSP_FLAG_FOLLOW_ACOUSTICS;
    let mode = match p.kind {
        KLANG_DSP_EQ4 => p
            .mode
            .to_le_bytes()
            .iter()
            .all(|band| u32::from(*band) <= KLANG_EQ_BAND_HIGH_SHELF),
        KLANG_DSP_COMPRESSOR => p.mode <= KLANG_COMP_MODE_PEAK,
        KLANG_DSP_DELAY => p.mode <= KLANG_DELAY_MODE_TAPE,
        _ => p.mode == 0,
    };
    let values = (0u32..).zip(&p.p).all(|(index, x)| {
        let (low, high) = range(p.kind, index);
        within(*x, low, high)
    });
    p.kind <= KLANG_DSP_CHORUS
        && p.flags & !FLAGS == 0
        && mode
        && values
        && within(p.wet, 0.0, 1.0)
        && time_ms(p.ramp_ms)
}

pub fn snapshot(p: &KlangSnapshotTransition) -> bool {
    within(p.weight, 0.0, 1.0)
        && time_ms(p.duration_ms)
        && matches!(p.curve, KLANG_FADE_S_CURVE | KLANG_FADE_LINEAR)
        && quantize(p.quantize)
}

/// Everything but the ids.
pub fn transition(p: &KlangMusicTransition) -> bool {
    quantize(p.quantize)
        && curve(p.fade_curve)
        && time_ms(p.fade_in_ms)
        && time_ms(p.fade_out_ms)
        && gain(p.stinger_gain)
        && p.sync_position <= 1
}

// ---- v1.1 ---------------------------------------------------------------------------------------
//
// Everything but `struct_size`, which has a status of its own, and what depends on the engine.

/// A level in dB. Everything below -144 dB is silence, however far.
fn level_db(x: f32) -> bool {
    within(x, f32::MIN, 24.0)
}

fn finite(x: f32) -> bool {
    x.is_finite()
}

/// Whether `struct_size` is that of `T`.
pub fn size_of_struct<T>(struct_size: u32) -> Result<(), KlangStatus> {
    if struct_size as usize == size_of::<T>() {
        Ok(())
    } else {
        Err(KlangStatus::AbiMismatch)
    }
}

pub fn soundfield(p: &KlangSoundfieldConfig) -> bool {
    p.order <= KLANG_MAX_SOUNDFIELD_ORDER
        && p.decode_mode <= KLANG_DECODE_DUAL_BAND
        && matches!(p.taps, 64 | 128 | 256)
        && p.direct_voices <= 32
        && p.reflection_order <= 1
        && p.reflection_voices <= 256
        && p.reserved == 0
}

/// `coefficients` holds ears, channels and taps; a symmetric head stores one ear.
pub fn hrtf_table(p: &KlangHrtfTableDesc, coefficients: &[f32]) -> bool {
    let ears = if p.flags & KLANG_HRTF_FLAG_SYMMETRIC != 0 {
        1
    } else {
        2
    };
    (1..=KLANG_MAX_SOUNDFIELD_ORDER).contains(&p.order)
        && (16..=KLANG_MAX_HRTF_TAPS).contains(&p.taps)
        && p.taps.is_multiple_of(16)
        && p.flags & !KLANG_HRTF_FLAG_SYMMETRIC == 0
        && within(p.latency_frames, 0.0, p.taps as f32)
        && within(p.head_radius_m, 0.01, 1.0)
        && p.reserved == 0
        && coefficients.len() as u32 == ears * (p.order + 1).pow(2) * p.taps
        && coefficients.iter().all(|x| finite(*x))
}

pub fn hdr(p: &KlangHdrConfig) -> bool {
    p.flags & !KLANG_HDR_FLAG_ENABLE == 0
        && p.reserved == 0
        && within(p.window_top_db, -60.0, 0.0)
        && within(p.window_size_db, 12.0, 96.0)
        && within(p.max_top_db, p.window_top_db, 60.0)
        && within(p.strength, 0.0, 1.0)
        && within(p.attack_ms, 1.0, 200.0)
        && within(p.hold_ms, 0.0, 2_000.0)
        && within(p.release_db_per_s, 1.0, 200.0)
        && within(p.knee_db, 1.0, 24.0)
}

pub fn event(event: u32) -> bool {
    event < KLANG_MAX_EVENTS
}

pub fn event_rules(p: &KlangEventRules) -> bool {
    p.flags & !(KLANG_RULE_FLAG_CULL_LOOPS | KLANG_RULE_FLAG_KEEP_OPEN) == 0
        && p.max_polyphony <= KLANG_MAX_INSTANCES
        && p.steal_policy <= KLANG_STEAL_FURTHEST
        && p.scope <= KLANG_SCOPE_EMITTER
        && p.group < KLANG_MAX_POLYPHONY_GROUPS
        && p.priority <= 255
        && within(p.cooldown_ms, 0.0, 60_000.0)
        && level_db(p.audibility_cull_db)
        && within(p.max_distance_m, 0.0, COORDINATE)
        && level_db(p.content_rms_db)
        && within(p.hdr_level_db, -40.0, 60.0)
        && within(p.steal_fade_ms, 1.0, 100.0)
        && p.reserved == [0; 3]
}

/// Group 0 means none and has no rules.
pub fn polyphony_group(group: u32, max_instances: u32, steal_policy: u32) -> bool {
    (1..KLANG_MAX_POLYPHONY_GROUPS).contains(&group)
        && max_instances <= KLANG_MAX_INSTANCES
        && steal_policy <= KLANG_STEAL_FURTHEST
}

/// Everything but the bus and the source.
pub fn instance(p: &KlangInstanceDesc) -> bool {
    event(p.event)
        && (KLANG_SOURCE_CLIP..=KLANG_SOURCE_PCM_STREAM).contains(&p.source_kind)
        && gain(p.gain)
        && within(p.occlusion, 0.0, 1.0)
        && p.flags & !KLANG_INSTANCE_FLAG_LOOP == 0
        && room(p.room)
        && p.reserved == 0
}

pub fn route(p: &KlangModRoute) -> bool {
    let (kind, index) = (p.source >> 24, p.source & 0x00FF_FFFF);
    let source = match kind {
        KLANG_MOD_SOURCE_CONSTANT => index == 0,
        KLANG_MOD_SOURCE_RTPC => rtpc_id(index),
        KLANG_MOD_SOURCE_MODULATOR => modulator_id(index),
        KLANG_MOD_SOURCE_BUILTIN => index <= KLANG_BUILTIN_AGE_S,
        _ => false,
    };
    // A curve needs a stretch to lie over.
    let curve = p.curve == KLANG_CURVE_LINEAR || curve_id(p.curve) && p.curve_min != p.curve_max;
    source
        && (KLANG_MOD_GAIN_DB..=KLANG_MOD_WEIGHT).contains(&p.target)
        && curve
        && [p.curve_min, p.curve_max, p.scale, p.offset]
            .into_iter()
            .all(finite)
}

pub fn curve_id(curve: u32) -> bool {
    curve < KLANG_MAX_CURVES
}

pub fn curve_points(points: &[f32]) -> bool {
    points.len() == KLANG_CURVE_POINTS as usize && points.iter().all(|x| finite(*x))
}

pub fn rtpc_id(rtpc: u32) -> bool {
    rtpc < KLANG_MAX_RTPCS
}

pub fn rtpc(p: &KlangRtpcDesc) -> bool {
    p.flags & !KLANG_RTPC_FLAG_INSTANCE == 0
        && finite(p.min_value)
        && finite(p.max_value)
        && within(p.default_value, p.min_value, p.max_value)
        && within(p.seek_up_per_s, 0.0, f32::MAX)
        && within(p.seek_down_per_s, 0.0, f32::MAX)
        && p.reserved == 0
}

/// Values for [`KlangParamValue::param`] being RTPC ids.
pub fn rtpc_values(values: &[KlangParamValue]) -> bool {
    values
        .iter()
        .all(|item| rtpc_id(item.param) && finite(item.value))
}

pub fn modulator_id(modulator: u32) -> bool {
    modulator < KLANG_MAX_MODULATORS
}

pub fn modulator(p: &KlangModulatorDesc) -> bool {
    const FLAGS: u32 = KLANG_MODULATOR_FLAG_FREE_RUN | KLANG_MODULATOR_FLAG_AUDIO_RATE;
    let audio_rate = p.flags & KLANG_MODULATOR_FLAG_AUDIO_RATE != 0;
    let wave = p.waveform <= KLANG_LFO_SMOOTH_RANDOM
        && (!audio_rate || p.kind == KLANG_MODULATOR_LFO && p.waveform <= KLANG_LFO_TRIANGLE);
    (KLANG_MODULATOR_LFO..=KLANG_MODULATOR_ENVELOPE).contains(&p.kind)
        && wave
        && p.flags & !FLAGS == 0
        && within(p.rate_hz, 0.001, if audio_rate { 200.0 } else { 20.0 })
        && finite(p.depth)
        && within(p.phase, 0.0, 1.0)
        && within(p.pulse_width, 0.01, 0.99)
        && [p.delay_ms, p.attack_ms, p.hold_ms, p.decay_ms, p.release_ms]
            .into_iter()
            .all(time_ms)
        && within(p.sustain, 0.0, 1.0)
        && p.reserved == 0
}

pub fn streaming(p: &KlangStreamingConfig) -> bool {
    p.flags == 0
        && p.max_streams <= KLANG_MAX_STREAMS
        && p.ring_frames.is_power_of_two()
        && (1 << 13..=1 << 18).contains(&p.ring_frames)
        && (256..=p.ring_frames / 4).contains(&p.refill_frames)
        && within(p.head_ms, 50.0, 1_000.0)
        && p.reserved == [0; 2]
}

/// Streams from a file have to be streams; from memory, ADPCM is welcome too.
pub fn encoded_clip(p: &KlangEncodedClipDesc) -> bool {
    let end = match p.loop_end_frame {
        0 => p.frame_count,
        end => end,
    };
    let rate = match p.storage {
        KLANG_STORAGE_OPUS_STREAM => p.sample_rate == 48_000,
        KLANG_STORAGE_ADPCM_RAM | KLANG_STORAGE_VORBIS_STREAM => {
            (8_000..=192_000).contains(&p.sample_rate)
        }
        _ => false,
    };
    rate && p.flags & !KLANG_ENCODED_FLAG_BORROW == 0
        && (1..=2).contains(&p.channels)
        && level_db(p.rms_db)
        && (1..=u64::from(u32::MAX)).contains(&p.frame_count)
        && end <= p.frame_count
        && p.loop_start_frame < end
        && p.reserved == [0; 2]
}

pub fn room(room: u32) -> bool {
    room < KLANG_MAX_ROOMS
}

pub fn portal_id(portal: u32) -> bool {
    (1..=KLANG_MAX_PORTALS).contains(&portal)
}

pub fn openness(x: f32) -> bool {
    within(x, 0.0, 1.0)
}

/// A width of 0 removes the portal, whatever the other fields say.
pub fn portal(p: &KlangPortalDesc) -> bool {
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let unit = |v: [f32; 3]| (dot(v, v) - 1.0).abs() < 1e-2;
    portal_id(p.id)
        && (p.half_width_m == 0.0
            || p.room_a != p.room_b
                && room(p.room_a)
                && room(p.room_b)
                && p.flags == 0
                && point(p.center)
                && unit(p.right)
                && unit(p.up)
                && dot(p.right, p.up).abs() < 1e-2
                && within(p.half_width_m, 0.0, COORDINATE)
                && within(p.half_height_m, 0.0, COORDINATE)
                && openness(p.openness)
                && p.loss_db.iter().all(|x| within(*x, 0.0, 144.0))
                && p.reserved == 0)
}

pub fn live_flags(flags: u32) -> bool {
    flags & !(KLANG_LIVE_FLAG_VOICES | KLANG_LIVE_FLAG_STAGES | KLANG_LIVE_FLAG_PATHS) == 0
}
