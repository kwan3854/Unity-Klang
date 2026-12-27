//! Groups of eight lanes (SPEC 04 section 7.1). Recursive filters cannot run along time in SIMD, so
//! they run across voices.
//!
//! ```text
//! 8 planar blocks ─► pack ─► low-pass ─► high-pass ─► path shelf ─► unpack ─► 8 planar blocks
//! ```
//!
//! A group is filled, run and emptied within one quantum. What a filter remembers in between belongs
//! to its voice ([`Filter`]), so a voice can sit in another lane every time, and nothing has to move
//! when voices start, end or turn virtual in the middle of a fade.
//!
//! There is one formula for all widths ([`Wide`]) and for all kinds of glides, and it never fuses a
//! multiplication with an addition. The scalar path, eight lanes and the AVX2 build therefore give
//! the same bits, whatever the other lanes of a group do. Down to the smallest normal numbers they
//! are also those of [`StereoSvf::chain`](crate::dsp::StereoSvf::chain).
//!
//! Some of the code is shaped by what compilers make of it. The benchmark is gate N9.2.

use crate::dsp::SvfCoefficients;
use crate::kernels::Kernels;
use crate::rt::{Block, QUANTUM};
#[cfg(test)]
use alloc::vec::Vec;

pub const LANES: usize = 8;

/// One sample or one coefficient of eight voices.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C, align(32))]
pub struct Lane8(pub [f32; LANES]);

/// One quantum of four voices, frame first.
type Half = [[f32; 4]; QUANTUM];

/// One quantum of eight voices, frame first in two halves: compilers know how to interleave four
/// signals, and wider registers put two halves together for free.
#[derive(Clone, Copy, Debug)]
#[repr(C, align(64))]
pub struct Block8 {
    halves: [Half; 2],
}

const _: () = assert!(size_of::<Block8>() == 2_048);

impl Default for Block8 {
    fn default() -> Self {
        Self {
            halves: [[[0.0; 4]; QUANTUM]; 2],
        }
    }
}

impl Block8 {
    /// Puts eight planar blocks side by side.
    #[inline(always)]
    pub fn pack(&mut self, planar: &[&mut Block; LANES]) {
        let [a, b, c, d, e, f, g, h] = planar;
        let [first, second] = &mut self.halves;
        interleave(first, a, b, c, d);
        interleave(second, e, f, g, h);
    }

    /// The other way round.
    #[inline(always)]
    pub fn unpack(&self, planar: &mut [&mut Block; LANES]) {
        let [a, b, c, d, e, f, g, h] = planar;
        let [first, second] = &self.halves;
        separate(first, a, b, c, d);
        separate(second, e, f, g, h);
    }
}

/// These two become one instruction per four frames on arm64, but only as functions of their own.
#[inline(never)]
fn interleave(to: &mut Half, a: &Block, b: &Block, c: &Block, d: &Block) {
    for index in 0..QUANTUM {
        to[index] = [a[index], b[index], c[index], d[index]];
    }
}

#[inline(never)]
fn separate(from: &Half, a: &mut Block, b: &mut Block, c: &mut Block, d: &mut Block) {
    for index in 0..QUANTUM {
        [a[index], b[index], c[index], d[index]] = from[index];
    }
}

/// Numbers that are worked on side by side. No fused operations.
trait Wide: Copy {
    fn all(value: f32) -> Self;
    /// Calculates every lane on its own.
    fn each(self, other: Self, f: impl Fn(f32, f32) -> f32) -> Self;
    /// `yes` in the lanes where `self` is not zero, `no` in the others.
    fn pick(self, yes: Self, no: Self) -> Self;
    /// No lane is zero.
    fn full(self) -> bool;

    #[inline(always)]
    fn plus(self, other: Self) -> Self {
        self.each(other, |a, b| a + b)
    }

    #[inline(always)]
    fn minus(self, other: Self) -> Self {
        self.each(other, |a, b| a - b)
    }

    #[inline(always)]
    fn times(self, other: Self) -> Self {
        self.each(other, |a, b| a * b)
    }
}

/// One voice.
impl Wide for f32 {
    #[inline(always)]
    fn all(value: f32) -> Self {
        value
    }

    #[inline(always)]
    fn each(self, other: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        f(self, other)
    }

    #[inline(always)]
    fn pick(self, yes: Self, no: Self) -> Self {
        if self != 0.0 { yes } else { no }
    }

    #[inline(always)]
    fn full(self) -> bool {
        self != 0.0
    }
}

impl Wide for Lane8 {
    #[inline(always)]
    fn all(value: f32) -> Self {
        Self([value; LANES])
    }

    #[inline(always)]
    fn each(self, other: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        Self(core::array::from_fn(|lane| f(self.0[lane], other.0[lane])))
    }

    #[inline(always)]
    fn pick(self, yes: Self, no: Self) -> Self {
        let pick = |lane| match self.0[lane] != 0.0 {
            true => yes.0[lane],
            false => no.0[lane],
        };
        Self(core::array::from_fn(pick))
    }

