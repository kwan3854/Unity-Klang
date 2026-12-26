//! Spatial stage (SPEC 02 section 3): from an emitter and the listener to gains, filters and ears.
//!
//! [`place`] runs at control rate for every voice. [`SpatialLane`] is the audio part of one real
//! voice, and the place to hook up `klang_spatial::BinauralPanner`: it gets the same mono block and
//! the same [`Placement`]. Until then headphones get the head shadow without the time difference
//! between the ears and without pinna cues.

use crate::abi::*;
use crate::rt::{Block, QUANTUM, Stereo, at, limit};
use core::f32::consts::{FRAC_PI_4, TAU};

const SOUND_SPEED: f32 = 343.0;
/// From here on a low-pass does nothing.
pub const OPEN_HZ: f32 = 20_000.0;
/// Air loss at 8 kHz in dB per metre.
const AIR_DB_PER_M: f32 = 0.04;

type Vec3 = [f32; 3];

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(v: Vec3) -> Option<Vec3> {
    let length = dot(v, v).sqrt();
    (length > 1e-6 && length.is_finite()).then(|| v.map(|x| x / length))
}

#[derive(Clone, Copy, Debug)]
pub struct Listener {
    position: Vec3,
    velocity: Vec3,
    right: Vec3,
    up: Vec3,
    forward: Vec3,
    speakers: bool,
}

impl Default for Listener {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            velocity: [0.0; 3],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            forward: [0.0, 0.0, 1.0],
            speakers: false,
        }
    }
}

impl Listener {
    /// `None` unless `forward` and `up` span a plane.
    pub fn from_abi(params: &KlangListenerParams) -> Option<Self> {
        let forward = unit(params.forward)?;
        // Left-handed: right = up x forward.
        let right = unit(cross(unit(params.up)?, forward))?;
        Some(Self {
            position: params.position,
            velocity: params.velocity,
            right,
            up: cross(forward, right),
            forward,
            speakers: params.output_mode == KLANG_LISTENER_SPEAKERS,
        })
    }
}

/// User-drawn attenuation, evenly spaced from the minimum to the maximum distance.
pub type Curves = [[f32; KLANG_ROLLOFF_CURVE_POINTS as usize]; KLANG_ROLLOFF_CURVES as usize];

/// How the listener hears one emitter right now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Distance, cone and occlusion.
    pub gain: f32,
    /// Pitch ratio.
    pub doppler: f32,
    /// Low-pass for air and occlusion, log2 of Hz.
    pub cutoff: f32,
    /// Unit vector from the listener in its own frame: right, up, forward.
    pub direction: Vec3,
    pub distance: f32,
    /// 0 = plain 2D, 1 = fully spatial.
    pub blend: f32,
    /// Loudness only, no direction.
    pub flat: bool,
    pub speakers: bool,
}

impl Placement {
    /// Where on the ear axis: -1 = left, 1 = right.
    pub fn lateral(&self) -> f32 {
        limit(self.direction[0], -1.0, 1.0)
    }
}

fn rolloff(params: &KlangSpatialParams, curves: &Curves, distance: f32) -> f32 {
    let near = params.min_distance_m.max(0.01);
    let far = params.max_distance_m.max(near + 0.01);
    let d = limit(distance, near, far);
    let u = (d - near) / (far - near);
    let factor = params.rolloff_factor.max(0.0);
    match params.rolloff {
        KLANG_ROLLOFF_LOG => 1.0 - factor * (d / near).ln() / (far / near).ln().max(1e-6),
        KLANG_ROLLOFF_LINEAR => 1.0 - factor * u,
        KLANG_ROLLOFF_CUSTOM => {
            let points = curves
                .get(params.rolloff_curve as usize)
                .map_or(&[][..], |curve| &curve[..]);
            let x = u * (KLANG_ROLLOFF_CURVE_POINTS - 1) as f32;
            let index = x as usize;
            let a = at(points, index);
            let b = points.get(index + 1).copied().unwrap_or(a);
            a + (b - a) * (x - index as f32)
        }
        // Inverse-square intensity is 1/d in pressure. The last 5 % of the range fade to zero.
        _ => near / (near + factor * (d - near)) * limit(20.0 * (1.0 - u), 0.0, 1.0),
    }
    .max(0.0)
}

/// Cutoff of a one-pole low-pass that passes `ratio` at `hz`.
fn cutoff_for(hz: f32, ratio: f32) -> f32 {
    limit(
        hz * ratio / (1.0 - ratio * ratio).max(1e-8).sqrt(),
        180.0,
        OPEN_HZ,
    )
}

