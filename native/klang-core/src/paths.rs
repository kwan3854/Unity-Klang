//! Rooms and portals (SPEC 04 section 6): up to two paths per voice, bent around the edges of doors.
//! The search runs on the control thread. The audio thread gets the result per voice and smooths it.

use crate::abi::*;
use crate::parts::{Desk, Outcome, Place, check};
use crate::rt::{Block, QUANTUM, Stereo, limit};
use crate::seat::{Part, Supply};
use crate::spatial_stage::{Curves, Listener, Placement, place};
use crate::valid;
use crate::voice::{generation_of, slot_of};
use alloc::boxed::Box;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicU32, Ordering, fence};
use klang_spatial::{
    SOUND_SPEED_MPS,
    propagation::portals::{
        DOORS, Door, Point, Ray, Route, Search, Traveller, closed, distance, fit,
    },
};
float_math!();

pub const CAPABILITIES: u32 = KLANG_CAP_PORTALS;

/// First-order shelf of one path (section 6.4): `gain * (LP + rest * (x - LP))`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shelf {
    /// Pole of the low-pass in Hz.
    pub hz: f32,
    /// Share of the highs that is left, relative to the lows.
    pub rest: f32,
}

impl Shelf {
    pub const OPEN: Self = Self {
        hz: 20_000.0,
        rest: 1.0,
    };

    // Keep ordinary illuminated-edge shelves (up to 5 dB of rise) on
    // the specified low-band gain ramp. Factor any additional rise into
    // the shared voice ramp so neither filter coefficient exceeds two.
    fn scale(self) -> f32 {
        (0.5 * self.rest).max(1.)
    }
}

/// One way from a voice to the listener.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathState {
    /// Linear, without the distance law. 0 for a way that does not exist.
    pub gain: f32,
    pub shelf: Shelf,
    /// Unit vector from the listener to the apparent source, in world axes.
    pub direction: [f32; 3],
    /// Length of the way in metres.
    pub distance: f32,
}

impl PathState {
    pub const NONE: Self = Self {
        gain: 0.0,
        shelf: Shelf::OPEN,
        direction: [0.0, 0.0, 1.0],
        distance: 0.0,
    };
}

/// The two loudest ways of a voice, first the one that carries its position.
pub type Ways = [PathState; KLANG_MAX_VOICE_PATHS as usize];

/// Control to audio. The ways themselves travel in mailboxes that a [`PathStage`] brings along.
#[derive(Clone, Copy, Debug)]
pub enum Message {}

/// Sound of the second way of a voice in one quantum, filtered, with the gain of its path but not of
/// its voice.
#[derive(Clone, Copy, Debug)]
pub struct Branch {
    pub audio: Block,
    /// As in [`Placement::direction`].
    pub direction: [f32; 3],
}

// Per-slot latest-value mailbox. The standard triple mailbox is padded to
// cache lines, which would exceed the budget with 512 virtual voices.
// A single writer brackets atomically stored words with an odd revision.
// Readers never spin or wait on a preempted control thread.
#[derive(Default, Debug)]
struct Mail {
    revision: AtomicU32,
    generation: AtomicU32,
    speed: AtomicU32,
    ways: [[AtomicU32; 7]; 2],
}

