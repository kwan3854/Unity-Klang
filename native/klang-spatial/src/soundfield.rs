//! Ambisonic soundfield of order 1 or 2 (SPEC 04 sections 2.1 to 2.4): encoder, rotation, decoder.
//!
//! Channels follow ambiX: ACN order, SN3D normalisation, no Condon-Shortley phase. Directions are
//! unit vectors `right, up, forward` in the axes of Unity; the change to the axes of ambiX
//! (ahead, left, up) happens in here and nowhere else.
//!
//! Everything but the constructor of [`HrtfTable`] is for the audio thread: no memory, no locks.

use crate::convolver::{self, Bank, Turns};
pub use crate::convolver::{Frames, Memory};
use crate::dsp::{BLOCK, Planar, flush, fused};

pub const MAX_ORDER: u32 = 2;
/// Channels of order 2.
pub const CHANNELS: usize = 9;
/// Sign of each channel after the world is mirrored from left to right.
pub const MIRROR: [f32; CHANNELS] = [1., -1., 1., 1., -1., -1., 1., 1., 1.];

pub type Vec3 = [f32; 3];
/// One value per channel.
pub type Gains = [f32; CHANNELS];
/// One mono block.
pub type Samples = [f32; BLOCK];

/// Where the voices of one bus add up, by ACN. Lines of the cache begin with it, because registers
/// that lie across two of them cost [`encode`] a third of its speed.
#[derive(Clone, Copy, Debug)]
#[repr(align(64))]
pub struct Sums(pub [Samples; CHANNELS]);

impl Sums {
    pub const SILENCE: Self = Self([[0.; BLOCK]; CHANNELS]);
}

const SQRT_3: f32 = 1.732_050_8;
/// Share of the way through a block that each sample has made.
pub(crate) const RAMP: Samples = {
    let mut ramp = [0.; BLOCK];
    let mut index = 0;
    while index < BLOCK {
        ramp[index] = (index + 1) as f32 / BLOCK as f32;
        index += 1;
    }
    ramp
};

/// Channels of an order.
pub const fn channels(order: u32) -> usize {
    let side = order as usize + 1;
    side * side
}

/// Degree of a channel.
pub const fn degree(channel: usize) -> usize {
    match channel {
        0 => 0,
        1..=3 => 1,
        _ => 2,
    }
}

/// Unity to ambiX.
#[inline]
fn axes([right, up, forward]: Vec3) -> Vec3 {
    [forward, -right, up]
}

/// Real spherical harmonics of a unit vector.
#[inline]
pub fn harmonics(direction: Vec3) -> Gains {
    let [x, y, z] = axes(direction);
    [
        1.,
        y,
        z,
        x,
        SQRT_3 * x * y,
        SQRT_3 * y * z,
        1.5 * z * z - 0.5,
        SQRT_3 * x * z,
        0.5 * SQRT_3 * (x * x - y * y),
    ]
}

/// Gains per channel of a source that fills a spherical cap evenly. `cos_width` is the cosine of the
/// angle from its middle to its edge: 1 is a point, 0 half the sky, -1 all of it.
#[inline]
pub fn aim(direction: Vec3, cos_width: f32) -> Gains {
    let first = 0.5 * (1. + cos_width);
    let second = cos_width * first;
    let [w, y, z, x, v, t, r, s, u] = harmonics(direction);
    [
        w,
        first * y,
        first * z,
        first * x,
        second * v,
        second * t,
        second * r,
        second * s,
        second * u,
    ]
}

/// Adds `x` to `out` with a gain that goes from `from` to `to` in a straight line.
#[inline]
pub fn add(x: &Samples, from: f32, to: f32, out: &mut Samples) {
    let step = to - from;
    if step == 0. {
        if to != 0. {
            for (out, x) in out.iter_mut().zip(x) {
                *out = fused(to, *x, *out);
            }
        }
    } else {
        for ((out, x), t) in out.iter_mut().zip(x).zip(&RAMP) {
            *out = fused(fused(step, *t, from), *x, *out);
        }
    }
}

/// Samples of a few channels worked on at once: as much as fits the registers of a processor.
pub(crate) const WIDE: usize = 16;

/// Adds a voice to the first channels of a field, as many as `field` has.
#[inline]
pub fn encode(x: &Samples, from: &Gains, to: &Gains, field: &mut [Samples]) {
    if field.len() < CHANNELS {
        encode_some::<0, 2>(x, from, to, field);
        encode_some::<2, 2>(x, from, to, field);
    } else {
        encode_some::<0, 3>(x, from, to, field);
        encode_some::<3, 3>(x, from, to, field);
        encode_some::<6, 3>(x, from, to, field);
    }
}

