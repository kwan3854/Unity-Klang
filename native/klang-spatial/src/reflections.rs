use core::hint::black_box;
float_math!();

use crate::{
    EarlyReflection, KlangAcousticProbeData, OPEN_LPF_HZ, RoomPreset, RoomSettings,
    dsp::*,
    soundfield::{Gains, RAMP, Samples, WIDE, encode, encode_second},
    speaker_gains,
};

/// Longest way of a reflection behind the direct sound, in seconds.
pub const MAX_TAP_S: f32 = 0.120;
/// Input below this is silence.
const SILENCE: f32 = 1e-7;

/// Where reflections go in a soundfield: channels 0 to 3 and no further, since what a wall sends
/// back is not that sharp.
#[derive(Debug)]
pub struct Spread<'a> {
    /// Accumulators by ACN, four or nine.
    pub channels: &'a mut [Samples],
    /// Loudness of the reflections at the start and at the end of the block, 0 or more.
    pub gain: [f32; 2],
    /// The sound itself comes along with these gains at both ends, as by [`encode`]. Together they
    /// take less time, because much of it goes into loading and storing the sums.
    pub direct: Option<[Gains; 2]>,
}

/// The ears get a pan, a soundfield gets the direction.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Tap {
    /// In frames.
    delay: f32,
    ears: [f32; 2],
    /// Gains of the channels 1 to 3.
    field: [f32; 3],
}

impl Tap {
    fn is_silent(&self) -> bool {
        self.ears == [0.; 2]
    }

    /// Gains of the channels 0 to 3. The pan keeps the power, so it still knows how loud the tap is.
    fn channels(&self) -> [f32; 4] {
        let [l, r] = self.ears;
        let [y, z, x] = self.field;
        [(l * l + r * r).sqrt().copysign(l + r), y, z, x]
    }
}

type Matrix = [Tap; 6];

/// What the line held at the taps.
fn read(line: &Line, taps: &Matrix, count: usize) -> Planar {
    let mut wet = [[0f32; BLOCK]; 2];
    for tap in taps {
        if tap.is_silent() {
            continue;
        }
        let past = line.read(tap.delay as usize, count);
        let frac = tap.delay.fract();
        let pairs = past.iter().zip(past.iter().skip(1));
        let [left, right] = &mut wet;
        for ((l, r), (old, new)) in left.iter_mut().zip(right).zip(pairs) {
            let x = new + frac * (old - new);
            *l += x * tap.ears[0];
            *r += x * tap.ears[1];
        }
    }
    wet
}

/// Adds [`read`] for a soundfield with a gain that runs from `from` to `to`. It takes the nearest
/// sample: taps do not glide, and reading between samples would only cost treble.
///
/// `near` is one more sound with its gains, for a gain that stays.
#[inline]
fn read_field(
    line: &Line,
    taps: &Matrix,
    [from, to]: [f32; 2],
    near: Option<(&Samples, &Gains)>,
    field: &mut [Samples],
) {
    let most = from.max(to);
    if most <= 0. {
        return;
    }
    let mut heard = [(&[0f32; BLOCK], [0f32; 4]); 7];
    let mut count = 0;
    let mut touched = 0;
    for (tap, heard) in taps.iter().filter(|tap| !tap.is_silent()).zip(&mut heard) {
        let past = line.read((tap.delay + 0.5) as usize, BLOCK);
        if let Some(past) = past.last_chunk::<BLOCK>() {
            *heard = (past, tap.channels().map(|x| x * most));
            count += 1;
            let [first, .., last] = past;
            touched |= first.to_bits() | last.to_bits();
        }
    }
    // The line is long, and what is that old is no longer in the nearest cache. It comes while the
    // channels that no reflection has are worked on.
    black_box(touched);
    if let Some((x, gains)) = near {
        encode_second(x, gains, gains, field);
        if let (Some(heard), Some(gains)) = (heard.get_mut(count), gains.first_chunk()) {
            *heard = (x, *gains);
            count += 1;
        }
    }
    let heard = heard.get(..count).unwrap_or(&heard);
    let Some(out) = field.first_chunk_mut::<4>() else {
        return;
    };
    let still = from == to;
    let (start, step) = (from / most, (to - from) / most);
    let [a, b, c, d] = out
        .each_mut()
        .map(|out| out.as_chunks_mut::<WIDE>().0.iter_mut());
    let ramps = RAMP.as_chunks::<WIDE>().0;
    for (index, ((((a, b), c), d), ramp)) in a.zip(b).zip(c).zip(d).zip(ramps).enumerate() {
        let mut sums = if still {
            [*a, *b, *c, *d]
        } else {
            [[0f32; WIDE]; 4]
        };
        for (past, gains) in heard {
            let Some(x) = past.as_chunks::<WIDE>().0.get(index) else {
                continue;
            };
            for (sum, gain) in sums.iter_mut().zip(gains) {
                for (y, x) in sum.iter_mut().zip(x) {
                    *y = fused(*gain, *x, *y);
                }
            }
        }
        if !still {
            for (sum, old) in sums.iter_mut().zip([&*a, &*b, &*c, &*d]) {
                for ((y, old), t) in sum.iter_mut().zip(old).zip(ramp) {
                    *y = fused(fused(step, *t, start), *y, *old);
                }
            }
        }
        [*a, *b, *c, *d] = sums;
    }
}

