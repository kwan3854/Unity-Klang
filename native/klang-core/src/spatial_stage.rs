//! Spatial stage (SPEC 02 section 3): from an emitter and the listener to gains, filters and ears.
//!
//! [`place`] runs at control rate for every voice. [`SpatialLane`] is the audio part of one real
//! voice: the propagation filters, the binaural panner and the early reflections of `klang-spatial`.
//!
//! ```text
//! mono ─► air ─► wall ─┬─► head or speakers ─► direct sound
//!                      └─► history ─► 6 taps ─► reflections
//! ```
//!
//! Beside a soundfield ([`crate::field`]) the sound before the head and the taps go there instead, or
//! to both places while a voice changes from one to the other.

use crate::abi::*;
use crate::field::{Way, images};
use crate::live::Stage;
use crate::mixer::{Mixer, crossfade, mix};
use crate::parts::Parts;
use crate::rt::{Block, SILENCE, Stereo, at, limit};
#[cfg(test)]
use alloc::vec::Vec;
use klang_spatial::reflections::Spread;
use klang_spatial::soundfield::{Gains, encode};
use klang_spatial::{
    BinauralCues, BinauralPanner, DirectPath, EarlyReflection, EarlyReflectionEngine, OPEN_LPF_HZ,
    Occlusion, OutputMode, PropagationProcessor, SOUND_SPEED_MPS,
};
float_math!();

/// Air loss at 8 kHz in dB per metre.
const AIR_DB_PER_M: f32 = 0.04;
/// Head of a listener who does not say.
const HEAD_RADIUS_M: f32 = 0.0875;
/// The cutoff of a wall applies in full from this occlusion on.
const FULL_WALL: f32 = 0.25;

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
    pub position: Vec3,
    pub velocity: Vec3,
    /// Unit vectors of the head in world axes.
    pub right: Vec3,
    pub up: Vec3,
    pub forward: Vec3,
    pub head_radius_m: f32,
    pub speakers: bool,
}

impl Default for Listener {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            velocity: [0.0; 3],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            forward: [0.0, 0.0, 1.0],
            head_radius_m: HEAD_RADIUS_M,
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
            head_radius_m: if params.head_radius_m > 0.0 {
                params.head_radius_m
            } else {
                HEAD_RADIUS_M
            },
            speakers: params.output_mode == KLANG_LISTENER_SPEAKERS,
        })
    }

    /// Turns a direction in the frame of the head into world axes.
    pub fn world(&self, [right, up, forward]: Vec3) -> Vec3 {
        let axes = self.right.iter().zip(&self.up).zip(&self.forward);
        let mut world = [0.0; 3];
        for (world, ((x, y), z)) in world.iter_mut().zip(axes) {
            *world = x * right + y * up + z * forward;
        }
        world
    }

    /// Tells one attitude of the head from the next.
    fn attitude(&self) -> u8 {
        let axes = self.right.iter().chain(&self.forward);
        let mixed = axes.fold(0u32, |sum, x| {
            (sum ^ x.to_bits())
                .wrapping_mul(0x9E37_79B1)
                .rotate_left(15)
        });
        (mixed >> 24) as u8
    }
}

/// User-drawn attenuation, evenly spaced from the minimum to the maximum distance.
pub type Curves = [[f32; KLANG_ROLLOFF_CURVE_POINTS as usize]; KLANG_ROLLOFF_CURVES as usize];

/// How the listener hears one emitter right now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Distance and cone.
    pub gain: f32,
    /// Pitch ratio.
    pub doppler: f32,
    /// Low-pass of the air in Hz.
    pub air_hz: f32,
    /// Share of the pressure that walls take away, and the low-pass of what gets through.
    pub occlusion: f32,
    pub wall_hz: f32,
    /// Unit vector from the listener in its own frame: right, up, forward.
    pub direction: Vec3,
    pub distance: f32,
    pub head_radius_m: f32,
    /// 0 = plain 2D, 1 = fully spatial.
    pub blend: f32,
    /// Loudness only, no direction.
    pub flat: bool,
    pub speakers: bool,
    /// Apparent size: half of 1 minus the cosine of the angle between the middle and the edge of the
    /// source, in 255 steps. 0 is a point.
    pub width: u8,
    /// The head has turned if this is another number. A source may turn with it.
    pub attitude: u8,
    /// `KLANG_SPATIAL_*` as the host asked for it.
    pub mode: u32,
}

