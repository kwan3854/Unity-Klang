use crate::{FlowDrive, FlowKind, FlowParams, dsp::*};
float_math!();

const DROPS: usize = 16;
/// Samples between two looks at the rising pitch of the bubbles.
const RISE: u32 = 16;
const DROP_Q: f32 = 18.0;

/// Sixteen independent rising resonances. New droplets replace the oldest. One field per array, so
/// that all of them ring in a few vector instructions.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Drops {
    fs: f32,
    noise: Noise,
    pitch: f32,
    hz: [f32; DROPS],
    age: [u32; DROPS],
    amplitude: [f32; DROPS],
    /// Impulse waiting to enter the filter.
    strike: [f32; DROPS],
    s1: [f32; DROPS],
    s2: [f32; DROPS],
    g: [f32; DROPS],
    a: [f32; DROPS],
    decay: f32,
    cursor: usize,
    clock: u32,
    schedule: [u32; DROPS],
    left: usize,
    elapsed: u32,
    tail: u32,
}

impl Drops {
    pub fn new(fs: f32, seed: u32) -> Self {
        Self {
            fs,
            noise: Noise(seed.max(1)),
            pitch: 1.0,
            hz: [0.0; DROPS],
            age: [0; DROPS],
            amplitude: [0.0; DROPS],
            strike: [0.0; DROPS],
            s1: [0.0; DROPS],
            s2: [0.0; DROPS],
            g: [0.0; DROPS],
            a: [0.0; DROPS],
            decay: 0.001_f32.powf(1.0 / (0.060 * fs)),
            cursor: 0,
            clock: 0,
            schedule: [0; DROPS],
            left: 0,
            elapsed: 0,
            tail: 0,
        }
    }

    /// Silence, with another sequence of droplets to come.
    pub fn restart(&mut self, seed: u32) {
        *self = Self {
            pitch: self.pitch,
            ..Self::new(self.fs, seed)
        };
    }

    pub fn set_pitch(&mut self, ratio: f32) {
        self.pitch = ratio;
    }

    pub fn burst(&mut self, count: u8) {
        self.left = usize::from(count).min(DROPS);
        self.elapsed = 0;
        let spacing = self.fs * 0.080 / self.left.max(1) as f32;
        let starts = self.schedule.iter_mut().take(self.left).rev();
        for (i, t) in starts.enumerate() {
            *t = (spacing * (i as f32 + 0.5 + 0.49 * self.noise.white())) as u32;
        }
    }

    /// Lets time pass. What was ringing is over, and later droplets of a burst still come.
    pub fn skip(&mut self, frames: u32) {
        self.elapsed = self.elapsed.saturating_add(frames);
        while let Some(start) = self.next_start()
            && start < self.elapsed
        {
            self.left -= 1;
        }
        self.amplitude = [0.0; DROPS];
        self.tail = 0;
    }

    fn next_start(&self) -> Option<u32> {
        self.schedule.get(self.left.checked_sub(1)?).copied()
    }

    pub fn emit(&mut self) {
        let slot = self.cursor % DROPS;
        let hz = 420.0 * (1.5 * (self.noise.white() + 1.0)).exp2();
        self.hz[slot] = hz;
        self.amplitude[slot] = 0.7 + 0.3 * self.noise.white();
        self.age[slot] = 0;
        // Normalize the response to a unit impulse so the low, round drops
        // are audible alongside the smaller, high-frequency ones.
        self.strike[slot] = 2.86 * self.fs / hz;
        (self.s1[slot], self.s2[slot]) = (0.0, 0.0);
        self.tune(slot);
        self.cursor = (slot + 1) % DROPS;
        self.tail = (self.fs * 0.081) as u32;
    }

    fn tune(&mut self, slot: usize) {
        let slot = slot % DROPS;
        let rise = (self.age[slot] as f32 / (0.045 * self.fs)).min(1.0);
        let hz = self.hz[slot] * self.pitch * (1.0 + 0.3 * rise);
        let g = (core::f32::consts::PI * (hz / self.fs).min(0.45)).tan();
        self.g[slot] = g;
        self.a[slot] = 1.0 / (1.0 + g * (g + 1.0 / DROP_Q));
    }

    /// Follows the rise of the pitch, and forgets what nobody can hear.
    fn control(&mut self) {
        for slot in 0..DROPS {
            if self.amplitude[slot] == 0.0 {
                continue;
            }
            self.age[slot] += RISE;
            if self.amplitude[slot] < 0.0001 {
                self.amplitude[slot] = 0.0;
                continue;
            }
            self.s1[slot] = clean(self.s1[slot]);
            self.s2[slot] = clean(self.s2[slot]);
            self.tune(slot);
        }
    }

    #[inline]
    pub fn tick(&mut self) -> f32 {
        if self.left != 0 {
            if self.next_start().is_none_or(|start| self.elapsed >= start) {
                self.left -= 1;
                self.emit();
            }
            self.elapsed += 1;
        }
        if self.tail == 0 {
            return 0.0;
        }
        self.tail -= 1;
        self.clock = (self.clock + 1) % RISE;
        if self.clock == 0 {
            self.control();
        }
        let mut y = [0f32; DROPS];
        for i in 0..DROPS {
            let bp = (self.s1[i] + self.g[i] * (self.strike[i] - self.s2[i])) * self.a[i];
            self.strike[i] = 0.0;
            self.s1[i] = 2.0 * bp - self.s1[i];
            self.s2[i] += 2.0 * self.g[i] * bp;
            y[i] = bp * self.amplitude[i];
            self.amplitude[i] *= self.decay;
        }
        let (y, _) = y.as_chunks::<4>();
        let sum = y.iter().fold([0f32; 4], |sum, y| {
            [sum[0] + y[0], sum[1] + y[1], sum[2] + y[2], sum[3] + y[3]]
        });
        0.25 / DROP_Q * ((sum[0] + sum[2]) + (sum[1] + sum[3]))
    }
}