/// Adds up to two versions of the same block, on the way from one to the other, with a gain that
/// changes in a straight line.
fn cross(
    wet: &mut Planar,
    now: &Planar,
    next: Option<&Planar>,
    [start, step]: [f32; 2],
    [early, early_step]: [f32; 2],
) {
    if let Some(next) = next {
        for ((wet, now), next) in wet.iter_mut().zip(now).zip(next) {
            for (i, ((y, a), b)) in wet.iter_mut().zip(now).zip(next).enumerate() {
                let t = i as f32;
                *y += (a + (b - a) * (start + step * t)) * (early + early_step * t);
            }
        }
    } else {
        for (wet, now) in wet.iter_mut().zip(now) {
            for (i, (y, x)) in wet.iter_mut().zip(now).enumerate() {
                *y += x * (early + early_step * i as f32);
            }
        }
    }
}

/// Six early image paths in parallel with the direct sound. One mono history
/// per emitter, with two read matrices during a 25 ms transition. Coalescing
/// updates keeps both work and memory bounded during a fast probe scan.
#[derive(Debug)]
pub struct EarlyReflectionEngine {
    fs: f32,
    line: Line,
    current: Matrix,
    next: Matrix,
    latest: Matrix,
    fade: u32,
    duration: u32,
    room: RoomSettings,
    /// Early gain and late send on their way to those of the room.
    gain: [f32; 2],
    /// Samples since the last sound went in, up to the length of the line.
    quiet: u32,
    longest: u32,
    started: bool,
}

impl EarlyReflectionEngine {
    pub fn new(sample_rate: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        let room = RoomPreset::OutdoorYard.settings();
        let longest = (MAX_TAP_S * fs).ceil() as usize + 1;
        Some(Self {
            fs,
            line: Line::new(longest),
            current: Default::default(),
            next: Default::default(),
            latest: Default::default(),
            fade: 0,
            // Whole blocks, so that a transition ends with one.
            duration: ((0.025 * fs) as u32).next_multiple_of(BLOCK as u32),
            room,
            gain: [room.early_gain, room.late_send],
            quiet: longest as u32,
            longest: longest as u32,
            started: false,
        })
    }

    /// Bytes of its delay memory.
    pub fn heap_bytes(&self) -> usize {
        self.line.heap_bytes()
    }

    /// Forgets what it heard. The next taps apply immediately.
    pub fn reset(&mut self) {
        if self.quiet < self.longest {
            self.line.clear();
            self.quiet = self.longest;
        }
        self.current = Default::default();
        self.next = Default::default();
        self.latest = Default::default();
        self.fade = 0;
        self.gain = [self.room.early_gain, self.room.late_send];
        self.started = false;
    }

    /// Reflections of past sounds are still to be heard.
    pub fn is_ringing(&self) -> bool {
        let reach = |taps: &Matrix| {
            let audible = taps.iter().filter(|tap| !tap.is_silent());
            audible.map(|tap| tap.delay as usize + 2).max().unwrap_or(0)
        };
        let reach = [&self.current, &self.next, &self.latest].map(reach);
        (self.quiet as usize) < reach.into_iter().fold(0, usize::max)
            && (self.gain[0] != 0. || self.room.early_gain != 0.)
    }