impl Placement {
    /// Share of the voice that reaches the listener.
    pub fn audible(&self) -> f32 {
        (1.0 - self.blend) + self.blend * self.gain * (1.0 - self.occlusion)
    }

    /// Cosine of the angle between the middle and the edge of the source.
    pub fn cos_width(&self) -> f32 {
        1.0 - f32::from(self.width) * (2.0 / 255.0)
    }

    /// Unit vector from the listener to the source in world axes.
    pub fn world(&self, listener: &Listener) -> Vec3 {
        let [right, up, forward] = self.direction;
        // A wide source has lost some of its way to the side, but not the side.
        let whole = (1.0 - up * up - forward * forward).max(0.0).sqrt();
        let right = if whole - right.abs() < 1e-3 {
            right
        } else {
            whole.copysign(right)
        };
        listener.world([right, up, forward])
    }
}

/// First reflections of a voice: the taps, and their common gain.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Echoes {
    pub taps: [EarlyReflection; 6],
    pub gain: f32,
}

impl Echoes {
    pub fn of(room: Option<&KlangAcousticState>) -> Self {
        room.map_or_else(Self::default, |room| Self {
            taps: core::array::from_fn(|index| EarlyReflection {
                delay_s: at(&room.tap_delay_ms, index) * 0.001,
                gain: at(&room.tap_gain, index),
                pan: at(&room.tap_pan, index),
            }),
            gain: room.early_gain,
        })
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
        OPEN_LPF_HZ,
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
        (SOUND_SPEED_MPS + speed(listener.velocity)) / (SOUND_SPEED_MPS + speed(params.velocity)),
        0.5,
        2.0,
    );

    let mut air_hz = OPEN_LPF_HZ;
    if params.air_absorption > 0.0 {
        let past = (distance.min(params.max_distance_m) - params.min_distance_m).max(0.0);
        let loss = (past * AIR_DB_PER_M * params.air_absorption).min(80.0);
        air_hz = cutoff_for(8_000.0, 10f32.powf(-loss * 0.05));
    }
    let flat = params.mode == KLANG_SPATIAL_2D;
    let (mut occlusion, mut wall_hz) = (0.0, OPEN_LPF_HZ);
    if let Some(room) = room {
        occlusion = limit(room.direct_occlusion, 0.0, 1.0);
        // Nothing to filter where nothing is in the way.
        let share = limit(occlusion / FULL_WALL, 0.0, 1.0);
        let through = limit(room.transmission_lpf_hz, 180.0, OPEN_LPF_HZ);
        wall_hz = limit(
            OPEN_LPF_HZ * (through / OPEN_LPF_HZ).powf(share),
            180.0,
            OPEN_LPF_HZ,
        );
    }
    if flat {
        gain *= 1.0 - occlusion;
        occlusion = 0.0;
    }

    // A source that surrounds the listener has no direction.
    let near = if params.source_radius_m > 0.0 {
        limit(distance / params.source_radius_m, 0.0, 1.0)
    } else {
        1.0
    };
    let focus = near * (1.0 - limit(params.spread_deg / 360.0, 0.0, 1.0));
    let local = [listener.right, listener.up, listener.forward].map(|axis| dot(axis, direction));
    // Half the spread, or the angle that the source fills if that is more.
    let mut cos_width = 1.0f32;
    if params.source_radius_m > 0.0 {
        let filled = limit(params.source_radius_m / distance.max(1e-4), 0.0, 1.0);
        cos_width = (1.0 - filled * filled).max(0.0).sqrt();
    }
    if params.spread_deg > 0.0 {
        let half = 0.5 * limit(params.spread_deg, 0.0, 360.0);
        cos_width = cos_width.min(half.to_radians().cos());
    }
    Placement {
        gain,
        doppler,
        air_hz,
        occlusion,
        wall_hz,
        direction: [local[0] * focus, local[1], local[2]],
        distance,
        head_radius_m: listener.head_radius_m,
        blend: limit(params.spatial_blend, 0.0, 1.0),
        flat,
        speakers: listener.speakers || params.mode == KLANG_SPATIAL_STEREO_PAN,
        width: (127.5 * (1.0 - cos_width) + 0.5) as u8,
        attitude: listener.attitude(),
        mode: params.mode,
    }
}