/// [`encode`] without the first four channels.
#[inline]
pub(crate) fn encode_second(x: &Samples, from: &Gains, to: &Gains, field: &mut [Samples]) {
    if field.len() >= CHANNELS {
        encode_some::<4, 3>(x, from, to, field);
        encode_some::<7, 2>(x, from, to, field);
    }
}

/// [`encode`] for `C` channels from `AT` on.
#[inline]
fn encode_some<const AT: usize, const C: usize>(
    x: &Samples,
    from: &Gains,
    to: &Gains,
    field: &mut [Samples],
) {
    let part = |gains: &Gains| {
        gains
            .get(AT..)
            .and_then(|gains| gains.first_chunk::<C>().copied())
    };
    let out = field
        .get_mut(AT..)
        .and_then(|field| field.first_chunk_mut::<C>());
    let (Some(from), Some(to), Some(out)) = (part(from), part(to), out) else {
        return;
    };
    let still = from == to;
    let mut step = to;
    for (step, from) in step.iter_mut().zip(from) {
        *step -= from;
    }
    let mut out = out
        .each_mut()
        .map(|out| out.as_chunks_mut::<WIDE>().0.iter_mut());
    let sound = x.as_chunks::<WIDE>().0.iter();
    for (x, ramp) in sound.zip(RAMP.as_chunks::<WIDE>().0) {
        for ((out, from), step) in out.iter_mut().zip(from).zip(step) {
            let Some(out) = out.next() else {
                return;
            };
            if still {
                for (y, x) in out.iter_mut().zip(x) {
                    *y = fused(from, *x, *y);
                }
            } else {
                for ((y, x), t) in out.iter_mut().zip(x).zip(ramp) {
                    *y = fused(fused(step, *t, from), *x, *y);
                }
            }
        }
    }
}

/// Turns a field from the axes of the world into those of the head: one matrix per degree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rotation {
    pub first: [[f32; 3]; 3],
    pub second: [[f32; 5]; 5],
}

/// `u' M_j v` for the symmetric matrices with `Y_j(a) = a' M_j a`, for ACN 4 to 8.
#[inline]
fn forms([ux, uy, uz]: Vec3, [vx, vy, vz]: Vec3) -> [f32; 5] {
    let half = 0.5 * SQRT_3;
    [
        half * (ux * vy + uy * vx),
        half * (uy * vz + uz * vy),
        uz * vz - 0.5 * (ux * vx + uy * vy),
        half * (ux * vz + uz * vx),
        half * (ux * vx - uy * vy),
    ]
}

impl Rotation {
    pub const NONE: Self = Self {
        first: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        second: [
            [1., 0., 0., 0., 0.],
            [0., 1., 0., 0., 0.],
            [0., 0., 1., 0., 0.],
            [0., 0., 0., 1., 0.],
            [0., 0., 0., 0., 1.],
        ],
    };

    /// For a head with these unit vectors in world axes.
    pub fn new(right: Vec3, up: Vec3, forward: Vec3) -> Self {
        // Rows of the rotation: the axes of the head in the axes of ambiX.
        let x = axes(forward);
        let y = axes(right.map(|v| -v));
        let z = axes(up);
        // `D2_ij = 2/3 trace(R' M_i R M_j)`, where `M_i` is a sum of products of two axes.
        let product = 2. / SQRT_3;
        let pair = |u, v| forms(u, v).map(|q| product * q);
        let (xx, yy) = (forms(x, x), forms(y, y));
        let mut difference = xx;
        for (d, yy) in difference.iter_mut().zip(yy) {
            *d = (*d - yy) / SQRT_3;
        }
        // The order of degree 1 is y, z, x.
        let acn = |[x, y, z]: Vec3| [y, z, x];
        Self {
            first: [acn(y), acn(z), acn(x)],
            // The trace of `M_j` is zero, which leaves one product for the middle row.
            second: [pair(x, y), pair(y, z), forms(z, z), pair(x, z), difference],
        }
    }

    /// The same turn applied to one value per channel.
    pub fn turn(&self, gains: &Gains) -> Gains {
        let mut out = *gains;
        let [_, first @ .., _, _, _, _, _] = gains;
        for (out, row) in out.iter_mut().skip(1).zip(&self.first) {
            *out = row.iter().zip(first).map(|(d, x)| d * x).sum();
        }
        for (out, row) in out.iter_mut().skip(4).zip(&self.second) {
            *out = row
                .iter()
                .zip(gains.iter().skip(4))
                .map(|(d, x)| d * x)
                .sum();
        }
        out
    }