    #[inline(always)]
    fn full(self) -> bool {
        self.0.iter().all(|x| *x != 0.0)
    }
}

/// One quantum of `C` signals that are read and written one frame at a time.
trait Frames<L, const C: usize> {
    fn load(&self, index: usize) -> [L; C];
    fn store(&mut self, index: usize, frame: [L; C]);
}

impl Frames<Lane8, 1> for Block8 {
    #[inline(always)]
    fn load(&self, index: usize) -> [Lane8; 1] {
        let [[a, b, c, d], [e, f, g, h]] = self.halves.each_ref().map(|half| half[index]);
        [Lane8([a, b, c, d, e, f, g, h])]
    }

    #[inline(always)]
    fn store(&mut self, index: usize, [Lane8([a, b, c, d, e, f, g, h])]: [Lane8; 1]) {
        let [first, second] = &mut self.halves;
        first[index] = [a, b, c, d];
        second[index] = [e, f, g, h];
    }
}

/// The channels of one voice.
impl<const C: usize> Frames<f32, C> for [Block; C] {
    #[inline(always)]
    fn load(&self, index: usize) -> [f32; C] {
        self.each_ref().map(|channel| channel[index])
    }

    #[inline(always)]
    fn store(&mut self, index: usize, frame: [f32; C]) {
        for (channel, x) in self.iter_mut().zip(frame) {
            channel[index] = x;
        }
    }
}

/// Position of each frame in a glide over the quantum, which ends at one.
static POSITIONS: [f32; QUANTUM] = {
    let mut positions = [0.0; QUANTUM];
    let mut index = 0;
    while index < QUANTUM {
        positions[index] = (index + 1) as f32 * (1.0 / QUANTUM as f32);
        index += 1;
    }
    positions
};

/// What a loop over a quantum has to do for a filter: the most that one of its lanes needs.
type Mode = u8;
/// No lane uses it.
const OFF: Mode = 0;
/// A low-pass or high-pass that stands still.
const STILL: Mode = 1;
/// The same with a moving cutoff.
const GLIDE: Mode = 2;
/// A filter of any kind that glides to any other kind. This is how filters turn on and off.
const BLEND: Mode = 3;

/// One filter of a voice: its setting, and what it remembers between two quanta.
#[derive(Clone, Copy, Debug)]
#[repr(C, align(16))]
pub struct Filter {
    setting: Setting,
    /// Of the left and the right channel, see [`Svf::state`].
    states: [[f32; 2]; 2],
    from: SvfCoefficients,
    /// At the end of this quantum.
    to: SvfCoefficients,
    /// What this quantum takes, and what the next one takes if nobody moves the filter again.
    mode: Mode,
    rest: Mode,
    is_high: bool,
}

/// `g`, its rise over the quantum, `k`, and a one that marks a lane in use.
type Setting = [f32; 4];
/// For a [`BLEND`]: the shares of the input and of both states in the output, the rises of all three
/// and of `k`, and a one that marks a lane which needs them.
type Shares = [f32; 8];

impl Filter {
    /// For the first place in [`Filters`].
    pub fn low() -> Self {
        Self::at_rest(false, SvfCoefficients::THROUGH)
    }

    /// For the second place in [`Filters`].
    pub fn high() -> Self {
        Self::at_rest(true, SvfCoefficients::THROUGH)
    }

    fn at_rest(is_high: bool, at: SvfCoefficients) -> Self {
        let rest = Self::rest(is_high, &at);
        Self {
            setting: [at.g, 0.0, at.k, 1.0],
            states: [[0.0; 2]; 2],
            from: at,
            to: at,
            mode: rest,
            rest,
            is_high,
        }
    }

    /// Anything but the plain filter of its place needs all its shares, even standing still.
    fn rest(is_high: bool, c: &SvfCoefficients) -> Mode {
        let plain = if is_high {
            c.m0 == 1.0 && c.m1 == -c.k && c.m2 == -1.0
        } else {
            c.m0 == 0.0 && c.m1 == 0.0 && c.m2 == 1.0
        };
        if plain { STILL } else { BLEND }
    }

    /// Clears the memory and starts from `setting`.
    pub fn reset(&mut self, setting: SvfCoefficients) {
        *self = Self::at_rest(self.is_high, setting);
    }

    /// Glides to `to` in this quantum.
    pub fn glide(&mut self, to: SvfCoefficients) {
        self.setting[1] = to.g - self.from.g;
        (self.to, self.rest) = (to, Self::rest(self.is_high, &to));
        self.mode = if to == self.from { self.rest } else { BLEND };
        let cutoff_only = SvfCoefficients {
            g: to.g,
            ..self.from
        };
        if self.mode == BLEND && self.rest == STILL && to == cutoff_only {
            self.mode = GLIDE;
        }
    }

    /// Glides to the cutoff of `g` in this quantum and leaves the rest of the setting as it is.
    #[inline(always)]
    pub fn sweep(&mut self, g: f32) {
        self.setting[1] = g - self.from.g;
        self.to.g = g;
        if g != self.from.g {
            self.mode = self.mode.max(GLIDE);
        }
    }