/// Mono path for distant handheld voices and the direct tier. Pan,
/// occlusion and filter coefficients glide even when the listener jumps.
#[derive(Debug, Default)]
struct SimplePath {
    started: bool,
    amount: f32,
    previous: Option<[f32; 3]>,
    z: f32,
}

impl SimplePath {
    fn fade(&mut self, simple: bool, rate: f32) -> [f32; 2] {
        let goal = f32::from(simple);
        let step = 1.0 / crate::tier::fade_quanta(rate as u32) as f32;
        let old = if self.started { self.amount } else { goal };
        self.started = true;
        self.amount = old + limit(goal - old, -step, step);
        [old, self.amount]
    }

    fn process(&mut self, x: &Block, p: &Placement, octaves: f32, rate: f32, audio: &mut Stereo) {
        let [l, r] = crate::lane::pan(p.direction[0]);
        let gain = 1.0 - p.occlusion;
        let hz = limit(
            octaves.exp2().min(p.air_hz).min(p.wall_hz),
            20.0,
            0.49 * rate,
        );
        let pole = (-core::f32::consts::TAU * hz / rate).exp();
        let to = [l * gain, r * gain, pole];
        let from = self.previous.replace(to).unwrap_or(to);
        let [left, right] = audio;
        for (i, ((l, r), sample)) in left.iter_mut().zip(right).zip(x).enumerate() {
            let t = (i + 1) as f32 / crate::rt::QUANTUM as f32;
            let ramp = |i: usize| from[i] + t * (to[i] - from[i]);
            self.z = sample + ramp(2) * (self.z - sample) + crate::rt::ANTI_DENORMAL;
            *l = self.z * ramp(0);
            *r = self.z * ramp(1);
        }
    }
}

/// Processors of one lane.
#[derive(Debug)]
struct Chain {
    path: PropagationProcessor,
    panner: BinauralPanner,
    room: EarlyReflectionEngine,
}

/// What a lane brings along for [`SpatialLane::render`], and where its sound may go besides `direct`
/// and `reflected`. Gains are pairs for the start and the end of the quantum.
#[derive(Debug)]
pub struct Outlet<'a> {
    pub parts: &'a mut Parts,
    pub mixer: &'a mut Mixer,
    pub listener: &'a Listener,
    pub lane: usize,
    pub voice: KlangVoiceId,
    pub bus: usize,
    /// Loudness of the spatial part. The caller applies it to `direct` and `reflected`, but not to
    /// what goes into a soundfield.
    pub space: [f32; 2],
    pub lowpass_octaves: f32,
    /// The caller sends `direct` to these returns. Whatever goes into a soundfield has to be sent
    /// from here.
    pub reverb: [f32; 2],
    pub delay: [f32; 2],
}

/// Audio part of the spatial stage for one real voice. All its memory is reserved in advance.
#[derive(Debug)]
pub struct SpatialLane {
    /// `None` only at sample rates no engine accepts.
    chain: Option<Chain>,
    simple: SimplePath,
    rate: f32,
    placement: Option<Placement>,
    echoes: Option<Echoes>,
}

impl SpatialLane {
    pub fn new(sample_rate: u32) -> Self {
        let chain = || {
            Some(Chain {
                path: PropagationProcessor::without_doppler(sample_rate)?,
                panner: BinauralPanner::new(sample_rate)?,
                room: EarlyReflectionEngine::new(sample_rate)?,
            })
        };
        Self {
            chain: chain(),
            simple: SimplePath::default(),
            rate: sample_rate as f32,
            placement: None,
            echoes: None,
        }
    }

    pub fn heap_bytes(&self) -> usize {
        self.chain
            .as_ref()
            .map_or(0, |chain| chain.room.heap_bytes())
    }