/// Places an emitter. `room` is its acoustic state, or that of the listener.
pub fn place(
    params: &KlangSpatialParams,
    listener: &Listener,
    room: Option<&KlangAcousticState>,
    curves: &Curves,
) -> Placement {
    let mut to = [0f32; 3];
    for ((to, a), b) in to.iter_mut().zip(params.position).zip(listener.position) {
        *to = limit(a - b, -1e6, 1e6);
    }
    let distance = dot(to, to).sqrt();
    // Coincident sources are straight ahead.
    let direction = if distance > 1e-4 {
        to.map(|x| x / distance)
    } else {
        listener.forward
    };

    let mut gain = rolloff(params, curves, distance);
    if params.cone_inner_deg < 360.0 {
        let axis = unit(params.forward).unwrap_or([0.0, 0.0, 1.0]);
        let angle = 2.0 * limit(-dot(axis, direction), -1.0, 1.0).acos().to_degrees();
        let width = (params.cone_outer_deg - params.cone_inner_deg).max(1.0);
        let t = limit((angle - params.cone_inner_deg) / width, 0.0, 1.0);
        gain *= 1.0 + (params.cone_outer_gain - 1.0) * t;
    }
    let speed = |v: Vec3| limit(dot(v, direction) * params.doppler_factor, -250.0, 250.0);
    let doppler = limit(
        (SOUND_SPEED + speed(listener.velocity)) / (SOUND_SPEED + speed(params.velocity)),
        0.5,
        2.0,
    );

    let mut cutoff = OPEN_HZ.log2();
    if params.air_absorption > 0.0 {
        let past = (distance.min(params.max_distance_m) - params.min_distance_m).max(0.0);
        let loss = (past * AIR_DB_PER_M * params.air_absorption).min(80.0);
        cutoff = cutoff_for(8_000.0, 10f32.powf(-loss * 0.05)).log2();
    }
    if let Some(room) = room {
        let occlusion = limit(room.direct_occlusion, 0.0, 1.0);
        gain *= 1.0 - occlusion;
        let blocked = limit(room.transmission_lpf_hz, 180.0, OPEN_HZ).log2();
        cutoff = cutoff.min(OPEN_HZ.log2() + (blocked - OPEN_HZ.log2()) * occlusion);
    }

    // A source that surrounds the listener has no direction.
    let near = if params.source_radius_m > 0.0 {
        limit(distance / params.source_radius_m, 0.0, 1.0)
    } else {
        1.0
    };
    let focus = near * (1.0 - limit(params.spread_deg / 360.0, 0.0, 1.0));
    let local = [listener.right, listener.up, listener.forward].map(|axis| dot(axis, direction));
    Placement {
        gain,
        doppler,
        cutoff,
        direction: [local[0] * focus, local[1], local[2]],
        distance,
        blend: limit(params.spatial_blend, 0.0, 1.0),
        flat: params.mode == KLANG_SPATIAL_2D,
        speakers: listener.speakers || params.mode == KLANG_SPATIAL_STEREO_PAN,
    }
}

/// Filter settings of one lane at a quantum edge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Setting {
    /// Coefficient of the air and occlusion low-pass; 1 lets everything through.
    air: f32,
    /// Coefficient of the head shadow.
    head: f32,
    gain: [f32; 2],
    /// Share of each ear that bypasses the shadow.
    clear: [f32; 2],
}

/// Audio part of the spatial stage for one real voice.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpatialLane {
    setting: Option<Setting>,
    air: f32,
    ears: [f32; 2],
}