/// Water, wind and air jets. A positive splash is an event, consumed only
/// by set_params. Send zero litres with subsequent continuous updates.
#[derive(Clone, Copy, Debug)]
pub struct FluidWindSynth {
    fs: f32,
    pitch: f32,
    noise: Noise,
    drops: Drops,
    drive: Ramp<4>,
    phase: f32,
    /// Low-passes of the brown and the pink noise: state, pole and level.
    colors: [[f32; 8]; 3],
    turbulence: Band,
    spray: Band,
    splash: f32,
    foam: f32,
    attack: f32,
    water: bool,
    decay: f32,
    control: u8,
    dc: f32,
    dc_pole: f32,
}

impl FluidWindSynth {
    pub fn new(sample_rate: u32, seed: u32) -> Option<Self> {
        let fs = rate(sample_rate)?;
        let mut spray = Band::default();
        spray.tune(fs, 1550.0, 0.7);
        let mut colors = [[0.0; 8]; 3];
        for (i, hz) in [24., 32., 96., 288., 864., 2592., 7776.]
            .into_iter()
            .enumerate()
        {
            let a = pole(fs, hz);
            colors[1][i] = a;
            // Every band has the power of the white noise. The six pink ones share it.
            colors[2][i] = ((1.0 + a) / (1.0 - a)).sqrt() / if i == 0 { 1.0 } else { 6.0 };
        }
        Some(Self {
            fs,
            pitch: 1.0,
            noise: Noise(seed.max(1)),
            drops: Drops::new(fs, seed ^ 0x7132_9631),
            drive: Ramp::new([0.0, 0.0, 0.55, 370.0]),
            phase: 0.0,
            colors,
            turbulence: Band::default(),
            spray,
            splash: 0.0,
            foam: 0.,
            attack: pole(fs, 26.),
            water: true,
            decay: 0.001_f32.powf(1.0 / (0.93 * fs)),
            control: 0,
            dc: 0.0,
            dc_pole: pole(fs, 20.0),
        })
    }

    /// Changes take 10 ms.
    pub fn set_params(&mut self, params: FlowParams) -> Option<()> {
        self.set_drive(params.kind, params.drive()?, params.splash_litres, 0.01);
        Some(())
    }

    /// The same with adjusted control values, and with the seconds a change takes.
    pub fn set_drive(&mut self, kind: FlowKind, d: FlowDrive, splash_litres: f32, glide_s: f32) {
        self.drive.set(
            [d.bubbles_hz, d.turbulence_gain, d.pink_mix, d.band_hz],
            (self.fs * glide_s) as u32,
        );
        if d.burst_count > 0 {
            self.drops.burst(d.burst_count);
            self.splash = (splash_litres / 8.0).clamp(0.0, 1.0).sqrt();
        }
        self.water = kind == FlowKind::Water;
        if !self.water {
            self.drops.burst(0);
            self.phase = 0.0;
        }
    }

    /// Scales every frequency.
    pub fn set_pitch(&mut self, ratio: f32) {
        if self.pitch != ratio {
            self.pitch = ratio;
            self.drops.set_pitch(ratio);
            self.spray.tune(self.fs, 1550.0 * ratio, 0.7);
        }
    }

    /// Lets time pass: a splash goes on, and steady noise is as good as before.
    pub fn skip(&mut self, frames: u64) {
        let frames = u32::try_from(frames).unwrap_or(u32::MAX);
        self.drops.skip(frames);
        self.splash = clean(self.splash * self.decay.powf(frames as f32));
        self.foam = self.splash;
    }

    pub fn render(&mut self, out: &mut [f32]) {
        for sample in out {
            let [rate, gain, pink_mix, hz] = self.drive.next();
            if self.control == 0 {
                self.turbulence.tune(self.fs, hz * self.pitch, 0.8);
                self.turbulence.flush();
                self.spray.flush();
                flush([&mut self.splash, &mut self.foam, &mut self.dc]);
            }
            self.control = (self.control + 1) & 15;
            if self.water {
                self.phase += rate.max(0.0) / self.fs;
            }
            if self.phase >= 1.0 {
                self.drops.emit();
                self.phase -= 1.0;
            }
            let noise = self.noise.white();
            let [states, poles, levels] = &mut self.colors;
            let mut bands = [0f32; 8];
            for i in 0..8 {
                states[i] = noise + poles[i] * (states[i] - noise);
                bands[i] = states[i] * levels[i];
            }
            let brown = bands[0];
            let pink = (bands[1] + bands[5]) + (bands[2] + bands[6]) + (bands[3] + bands[4]);
            let wind = self.turbulence.tick(brown + pink_mix * (pink - brown));
            let foam = self.spray.tick(noise) * low(&mut self.foam, self.splash, self.attack);
            self.splash *= self.decay;
            let x = wind * gain + self.drops.tick() + 0.37 * foam;
            *sample = bounded(x - low(&mut self.dc, x, self.dc_pole));
        }
    }
}