    /// Forgets what it heard. The next placement applies at once.
    pub fn reset(&mut self) {
        self.simple = SimplePath::default();
        self.reset_full();
    }

    fn reset_full(&mut self) {
        if self.placement.take().is_some()
            && let Some(chain) = &mut self.chain
        {
            chain.path.reset();
            chain.panner.reset();
            chain.room.reset();
        }
        self.echoes = None;
    }

    /// Reflections of past sounds are still to come.
    pub fn rings(&self) -> bool {
        let room = self.chain.as_ref().map(|chain| &chain.room);
        self.placement.is_some() && room.is_some_and(EarlyReflectionEngine::is_ringing)
    }

    /// Spatial part of one quantum of a voice. `x` is its mono sound and may be changed.
    pub fn render(
        &mut self,
        x: &mut Block,
        placement: &Placement,
        echoes: &Echoes,
        direct: &mut Stereo,
        reflected: &mut Stereo,
        outlet: &mut Outlet<'_>,
    ) {
        let (lane, voice) = (outlet.lane, outlet.voice);
        let mut branch = None;
        if let Some(paths) = outlet.parts.paths.get_mut() {
            if !self.simple.started {
                paths.reset(lane);
            }
            branch = paths.split(lane, voice, x);
        }
        // Keep the portal split running exactly once, even when the panner
        // and the field are asleep. Both paths hear the same portal ramp.
        let simple = outlet.parts.tier.target.simple(placement.distance);
        let [old, new] = self.simple.fade(simple, self.rate);
        if old == 0.0 && new == 0.0 {
            return self.full(
                x,
                placement,
                echoes,
                branch.as_ref(),
                direct,
                reflected,
                outlet,
            );
        }
        let mut light = SILENCE;
        self.simple
            .process(x, placement, outlet.lowpass_octaves, self.rate, &mut light);
        if let Some(second) = &branch
            && let Some(paths) = outlet.parts.paths.get_mut()
        {
            paths.pan(lane, second, &mut light);
        }
        if old == 1.0 && new == 1.0 {
            *direct = light;
            outlet.parts.lap(Stage::Spatial);
            return;
        }
        // The field is mixed elsewhere, so it needs the same envelope at
        // its input. Its short convolution history can drain naturally.
        let space = outlet.space;
        outlet.space = [space[0] * (1.0 - old), space[1] * (1.0 - new)];
        self.full(
            x,
            placement,
            echoes,
            branch.as_ref(),
            direct,
            reflected,
            outlet,
        );
        outlet.space = space;
        crossfade(direct, &light, 1.0 - old, 1.0 - new);
        crossfade(reflected, &SILENCE, 1.0 - old, 1.0 - new);
        if new == 1.0 {
            self.reset_full();
        } else if new == 0.0 {
            self.simple.previous = None;
            self.simple.z = 0.0;
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "both outputs share the portal split and field outlet"
    )]
    fn full(
        &mut self,
        x: &Block,
        placement: &Placement,
        echoes: &Echoes,
        branch: Option<&crate::paths::Branch>,
        direct: &mut Stereo,
        reflected: &mut Stereo,
        outlet: &mut Outlet<'_>,
    ) {
        let lane = outlet.lane;
        let way = self.way(placement, outlet);
        let Some(way) = way else {
            let mono = self.through(x, placement, direct);
            if let Some(branch) = branch
                && let Some(paths) = outlet.parts.paths.get_mut()
            {
                paths.pan(lane, branch, direct);
            }
            outlet.parts.lap(Stage::Spatial);
            self.walls(&mono, echoes, reflected);
            outlet.parts.lap(Stage::Reflections);
            return;
        };

        // What the panner is told depends on how far the voice has got.
        let placement = Placement {
            speakers: way.speakers,
            head_radius_m: way.head_radius_m,
            ..*placement
        };
        let (mono, turned) = self.air(x, &placement);
        // A panner that sleeps misses where the voice goes, but it does not wake up unannounced.
        if way.wakes || way.own != [0.0; 2] {
            let mut heard = SILENCE;
            if let Some(Chain { panner, .. }) = &mut self.chain {
                if way.wakes {
                    panner.reset();
                }
                if way.wakes || turned {
                    point(panner, &placement);
                }
                panner.process_aligned(&mono, &way.align, &mut heard);
            }
            if let Some(branch) = branch
                && let Some(paths) = outlet.parts.paths.get_mut()
            {
                paths.pan(lane, branch, &mut heard);
            }
            if way.own == [1.0; 2] {
                *direct = heard;
            } else {
                mix(direct, &heard, way.own);
            }
        }
        // The sound itself goes into the field together with its reflections.
        let mut near = None;
        if let Some(field) = outlet.parts.field.get_mut() {
            let [from, to] = outlet.space;
            let gain = [from * way.field[0], to * way.field[1]];
            if gain != [0.0; 2] {
                let [first, last] = &way.gains;
                let first = first.map(|x| x * gain[0]);
                let last = last.map(|x| x * gain[1]);
                near = Some([first, last]);
                send(outlet.mixer, &mono, gain, [outlet.reverb, outlet.delay]);
            }
            match branch {
                Some(branch) if gain != [0.0; 2] => {
                    let (sound, from) = (&branch.audio, branch.direction);
                    field.add_branch(outlet.bus, lane, sound, from, outlet.listener, gain);
                    send(outlet.mixer, sound, gain, [outlet.reverb, outlet.delay]);
                }
                _ => field.end_branch(lane),
            }
        }
        outlet.parts.lap(Stage::Spatial);
        self.deep_walls(&mono, echoes, &way, near, reflected, outlet);
        outlet.parts.lap(Stage::Reflections);
    }

