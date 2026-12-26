use crate::{KlangAcousticProbeData, OPEN_LPF_HZ, RoomPreset, RoomSettings, dsp::*, speaker_gains};

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Tap {
    delay: usize,
    frac: f32,
    gains: [f32; 2],
}

type Matrix = [Tap; 6];

#[inline]
fn read(history: &History, taps: &Matrix) -> [f32; 2] {
    let mut l = 0.;
    let mut r = 0.;
    for tap in taps {
        let x = history.get(tap.delay);
        let x = x + tap.frac * (history.get(tap.delay + 1) - x);
        l += x * tap.gains[0];
        r += x * tap.gains[1];
    }
    [l, r]
}

/// Six early image paths in parallel with the direct sound. One mono history
/// per emitter, with two read matrices during a 25 ms transition. Coalescing
/// updates keeps both work and memory bounded during a fast probe scan.
#[derive(Debug)]
pub struct EarlyReflectionEngine {
    fs: f32,
    history: History,
    current: Matrix,
    next: Matrix,
    latest: Matrix,
    fade: u32,
    duration: u32,
    room: RoomSettings,
    gain: [f32; 2],
    slew: f32,
    started: bool,
}

impl EarlyReflectionEngine {
    pub fn new(sample_rate: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        let room = RoomPreset::OutdoorYard.settings();
        Some(Self {
            fs,
            history: History::new((0.120 * fs).ceil() as usize),
            current: Default::default(),
            next: Default::default(),
            latest: Default::default(),
            fade: 0,
            duration: (0.025 * fs) as u32,
            room,
            gain: [room.early_gain, room.late_send],
            slew: 1. - (-1. / (0.1 * fs)).exp(),
            started: false,
        })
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
        {
            return None;
        }
        let mut taps = Matrix::default();
        for (tap, t) in taps.iter_mut().zip(probe.taps) {
            if t == Default::default() {
                continue;
            }
            if !(0.001..=0.120).contains(&t.delay_s)
                || !(0.0..=1.).contains(&t.gain)
                || !(-1.0..=1.0).contains(&t.pan)
            {
                return None;
            }
            let d = t.delay_s * self.fs;
            tap.delay = d as usize;
            tap.frac = d.fract();
            tap.gains = speaker_gains(t.pan, 1.)?.map(|v| v * t.gain);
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
        self.latest = taps;
        if !self.started {
            self.current = taps;
            self.gain = [room.early_gain, room.late_send];
        } else if self.fade == 0 {
            self.transition();
        }
        Some(())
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
        self.started |= !mono.is_empty();
        for (i, (&sample, out)) in mono.iter().zip(stereo).enumerate() {
            let x = input(sample);
            self.history.push(x);
            let [mut l, mut r] = read(&self.history, &self.current);
            if self.fade > 0 {
                let [a, b] = read(&self.history, &self.next);
                self.fade -= 1;
                let w = 1. - self.fade as f32 / self.duration as f32;
                l += w * (a - l);
                r += w * (b - r);
                if self.fade == 0 {
                    self.current = self.next;
                    self.transition();
                }
            }
            self.gain[0] = clean(self.gain[0] + self.slew * (self.room.early_gain - self.gain[0]));
            self.gain[1] = clean(self.gain[1] + self.slew * (self.room.late_send - self.gain[1]));
            out[0] = clean(clean(out[0]) + l * self.gain[0]);
            out[1] = clean(clean(out[1]) + r * self.gain[0]);
            if let Some(bus) = &mut send {
                bus[i] = clean(clean(bus[i]) + x * self.gain[1]);
            }
        }
        Some(())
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
        Some(())
    }
}