    /// Use ProbeInput::estimate to compute image delays and gains from wall
    /// distances and absorption. Explicit portal blends override late settings.
    /// With no zone, an open probe retains its valid taps and yard ambience.
    pub fn set_probe(
        &mut self,
        probe: KlangAcousticProbeData,
        zone: Option<RoomSettings>,
    ) -> Option<()> {
        if !(0.0..=512_000.).contains(&probe.volume_m3)
            || !(0.2..=12.).contains(&probe.rt60_s)
            || !(0.0..=1.0).contains(&probe.occlusion)
            || !(180.0..=OPEN_LPF_HZ).contains(&probe.transmission_lpf_hz)
            || probe.distance_m.iter().any(|d| !(0.0..=40.).contains(d))
            || probe.absorption_1k.iter().any(|a| !(0.0..=1.0).contains(a))
            || probe.taps.iter().any(|t| {
                *t != Default::default()
                    && (!(0.001..=MAX_TAP_S).contains(&t.delay_s)
                        || !(0.0..=1.).contains(&t.gain)
                        || !(-1.0..=1.0).contains(&t.pan))
            })
        {
            return None;
        }
        let room = match zone {
            Some(settings) => settings.doorway(settings, -1.)?,
            None if probe.volume_m3 == 0. => RoomPreset::OutdoorYard.settings(),
            None => RoomSettings {
                rt60_s: probe.rt60_s,
                ..RoomPreset::TimberLivingRoom.settings()
            },
        };
        self.room = room;
        self.set_taps(probe.taps, room.early_gain);
        Some(())
    }

    /// Taps of any origin and their common gain. Values that make no sense are brought into range,
    /// and a tap that comes too late is silent.
    pub fn set_taps(&mut self, taps: [EarlyReflection; 6], early_gain: f32) {
        self.set_images(taps, early_gain, &[[0.; 3]; 6], 0.);
    }

    /// [`Self::set_taps`] beside a soundfield. `images` are unit vectors in the axes of the world,
    /// from the listener to where each tap comes from; `later` frames are how long the direct sound
    /// waits for the decoder. A line that is full makes a late tap wait less.
    pub fn set_images(
        &mut self,
        taps: [EarlyReflection; 6],
        early_gain: f32,
        images: &[[f32; 3]; 6],
        later: f32,
    ) {
        let mut matrix = Matrix::default();
        for ((tap, t), [right, up, forward]) in matrix.iter_mut().zip(taps).zip(images) {
            if !(0.0..=MAX_TAP_S).contains(&t.delay_s) || t.gain == 0. {
                continue;
            }
            let delay = t.delay_s * self.fs;
            tap.delay = delay.max((delay + later).min(MAX_TAP_S * self.fs));
            let gain = clean(t.gain).clamp(-4., 4.);
            tap.ears = speaker_gains(t.pan, 1.)
                .unwrap_or_default()
                .map(|v| v * gain);
            tap.field = [-right, *up, *forward].map(|v| v * gain);
        }
        self.room.early_gain = clean(early_gain).clamp(0., 4.);
        self.latest = matrix;
        if !self.started {
            self.current = matrix;
            self.gain = [self.room.early_gain, self.room.late_send];
        } else if self.fade == 0 {
            self.transition();
        }
    }

    pub fn room(&self) -> RoomSettings {
        self.room
    }

    fn transition(&mut self) {
        if self.current != self.latest {
            self.next = self.latest;
            self.fade = self.duration;
        }
    }

    /// Add reflections to an existing stereo mix. Optionally add the mono
    /// late send to a shared bus for one subsequent LateReverb pass.
    pub fn process(
        &mut self,
        mono: &[f32],
        stereo: &mut [[f32; 2]],
        mut send: Option<&mut [f32]>,
    ) -> Option<()> {
        if mono.len() != stereo.len() || send.as_ref().is_some_and(|s| s.len() != mono.len()) {
            return None;
        }
        let mut done = 0;
        while done < mono.len() {
            // A transition ends with a block.
            let most = match self.fade as usize {
                0 => BLOCK,
                left => left.min(BLOCK),
            };
            let part = done..mono.len().min(done + most);
            let mono = &mono[part.clone()];
            let mut wet = [[0.; BLOCK]; 2];
            let [_, late] = self.block(mono, Some(&mut wet), None);
            let [left, right] = &wet;
            for ((out, l), r) in stereo[part.clone()].iter_mut().zip(left).zip(right) {
                *out = [clean(clean(out[0]) + l), clean(clean(out[1]) + r)];
            }
            if let Some(send) = &mut send {
                for (i, (bus, x)) in send[part.clone()].iter_mut().zip(mono).enumerate() {
                    *bus = clean(clean(*bus) + input(*x) * (late[0] + late[1] * i as f32));
                }
            }
            done = part.end;
        }
        Some(())
    }