    fn shares(&self) -> Shares {
        let (from, to) = (&self.from, &self.to);
        let [r0, r1, r2] = [to.m0 - from.m0, to.m1 - from.m1, to.m2 - from.m2];
        [from.m0, from.m1, from.m2, r0, r1, r2, to.k - from.k, 1.0]
    }

    /// The quantum is over.
    #[inline(always)]
    fn settle(&mut self) {
        if self.mode == STILL {
            return;
        }
        if self.mode == GLIDE {
            self.from.g = self.to.g;
        } else {
            self.from = self.to;
            self.setting[2] = self.to.k;
        }
        self.setting[0] = self.to.g;
        self.setting[1] = 0.0;
        self.mode = self.rest;
    }
}

/// Low-pass and high-pass of a voice. `None` is a filter that is off.
pub type Filters<'a> = [Option<&'a mut Filter>; 2];

/// Ends the quantum for the filters of a voice, after all its channels.
#[inline(always)]
pub fn settle(filters: &mut Filters<'_>) {
    for filter in filters.iter_mut().flatten() {
        filter.settle();
    }
}

/// One state-variable filter for `C` signals with the same setting, in every lane.
///
/// A plain low-pass gives `v2` and a plain high-pass `x - k v1 - v2`, with `v1` and `v2` as in
/// `SvfCoefficients::advance`. A lane that is not in use is zero everywhere. Its states stay zero, so
/// there are no denormals in it, and that high-pass gives `x`, even the sign of a zero.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Svf<L, const C: usize> {
    /// Half of both states of `SvfCoefficients::advance`, see [`Drive::step`].
    state: [[L; 2]; C],
    /// At the start of the quantum, and how far it goes until the end.
    g: L,
    g_rise: L,
    k: L,
    used: L,
    mode: Mode,
}

/// What a filter does in one frame.
#[derive(Clone, Copy)]
struct Drive<L> {
    /// Twice the `[a1, a2, a3]` of [`SvfCoefficients::feedback`].
    feedback: [L; 3],
    k: L,
    /// For a [`BLEND`]: shares of the input and of both states in the output.
    mix: [L; 3],
}

impl<L: Wide, const C: usize> Svf<L, C> {
    /// At position `t` of the quantum.
    #[inline(always)]
    fn drive<const MODE: Mode>(&self, shares: &[L; 8], t: f32) -> Drive<L> {
        // A vector of `t` would be written to memory in every round.
        let moved = |from: L, rise: L| from.each(rise, |from, rise| from + rise * t);
        let g = match MODE {
            STILL => self.g,
            _ => moved(self.g, self.g_rise),
        };
        let [m0, m1, m2, r0, r1, r2, k_rise, _] = *shares;
        let (k, mix) = match MODE {
            BLEND => {
                let mix = [moved(m0, r0), moved(m1, r1), moved(m2, r2)];
                (moved(self.k, k_rise), mix)
            }
            _ => (self.k, [m0, m1, m2]),
        };
        let a1 = g.each(k, |g, k| 2.0 / (1.0 + g * (g + k)));
        let a2 = g.times(a1);
        Drive {
            feedback: [a1, a2, g.times(a2)],
            k,
            mix,
        }
    }
}

impl<L: Wide> Drive<L> {
    /// One frame of one signal.
    ///
    /// The formula of `SvfCoefficients::advance` with half of the states. Doubling is exact, so the
    /// result has the same bits, but the way from one sample to the next is shorter.
    #[inline(always)]
    fn step<const IS_HIGH: bool, const MODE: Mode, const FULL: bool>(
        &self,
        [s1, s2]: &mut [L; 2],
        used: L,
        blend: L,
        x: L,
    ) -> L {
        let [a1, a2, a3] = self.feedback;
        let v3 = x.each(*s2, |x, s2| x * 0.5 - s2);
        let v1 = a1.times(*s1).plus(a2.times(v3));
        let v2 = s2.plus(*s2).plus(a2.times(*s1)).plus(a3.times(v3));
        *s1 = v1.minus(*s1);
        *s2 = v2.minus(*s2);

        let mut y = if IS_HIGH {
            x.minus(self.k.times(v1)).minus(v2)
        } else {
            v2
        };
        if MODE == BLEND {
            let [m0, m1, m2] = self.mix;
            let mixed = m0.times(x).plus(m1.times(v1)).plus(m2.times(v2));
            // The other lanes get the same bits as without this one, even the sign of a zero.
            y = blend.pick(mixed, y);
        }
        if IS_HIGH || FULL { y } else { used.pick(y, x) }
    }
}