    /// Renders the mono block `x` for both ears: the direct sound, and what the walls send back.
    /// Loudness is applied by the caller.
    pub fn process(
        &mut self,
        x: &Block,
        placement: &Placement,
        echoes: &Echoes,
        direct: &mut Stereo,
        reflected: &mut Stereo,
    ) {
        let mono = self.through(x, placement, direct);
        self.walls(&mono, echoes, reflected);
    }

    /// Where this quantum goes beside a soundfield. `None` without one.
    #[inline]
    fn way(&self, placement: &Placement, outlet: &mut Outlet<'_>) -> Option<Way> {
        let field = outlet.parts.field.get_mut()?;
        let place = |at: &Placement| (at.direction, at.distance, at.width, at.attitude);
        let moved = self.placement.as_ref().map(place) != Some(place(placement));
        let panner = self.chain.as_ref().map(|chain| &chain.panner);
        let news = [
            self.placement.is_none(),
            moved,
            panner.is_some_and(BinauralPanner::is_switching),
        ];
        field.follow(outlet.lane, outlet.voice, placement, outlet.listener, news)
    }

    /// The way through air and walls to both ears. Returns the sound before the head.
    #[inline]
    fn through(&mut self, x: &Block, placement: &Placement, direct: &mut Stereo) -> Block {
        let (mono, turned) = self.air(x, placement);
        if let Some(Chain { panner, .. }) = &mut self.chain {
            if turned {
                point(panner, placement);
            }
            panner.process_block(&mono, direct);
        }
        mono
    }

    /// The way through air and walls to the head. The second value tells whether the source is
    /// somewhere else now, as far as a panner is concerned.
    #[inline]
    fn air(&mut self, x: &Block, placement: &Placement) -> (Block, bool) {
        let mut mono = *x;
        let Some(Chain { path, .. }) = &mut self.chain else {
            return (mono, false);
        };
        let old = self.placement.replace(*placement);
        let mut turned = false;
        if old != Some(*placement) {
            let pose = |p: &Placement| (p.direction, p.distance, p.head_radius_m, p.speakers);
            turned = old.as_ref().map(pose) != Some(pose(placement));
            // Every value is in range, so the setter cannot refuse.
            let air = DirectPath {
                gain: 1.0,
                air_lpf_hz: placement.air_hz,
            };
            let wall = Occlusion {
                factor: placement.occlusion,
                lpf_hz: placement.wall_hz,
            };
            let _ = path.set_path(air, wall);
        }
        path.process(&mut mono);
        (mono, turned)
    }