    /// Turns a block of a field while the head moves from `from` to `self`. The entries go in
    /// straight lines, which costs less than 0.002 dB at 720 degrees per second.
    pub fn apply(&self, from: &Self, field: &[Samples], out: &mut [Samples; CHANNELS]) {
        for channel in out.iter_mut() {
            *channel = [0.; BLOCK];
        }
        if let (Some(out), Some(field)) = (out.first_mut(), field.first()) {
            *out = *field;
        }
        let rows = out
            .iter_mut()
            .skip(1)
            .zip(from.first.iter().zip(&self.first));
        for (out, (from, to)) in rows {
            for ((x, from), to) in field.iter().skip(1).zip(from).zip(to) {
                add(x, *from, *to, out);
            }
        }
        let rows = out
            .iter_mut()
            .skip(4)
            .zip(from.second.iter().zip(&self.second));
        for (out, (from, to)) in rows {
            for ((x, from), to) in field.iter().skip(4).zip(from).zip(to) {
                add(x, *from, *to, out);
            }
        }
    }
}

/// Filters of the decoder: one per ear and channel, or one per channel for a symmetric head.
#[derive(Clone, Debug)]
pub struct HrtfTable {
    order: u32,
    taps: usize,
    symmetric: bool,
    /// Delay that all filters share, in frames.
    pub latency_frames: f32,
    /// Head that the filters stand for, for voices with an HRTF of their own.
    pub head_radius_m: f32,
    turns: Turns,
    bank: Bank,
}

impl HrtfTable {
    /// `coefficients` holds ears, channels and taps, in this order. `None` if their number is
    /// wrong.
    pub fn new(
        order: u32,
        symmetric: bool,
        latency_frames: f32,
        head_radius_m: f32,
        coefficients: &[f32],
    ) -> Option<Self> {
        if !(1..=MAX_ORDER).contains(&order) {
            return None;
        }
        let (channels, ears) = (channels(order), if symmetric { 1 } else { 2 });
        let taps = coefficients.len() / (channels * ears);
        if taps == 0 || taps * channels * ears != coefficients.len() {
            return None;
        }
        let turns = Turns::default();
        let bank = Bank::new(coefficients, ears, channels, taps, &turns);
        Some(Self {
            order,
            taps,
            symmetric,
            latency_frames,
            head_radius_m,
            turns,
            bank,
        })
    }

    pub fn order(&self) -> u32 {
        self.order
    }

    pub fn taps(&self) -> usize {
        self.taps
    }

    /// Blocks before the present one that still sound.
    pub fn blocks(&self) -> usize {
        self.taps.div_ceil(BLOCK)
    }

    pub fn is_symmetric(&self) -> bool {
        self.symmetric
    }

    pub fn heap_bytes(&self) -> usize {
        self.bank.heap_bytes()
    }

    /// Goes a share of the way to `other`. `false` if the two have different shapes, which leaves
    /// this one as it is.
    pub fn blend(&mut self, other: &Self, share: f32) -> bool {
        self.bank.blend(&other.bank, share)
    }

    /// Adds the sound of a field for both ears. `blocks` gives the field in the axes of the head,
    /// the present block for 0 and older ones after that.
    ///
    /// `fade` is a table that this one takes over from, and the share that this one has at the
    /// start and at the end of the block. `memory` may hold what the same field left there one block
    /// ago.
    #[inline]
    pub fn decode<'a>(
        &self,
        fade: Option<(&Self, [f32; 2])>,
        blocks: impl Fn(usize) -> Option<&'a Frames>,
        memory: Option<&mut Memory>,
        out: &mut Planar,
    ) {
        let old = fade.map(|(old, _)| &old.bank);
        let mut heard = [[[0f32; BLOCK]; 2]; 2];
        let banks = [Some(&self.bank), old];
        convolver::run(&self.turns, banks, blocks, memory, &mut heard);
        let [new, before] = &mut heard;
        for (index, (out, new)) in out.iter_mut().zip(new).enumerate() {
            flush(new);
            if let Some((_, [from, to])) = fade {
                add(new, from, to, out);
                if let Some(old) = before.get_mut(index) {
                    flush(old);
                    add(old, 1. - from, 1. - to, out);
                }
            } else {
                for (out, x) in out.iter_mut().zip(new) {
                    *out += *x;
                }
            }
        }
    }
}
