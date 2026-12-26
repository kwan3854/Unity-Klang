use crate::{FlowKind, FlowParams, dsp::*};

#[derive(Clone, Copy, Default, Debug)]
struct Bubble {
    filter: Band,
    hz: f32,
    age: u32,
    amplitude: f32,
}

impl Bubble {
    fn tick(&mut self, fs: f32, decay: f32) -> f32 {
        if self.amplitude == 0.0 {
            return 0.0;
        }
        if self.age.is_multiple_of(8) {
            let rise = (self.age as f32 / (0.045 * fs)).min(1.0);
            self.filter.tune(fs, self.hz * (1.0 + 0.3 * rise), 18.0);
        }
        // Normalize the response to a unit impulse so the low, round drops
        // are audible alongside the smaller, high-frequency ones.
        let strike = if self.age == 0 {
            2.86 * fs / self.hz
        } else {
            0.0
        };
        let y = self.filter.tick(strike) * self.amplitude;
        self.age += 1;
        self.amplitude *= decay;
        if self.amplitude < 0.0001 {
            self.amplitude = 0.0;
        }
        y
    }
}

/// Sixteen independent rising resonances. New droplets replace the oldest.
#[derive(Debug)]
pub(crate) struct Drops {
    fs: f32,
    noise: Noise,
    slots: [Bubble; 16],
    decay: f32,
    cursor: usize,
    schedule: [u32; 16],
    left: usize,
    elapsed: u32,
    tail: u32,
}

impl Drops {
    pub fn new(fs: f32, seed: u32) -> Self {
        Self {
            fs,
            noise: Noise(seed.max(1)),
            slots: [Bubble::default(); 16],
            decay: 0.001_f32.powf(1.0 / (0.060 * fs)),
            cursor: 0,
            schedule: [0; 16],
            left: 0,
            elapsed: 0,
            tail: 0,
        }
    }

    pub fn burst(&mut self, count: u8) {
        self.left = usize::from(count.min(16));
        self.elapsed = 0;
        let spacing = self.fs * 0.080 / self.left.max(1) as f32;
        for (i, t) in self.schedule[..self.left].iter_mut().rev().enumerate() {
            *t = (spacing * (i as f32 + 0.5 + 0.49 * self.noise.white())) as u32;
        }
    }

    pub fn emit(&mut self) {
        self.slots[self.cursor] = Bubble {
            hz: 420.0 * (1.5 * (self.noise.white() + 1.0)).exp2(),
            amplitude: 0.7 + 0.3 * self.noise.white(),
            ..Bubble::default()
        };
        self.cursor = (self.cursor + 1) & 15;
        self.tail = (self.fs * 0.081) as u32;
    }

    pub fn tick(&mut self) -> f32 {
        if self.left != 0 {
            if self.elapsed >= self.schedule[self.left - 1] {
                self.left -= 1;
                self.emit();
            }
            self.elapsed += 1;
        }
        if self.tail == 0 {
            return 0.0;
        }
        self.tail -= 1;
        let mut y = 0.0;
        for b in &mut self.slots {
            y += b.tick(self.fs, self.decay);
        }
        0.25 * y
    }
}

/// Water, wind and air jets. A positive splash is an event, consumed only
/// by set_params. Send zero litres with subsequent continuous updates.
#[derive(Debug)]
pub struct FluidWindSynth {
    fs: f32,
    noise: Noise,
    drops: Drops,
    drive: Ramp<4>,
    phase: f32,
    bands: [(f32, f32, f32); 7],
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
        Some(Self {
            fs,
            noise: Noise(seed.max(1)),
            drops: Drops::new(fs, seed ^ 0x7132_9631),
            drive: Ramp::new([0.0, 0.0, 0.55, 370.0]),
            phase: 0.0,
            bands: [24., 32., 96., 288., 864., 2592., 7776.].map(|f| {
                let a = pole(fs, f);
                (0.0, a, ((1.0 + a) / (1.0 - a)).sqrt())
            }),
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

    pub fn set_params(&mut self, params: FlowParams) -> Option<()> {
        let d = params.drive()?;
        self.drive.set(
            [d.bubbles_hz, d.turbulence_gain, d.pink_mix, d.band_hz],
            (self.fs * 0.01) as u32,
        );
        if d.burst_count > 0 {
            self.drops.burst(d.burst_count);
            self.splash = (params.splash_litres / 8.0).min(1.0).sqrt();
        }
        self.water = params.kind == FlowKind::Water;
        if !self.water {
            self.drops.burst(0);
            self.phase = 0.0;
        }
        Some(())
    }

    pub fn render(&mut self, out: &mut [f32]) {
        for sample in out {
            let [rate, gain, pink_mix, hz] = self.drive.next();
            if self.control == 0 {
                self.turbulence.tune(self.fs, hz, 0.8);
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
            let mut colors = self
                .bands
                .iter_mut()
                .map(|(state, a, scale)| low(state, noise, *a) * *scale);
            let brown = colors.next().unwrap_or_default();
            let pink = colors.sum::<f32>() / 6.0;
            let wind = self.turbulence.tick(brown + pink_mix * (pink - brown));
            let foam = self.spray.tick(noise) * low(&mut self.foam, self.splash, self.attack);
            self.splash = clean(self.splash * self.decay);
            let x = wind * gain + self.drops.tick() + 0.37 * foam;
            *sample = bounded(x - low(&mut self.dc, x, self.dc_pole));
        }
    }
}