/// Runs a low-pass and a high-pass over a quantum, with the cheapest loop for what they do. The
/// fields of [`Shares`] only matter in a [`BLEND`].
#[inline(always)]
fn run<L: Wide, const C: usize>(
    svfs: &mut [Svf<L, C>; 2],
    shares: &[[L; 8]; 2],
    audio: &mut impl Frames<L, C>,
) {
    let [low, high] = svfs;
    let full = low.used.full();
    match (low.mode, high.mode) {
        (OFF, OFF) => {}
        (OFF, STILL) => pass::<_, _, OFF, STILL, true>(low, high, shares, audio),
        (OFF, GLIDE) => pass::<_, _, OFF, GLIDE, true>(low, high, shares, audio),
        (STILL, OFF) if full => pass::<_, _, STILL, OFF, true>(low, high, shares, audio),
        (STILL, OFF) => pass::<_, _, STILL, OFF, false>(low, high, shares, audio),
        (GLIDE, OFF) if full => pass::<_, _, GLIDE, OFF, true>(low, high, shares, audio),
        (GLIDE, OFF) => pass::<_, _, GLIDE, OFF, false>(low, high, shares, audio),
        (STILL, STILL) if full => pass::<_, _, STILL, STILL, true>(low, high, shares, audio),
        (STILL, STILL) => pass::<_, _, STILL, STILL, false>(low, high, shares, audio),
        (GLIDE, STILL) if full => pass::<_, _, GLIDE, STILL, true>(low, high, shares, audio),
        (GLIDE, STILL) => pass::<_, _, GLIDE, STILL, false>(low, high, shares, audio),
        (STILL | GLIDE, GLIDE) if full => {
            pass::<_, _, GLIDE, GLIDE, true>(low, high, shares, audio)
        }
        (STILL | GLIDE, GLIDE) => pass::<_, _, GLIDE, GLIDE, false>(low, high, shares, audio),
        (OFF, _) => pass::<_, _, OFF, BLEND, true>(low, high, shares, audio),
        (_, OFF) => pass::<_, _, BLEND, OFF, false>(low, high, shares, audio),
        _ => pass::<_, _, BLEND, BLEND, false>(low, high, shares, audio),
    }
}

/// Both filters in one loop: each spends most of its time waiting for its own last sample. `FULL`
/// says that the low-pass works in every lane.
#[inline(always)]
fn pass<L: Wide, const C: usize, const LOW: Mode, const HIGH: Mode, const FULL: bool>(
    low: &mut Svf<L, C>,
    high: &mut Svf<L, C>,
    shares: &[[L; 8]; 2],
    audio: &mut impl Frames<L, C>,
) {
    let [mut low_state, mut high_state] = [low.state, high.state];
    let used = low.used;
    let blend = [shares[0][7], shares[1][7]];
    let still = [
        low.drive::<STILL>(&shares[0], 0.0),
        high.drive::<STILL>(&shares[1], 0.0),
    ];
    for (index, t) in POSITIONS.iter().enumerate() {
        let mut frame = audio.load(index);
        let low = match LOW {
            OFF | STILL => still[0],
            _ => low.drive::<LOW>(&shares[0], *t),
        };
        let high = match HIGH {
            OFF | STILL => still[1],
            _ => high.drive::<HIGH>(&shares[1], *t),
        };
        for channel in 0..C {
            let x = &mut frame[channel];
            if LOW != OFF {
                *x = low.step::<false, LOW, FULL>(&mut low_state[channel], used, blend[0], *x);
            }
            if HIGH != OFF {
                *x = high.step::<true, HIGH, FULL>(&mut high_state[channel], used, blend[1], *x);
            }
        }
        audio.store(index, frame);
    }
    (low.state, high.state) = (low_state, high_state);
}

/// Filters one voice on its own, all its channels at once.
pub fn alone<const C: usize>(mut filters: Filters<'_>, audio: &mut [Block; C]) {
    let mut svfs = [Svf::<f32, C> {
        state: [[0.0; 2]; C],
        g: 0.0,
        g_rise: 0.0,
        k: 0.0,
        used: 0.0,
        mode: OFF,
    }; 2];
    let mut shares = [[0.0; 8]; 2];
    for ((svf, shares), filter) in svfs.iter_mut().zip(&mut shares).zip(&filters) {
        let Some(filter) = filter else { continue };
        [svf.g, svf.g_rise, svf.k, svf.used] = filter.setting;
        svf.mode = filter.mode;
        for (to, from) in svf.state.iter_mut().zip(&filter.states) {
            *to = *from;
        }
        if filter.mode == BLEND {
            *shares = filter.shares();
        }
    }
    run(&mut svfs, &shares, audio);
    for (svf, filter) in svfs.iter().zip(&mut filters) {
        let Some(filter) = filter else { continue };
        for (from, to) in svf.state.iter().zip(&mut filter.states) {
            *to = *from;
        }
    }
    settle(&mut filters);
}

/// One-pole shelf of a sound path: `gain * (LP + rest * (x - LP))` (SPEC 04 section 6.4).
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Shelf<L> {
    state: L,
    /// `g / (1 + g)` of the low-pass.
    a: L,
    gain: L,
    rest: L,
    on: bool,
}

impl<L: Wide> Shelf<L> {
    /// Lets everything through.
    #[inline(always)]
    fn idle() -> Self {
        Self {
            state: L::all(0.0),
            a: L::all(0.0),
            gain: L::all(1.0),
            rest: L::all(1.0),
            on: false,
        }
    }