    /// First reflections of the sound before the head.
    #[inline]
    fn walls(&mut self, mono: &Block, echoes: &Echoes, reflected: &mut Stereo) {
        let Some(Chain { room, .. }) = &mut self.chain else {
            return;
        };
        if self.echoes.replace(*echoes) != Some(*echoes) {
            room.set_taps(echoes.taps, echoes.gain);
        }
        room.process_block(mono, reflected);
    }

    /// [`Self::walls`] beside a soundfield: from left and right, from where they are, or both.
    /// `near` holds the gains of the sound itself, if that goes into the field as well.
    #[inline]
    fn deep_walls(
        &mut self,
        mono: &Block,
        echoes: &Echoes,
        way: &Way,
        near: Option<[Gains; 2]>,
        reflected: &mut Stereo,
        outlet: &mut Outlet<'_>,
    ) {
        let [flat, deep] = way.walls;
        let [from, to] = outlet.space;
        let gain = [from * deep[0], to * deep[1]];
        let room = self.chain.as_mut().map(|chain| &mut chain.room);
        let rings = |room: &EarlyReflectionEngine| echoes.gain != 0.0 || room.is_ringing();
        let spreads = gain != [0.0; 2] && room.as_deref().is_some_and(rings);
        // Whoever asks for the sums of a bus makes it play.
        let field = outlet.parts.field.get_mut();
        let field = field.filter(|_| spreads || near.is_some());
        let mut spread = None;
        if let Some(channels) = field.and_then(|field| field.sums(outlet.bus)) {
            if spreads {
                spread = Some(Spread {
                    channels,
                    gain,
                    direct: near,
                });
            } else if let Some([first, last]) = near {
                encode(mono, &first, &last, channels);
            }
        }
        let Some(room) = room else {
            return;
        };
        if self.echoes.replace(*echoes) != Some(*echoes) || way.anew {
            let from = images(way.position, echoes);
            room.set_images(echoes.taps, echoes.gain, &from, way.later);
        }
        if flat == [0.0; 2] {
            room.process_images(mono, None, spread);
        } else if flat == [1.0; 2] {
            room.process_images(mono, Some(reflected), spread);
        } else {
            let mut heard = SILENCE;
            room.process_images(mono, Some(&mut heard), spread);
            mix(reflected, &heard, flat);
        }
    }
}

/// Points a panner at a source.
fn point(panner: &mut BinauralPanner, placement: &Placement) {
    let cues = BinauralCues::toward(
        placement.direction,
        placement.distance,
        placement.head_radius_m,
    );
    let mode = if placement.speakers {
        OutputMode::Speakers { width: 1.0 }
    } else {
        OutputMode::Headphones
    };
    // Every value is in range, so the setter cannot refuse.
    let _ = panner.set_cues(&cues, mode);
}