    /// The reflections alone, for a whole block.
    pub fn process_block(&mut self, mono: &[f32; BLOCK], out: &mut Planar) {
        *out = [[0.; BLOCK]; 2];
        self.block(mono, Some(out), None);
    }

    /// Adds the reflections to `ears` and to `field`, or takes in the sound for later if there is
    /// neither.
    pub fn process_images(
        &mut self,
        mono: &[f32; BLOCK],
        ears: Option<&mut Planar>,
        field: Option<Spread<'_>>,
    ) {
        self.block(mono, ears, field);
    }

    /// Adds the reflections to `ears` and `field`, the latter for whole blocks only. Returns the
    /// early gain and the late send at the first sample and their change per sample.
    fn block(
        &mut self,
        mono: &[f32],
        ears: Option<&mut Planar>,
        field: Option<Spread<'_>>,
    ) -> [[f32; 2]; 2] {
        self.started |= !mono.is_empty();
        let count = mono.len();
        // Without the sign, the bits of numbers have the same order as the numbers. Those of
        // anything that is not finite come after all others.
        let top = mono
            .iter()
            .fold(0u32, |top, x| top.max(x.to_bits() & 0x7fff_ffff));
        let loud = top > SILENCE.to_bits();
        self.quiet = if loud {
            0
        } else {
            (self.quiet + count as u32).min(self.longest)
        };
        if top <= 16f32.to_bits() {
            self.line.push(mono);
        } else {
            let mut x = [0f32; BLOCK];
            for (x, sample) in x.iter_mut().zip(mono) {
                *x = input(*sample);
            }
            self.line.push(x.get(..count).unwrap_or(&x));
        }

        // 100 ms to the settings of the room.
        let targets = [self.room.early_gain, self.room.late_send];
        let mut slopes = self.gain.map(|gain| [gain, 0.]);
        if self.gain != targets {
            let hold = (-(count as f32) / (0.1 * self.fs)).exp();
            for ((slope, gain), target) in slopes.iter_mut().zip(&mut self.gain).zip(targets) {
                let from = *gain;
                let to = target + (from - target) * hold;
                *gain = if (to - target).abs() < 1e-5 {
                    target
                } else {
                    to
                };
                let step = (*gain - from) / count.max(1) as f32;
                *slope = [from + step, step];
            }
        }

        if loud || self.is_ringing() {
            let [early, _] = slopes;
            // While both matrices are heard, their weights add up to one.
            let step = 1. / self.duration.max(1) as f32;
            let start = 1. - self.fade.saturating_sub(1) as f32 * step;
            let fades = self.fade > 0;
            if let Some(ears) = ears {
                let now = read(&self.line, &self.current, count);
                let next = fades.then(|| read(&self.line, &self.next, count));
                cross(ears, &now, next.as_ref(), [start, step], early);
            }
            if let Some(field) = field {
                let [first, rise] = early;
                let from = (first - rise) * field.gain[0];
                let to = (first + rise * (count.max(1) - 1) as f32) * field.gain[1];
                let x = mono.first_chunk::<BLOCK>();
                // What stays as it is has nothing but gains, just like a reflection.
                let still = !fades && from == to && from > 0.;
                let mut near = None;
                match (field.direct, x) {
                    (Some([first, last]), Some(x)) if still && first == last => {
                        near = Some((x, first));
                    }
                    (Some([first, last]), Some(x)) => encode(x, &first, &last, field.channels),
                    _ => {}
                }
                // How much of the next matrix is heard at both ends.
                let share = if fades {
                    [start - step, start + step * (count as f32 - 1.)]
                } else {
                    [0.; 2]
                };
                let gain = |[first, last]: [f32; 2]| [first * from, last * to];
                let now = gain(share.map(|share| 1. - share));
                let near = near.as_ref().map(|(x, gains)| (*x, gains));
                read_field(&self.line, &self.current, now, near, field.channels);
                if fades {
                    read_field(&self.line, &self.next, gain(share), None, field.channels);
                }
            }
        } else if let Some(Spread {
            channels,
            direct: Some([first, last]),
            ..
        }) = field
            && let Some(x) = mono.first_chunk()
        {
            encode(x, &first, &last, channels);
        }
        if self.fade > 0 {
            self.fade = self.fade.saturating_sub(count as u32);
            if self.fade == 0 {
                self.current = self.next;
                self.transition();
            }
        }
        slopes
    }
}