    #[inline(always)]
    fn run(&mut self, audio: &mut impl Frames<L, 1>) {
        let mut state = self.state;
        for index in 0..QUANTUM {
            let [x] = audio.load(index);
            // Trapezoidal, so the cutoff is where it should be up to the top.
            let v = x.minus(state).times(self.a);
            let low = v.plus(state);
            state = low.plus(v);
            let high = x.minus(low);
            audio.store(index, [self.gain.times(low.plus(self.rest.times(high)))]);
        }
        self.state = state;
    }
}

/// Both filters of all lanes: low-pass first.
const SLOTS: usize = 2 * LANES;

/// One number per slot.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C, align(64))]
struct Column([Lane; 2]);
type Lane = [f32; LANES];

/// The filters and path shelves of the voices in a group.
///
/// Voices hand in one row per lane, which is one copy. All rows together turn into columns in a few
/// instructions.
#[derive(Clone, Copy, Debug)]
#[repr(C, align(64))]
pub struct FilterState8 {
    settings: [Setting; SLOTS],
    states: [[f32; 2]; SLOTS],
    shares: [Shares; SLOTS],
    /// What the low-passes and the high-passes have to do.
    modes: [Mode; 2],
    shelf: Shelf<Lane8>,
    /// All these, one column per field.
    setting_columns: [Column; 4],
    state_columns: [Column; 2],
    share_columns: [[Lane8; 8]; 2],
}

impl Default for FilterState8 {
    /// Every lane lets everything through.
    fn default() -> Self {
        Self {
            settings: [[0.0; 4]; SLOTS],
            states: [[0.0; 2]; SLOTS],
            shares: [[0.0; 8]; SLOTS],
            modes: [OFF; 2],
            shelf: Shelf::idle(),
            setting_columns: [Column::default(); 4],
            state_columns: [Column::default(); 2],
            share_columns: [[Lane8::default(); 8]; 2],
        }
    }
}

impl FilterState8 {
    /// Back to the default, writing no more than what has changed.
    #[inline(always)]
    fn clear(&mut self) {
        self.settings = [[0.0; 4]; SLOTS];
        self.states = [[0.0; 2]; SLOTS];
        if self.modes.contains(&BLEND) {
            self.shares = [[0.0; 8]; SLOTS];
        }
        self.modes = [OFF; 2];
        if self.shelf.on {
            self.shelf = Shelf::idle();
        }
    }

    #[inline(always)]
    fn enter(&mut self, lane: usize, channel: usize, filters: &Filters<'_>) {
        for (index, filter) in filters.iter().enumerate() {
            let Some(filter) = filter else { continue };
            let slot = (index * LANES + lane) % SLOTS;
            self.settings[slot] = filter.setting;
            self.states[slot] = filter.states[channel & 1];
            if filter.mode > self.modes[index] {
                self.modes[index] = filter.mode;
            }
            if filter.mode == BLEND {
                self.shares[slot] = filter.shares();
            }
        }
    }

    #[inline(always)]
    fn leave(&self, lane: usize, channel: usize, filters: &mut Filters<'_>) {
        for (index, filter) in filters.iter_mut().enumerate() {
            if let Some(filter) = filter {
                filter.states[channel & 1] = self.states[(index * LANES + lane) % SLOTS];
            }
        }
    }

    #[inline(always)]
    fn run(&mut self, audio: &mut Block8) {
        let [g, g_rise, k, used] = &mut self.setting_columns;
        let columns = [g, g_rise, k, used].map(|column| column.0.as_flattened_mut());
        split_four(&self.settings, columns);
        let columns = self.state_columns.each_mut();
        split_two(
            &self.states,
            columns.map(|column| column.0.as_flattened_mut()),
        );

        // Written out for both filters: with a loop, compilers copy everything over the stack.
        let ([g, g_rise, k, used], [s1, s2]) = (&self.setting_columns, &self.state_columns);
        let mut svfs = [
            Svf {
                state: [[Lane8(s1.0[0]), Lane8(s2.0[0])]],
                g: Lane8(g.0[0]),
                g_rise: Lane8(g_rise.0[0]),
                k: Lane8(k.0[0]),
                used: Lane8(used.0[0]),
                mode: self.modes[0],
            },
            Svf {
                state: [[Lane8(s1.0[1]), Lane8(s2.0[1])]],
                g: Lane8(g.0[1]),
                g_rise: Lane8(g_rise.0[1]),
                k: Lane8(k.0[1]),
                used: Lane8(used.0[1]),
                mode: self.modes[1],
            },
        ];
        if self.modes.contains(&BLEND) {
            self.turn_shares();
        }
        run(&mut svfs, &self.share_columns, audio);
        let [low, high] = svfs.map(|svf| svf.state[0]);
        let [s1, s2] = &mut self.state_columns;
        (s1.0, s2.0) = ([low[0].0, high[0].0], [low[1].0, high[1].0]);
        join_two(&mut self.states, s1.0.as_flattened(), s2.0.as_flattened());
        if self.shelf.on {
            self.shelf.run(audio);
        }
    }