/// Sends a sound without a direction to the returns.
fn send(mixer: &mut Mixer, x: &Block, gain: [f32; 2], [reverb, delay]: [[f32; 2]; 2]) {
    let sends = [
        (KLANG_BUS_REVERB_SEND as usize, reverb),
        (KLANG_BUS_DELAY_SEND as usize, delay),
    ];
    for (bus, [from, to]) in sends {
        let gain = [gain[0] * from, gain[1] * to];
        if gain != [0.0; 2]
            && let Some(input) = mixer.input(bus)
        {
            mix(input, &[*x; 2], gain);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defaults;
    use crate::rt::QUANTUM;
    use core::f32::consts::TAU;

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
        assert!((placed(0.0, 2.0).direction[0] + 1.0).abs() < 1e-6);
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
        assert_eq!((blocked.gain, blocked.occlusion), (1.0, 0.5));
        assert_eq!(blocked.audible(), 0.5);
        assert!((blocked.wall_hz - 500.0).abs() < 0.1);
        // A little in the way takes little, and nothing takes nothing.
        let wall = |direct_occlusion| {
            let room = KlangAcousticState {
                direct_occlusion,
                ..room
            };
            place(&near, &listener, Some(&room), &CURVES).wall_hz
        };
        assert_eq!(wall(0.0), OPEN_LPF_HZ);
        // Halfway between 20 kHz and 500 Hz in octaves.
        assert!((wall(0.125) - (20_000f32 * 500.0).sqrt()).abs() < 5.0);
        // Loudness is all there is to a flat voice.
        let flat = KlangSpatialParams {
            mode: KLANG_SPATIAL_2D,
            ..near
        };
        let flat = place(&flat, &listener, Some(&room), &CURVES);
        assert_eq!((flat.gain, flat.occlusion), (0.5, 0.0));
    }

    /// Plays `x` in place and returns the direct sound and the reflections of both ears.
    fn play(lane: &mut SpatialLane, x: &[f32], at: &Placement, echoes: &Echoes) -> [Vec<f32>; 4] {
        let mut out: [Vec<f32>; 4] = Default::default();
        for x in x.as_chunks::<QUANTUM>().0 {
            let mut heard = [[[0.0; QUANTUM]; 2]; 2];
            let [direct, reflected] = &mut heard;
            lane.process(x, at, echoes, direct, reflected);
            for (out, heard) in out.iter_mut().zip(heard.as_flattened()) {
                out.extend(heard);
            }
        }
        out
    }

    fn energy(x: &[f32]) -> f32 {
        x.iter().map(|x| x * x).sum()
    }

    #[test]
    fn the_far_ear_hears_less_treble_and_hears_it_later() {
        let listener = Listener::default();
        let at_right = place(&at_position([1.0, 0.0, 0.0]), &listener, None, &CURVES);
        let ears = |hz: f32| {
            let x: Vec<f32> = (0..6_400)
                .map(|i| (TAU * hz * i as f32 / 48_000.0).sin())
                .collect();
            let mut lane = SpatialLane::new(48_000);
            let [left, right, ..] = play(&mut lane, &x, &at_right, &Echoes::default());
            10.0 * (energy(&left[1_280..]) / energy(&right[1_280..])).log10()
        };
        assert!(ears(100.0) > -0.5, "{}", ears(100.0));
        // 16 dB is the asymptote.
        assert!(ears(12_000.0) < -10.0, "{}", ears(12_000.0));

        let mut click = [0.0; 256];
        click[10] = 1.0;
        let mut lane = SpatialLane::new(48_000);
        let [left, right, ..] = play(&mut lane, &click, &at_right, &Echoes::default());
        let onset = |x: &[f32]| x.iter().position(|x| x.abs() > 0.02).unwrap();
        // Woodworth: 0.0875 / 343 * (pi / 2 + 1) s are 31 samples.
        let late = onset(&left) - onset(&right);
        assert!((28..=33).contains(&late), "{late}");
    }

    #[test]
    fn walls_answer_once_and_a_reset_lane_is_silent() {
        let at_front = place(
            &at_position([0.0, 0.0, 1.0]),
            &Listener::default(),
            None,
            &CURVES,
        );
        let mut room = KlangAcousticState {
            early_gain: 0.5,
            ..Default::default()
        };
        (room.tap_delay_ms[0], room.tap_gain[0], room.tap_pan[0]) = (10.0, 0.6, -1.0);
        let echoes = Echoes::of(Some(&room));
        let mut click = [0.0; 1_024];
        click[0] = 1.0;
        let mut lane = SpatialLane::new(48_000);
        assert!(!lane.rings());
        let [_, _, left, right] = play(&mut lane, &click[..64], &at_front, &echoes);
        assert!(lane.rings() && energy(&left) + energy(&right) == 0.0);
        let [_, _, left, right] = play(&mut lane, &click[64..], &at_front, &echoes);
        assert!((left[480 - 64] - 0.3).abs() < 1e-3, "{}", left[480 - 64]);
        assert!((energy(&left) - 0.09).abs() < 1e-3 && energy(&right) < 1e-6);
        assert!(!lane.rings());

        play(&mut lane, &click[..64], &at_front, &echoes);
        lane.reset();
        assert!(!lane.rings());
        let heard = play(&mut lane, &click[64..], &at_front, &echoes);
        assert!(heard.iter().all(|x| energy(x) == 0.0));
    }
}