/// Optional shared FDN-8 for hosts without a late bus. The orthogonal
/// Householder feedback matrix costs one sum and one subtraction per line.
#[derive(Debug)]
pub struct LateReverb {
    fs: f32,
    pre: History,
    predelay: usize,
    next: usize,
    latest: usize,
    left: u32,
    fade: u32,
    lines: [History; 8],
    lengths: [usize; 8],
    gain: [f32; 8],
    target: [f32; 8],
    lp: [f32; 8],
    damp: f32,
    target_damp: f32,
    slew: f32,
    started: bool,
}

impl LateReverb {
    pub fn new(sample_rate: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        let lengths = [1429., 1559., 1699., 1867., 2027., 2203., 2381., 2591.]
            .map(|n| (n * fs / 48000.).round() as usize);
        let mut reverb = Self {
            fs,
            pre: History::new((0.2 * fs).ceil() as usize),
            predelay: 0,
            next: 0,
            latest: 0,
            left: 0,
            fade: (0.1 * fs) as u32,
            lines: lengths.map(History::new),
            lengths,
            gain: [0.; 8],
            target: [0.; 8],
            lp: [0.; 8],
            damp: 0.,
            target_damp: 0.,
            slew: 1. - (-1. / (0.1 * fs)).exp(),
            started: false,
        };
        reverb.set_room(RoomPreset::OutdoorYard.settings())?;
        Some(reverb)
    }

    pub fn set_room(&mut self, room: RoomSettings) -> Option<()> {
        room.doorway(room, -1.)?;
        self.target = self
            .lengths
            .map(|n| 0.001_f32.powf(n as f32 / (room.rt60_s * self.fs)));
        self.target_damp = pole(self.fs, room.damping_hz);
        self.latest = (room.predelay_s * self.fs).round() as usize;
        if !self.started {
            self.gain = self.target;
            self.damp = self.target_damp;
            self.predelay = self.latest;
        }
        Some(())
    }

    pub fn process(&mut self, send: &[f32], stereo: &mut [[f32; 2]]) -> Option<()> {
        if send.len() != stereo.len() {
            return None;
        }
        self.started |= !send.is_empty();
        for (&sample, out) in send.iter().zip(stereo) {
            self.pre.push(input(sample));
            let mut x = self.pre.get(self.predelay);
            if self.left == 0 && self.predelay != self.latest {
                self.next = self.latest;
                self.left = self.fade;
            }
            if self.left > 0 {
                self.left -= 1;
                x += (self.pre.get(self.next) - x) * (1. - self.left as f32 / self.fade as f32);
                if self.left == 0 {
                    self.predelay = self.next;
                }
            }
            self.damp += self.slew * (self.target_damp - self.damp);
            let mut y = [0.; 8];
            for (i, v) in y.iter_mut().enumerate() {
                self.gain[i] += self.slew * (self.target[i] - self.gain[i]);
                let delayed = self.lines[i].get(self.lengths[i] - 1);
                *v = low(&mut self.lp[i], delayed, self.damp);
            }
            let twice_mean = 0.25 * y.iter().sum::<f32>();
            for (i, line) in self.lines.iter_mut().enumerate() {
                line.push(0.35355338 * x + self.gain[i] * (y[i] - twice_mean));
            }
            let [a, b, c, d, e, f, g, h] = y;
            out[0] = clean(clean(out[0]) + 0.5 * (a - b + c - d + e - f + g - h));
            out[1] = clean(clean(out[1]) + 0.5 * (a + b - c - d - e - f + g + h));
        }
        flush(&mut self.lp);
        Some(())
    }
}