    #[cold]
    #[inline(never)]
    fn turn_shares(&mut self) {
        for (slot, row) in self.shares.iter().enumerate() {
            for (column, value) in self.share_columns[slot / LANES].iter_mut().zip(row) {
                column.0[slot % LANES] = *value;
            }
        }
    }
}

/// Slices, because compilers unroll short arrays before they see that this is an interleaved load.
#[inline(never)]
fn split_four(rows: &[Setting], [a, b, c, d]: [&mut [f32]; 4]) {
    for ((((row, a), b), c), d) in rows.iter().zip(a).zip(b).zip(c).zip(d) {
        [*a, *b, *c, *d] = *row;
    }
}

#[inline(never)]
fn split_two(rows: &[[f32; 2]], [a, b]: [&mut [f32]; 2]) {
    for ((row, a), b) in rows.iter().zip(a).zip(b) {
        [*a, *b] = *row;
    }
}

#[inline(never)]
fn join_two(rows: &mut [[f32; 2]], a: &[f32], b: &[f32]) {
    for ((row, a), b) in rows.iter_mut().zip(a).zip(b) {
        *row = [*a, *b];
    }
}

/// Eight channels of real voices.
#[derive(Clone, Copy, Debug, Default)]
pub struct Group {
    block: Block8,
    filters: FilterState8,
    /// Lanes in use, from the first one on.
    live: usize,
}

impl Group {
    /// Gives the next lane to a channel of a voice and returns its number.
    #[inline(always)]
    pub fn enter(&mut self, channel: usize, filters: &Filters<'_>) -> usize {
        let lane = self.live;
        self.filters.enter(lane, channel, filters);
        self.live += 1;
        lane
    }

    /// Hands back what the filters of a channel have to remember. [`settle`] follows once per voice.
    #[inline(always)]
    pub fn leave(&self, lane: usize, channel: usize, filters: &mut Filters<'_>) {
        self.filters.leave(lane, channel, filters);
    }

    /// Makes room for other voices.
    #[inline(always)]
    pub fn clear(&mut self) {
        self.filters.clear();
        self.live = 0;
    }

    /// Filters eight planar blocks in place, one per lane.
    #[inline]
    pub fn filters(&mut self, kernels: &Kernels, planar: &mut [&mut Block; LANES]) {
        #[cfg(target_arch = "x86_64")]
        if kernels.simd() == crate::kernels::Simd::Avx2 {
            // SAFETY: `Kernels` only says so on a processor with AVX2.
            return unsafe { filters_avx2(self, planar) };
        }
        let _ = kernels;
        filters_portable(self, planar);
    }

    #[inline(always)]
    fn through(&mut self, planar: &mut [&mut Block; LANES]) {
        self.block.pack(planar);
        self.filters.run(&mut self.block);
        self.block.unpack(planar);
    }
}

