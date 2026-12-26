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
    const FLAGS: u32 = (KLANG_VOICE_FLAG_START_PAUSED << 1) - 1;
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
        && p.mode <= KLANG_SPATIAL_HRTF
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