impl SpatialLane {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Renders the mono block `x` for both ears. `cutoff` is the smoothed value of
    /// [`Placement::cutoff`]. Loudness is applied by the caller.
    pub fn process(
        &mut self,
        x: &Block,
        placement: &Placement,
        cutoff: f32,
        sample_rate: f32,
        out: &mut Stereo,
    ) {
        let pole = |hz: f32| 1.0 - (-TAU * hz / sample_rate).exp();
        let lateral = placement.lateral();
        let hz = cutoff.exp2();
        let air = if hz >= OPEN_HZ - 1.0 { 1.0 } else { pole(hz) };
        let to = if placement.speakers {
            let (right, left) = (FRAC_PI_4 * (1.0 + lateral)).sin_cos();
            Setting {
                air,
                head: 1.0,
                gain: [left.max(0.0), right],
                clear: [1.0; 2],
            }
        } else {
            // The far ear loses up to 16 dB above the shadow corner.
            let shadow = |side: f32| 10f32.powf(-0.8 * side.max(0.0));
            Setting {
                air,
                head: pole(4_800.0 - 3_300.0 * lateral.abs()),
                gain: [1.0; 2],
                clear: [shadow(lateral), shadow(-lateral)],
            }
        };
        let from = self.setting.replace(to).unwrap_or(to);
        let [left, right] = out;
        let (mut low, mut ears) = (self.air, self.ears);
        for (index, ((x, l), r)) in x.iter().zip(left).zip(right).enumerate() {
            let t = (index + 1) as f32 * (1.0 / QUANTUM as f32);
            let glide = |a: f32, b: f32| a + (b - a) * t;
            low += (x - low) * glide(from.air, to.air);
            let head = glide(from.head, to.head);
            let mut heard = [0f32; 2];
            for ear in 0..2 {
                ears[ear] += (low - ears[ear]) * head;
                let clear = glide(from.clear[ear], to.clear[ear]);
                heard[ear] =
                    (ears[ear] + (low - ears[ear]) * clear) * glide(from.gain[ear], to.gain[ear]);
            }
            [*l, *r] = heard;
        }
        (self.air, self.ears) = (low, ears);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defaults;

    const CURVES: Curves = [[0.0; 32]; 16];

    fn at_position(position: Vec3) -> KlangSpatialParams {
        KlangSpatialParams {
            position,
            ..defaults::spatial()
        }
    }

    #[test]
    fn distance_curves_match_their_formulas() {
        let listener = Listener::default();
        let gain = |rolloff, z: f32| {
            let params = KlangSpatialParams {
                rolloff,
                ..at_position([0.0, 0.0, z])
            };
            let mut curves = CURVES;
            curves[0] = core::array::from_fn(|i| 1.0 - i as f32 / 31.0);
            place(&params, &listener, None, &curves).gain
        };
        for (rolloff, z, expected) in [
            (KLANG_ROLLOFF_INVERSE_SQUARE, 0.5, 1.0),
            (KLANG_ROLLOFF_INVERSE_SQUARE, 4.0, 0.25),
            (KLANG_ROLLOFF_INVERSE_SQUARE, 50.0, 0.0),
            (KLANG_ROLLOFF_LOG, 50f32.sqrt(), 0.5),
            (KLANG_ROLLOFF_LINEAR, 25.5, 0.5),
            (KLANG_ROLLOFF_CUSTOM, 25.5, 0.5),
            (KLANG_ROLLOFF_CUSTOM, 500.0, 0.0),
        ] {
            let gain = gain(rolloff, z);
            assert!((gain - expected).abs() < 1e-4, "{rolloff} {z}: {gain}");
        }
    }

    #[test]
    fn directions_follow_the_listener() {
        // Facing +X, so something at +Z is on the left in a left-handed frame.
        let listener = Listener::from_abi(&KlangListenerParams {
            forward: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            ..Default::default()
        })
        .unwrap();
        let placed = |x, z| place(&at_position([x, 0.0, z]), &listener, None, &CURVES);
        assert!((placed(0.0, 2.0).lateral() + 1.0).abs() < 1e-6);
        assert!((placed(3.0, 0.0).direction[2] - 1.0).abs() < 1e-6);
        assert!((placed(0.0, 0.0).direction[2] - 1.0).abs() < 1e-6);
        let flat = KlangListenerParams {
            forward: [0.0, 1.0, 0.0],
            up: [0.0, 1.0, 0.0],
            ..Default::default()
        };
        assert!(Listener::from_abi(&flat).is_none());
    }

    #[test]
    fn doppler_cone_and_occlusion() {
        let listener = Listener::default();
        let approaching = KlangSpatialParams {
            velocity: [0.0, 0.0, -34.3],
            ..at_position([0.0, 0.0, 10.0])
        };
        let placed = place(&approaching, &listener, None, &CURVES);
        assert!((placed.doppler - 1.0 / 0.9).abs() < 1e-4);

        // Emits along +Z, so the listener is right behind it.
        let away = KlangSpatialParams {
            cone_inner_deg: 60.0,
            cone_outer_deg: 120.0,
            cone_outer_gain: 0.25,
            ..at_position([0.0, 0.0, 2.0])
        };
        assert!((place(&away, &listener, None, &CURVES).gain - 0.125).abs() < 1e-3);

        let room = KlangAcousticState {
            direct_occlusion: 0.5,
            transmission_lpf_hz: 500.0,
            ..Default::default()
        };
        let near = at_position([0.0, 0.0, 1.0]);
        let blocked = place(&near, &listener, Some(&room), &CURVES);
        assert_eq!(blocked.gain, 0.5);
        // Halfway between 20 kHz and 500 Hz in octaves.
        assert!((blocked.cutoff.exp2() - (20_000f32 * 500.0).sqrt()).abs() < 5.0);
    }

    #[test]
    fn far_ear_is_shadowed_at_high_frequencies_only() {
        let placement = place(
            &at_position([1.0, 0.0, 0.0]),
            &Listener::default(),
            None,
            &CURVES,
        );
        let ears = |hz: f32| {
            let mut lane = SpatialLane::default();
            let mut energy = [0f32; 2];
            for quantum in 0..100 {
                let x = core::array::from_fn(|i| {
                    (TAU * hz * (quantum * 64 + i) as f32 / 48_000.0).sin()
                });
                let mut out = [[0.0; QUANTUM]; 2];
                lane.process(&x, &placement, OPEN_HZ.log2(), 48_000.0, &mut out);
                if quantum >= 20 {
                    for (energy, y) in energy.iter_mut().zip(&out) {
                        *energy += y.iter().map(|y| y * y).sum::<f32>();
                    }
                }
            }
            10.0 * (energy[0] / energy[1]).log10()
        };
        assert!(ears(100.0) > -0.5, "{}", ears(100.0));
        // 16 dB is the asymptote.
        assert!(ears(12_000.0) < -10.0, "{}", ears(12_000.0));
    }
}