fn filters_portable(group: &mut Group, planar: &mut [&mut Block; LANES]) {
    group.through(planar);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn filters_avx2(group: &mut Group, planar: &mut [&mut Block; LANES]) {
    group.through(planar);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::{StereoSvf, SvfKind};
    use crate::kernels::Simd;
    use crate::rt::{FpGuard, Rng, SILENCE, Stereo};

    /// Every build that this processor can run.
    fn builds() -> Vec<Kernels> {
        let mut builds = vec![Kernels::of(Simd::Portable), Kernels::of(Simd::Avx2)];
        builds.dedup_by_key(|kernels| kernels.simd());
        builds
    }

    fn unit(rng: &mut Rng) -> f32 {
        0.5 + 0.5 * rng.bipolar()
    }

    fn one_in(rng: &mut Rng, count: u32) -> bool {
        rng.next_u32().is_multiple_of(count)
    }

    /// Any filter there is, most often the one that belongs in the place.
    fn setting(rng: &mut Rng, place: usize) -> SvfCoefficients {
        let kinds = [
            SvfKind::BandPass,
            SvfKind::Peak,
            SvfKind::LowShelf,
            SvfKind::HighShelf,
            SvfKind::LowPass,
            SvfKind::HighPass,
        ];
        let kind = match rng.next_u32() as usize % 12 {
            other @ 0..6 => kinds[other],
            _ => kinds[4 + place],
        };
        let hz = 10.0 * 2_300f32.powf(unit(rng));
        let q = 0.3 + 4.0 * unit(rng) * unit(rng);
        SvfCoefficients::new(kind, hz, 20.0 * rng.bipolar(), q, 48_000.0)
    }

    fn block(rng: &mut Rng) -> Block {
        match rng.next_u32() % 8 {
            0 => [0.0; QUANTUM],
            1 => [-0.0; QUANTUM],
            2 => core::array::from_fn(|index| if index == 9 { 1.0 } else { 0.0 }),
            loud => core::array::from_fn(|_| 0.02 * loud as f32 * rng.bipolar()),
        }
    }

    /// One voice with several sets of filters that all do the same.
    struct Voice {
        channels: usize,
        on: [bool; 2],
        v01: [StereoSvf; 2],
        targets: [SvfCoefficients; 2],
        alone: [Filter; 2],
        /// For each build.
        grouped: Vec<[Filter; 2]>,
    }

    impl Voice {
        fn new(channels: usize, builds: usize) -> Self {
            let filters = [Filter::low(), Filter::high()];
            Self {
                channels,
                on: [true; 2],
                v01: [StereoSvf::new(SvfCoefficients::THROUGH); 2],
                targets: [SvfCoefficients::THROUGH; 2],
                alone: filters,
                grouped: vec![filters; builds],
            }
        }

        /// Changes the same thing in all sets.
        fn edit(&mut self, place: usize, edit: impl Fn(&mut Filter)) {
            edit(&mut self.alone[place]);
            self.grouped.iter_mut().for_each(|x| edit(&mut x[place]));
        }

        /// What may happen to a voice between two quanta.
        fn disturb(&mut self, rng: &mut Rng) {
            for place in 0..2 {
                let to = setting(rng, place);
                match rng.next_u32() % 12 {
                    0..4 => {
                        self.targets[place].g = to.g;
                        self.edit(place, |filter| filter.sweep(to.g));
                    }
                    4 | 5 => {
                        self.targets[place] = to;
                        self.edit(place, |filter| filter.glide(to));
                    }
                    6 => {
                        let through = self.targets[place].through();
                        self.targets[place] = through;
                        self.edit(place, |filter| filter.glide(through));
                    }
                    7 => {
                        self.targets[place] = to;
                        self.v01[place] = StereoSvf::new(to);
                        self.edit(place, |filter| filter.reset(to));
                    }
                    _ => {}
                }
                if one_in(rng, 10) {
                    self.on[place] = !self.on[place];
                }
            }
        }

        fn as_in_v01(&mut self, audio: &mut Stereo) {
            let ([low, high], [a, b]) = (self.v01.each_mut(), self.targets);
            match self.on {
                [true, true] => StereoSvf::chain([(low, a), (high, b)], audio),
                [true, false] => StereoSvf::chain([(low, a)], audio),
                [false, true] => StereoSvf::chain([(high, b)], audio),
                [false, false] => {}
            }
        }
    }

    fn filters(pair: &mut [Filter; 2], on: [bool; 2]) -> Filters<'_> {
        let [low, high] = pair;
        [on[0].then_some(low), on[1].then_some(high)]
    }

    fn bits(audio: &Block) -> [u32; QUANTUM] {
        audio.map(f32::to_bits)
    }

    /// Runs the voices side by side in the given order, next to noise in the lanes nobody needs.
    fn group(
        kernels: &Kernels,
        build: usize,
        order: &[usize],
        voices: &mut [Voice],
        audio: &mut [Stereo],
        rng: &mut Rng,
    ) {
        let mut group = Group::default();
        let mut blocks: [Block; LANES] = core::array::from_fn(|_| block(rng));
        let others = blocks;
        for index in order {
            let voice = &mut voices[*index];
            let on = voice.on;
            for (channel, input) in audio[*index].iter().enumerate().take(voice.channels) {
                let lane = group.enter(channel, &filters(&mut voice.grouped[build], on));
                blocks[lane] = *input;
            }
        }
        group.filters(kernels, &mut blocks.each_mut());
        let mut lane = 0;
        for index in order {
            let voice = &mut voices[*index];
            let mut filters = filters(&mut voice.grouped[build], voice.on);
            for (channel, output) in audio[*index].iter_mut().enumerate().take(voice.channels) {
                group.leave(lane, channel, &mut filters);
                *output = blocks[lane];
                lane += 1;
            }
            settle(&mut filters);
        }
        for idle in lane..LANES {
            assert_eq!(bits(&blocks[idle]), bits(&others[idle]), "idle lane {idle}");
            for slot in [idle, LANES + idle] {
                let states = group.filters.states[slot].map(f32::to_bits);
                assert_eq!(states, [0; 2], "memory of idle lane {idle}");
            }
        }
    }

    /// Gate N9.1. Voices with one or two channels change filters, cutoffs and lanes all the time.
    #[test]
    fn a_voice_has_the_same_bits_alone_and_in_every_lane() {
        let _fp = FpGuard::enter();
        let builds = builds();
        println!("{builds:?}");
        let mut quanta = 0;
        for seed in 1..=240 {
            let mut rng = Rng::new(seed);
            let lanes = 1 + seed as usize % LANES;
            let (mut voices, mut width) = (Vec::new(), 0);
            while width < lanes {
                let channels = if one_in(&mut rng, 3) { 2 } else { 1 }.min(lanes - width);
                voices.push(Voice::new(channels, builds.len()));
                width += channels;
            }
            for quantum in 0..60 {
                voices.iter_mut().for_each(|voice| voice.disturb(&mut rng));
                let input: Vec<Stereo> = voices
                    .iter()
                    .map(|voice| match voice.channels {
                        1 => [block(&mut rng), [0.0; QUANTUM]],
                        _ => [block(&mut rng), block(&mut rng)],
                    })
                    .collect();
                let mut alone = input.clone();
                for (voice, audio) in voices.iter_mut().zip(&mut alone) {
                    let mut old = *audio;
                    voice.as_in_v01(&mut old);
                    let filters = filters(&mut voice.alone, voice.on);
                    match (voice.channels, &mut *audio) {
                        (1, [mono, _]) => super::alone(filters, core::array::from_mut(mono)),
                        (_, stereo) => super::alone(filters, stereo),
                    }
                    // Half the memory turns to zero a little earlier, and v0.1 has other signs of zero.
                    let pairs = old.iter().zip(&*audio).take(voice.channels);
                    for (x, y) in pairs.flat_map(|(old, new)| old.iter().zip(new)) {
                        let same = (x - y).abs() < 1e-35;
                        assert!(same, "seed {seed}, quantum {quantum}: {x:e}, now {y:e}");
                    }
                }
                let mut order: Vec<usize> = (0..voices.len()).collect();
                for index in 1..order.len() {
                    order.swap(index, rng.next_u32() as usize % (index + 1));
                }
                for (build, kernels) in builds.iter().enumerate() {
                    let mut audio = input.clone();
                    group(kernels, build, &order, &mut voices, &mut audio, &mut rng);
                    for (index, (x, y)) in alone.iter().zip(&audio).enumerate() {
                        let place = (seed, quantum, index, kernels.simd());
                        assert_eq!(x.map(|x| bits(&x)), y.map(|y| bits(&y)), "{place:?}");
                    }
                }
                quanta += voices.len();
            }
        }
        println!("{quanta} quanta");
    }

    #[test]
    fn tails_fade_to_nothing_without_denormals() {
        let _fp = FpGuard::enter();
        let mut rng = Rng::new(7);
        let low = SvfCoefficients::new(SvfKind::LowPass, 900.0, 0.0, 0.707, 48_000.0);
        let high = SvfCoefficients::new(SvfKind::HighPass, 25.0, 0.0, 0.707, 48_000.0);
        let mut voices: Vec<Voice> = (0..5).map(|_| Voice::new(1, 1)).collect();
        for voice in &mut voices {
            voice.edit(0, |filter| filter.reset(low));
            voice.edit(1, |filter| filter.reset(high));
        }
        let order: Vec<usize> = (0..voices.len()).collect();
        let kernels = Kernels::of(Simd::Portable);
        let mut last = 0;
        for quantum in 0..2_000 {
            let mut audio = vec![SILENCE; voices.len()];
            if quantum < 2 {
                audio
                    .iter_mut()
                    .for_each(|audio| audio[0] = block(&mut rng));
                audio[0][0] = core::array::from_fn(|_| rng.bipolar());
            }
            group(
                &kernels,
                0,
                &order,
                &mut voices,
                &mut audio,
                &mut Rng::new(3),
            );
            let samples = audio.iter().flat_map(|audio| audio[0]);
            let states = voices.iter().flat_map(|voice| voice.grouped[0]);
            let states = states.flat_map(|filter| filter.states.into_iter().flatten());
            for x in samples.chain(states) {
                assert!(!x.is_subnormal(), "{x:e} in quantum {quantum}");
                // The memory may stop at a tiny number whose next step would be a denormal.
                if x.abs() > 1e-30 {
                    last = quantum;
                }
            }
        }
        assert!((100..1_000).contains(&last), "silent after {last} quanta");
    }

    #[test]
    fn a_shelf_works_in_each_lane_and_rests_unless_it_is_on() {
        let _fp = FpGuard::enter();
        let mut rng = Rng::new(11);
        let input: [Block; LANES] =
            core::array::from_fn(|_| core::array::from_fn(|_| rng.bipolar()));
        let mut lanes = || core::array::from_fn(|_| unit(&mut rng));
        let (a, gain, rest): (Lane, Lane, Lane) = (lanes(), lanes(), lanes());
        let mut group = Group::default();
        let mut planar = input;
        group.filters.shelf = Shelf {
            state: Lane8::default(),
            a: Lane8(a),
            gain: Lane8(gain),
            rest: Lane8(rest),
            on: true,
        };
        group.filters(&Kernels::of(Simd::Portable), &mut planar.each_mut());
        for (lane, (input, output)) in input.iter().zip(&planar).enumerate() {
            let mut state = 0f32;
            for (x, y) in input.iter().zip(output) {
                let v = (x - state) * a[lane];
                let low = v + state;
                state = low + v;
                let expected = gain[lane] * (low + rest[lane] * (x - low));
                assert_eq!(expected.to_bits(), y.to_bits(), "lane {lane}");
            }
        }
        group.clear();
        let mut planar = input;
        group.filters(&Kernels::of(Simd::Portable), &mut planar.each_mut());
        assert_eq!(planar, input);
    }
}