impl Mail {
    fn publish(&self, generation: u32, speed: f32, ways: Ways) {
        let rev = self.revision.load(Ordering::Relaxed);
        self.revision.store(rev.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        self.generation.store(generation, Ordering::Relaxed);
        self.speed.store(speed.to_bits(), Ordering::Relaxed);
        for (words, path) in self.ways.iter().zip(ways) {
            let [x, y, z] = path.direction;
            let values = [
                path.gain,
                path.shelf.hz,
                path.shelf.rest,
                x,
                y,
                z,
                path.distance,
            ];
            for (out, value) in words.iter().zip(values) {
                out.store(value.to_bits(), Ordering::Relaxed);
            }
        }
        self.revision.store(rev.wrapping_add(2), Ordering::Release);
    }
    fn read(&self, generation: u32) -> Option<(Ways, f32)> {
        let rev = self.revision.load(Ordering::Acquire);
        if rev & 1 != 0 || self.generation.load(Ordering::Relaxed) != generation {
            return None;
        }
        let speed = f32::from_bits(self.speed.load(Ordering::Relaxed));
        let ways = self.ways.each_ref().map(|words| {
            let [gain, hz, rest, x, y, z, distance] = words
                .each_ref()
                .map(|v| f32::from_bits(v.load(Ordering::Relaxed)));
            PathState {
                gain,
                shelf: Shelf { hz, rest },
                direction: [x, y, z],
                distance,
            }
        });
        fence(Ordering::Acquire);
        (rev == self.revision.load(Ordering::Relaxed)).then_some((ways, speed))
    }
}

fn clean(x: f32) -> f32 {
    if x.is_normal() { x } else { 0. }
}
fn mix(a: f32, b: f32, t: f32) -> f32 {
    if (a - b).abs() < 1e-6 {
        b
    } else {
        clean(a + (b - a) * t)
    }
}
fn glide(old: Point, new: Point, t: f32) -> Point {
    core::array::from_fn(|i| mix(old[i], new[i], t))
}

#[derive(Debug, Clone, Copy, Default)]
struct Coeff {
    low: f32,
    pole: f32,
    high: f32,
}
impl Coeff {
    const DRY: Self = Self {
        low: 1.,
        pole: 0.5,
        high: 1.,
    };
    fn peak(self) -> f32 {
        self.low.max(self.high)
    }
    fn new(peak: f32, shelf: Shelf, fs: f32) -> Self {
        let g = (core::f32::consts::PI * limit(shelf.hz / fs, 1e-6, 0.49)).tan();
        // Interpolate the two asymptotes independently. Interpolating
        // low gain and a very large high/low ratio separately can produce
        // a burst on transitions between rising and falling custom losses.
        Self {
            low: peak / shelf.scale(),
            pole: g / (1. + g),
            high: peak * shelf.rest.min(2.),
        }
    }
}
#[derive(Debug, Clone, Copy, Default)]
struct Filter {
    coeff: Coeff,
    state: f32,
}
impl Filter {
    fn run(&mut self, block: &mut Block, target: Coeff, step: f32) {
        let start = self.coeff;
        let end = Coeff {
            low: mix(start.low, target.low, step),
            pole: mix(start.pole, target.pole, step),
            high: mix(start.high, target.high, step),
        };
        let mut z = self.state;
        for (i, x) in block.iter_mut().enumerate() {
            let t = (i + 1) as f32 / QUANTUM as f32;
            let g = start.low + t * (end.low - start.low);
            let k = start.pole + t * (end.pole - start.pole);
            let r = start.high + t * (end.high - start.high);
            let v = k * (*x - z);
            let low = z + v;
            z = low + v;
            *x = clean(g * low + r * (*x - low));
        }
        self.state = clean(z);
        self.coeff = end;
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Target {
    generation: u32,
    filters: [Coeff; 2],
    direction: Point,
    gain: f32,
    distance: f32,
    doppler: f32,
    second: Point,
    air: f32,
    wall: f32,
}
#[derive(Debug, Clone, Copy, Default)]
struct Lane {
    filters: [Filter; 2],
    second: Point,
    poles: [f32; 3],
    air: f32,
    wall: f32,
    started: bool,
}

/// Only real lanes (including 32 fading tails) need filter history.
#[derive(Debug)]
pub struct PathStage {
    mail: Arc<[Mail]>,
    targets: Box<[Target]>,
    lanes: Box<[Lane]>,
    fs: f32,
    change: f32,
    closing: f32,
    opening: f32,
}

impl Part for PathStage {}

impl PathStage {
    pub fn apply(&mut self, message: &Message, _now: u64) {
        match *message {}
    }

    pub fn place(
        &mut self,
        voice: KlangVoiceId,
        params: &KlangSpatialParams,
        listener: &Listener,
        room: Option<&KlangAcousticState>,
        curves: &Curves,
    ) -> Option<Placement> {
        let slot = slot_of(voice);
        let generation = generation_of(voice);
        let target = self.targets.get_mut(slot)?;
        let first = target.generation != generation;
        let Some((ways, speed)) = self.mail.get(slot)?.read(generation) else {
            // If the writer was interrupted mid-publication, keep the last
            // placement. Falling through to a dry path would briefly open
            // even a sealed wall. Never reuse the previous voice's values.
            if first {
                return None;
            }
            return Some(Placement {
                direction: target.direction,
                gain: target.gain,
                doppler: target.doppler,
                distance: target.distance,
                ..place(params, listener, None, curves)
            });
        };
        if ways[0] == PathState::NONE || params.mode == KLANG_SPATIAL_2D {
            target.generation = 0;
            return None;
        }
        let locate = |path: PathState| {
            let mut apparent = *params;
            apparent.position =
                core::array::from_fn(|i| listener.position[i] + path.distance * path.direction[i]);
            // A negative pole denotes the ray whose two-pole filter already
            // lives in the v1.0 spatializer. Its pressure is in path.gain.
            let mut p = place(
                &apparent,
                listener,
                if path.shelf.hz < 0. { room } else { None },
                curves,
            );
            p.occlusion = 0.;
            p.gain *= (path.gain * path.shelf.scale()).min(1.);
            p
        };
        let mut main = locate(ways[0]);
        main.doppler = limit(
            SOUND_SPEED_MPS / (SOUND_SPEED_MPS + limit(speed * params.doppler_factor, -250., 250.)),
            0.5,
            2.,
        );
        if !first {
            main.direction = glide(target.direction, main.direction, self.change);
        }
        target.direction = main.direction;
        target.generation = generation;
        let primary = main.gain;
        let mut secondary = 0.;
        if ways[1].gain > 0. {
            let b = locate(ways[1]);
            secondary = b.gain;
            target.second = b.direction;
            let pole = |hz: f32| {
                if hz >= 20000. {
                    0.
                } else {
                    (-core::f32::consts::TAU * hz / self.fs).exp()
                }
            };
            target.air = pole(b.air_hz);
            target.wall = pole(b.wall_hz);
        }
        // The common distance/gain ramp is applied by the lane, exactly once.
        main.gain = primary.max(secondary);
        target.gain = main.gain;
        target.distance = main.distance;
        target.doppler = main.doppler;
        let scale = main.gain.max(1e-15).recip();
        target.filters = [
            Coeff::new(primary * scale, ways[0].shelf, self.fs),
            Coeff::new(secondary * scale, ways[1].shelf, self.fs),
        ];
        Some(main)
    }

    pub fn split(&mut self, lane: usize, voice: KlangVoiceId, x: &mut Block) -> Option<Branch> {
        let lane = self.lanes.get_mut(lane)?;
        let target = self.targets.get(slot_of(voice))?;
        let active = target.generation == generation_of(voice) && target.generation != 0;
        if !active && !lane.started {
            return None;
        }
        let [a, b] = if active {
            target.filters
        } else {
            [Coeff::DRY, Coeff::default()]
        };
        if !lane.started {
            lane.filters[0].coeff = a;
            lane.filters[1].coeff = b;
            lane.second = target.second;
            lane.air = target.air;
            lane.wall = target.wall;
            lane.started = true;
        }
        let mut branch = None;
        if b.peak() > 0. || lane.filters[1].coeff.peak() > 0. {
            let mut audio = *x;
            let step = if b.peak() < lane.filters[1].coeff.peak() {
                self.closing
            } else {
                self.opening
            };
            lane.filters[1].run(&mut audio, b, step);
            if b.peak() > 0. {
                lane.second = glide(lane.second, target.second, self.closing);
                lane.air = mix(lane.air, target.air, self.closing);
                lane.wall = mix(lane.wall, target.wall, self.closing);
            }
            for x in &mut audio {
                for (z, k) in lane.poles.iter_mut().zip([lane.air, lane.wall, lane.wall]) {
                    *z = clean(*x + k * (*z - *x));
                    *x = *z;
                }
            }
            branch = Some(Branch {
                audio,
                direction: lane.second,
            });
        }
        let step = if a.high < lane.filters[0].coeff.high {
            self.closing
        } else {
            self.opening
        };
        lane.filters[0].run(x, a, step);
        if !active
            && branch.is_none()
            && lane.filters[0].coeff.high == 1.
            && lane.filters[0].coeff.low == 1.
        {
            lane.started = false;
        }
        branch
    }
    pub fn pan(&mut self, _lane: usize, branch: &Branch, direct: &mut Stereo) {
        let gains = klang_spatial::speaker_gains(branch.direction[0], 1.).unwrap_or([0.; 2]);
        for (out, g) in direct.iter_mut().zip(gains) {
            for (y, x) in out.iter_mut().zip(branch.audio) {
                *y = clean(*y + g * x);
            }
        }
    }
    pub fn reset(&mut self, lane: usize) {
        if let Some(lane) = self.lanes.get_mut(lane) {
            *lane = Lane::default();
        }
    }
}

/// The ABI does not supply a wall material when there is no ray. Use the
/// SPEC 02 StoneConcrete values (48/56 dB at 1/4 kHz), 4 dB per octave.
fn transmission(listener: Point, source: Point, ray: u16) -> Ray {
    let mut r = Ray::direct(listener, source);
    r.power = if ray == 0 {
        closed([36., 48., 60.])
    } else {
        [(1. - f32::from(ray - 1) / 65534.).powi(2); 7]
    };
    r
}

#[derive(Debug, Default, Clone, Copy)]
struct Track {
    generation: u32,
    traveller: Traveller,
    routes: [Route; 2],
    length: f32,
    ray: u16,
    count: u8,
}

impl Track {
    fn for_voice(&mut self, voice: KlangVoiceId) {
        let generation = generation_of(voice);
        if self.generation != generation {
            *self = Self {
                generation,
                ..Default::default()
            };
        }
    }

    fn solve(&mut self, search: &Search<'_>, doors: &[Door], listener: &Traveller) -> Ways {
        let mut ways = [PathState::NONE; 2];
        self.count = 1;
        self.routes = [Route::default(); 2];
        if self.traveller.room == listener.room {
            self.length = distance(listener.position, self.traveller.position);
            return ways;
        }
        let a = listener.position;
        let b = self.traveller.position;
        let [one, two] = search.routes(self.traveller.room, b);
        let wall = transmission(a, b, self.ray);
        let mut best = [(Route::default(), wall); 2];
        let mut count = 0;
        for route in [one, two] {
            if route.count != 0 {
                let r = route.solve(doors, a, b);
                best[count] = (route, r);
                count += 1;
            }
        }
        // Rank at the reference band. Only transmission has a 30 dB
        // exclusion threshold. A shut aperture remains a candidate.
        if count == 2 && best[1].1.power[3] > best[0].1.power[3] {
            best.swap(0, 1);
        }
        if count == 0 || wall.power[3] >= 0.001 * best[0].1.power[3] {
            if count == 0 || wall.power[3] > best[0].1.power[3] {
                best[1] = best[0];
                best[0] = (Route::default(), wall);
            } else if count == 1 || wall.power[3] > best[1].1.power[3] {
                best[1] = (Route::default(), wall);
            }
            count = (count + 1).min(2);
        }
        self.count = count as u8;
        for (i, (route, r)) in best.into_iter().take(count).enumerate() {
            let f = fit(r.power);
            let ray = route.count == 0 && self.ray != 0;
            ways[i] = PathState {
                gain: f.gain,
                shelf: Shelf {
                    hz: if ray { -1. } else { f.pole_hz },
                    rest: f.rest,
                },
                direction: r.direction,
                distance: r.length,
            };
            self.routes[i] = route;
        }
        self.length = ways[0].distance;
        ways
    }
}

// Keep a coherent last-update snapshot even if a door is edited or removed
// before the debugger asks. Reconstruct at most eight crossing points on
// demand instead of storing two 104-byte ABI records per virtual voice.
#[derive(Debug)]
struct State {
    doors: [Door; DOORS],
    snapshot: [Door; DOORS],
    used: usize,
    listener: Traveller,
    voices: Box<[Track]>,
    mail: Arc<[Mail]>,
    info: [KlangPathInfo; 2],
    now: u64,
    bytes: usize,
}

#[derive(Debug)]
pub struct Paths {
    supply: Supply<PathStage>,
    state: Option<Box<State>>,
}

impl Paths {
    pub(crate) fn new(supply: Supply<PathStage>) -> Self {
        Self {
            supply,
            state: None,
        }
    }

    fn enable(&mut self, desk: &mut Desk<'_>) -> Outcome<&mut State> {
        if self.state.is_none() {
            let slots = desk.config.max_virtual_voices as usize;
            let lanes = desk.config.max_real_voices as usize + 32;
            let fs = desk.config.sample_rate as f32;
            let rate = |samples: usize, ms: f32| 1. - (-(samples as f32) * 1000. / (ms * fs)).exp();
            let mail: Arc<[Mail]> = (0..slots).map(|_| Mail::default()).collect();
            let stage = Box::new(PathStage {
                mail: Arc::clone(&mail),
                targets: vec![Target::default(); slots].into_boxed_slice(),
                lanes: vec![Lane::default(); lanes].into_boxed_slice(),
                fs,
                change: rate(crate::lane::TICK as usize, 20.),
                closing: rate(QUANTUM, 20.),
                opening: rate(QUANTUM, 80.),
            });
            let bytes = size_of::<State>()
                + size_of::<PathStage>()
                + 2 * size_of::<usize>()
                + slots * (size_of::<Track>() + size_of::<Mail>() + size_of::<Target>())
                + lanes * size_of::<Lane>();
            desk.install(&mut self.supply, Place::Paths, stage, [])?;
            self.state = Some(Box::new(State {
                doors: [Door::default(); DOORS],
                snapshot: [Door::default(); DOORS],
                used: 0,
                listener: Traveller::default(),
                voices: vec![Track::default(); slots].into_boxed_slice(),
                mail,
                info: [KlangPathInfo::default(); 2],
                now: desk.now,
                bytes,
            }));
        }
        self.state.as_deref_mut().ok_or(KlangStatus::InvalidState)
    }

    pub fn update_portals(&mut self, portals: &[KlangPortalDesc], desk: &mut Desk<'_>) -> Outcome {
        check(portals.iter().all(valid::portal))?;
        if portals.is_empty() {
            return Ok(());
        }
        let s = self.enable(desk)?;
        for d in portals {
            let slot = d.id as usize - 1;
            s.doors[slot] = if d.half_width_m == 0. {
                Door::default()
            } else {
                Door {
                    rooms: [d.room_a as u8, d.room_b as u8],
                    center: d.center,
                    right: d.right,
                    up: d.up,
                    half_width: d.half_width_m,
                    half_height: d.half_height_m,
                    openness: d.openness,
                    loss_db: d.loss_db,
                }
            };
            s.used = s.used.max(slot + 1);
        }
        while s.used > 0 && s.doors[s.used - 1].half_width == 0. {
            s.used -= 1;
        }
        Ok(())
    }

    pub fn set_openness(
        &mut self,
        portals: &[u32],
        openness: &[f32],
        _desk: &mut Desk<'_>,
    ) -> Outcome {
        check(
            portals.len() == openness.len()
                && portals.iter().all(|id| valid::portal_id(*id))
                && openness.iter().all(|x| valid::openness(*x)),
        )?;
        if portals.is_empty() {
            return Ok(());
        }
        let s = self.state.as_mut().ok_or(KlangStatus::InvalidHandle)?;
        if portals
            .iter()
            .any(|id| s.doors[*id as usize - 1].half_width == 0.)
        {
            return Err(KlangStatus::InvalidHandle);
        }
        for (&id, &o) in portals.iter().zip(openness) {
            s.doors[id as usize - 1].openness = o;
        }
        Ok(())
    }
    pub fn set_voice_rooms(
        &mut self,
        voices: &[KlangVoiceId],
        rooms: &[u32],
        desk: &mut Desk<'_>,
    ) -> Outcome {
        check(voices.len() == rooms.len() && rooms.iter().all(|room| valid::room(*room)))?;
        if voices.is_empty() {
            return Ok(());
        }
        let s = self.enable(desk)?;
        for (&voice, &room) in voices.iter().zip(rooms) {
            if let Ok(slot) = desk.slot(voice) {
                let track = &mut s.voices[slot];
                track.for_voice(voice);
                track.traveller.name(room as u8);
            }
        }
        Ok(())
    }
    pub fn set_listener_room(&mut self, room: u32, desk: &mut Desk<'_>) -> Outcome {
        check(valid::room(room))?;
        self.enable(desk)?.listener.name(room as u8);
        Ok(())
    }

    pub fn paths_of(&mut self, voice: KlangVoiceId, desk: &Desk<'_>) -> Outcome<&[KlangPathInfo]> {
        let slot = desk.slot(voice)?;
        let Some(s) = self.state.as_deref_mut() else {
            return Ok(&[]);
        };
        let track = &s.voices[slot];
        if track.generation != generation_of(voice) {
            return Ok(&[]);
        }
        let a = s.listener.position;
        let b = track.traveller.position;
        let out = &mut s.info[..track.count as usize];
        for (info, route) in out.iter_mut().zip(track.routes) {
            let (kind, r) = if route.count != 0 {
                (KLANG_PATH_PORTAL, route.solve(&s.snapshot, a, b))
            } else if s.listener.room == track.traveller.room {
                (KLANG_PATH_DIRECT, Ray::direct(a, b))
            } else {
                (KLANG_PATH_TRANSMISSION, transmission(a, b, track.ray))
            };
            *info = KlangPathInfo {
                kind,
                portal_count: route.count as u32,
                length_m: r.length,
                bend_deg: r.bend_deg(a, b, route.count as usize),
                loss_db: [0, 3, 6].map(|i| -10. * r.power[i].max(1e-30).log10()),
                apparent_position: if route.count == 0 { b } else { r.apparent(a) },
                ..Default::default()
            };
            for i in 0..route.count as usize {
                info.portals[i] = u32::from(route.doors[i]) + 1;
                info.points[3 * i..3 * i + 3].copy_from_slice(&r.points[i]);
            }
        }
        Ok(out)
    }

    /// Predict a room for a new event on a tracked emitter during host lag.
    pub fn room_of(&self, position: Point, named: u32) -> u32 {
        if let Some(s) = self.state.as_deref() {
            for t in &s.voices {
                if t.count != 0
                    && t.traveller.position == position
                    && t.traveller.host_room() as u32 == named
                {
                    return t.traveller.room as u32;
                }
            }
        }
        named
    }

    pub fn heap_bytes(&self) -> usize {
        self.state.as_ref().map_or(0, |s| s.bytes)
    }

    pub(crate) fn update(&mut self, desk: &mut Desk<'_>) {
        let Some(s) = self.state.as_deref_mut() else {
            return;
        };
        self.supply.collect();
        let doors = &s.doors[..s.used];
        s.snapshot[..s.used].copy_from_slice(doors);
        let jumped = s.listener.advance(desk.listener.position, doors);
        let search = Search::new(doors, s.listener.room, s.listener.position);
        let elapsed = desk.now.saturating_sub(s.now);
        s.now = desk.now;
        let mut total = 0;
        // Keep ended emitters out of room_of even if their slots are idle.
        for t in &mut s.voices {
            t.count = 0;
        }
        for v in desk.living() {
            let Some(p) = v.position else {
                continue;
            };
            let t = &mut s.voices[v.slot];
            t.for_voice(v.voice);
            let teleport = t.traveller.advance(p, doors);
            let last = (t.length, t.routes[0]);
            t.ray = desk.issued[v.slot].ray;
            let ways = t.solve(&search, doors, &s.listener);
            let speed = if jumped || teleport || elapsed == 0 || last.1 != t.routes[0] {
                0.
            } else {
                ((t.length - last.0) * desk.config.sample_rate as f32 / elapsed as f32)
                    .clamp(-40., 40.)
            };
            s.mail[v.slot].publish(t.generation, speed, ways);
            total += t.routes.iter().filter(|r| r.count != 0).count() as u32;
        }
        desk.stats.paths.portal_paths = total;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extreme_custom_loss_does_not_boost_during_interpolation() {
        let mut filter = Filter::default();
        for losses in [[144., 72., 0.], [0., 72., 144.], [0.; 3]] {
            let f = fit(closed(losses));
            let coeff = Coeff::new(
                1.,
                Shelf {
                    hz: f.pole_hz,
                    rest: f.rest,
                },
                48000.,
            );
            for _ in 0..64 {
                let mut block = [0.25; QUANTUM];
                filter.run(&mut block, coeff, 0.25);
                assert!(block.iter().all(|v| v.abs() <= 0.5));
            }
        }
    }

    #[test]
    fn interrupted_writer_holds_the_previous_voice_placement_only() {
        let mut stage = PathStage {
            mail: Arc::from([Mail::default()]),
            targets: vec![Target::default()].into_boxed_slice(),
            lanes: vec![Lane::default()].into_boxed_slice(),
            fs: 48000.,
            change: 0.2,
            closing: 0.1,
            opening: 0.05,
        };
        let listener = Listener::default();
        let params = crate::defaults::spatial();
        let curves = [[0.; 32]; KLANG_ROLLOFF_CURVES as usize];
        let id = 1 << 32 | 1;
        let path = PathState {
            gain: 0.1,
            distance: 3.,
            direction: [1., 0., 0.],
            shelf: Shelf::OPEN,
        };
        stage.mail[0].publish(1, 20., [path, PathState::NONE]);
        let previous = stage.place(id, &params, &listener, None, &curves).unwrap();
        stage.mail[0].revision.store(3, Ordering::Release);
        let next = stage.place(id, &params, &listener, None, &curves).unwrap();
        assert_eq!(previous.gain, next.gain);
        assert_eq!(previous.direction, next.direction);
        assert_eq!(previous.doppler, next.doppler);
        assert_eq!(previous.distance, next.distance);
        assert!(
            stage
                .place(2 << 32 | 1, &params, &listener, None, &curves)
                .is_none()
        );
    }

    #[test]
    fn lazy_memory_fits_even_at_256_real_voices() {
        for real in [64, 256] {
            let (mut c, _) = crate::engine::create(&KlangEngineConfig {
                max_real_voices: real,
                ..crate::engine::default_config()
            })
            .unwrap();
            let before = c.info().memory_bytes;
            c.feature(|f, d| f.paths.set_listener_room(1, d)).unwrap();
            let added = c.info().memory_bytes - before;
            println!("G4 real {real}: idle {before}, first use {added}");
            assert!(added <= 147456);
        }
    }
}
