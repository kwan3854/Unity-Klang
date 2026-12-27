//! Rectangular apertures, bounded listener search and diffraction (SPEC 04 §6).
//! Control thread only. Door indices are zero-based, including in routes.

use crate::{SOUND_SPEED_MPS, dot};
use core::f32::consts::TAU;
float_math!();

pub type Point = [f32; 3];
pub type Bands = [f32; 7];
pub const HZ: Bands = [125., 250., 500., 1000., 2000., 4000., 8000.];
pub const DOORS: usize = 256;
const ROOMS: usize = 128;
const DEPTH: usize = 4;

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn offset(a: Point, b: Point, s: f32) -> Point {
    [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
}
fn norm(a: Point) -> f32 {
    dot(a, a).sqrt()
}
pub fn distance(a: Point, b: Point) -> f32 {
    norm(sub(a, b))
}
fn unit(a: Point) -> Point {
    let n = norm(a);
    if n > 1e-8 {
        a.map(|v| v / n)
    } else {
        [0., 0., 1.]
    }
}
fn normal(a: Point, b: Point) -> Point {
    unit([
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ])
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Door {
    pub rooms: [u8; 2],
    pub center: Point,
    pub right: Point,
    pub up: Point,
    pub half_width: f32,
    pub half_height: f32,
    pub openness: f32,
    pub loss_db: Point,
}

impl Door {
    fn width(&self) -> f32 {
        self.half_width * self.openness.max(0.02)
    }
    fn normal(&self) -> Point {
        normal(self.right, self.up)
    }
    fn project(&self, p: Point) -> Point {
        let v = sub(p, self.center);
        let x = dot(v, self.right).clamp(-self.width(), self.width());
        let y = dot(v, self.up).clamp(-self.half_height, self.half_height);
        offset(offset(self.center, self.right, x), self.up, y)
    }
    // Absolute signed distances are equivalent to reflecting b when both
    // neighbours lie on the same side. Parallel, coplanar rays use the midpoint.
    fn crossing(&self, a: Point, b: Point) -> Point {
        let n = self.normal();
        let x = dot(sub(a, self.center), n).abs();
        let y = dot(sub(b, self.center), n).abs();
        self.project(offset(
            a,
            sub(b, a),
            if x + y > 1e-9 { x / (x + y) } else { 0.5 },
        ))
    }

    fn delta(&self, a: Point, p: Point, b: Point) -> f32 {
        let n = self.normal();
        let av = sub(a, self.center);
        let bv = sub(b, self.center);
        let x = dot(av, n);
        let y = dot(bv, n);
        let straight = distance(a, b);
        let ray = offset(av, sub(b, a), if x != y { x / (x - y) } else { 0.5 });
        if x * y > 0.
            || dot(ray, self.right).abs() > self.width()
            || dot(ray, self.up).abs() > self.half_height
        {
            return (distance(a, p) + distance(p, b) - straight).max(0.);
        }
        // On the lit side the shortest broken ray via an edge is obtained
        // by unfolding around that line, then clamping to its two endpoints.
        let mut best = f32::INFINITY;
        for (axis, along, r, h) in [
            (self.right, self.up, self.width(), self.half_height),
            (self.up, self.right, self.half_height, self.width()),
        ] {
            let u = dot(av, along);
            let v = dot(bv, along);
            for side in [-r, r] {
                let da = (x * x + (dot(av, axis) - side).powi(2)).sqrt();
                let db = (y * y + (dot(bv, axis) - side).powi(2)).sqrt();
                let k = (u + (v - u) * da / (da + db).max(1e-12)).clamp(-h, h);
                best = best
                    .min(((u - k).powi(2) + da * da).sqrt() + ((v - k).powi(2) + db * db).sqrt());
            }
        }
        -(best - straight).max(0.)
    }
}

/// A room assignment has two independent inputs. Record even an unchanged
/// host value, so a jump can restore it without waiting for another message.
#[derive(Debug, Default, Clone, Copy)]
pub struct Traveller {
    pub position: Point,
    pub room: u8,
    named: u8,
    changed: bool,
    seen: bool,
    last: u16, // index + 1
    side: i8,  // direction into the new room if stopped right on the plane
}

impl Traveller {
    pub fn host_room(&self) -> u8 {
        self.named
    }

    pub fn name(&mut self, room: u8) {
        self.changed |= self.named != room;
        self.named = room;
    }

    /// Returns true on initial placement or a teleport. A crossing *ending*
    /// on the plane counts. Leaving it in the same direction must not count twice.
    pub fn advance(&mut self, p: Point, doors: &[Door]) -> bool {
        let a = self.position;
        self.position = p;
        if !self.seen || distance(a, p) > 2. {
            self.seen = true;
            self.room = self.named;
            self.last = 0;
            self.changed = false;
            return true;
        }
        if p != a {
            let mut after = -1.;
            for _ in 0..doors.len() {
                let mut next = 2.;
                let mut hit = None;
                for (i, d) in doors.iter().enumerate() {
                    if d.half_width == 0. || d.openness == 0. || !d.rooms.contains(&self.room) {
                        continue;
                    }
                    let n = d.normal();
                    let x = dot(sub(a, d.center), n);
                    let y = dot(sub(p, d.center), n);
                    if x * y > 0. || x == y {
                        continue;
                    }
                    let side = if y > x { 1 } else { -1 };
                    if x == 0. && self.last == i as u16 + 1 && self.side == side {
                        continue;
                    }
                    let t = x / (x - y);
                    if t <= after || t >= next {
                        continue;
                    }
                    let v = sub(offset(a, sub(p, a), t), d.center);
                    if dot(v, d.right).abs() <= d.width() && dot(v, d.up).abs() <= d.half_height {
                        next = t;
                        hit = Some((i, side, d.rooms[0] ^ d.rooms[1] ^ self.room));
                    }
                }
                let Some((i, side, room)) = hit else { break };
                after = next;
                self.last = i as u16 + 1;
                self.side = side;
                self.room = room;
            }
        }
        if self.last != 0 {
            if let Some(d) = doors.get(self.last as usize - 1)
                && d.half_width > 0.
                && distance(d.project(p), p) <= 0.5
            {
                return false;
            }
            self.last = 0;
        }
        if self.changed {
            self.room = self.named;
            self.changed = false;
        }
        false
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub doors: [u8; DEPTH],
    pub count: u8,
}

// Search states are directed crossings. Each depth gets its own label:
// a cheaper prefix with four doors cannot replace one with hops left.
const SIDES: usize = DOORS * 2;
const STATES: usize = SIDES * DEPTH;
const NONE: u16 = u16::MAX;
#[derive(Debug)]
struct Queue {
    cost: [f32; STATES],
    parent: [u16; STATES],
    heap: [u16; STATES],
    index: [u16; STATES],
    len: usize,
}

impl Queue {
    fn swap(&mut self, i: usize, j: usize) {
        self.heap.swap(i, j);
        self.index[self.heap[i] as usize] = i as u16;
        self.index[self.heap[j] as usize] = j as u16;
    }
    fn less(&self, i: usize, j: usize) -> bool {
        self.cost[self.heap[i] as usize] < self.cost[self.heap[j] as usize]
    }
    fn offer(&mut self, k: usize, cost: f32, parent: u16) {
        if cost >= self.cost[k] {
            return;
        }
        self.cost[k] = cost;
        self.parent[k] = parent;
        let mut i = self.index[k] as usize;
        if i == NONE as usize {
            i = self.len;
            self.len += 1;
            self.index[k] = i as u16;
            self.heap[i] = k as u16;
        }
        while i > 0 && self.less(i, (i - 1) / 2) {
            self.swap(i, (i - 1) / 2);
            i = (i - 1) / 2;
        }
    }
    fn pop(&mut self) -> Option<usize> {
        self.len = self.len.checked_sub(1)?;
        self.swap(0, self.len);
        let mut i = 0;
        while i * 2 + 1 < self.len {
            let mut j = i * 2 + 1;
            if j + 1 < self.len && self.less(j + 1, j) {
                j += 1;
            }
            if !self.less(j, i) {
                break;
            }
            self.swap(i, j);
            i = j;
        }
        Some(self.heap[self.len] as usize)
    }
}

/// Reusable for all sources in the same update. Only the best label per
/// directed crossing is retained after the queue has emptied.
#[derive(Debug)]
pub struct Search<'a> {
    doors: &'a [Door],
    head: [u16; ROOMS],
    next: [u16; SIDES],
    routes: [Route; SIDES],
    cost: [f32; SIDES],
    origin: u8,
}

impl<'a> Search<'a> {
    pub fn new(doors: &'a [Door], room: u8, listener: Point) -> Self {
        let mut s = Self {
            doors,
            head: [NONE; ROOMS],
            next: [NONE; SIDES],
            routes: [Route::default(); SIDES],
            cost: [f32::INFINITY; SIDES],
            origin: room,
        };
        let mut queue = Queue {
            cost: [f32::INFINITY; STATES],
            parent: [NONE; STATES],
            heap: [0; STATES],
            index: [NONE; STATES],
            len: 0,
        };
        for (i, d) in doors.iter().take(DOORS).enumerate().rev() {
            if d.half_width <= 0. || d.rooms.iter().any(|&r| r as usize >= ROOMS) {
                continue;
            }
            for side in 0..2 {
                let k = i * 2 + side;
                let r = d.rooms[side];
                s.next[k] = s.head[r as usize];
                s.head[r as usize] = k as u16;
                if r == room {
                    queue.offer(k ^ 1, distance(listener, d.center), NONE);
                }
            }
        }
        while let Some(k) = queue.pop() {
            let side = k % SIDES;
            let depth = k / SIDES + 1;
            let door = &doors[side / 2];
            let dest = door.rooms[side & 1];
            let cost = queue.cost[k];
            if cost < s.cost[side] {
                let mut route = Route {
                    count: depth as u8,
                    ..Default::default()
                };
                let mut cursor = k;
                for id in route.doors[..depth].iter_mut().rev() {
                    *id = ((cursor % SIDES) / 2) as u8;
                    cursor = queue.parent[cursor] as usize;
                }
                s.routes[side] = route;
                s.cost[side] = cost;
            }
            if depth == DEPTH {
                continue;
            }
            let mut edge = s.head[dest as usize];
            while edge != NONE {
                let e = edge as usize;
                edge = s.next[e];
                let d = &doors[e / 2];
                let next = d.rooms[(e ^ 1) & 1];
                if next == room || e / 2 == side / 2 {
                    continue;
                }
                // Do not offer a loop as a second path back into the same room.
                let mut prev = queue.parent[k];
                while prev != NONE {
                    let a = (prev as usize) % SIDES;
                    if doors[a / 2].rooms[a & 1] == next {
                        break;
                    }
                    prev = queue.parent[prev as usize];
                }
                if prev != NONE {
                    continue;
                }
                let cost = cost + distance(d.center, door.center);
                queue.offer(depth * SIDES + (e ^ 1), cost, k as u16);
            }
        }
        s
    }
    pub fn routes(&self, room: u8, source: Point) -> [Route; 2] {
        let mut result = [Route::default(); 2];
        if room == self.origin {
            return result;
        }
        let mut best = [f32::INFINITY; 2];
        let mut edge = self.head.get(room as usize).copied().unwrap_or(NONE);
        while edge != NONE {
            let e = edge as usize;
            edge = self.next[e];
            let cost = self.cost[e] + distance(source, self.doors[e / 2].center);
            if cost < best[1] {
                let i = usize::from(cost >= best[0]);
                best[1] = best[i];
                result[1] = result[i];
                best[i] = cost;
                result[i] = self.routes[e];
            }
        }
        result
    }
}

/// Pressure squared after diffraction. Keeping the computation in power
/// avoids a log and a pow per edge and band, including in the illuminated zone.
pub fn diffraction(n: f32) -> f32 {
    if n <= -0.1916 {
        return 1.;
    }
    if n >= 16. {
        return 0.0031622776;
    }
    if n.abs() < 1e-8 {
        return 0.31622776;
    }
    let r = (TAU * n.abs()).sqrt();
    let t = if n > 0. { r.tanh() } else { r.tan() };
    (0.31622776 * (t / r).powi(2)).clamp(0.0031622776, 1.)
}

pub fn closed(loss: Point) -> Bands {
    let [a, b, c] = loss.map(|db| 10f32.powf(-0.1 * db));
    let s = (b / a).cbrt();
    let t = (c / b).cbrt();
    [a, a * s, a * s * s, b, b * t, b * t * t, c]
}

pub fn edge_power(delta: f32, openness: f32, weight: f32, loss: Point) -> Bands {
    let o = 1. - weight * (1. - openness);
    let leak = if o == 1. { [0.; 7] } else { closed(loss) };
    core::array::from_fn(|i| {
        let p = diffraction(2. * delta * HZ[i] / SOUND_SPEED_MPS);
        let p = if weight == 1. { p } else { p.powf(weight) };
        o * p + (1. - o) * leak[i]
    })
}

#[derive(Debug, Clone, Copy)]
pub struct Fit {
    pub gain: f32,
    pub rest: f32,
    pub pole_hz: f32,
}

impl Fit {
    pub fn power(self, hz: f32) -> f32 {
        let u = (hz / self.pole_hz).powi(2);
        self.gain * self.gain * (1. + self.rest * self.rest * u) / (1. + u)
    }
}

/// Minimax over the seven octave bands. Comparing the largest ratio or
/// reciprocal is equivalent to comparing maximum absolute error in dB.
pub fn fit(power: Bands) -> Fit {
    if power[6] > power[0] {
        // An illuminated opening has *less* loss at high frequencies.
        // Reflect the octave grid around 1 kHz and exchange the asymptotes.
        let mut reversed = power;
        reversed.reverse();
        let f = falling(reversed);
        return Fit {
            gain: f.gain * f.rest,
            rest: 1. / f.rest,
            pole_hz: 1e6 / f.pole_hz,
        };
    }
    falling(power)
}

fn falling(power: Bands) -> Fit {
    let p = power.map(|v| v.max(1e-30));
    let lo = p[0] * (p[0] / p[1]).sqrt().sqrt();
    let rho = (p[6] / lo).min(1.);
    if rho > 0.999 {
        return Fit {
            gain: p[3].sqrt(),
            rest: 1.,
            pole_hz: 20000.,
        };
    }
    let eps = 1e-4 * (1. - rho);
    let mut best = f32::INFINITY;
    let mut pole = 1.;
    for k in 1..6 {
        let q = (p[k] / lo).clamp(rho + eps, 1. - eps);
        let u = (1. - q) / (q - rho);
        let mut error = 1f32;
        let mut t = u * (125. / HZ[k]).powi(2);
        for goal in p {
            let ratio = lo * (1. + rho * t) / (goal * (1. + t));
            error = error.max(ratio).max(ratio.recip());
            t *= 4.;
        }
        if error < best {
            best = error;
            pole = HZ[k] / u.sqrt();
        }
    }
    Fit {
        gain: lo.sqrt(),
        rest: rho.sqrt(),
        pole_hz: pole,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Ray {
    pub direction: Point,
    pub length: f32,
    pub power: Bands,
    pub points: [Point; DEPTH],
}

impl Ray {
    pub fn direct(listener: Point, source: Point) -> Self {
        Self {
            direction: unit(sub(source, listener)),
            length: distance(listener, source),
            power: [1.; 7],
            points: [[0.; 3]; DEPTH],
        }
    }
    pub fn apparent(&self, listener: Point) -> Point {
        offset(listener, self.direction, self.length)
    }
    pub fn bend_deg(&self, listener: Point, source: Point, count: usize) -> f32 {
        let mut last = listener;
        let mut total = 0.;
        for i in 0..count {
            let p = self.points[i];
            let next = if i + 1 < count {
                self.points[i + 1]
            } else {
                source
            };
            let a = sub(p, last);
            let b = sub(next, p);
            let ab = norm(a) * norm(b);
            if ab > 1e-9 {
                total += (dot(a, b) / ab).clamp(-1., 1.).acos();
            }
            last = p;
        }
        total.to_degrees()
    }
}

impl Route {
    pub fn solve(self, doors: &[Door], listener: Point, source: Point) -> Ray {
        self.sweeps(doors, listener, source, 8)
    }

    /// Extra sweeps are useful as a convergence reference for offline tests.
    pub fn sweeps(self, doors: &[Door], listener: Point, source: Point, sweeps: usize) -> Ray {
        let n = self.count as usize;
        if n == 0 {
            return Ray::direct(listener, source);
        }
        let door = |i: usize| &doors[self.doors[i] as usize];
        let mut q = [[0.; 3]; DEPTH + 2];
        q[0] = listener;
        q[n + 1] = source;
        for i in 0..n {
            q[i + 1] = door(i).center;
        }
        for _ in 0..sweeps {
            let mut moved = false;
            for i in 0..n {
                let point = door(i).crossing(q[i], q[i + 2]);
                moved |= point != q[i + 1];
                q[i + 1] = point;
            }
            if !moved {
                break;
            }
        }
        let t = (distance(listener, q[1]) * 2.).min(1.);
        let w = t * t * (3. - 2. * t);
        let target = offset(q[2], sub(q[1], q[2]), w);
        let mut ray = Ray {
            direction: unit(sub(target, listener)),
            length: distance(q[n], source),
            points: [[0.; 3]; DEPTH],
            power: [1.; 7],
        };
        for i in 0..n {
            let d = door(i);
            ray.points[i] = q[i + 1];
            ray.length += distance(q[i], q[i + 1]);
            let delta = d.delta(q[i], q[i + 1], q[i + 2]);
            let p = edge_power(delta, d.openness, if i == 0 { w } else { 1. }, d.loss_db);
            for (out, x) in ray.power.iter_mut().zip(p) {
                *out *= x;
            }
        }
        ray
    }
}
