//! SPEC_02 controls and mono procedural sources. Render calls replace the whole
//! output slice. Construct voices once and reuse them on the audio thread.
#![forbid(unsafe_code)]
#![no_std]

extern crate alloc;
#[cfg(test)]
#[macro_use]
extern crate std;

// Cargo may unify num-traits with a std-enabled host tool. In that case the
// inherent float methods take precedence over the no_std libm extension.
macro_rules! float_math {
    () => {
        #[allow(unused_imports)]
        use num_traits::Float as _;
    };
}

float_math!();
mod dsp;
pub mod fluid;
pub mod friction;
pub mod gibberish;
pub mod modal;

pub use fluid::FluidWindSynth;
pub use friction::ContinuousFrictionSynth;
pub use gibberish::{FormantGibberishSynth, SynthEnvelope};
pub use modal::{ModalPatch, ModalVoice};

use core::f32::consts::{PI, TAU};

pub const MATERIAL_COUNT: usize = 16;
pub const PRESET_MODES: usize = 8;
pub const MAX_MODES: usize = 16;

/// Stable row/column order. Decode untrusted integer IDs before use.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Material {
    WoodSoft = 0,
    WoodHard = 1,
    HollowPlank = 2,
    EnamelPot = 3,
    ThinTin = 4,
    HeavySteel = 5,
    PlasticHard = 6,
    Rubber = 7,
    ClaySkinSlap = 8,
    ClothWool = 9,
    PlasterWall = 10,
    StoneConcrete = 11,
    CeramicGlass = 12,
    GrassFoliage = 13,
    GravelDirt = 14,
    WaterSurface = 15,
}

impl Material {
    pub const ALL: [Self; MATERIAL_COUNT] = [
        Self::WoodSoft,
        Self::WoodHard,
        Self::HollowPlank,
        Self::EnamelPot,
        Self::ThinTin,
        Self::HeavySteel,
        Self::PlasticHard,
        Self::Rubber,
        Self::ClaySkinSlap,
        Self::ClothWool,
        Self::PlasterWall,
        Self::StoneConcrete,
        Self::CeramicGlass,
        Self::GrassFoliage,
        Self::GravelDirt,
        Self::WaterSurface,
    ];

    /// The material with this ABI number.
    pub fn from_id(id: u32) -> Option<Self> {
        Self::ALL.get(id as usize).copied()
    }

    pub fn preset(self) -> &'static MaterialPreset {
        // The mask tells the optimiser what the type already says.
        &MATERIALS[self as usize % MATERIAL_COUNT]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mode {
    pub hz: f32,
    pub gain: f32,
    pub t60_s: f32,
}

const fn mode(hz: f32, gain: f32, t60_s: f32) -> Mode {
    Mode { hz, gain, t60_s }
}

/// Tuned game defaults. Both two-band fields use [1 kHz, 4 kHz].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialPreset {
    pub material: Material,
    pub absorption: [f32; 2],
    pub transmission_loss_db: [f32; 2],
    pub scattering: f32,
    pub reference_mass_kg: f32,
    pub hardness: f32,
    pub modes: [Mode; PRESET_MODES],
}

pub static MATERIALS: [MaterialPreset; MATERIAL_COUNT] = [
    MaterialPreset {
        material: Material::WoodSoft,
        absorption: [0.16, 0.24],
        transmission_loss_db: [18.0, 24.0],
        scattering: 0.3,
        reference_mass_kg: 1.2,
        hardness: 0.44,
        modes: [
            mode(128.0, 1.0, 0.38),
            mode(312.0, 0.72, 0.28),
            mode(566.0, 0.53, 0.24),
            mode(895.0, 0.43, 0.18),
            mode(1310.0, 0.31, 0.14),
            mode(1855.0, 0.22, 0.105),
            mode(2470.0, 0.15, 0.08),
            mode(3360.0, 0.1, 0.06),
        ],
    },
    MaterialPreset {
        material: Material::WoodHard,
        absorption: [0.09, 0.13],
        transmission_loss_db: [24.0, 31.0],
        scattering: 0.19,
        reference_mass_kg: 1.5,
        hardness: 0.78,
        modes: [
            mode(224.0, 1.0, 0.6),
            mode(493.0, 0.8, 0.48),
            mode(842.0, 0.63, 0.39),
            mode(1285.0, 0.54, 0.32),
            mode(1870.0, 0.39, 0.24),
            mode(2630.0, 0.32, 0.19),
            mode(3645.0, 0.23, 0.145),
            mode(4920.0, 0.14, 0.095),
        ],
    },
    MaterialPreset {
        material: Material::HollowPlank,
        absorption: [0.14, 0.18],
        transmission_loss_db: [15.0, 21.0],
        scattering: 0.35,
        reference_mass_kg: 2.4,
        hardness: 0.6,
        modes: [
            mode(93.0, 1.0, 0.73),
            mode(205.0, 0.91, 0.58),
            mode(361.0, 0.61, 0.47),
            mode(587.0, 0.69, 0.35),
            mode(944.0, 0.42, 0.29),
            mode(1450.0, 0.31, 0.205),
            mode(2112.0, 0.24, 0.15),
            mode(3025.0, 0.16, 0.092),
        ],
    },
    MaterialPreset {
        material: Material::EnamelPot,
        absorption: [0.04, 0.06],
        transmission_loss_db: [12.0, 18.0],
        scattering: 0.27,
        reference_mass_kg: 0.85,
        hardness: 0.9,
        modes: [
            mode(391.0, 0.72, 1.18),
            mode(622.0, 1.0, 1.54),
            mode(933.0, 0.84, 1.25),
            mode(1447.0, 0.61, 1.02),
            mode(2206.0, 0.67, 0.84),
            mode(3165.0, 0.49, 0.66),
            mode(4528.0, 0.34, 0.41),
            mode(6470.0, 0.21, 0.27),
        ],
    },
    MaterialPreset {
        material: Material::ThinTin,
        absorption: [0.06, 0.09],
        transmission_loss_db: [8.0, 13.0],
        scattering: 0.52,
        reference_mass_kg: 0.32,
        hardness: 0.83,
        modes: [
            mode(537.0, 0.47, 0.54),
            mode(875.0, 0.82, 0.68),
            mode(1308.0, 1.0, 0.74),
            mode(1930.0, 0.75, 0.49),
            mode(2702.0, 0.79, 0.39),
            mode(3788.0, 0.63, 0.32),
            mode(5140.0, 0.5, 0.23),
            mode(7235.0, 0.35, 0.14),
        ],
    },
    MaterialPreset {
        material: Material::HeavySteel,
        absorption: [0.025, 0.035],
        transmission_loss_db: [42.0, 49.0],
        scattering: 0.12,
        reference_mass_kg: 8.0,
        hardness: 0.98,
        modes: [
            mode(164.0, 0.89, 2.68),
            mode(369.0, 1.0, 3.25),
            mode(712.0, 0.73, 2.47),
            mode(1268.0, 0.72, 1.9),
            mode(2141.0, 0.61, 1.54),
            mode(3507.0, 0.48, 1.19),
            mode(5280.0, 0.37, 0.84),
            mode(7872.0, 0.27, 0.51),
        ],
    },
    MaterialPreset {
        material: Material::PlasticHard,
        absorption: [0.08, 0.12],
        transmission_loss_db: [16.0, 23.0],
        scattering: 0.24,
        reference_mass_kg: 0.42,
        hardness: 0.71,
        modes: [
            mode(246.0, 1.0, 0.34),
            mode(424.0, 0.78, 0.295),
            mode(718.0, 0.84, 0.22),
            mode(1110.0, 0.49, 0.162),
            mode(1674.0, 0.54, 0.122),
            mode(2410.0, 0.33, 0.09),
            mode(3460.0, 0.25, 0.068),
            mode(4852.0, 0.17, 0.045),
        ],
    },
    MaterialPreset {
        material: Material::Rubber,
        absorption: [0.21, 0.34],
        transmission_loss_db: [20.0, 28.0],
        scattering: 0.28,
        reference_mass_kg: 0.55,
        hardness: 0.16,
        modes: [
            mode(85.0, 1.0, 0.195),
            mode(172.0, 0.88, 0.154),
            mode(289.0, 0.57, 0.126),
            mode(443.0, 0.35, 0.095),
            mode(695.0, 0.3, 0.072),
            mode(1060.0, 0.19, 0.049),
            mode(1618.0, 0.12, 0.038),
            mode(2510.0, 0.07, 0.024),
        ],
    },
    MaterialPreset {
        material: Material::ClaySkinSlap,
        absorption: [0.32, 0.46],
        transmission_loss_db: [14.0, 22.0],
        scattering: 0.38,
        reference_mass_kg: 1.8,
        hardness: 0.31,
        modes: [
            mode(156.0, 0.85, 0.117),
            mode(323.0, 1.0, 0.094),
            mode(634.0, 0.71, 0.076),
            mode(1065.0, 0.65, 0.062),
            mode(1720.0, 0.77, 0.048),
            mode(2690.0, 0.61, 0.036),
            mode(4010.0, 0.46, 0.028),
            mode(5840.0, 0.29, 0.019),
        ],
    },
    MaterialPreset {
        material: Material::ClothWool,
        absorption: [0.68, 0.85],
        transmission_loss_db: [4.0, 9.0],
        scattering: 0.64,
        reference_mass_kg: 0.2,
        hardness: 0.06,
        modes: [
            mode(75.0, 1.0, 0.088),
            mode(159.0, 0.55, 0.061),
            mode(304.0, 0.31, 0.046),
            mode(561.0, 0.22, 0.032),
            mode(950.0, 0.14, 0.024),
            mode(1540.0, 0.1, 0.018),
            mode(2400.0, 0.06, 0.014),
            mode(3700.0, 0.03, 0.01),
        ],
    },
    MaterialPreset {
        material: Material::PlasterWall,
        absorption: [0.07, 0.09],
        transmission_loss_db: [35.0, 44.0],
        scattering: 0.18,
        reference_mass_kg: 12.0,
        hardness: 0.72,
        modes: [
            mode(104.0, 1.0, 0.43),
            mode(211.0, 0.83, 0.32),
            mode(413.0, 0.56, 0.245),
            mode(701.0, 0.48, 0.186),
            mode(1146.0, 0.37, 0.144),
            mode(1852.0, 0.24, 0.103),
            mode(2952.0, 0.17, 0.079),
            mode(4510.0, 0.11, 0.054),
        ],
    },
    MaterialPreset {
        material: Material::StoneConcrete,
        absorption: [0.03, 0.045],
        transmission_loss_db: [48.0, 56.0],
        scattering: 0.26,
        reference_mass_kg: 30.0,
        hardness: 0.94,
        modes: [
            mode(137.0, 0.92, 0.55),
            mode(295.0, 1.0, 0.45),
            mode(572.0, 0.81, 0.34),
            mode(1024.0, 0.64, 0.26),
            mode(1768.0, 0.59, 0.198),
            mode(2860.0, 0.41, 0.153),
            mode(4460.0, 0.32, 0.11),
            mode(6690.0, 0.19, 0.069),
        ],
    },
    MaterialPreset {
        material: Material::CeramicGlass,
        absorption: [0.035, 0.05],
        transmission_loss_db: [27.0, 34.0],
        scattering: 0.1,
        reference_mass_kg: 0.35,
        hardness: 0.96,
        modes: [
            mode(482.0, 0.59, 1.72),
            mode(947.0, 1.0, 2.4),
            mode(1592.0, 0.87, 1.97),
            mode(2396.0, 0.71, 1.55),
            mode(3374.0, 0.62, 1.22),
            mode(4621.0, 0.55, 0.94),
            mode(6350.0, 0.39, 0.65),
            mode(8622.0, 0.28, 0.36),
        ],
    },
    MaterialPreset {
        material: Material::GrassFoliage,
        absorption: [0.49, 0.72],
        transmission_loss_db: [3.0, 8.0],
        scattering: 0.83,
        reference_mass_kg: 0.1,
        hardness: 0.12,
        modes: [
            mode(119.0, 0.56, 0.109),
            mode(273.0, 0.79, 0.095),
            mode(510.0, 1.0, 0.078),
            mode(894.0, 0.81, 0.057),
            mode(1470.0, 0.63, 0.044),
            mode(2224.0, 0.47, 0.035),
            mode(3527.0, 0.34, 0.025),
            mode(5510.0, 0.21, 0.016),
        ],
    },
    MaterialPreset {
        material: Material::GravelDirt,
        absorption: [0.38, 0.55],
        transmission_loss_db: [9.0, 16.0],
        scattering: 0.89,
        reference_mass_kg: 0.4,
        hardness: 0.53,
        modes: [
            mode(172.0, 0.73, 0.145),
            mode(388.0, 0.92, 0.124),
            mode(663.0, 1.0, 0.102),
            mode(1104.0, 0.82, 0.085),
            mode(1783.0, 0.73, 0.065),
            mode(2684.0, 0.61, 0.046),
            mode(3980.0, 0.42, 0.032),
            mode(5960.0, 0.32, 0.021),
        ],
    },
    MaterialPreset {
        material: Material::WaterSurface,
        absorption: [0.08, 0.12],
        transmission_loss_db: [29.0, 35.0],
        scattering: 0.42,
        reference_mass_kg: 1.0,
        hardness: 0.1,
        modes: [
            mode(102.0, 0.82, 0.28),
            mode(220.0, 1.0, 0.224),
            mode(381.0, 0.76, 0.19),
            mode(637.0, 0.6, 0.154),
            mode(1010.0, 0.53, 0.123),
            mode(1640.0, 0.42, 0.098),
            mode(2765.0, 0.34, 0.074),
            mode(4310.0, 0.23, 0.048),
        ],
    },
];

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceModifier {
    Dry,
    Wet,
    Gravel,
    Snow,
    Grass,
    Dust,
}

impl SurfaceModifier {
    pub const ALL: [Self; 6] = [
        Self::Dry,
        Self::Wet,
        Self::Gravel,
        Self::Snow,
        Self::Grass,
        Self::Dust,
    ];

    /// The modifier with this ABI number.
    pub fn from_id(id: u32) -> Option<Self> {
        Self::ALL.get(id as usize).copied()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaterialPair {
    pub striker: Material,
    pub target: Material,
    pub modifier: SurfaceModifier,
}

impl MaterialPair {
    /// Striker-major within each overlay. The dry table occupies slots 0..256.
    pub const fn index(self) -> usize {
        (self.modifier as usize * MATERIAL_COUNT + self.striker as usize) * MATERIAL_COUNT
            + self.target as usize
    }
}

/// Normal speed is the positive closing speed. Position is a normalized strike coordinate.
#[derive(Debug, Clone, Copy)]
pub struct ModalTrigger {
    pub pair: MaterialPair,
    pub mass_kg: f32,
    pub velocity_mps: f32,
    pub position: f32,
    pub wetness: f32,
    pub striker_hardness: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Pole {
    /// A complex pole (real, imaginary), with excitation into the real state.
    pub re: f32,
    pub im: f32,
    pub gain: f32,
}

/// A mode at the sample rate of its voice. The pole follows from it for any pitch.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Partial {
    /// Turns per sample.
    pub turns: f32,
    /// Natural logarithm of the radius.
    pub decay: f32,
    pub gain: f32,
}

impl Partial {
    /// Modes at or above 0.45 of the sample rate are silent.
    pub fn pole(self, ratio: f32) -> Pole {
        let turns = self.turns * ratio;
        if turns >= 0.45 {
            return Pole::default();
        }
        let radius = self.decay.exp();
        let (sin, cos) = (TAU * turns).sin_cos();
        Pole {
            re: radius * cos,
            im: radius * sin,
            gain: self.gain,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ImpactPlan {
    pub poles: [Pole; PRESET_MODES],
    pub contact_s: f32,
    pub exciter_cutoff_hz: f32,
    /// Linear gains in transient, body, modifier order, before bus gain.
    pub layers: [f32; 3],
}

impl ModalTrigger {
    /// Prepare the default eight-mode bank once per hit. No heap or sample loop.
    pub fn plan(self, sample_rate: u32) -> Option<ImpactPlan> {
        let mut partials = [Partial::default(); PRESET_MODES];
        let (contact_s, layers) = self.prepare(
            sample_rate,
            ModalPatch::preset(self.pair.target),
            &mut partials,
        )?;
        Some(ImpactPlan {
            poles: partials.map(|partial| partial.pole(1.0)),
            contact_s,
            exciter_cutoff_hz: (1.0 / contact_s).min(0.45 * sample_rate as f32),
            layers,
        })
    }

    fn prepare(
        self,
        sample_rate: u32,
        patch: ModalPatch<'_>,
        partials: &mut [Partial],
    ) -> Option<(f32, [f32; 3])> {
        let fs = dsp::rate(sample_rate)?;
        if ![
            self.mass_kg,
            self.velocity_mps,
            self.position,
            self.wetness,
            self.striker_hardness,
        ]
        .iter()
        .all(|v| v.is_finite())
            || self.mass_kg <= 0.0
            || self.velocity_mps < 0.0
        {
            return None;
        }
        let target = self.pair.target.preset();
        let pitch = (patch.mass_kg / self.mass_kg.clamp(0.01, 1000.0))
            .cbrt()
            .clamp(0.25, 4.0);
        let v = (self.velocity_mps / 6.0).min(1.0);
        let wet = self.wetness.clamp(0.0, 1.0);
        let position = self.position.clamp(0.0, 1.0);
        let hard = (self.striker_hardness.clamp(0.0, 1.0) * target.hardness).sqrt();
        let brightness =
            ((0.25 + 0.75 * v.sqrt()) * hard * (1.0 - 0.3 * wet) * patch.brightness).min(1.0);
        let contact_s = if patch.contact_ms > 0.0 {
            // Authored at medium speed. A hard hit is shorter.
            patch.contact_ms * 0.001 * (1.0 - 2.0 * v.sqrt()).exp2()
        } else {
            0.0001 * 80.0_f32.powf(1.0 - brightness)
        };
        let last = patch.modes.len().saturating_sub(1).max(1) as f32;
        for (i, (partial, mode)) in partials.iter_mut().zip(patch.modes).enumerate() {
            let hz = mode.hz * pitch / patch.size_scale;
            if hz >= 0.45 * fs {
                continue;
            }
            let t60 = mode.t60_s * (1.0 - 0.35 * wet) / patch.damping_scale;
            let shape = 0.15 + 0.85 * (PI * (i + 1) as f32 * position).sin().abs();
            *partial = Partial {
                turns: hz / fs,
                decay: 0.001_f32.ln() / (t60 * fs),
                gain: mode.gain * shape * (0.25 + 0.75 * brightness).powf(i as f32 / last),
            };
        }
        let overlay = match self.pair.modifier {
            SurfaceModifier::Dry => 0.0,
            SurfaceModifier::Wet => 0.32 * wet,
            SurfaceModifier::Gravel => 0.26,
            SurfaceModifier::Snow => 0.21,
            SurfaceModifier::Grass => 0.17,
            SurfaceModifier::Dust => 0.11,
        };
        let layers = [0.20 + 0.13 * hard, 0.35, overlay].map(|g| g * v.sqrt());
        Some((contact_s, layers))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shoe {
    Bare,
    LeatherBoot,
    RubberSole,
    WoodClog,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FootPhase {
    HeelStrike,
    ToeOff,
}

#[derive(Debug, Clone, Copy)]
pub struct FootstepParams {
    pub shoe: Shoe,
    pub phase: FootPhase,
    pub target: Material,
    pub modifier: SurfaceModifier,
    pub wetness: f32,
    pub speed_mps: f32,
    pub supported_mass_kg: f32,
    pub squat: f32,
    pub slip_mps: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct StepPlan {
    pub trigger: ModalTrigger,
    pub transient_pitch: f32,
    pub thud_gain: f32,
    pub skid: bool,
}

impl FootstepParams {
    /// The walk curve controls excitation. Actor mass must not retune the floor.
    pub fn plan(self) -> Option<StepPlan> {
        if ![
            self.wetness,
            self.speed_mps,
            self.supported_mass_kg,
            self.squat,
            self.slip_mps,
        ]
        .iter()
        .all(|v| v.is_finite())
            || self.supported_mass_kg <= 0.0
        {
            return None;
        }
        let (striker, heel, toe) = match self.shoe {
            Shoe::Bare => (Material::ClaySkinSlap, 0.32, 0.21),
            Shoe::LeatherBoot => (Material::WoodSoft, 0.74, 0.46),
            Shoe::RubberSole => (Material::Rubber, 0.40, 0.28),
            Shoe::WoodClog => (Material::WoodHard, 0.90, 0.78),
        };
        let speed = self.speed_mps.clamp(0.0, 6.0);
        let velocity = if speed <= 0.5 {
            speed * 0.6
        } else if speed <= 2.0 {
            0.3 + 0.8 * (speed - 0.5)
        } else {
            1.5 + 0.75 * (speed - 2.0)
        };
        let wetness = self.wetness.clamp(0.0, 1.0);
        let modifier = if wetness >= 0.2 {
            SurfaceModifier::Wet
        } else {
            self.modifier
        };
        let squat = self.squat.clamp(0.0, 1.0);
        let load = (self.supported_mass_kg / 70.0).clamp(0.2, 4.0);
        let (striker_hardness, position, strength) = match self.phase {
            FootPhase::HeelStrike => (heel, 0.32, 1.0),
            FootPhase::ToeOff => (toe, 0.69, 0.48),
        };
        Some(StepPlan {
            trigger: ModalTrigger {
                pair: MaterialPair {
                    striker,
                    target: self.target,
                    modifier,
                },
                mass_kg: self.target.preset().reference_mass_kg,
                velocity_mps: velocity * strength * (1.0 + 0.25 * squat),
                position,
                wetness,
                striker_hardness,
            },
            transient_pitch: (load.powf(-1.0 / 6.0) * (1.0 - 0.10 * squat)).clamp(0.7, 1.4),
            thud_gain: (load.sqrt() * (1.0 + 0.4 * squat)).min(2.0),
            skid: self.slip_mps >= 0.8,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FrictionParams {
    pub slide_speed_mps: f32,
    pub normal_force_n: f32,
    pub roughness: f32,
    pub tension: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct FrictionDrive {
    pub slips_hz: f32,
    pub impulse: f32,
    pub noise_gain: f32,
    pub band_hz: f32,
    pub body_pitch: f32,
}

impl FrictionParams {
    pub fn drive(self) -> Option<FrictionDrive> {
        if ![
            self.slide_speed_mps,
            self.normal_force_n,
            self.roughness,
            self.tension,
        ]
        .iter()
        .all(|v| v.is_finite())
        {
            return None;
        }
        let speed = self.slide_speed_mps.abs().min(8.0);
        let force = (self.normal_force_n / 500.0).clamp(0.0, 1.0);
        let rough = self.roughness.clamp(0.0, 1.0);
        let tension = self.tension.clamp(0.0, 1.0);
        let drive = (speed / (speed + 0.15) * force).sqrt();
        Some(FrictionDrive {
            slips_hz: (speed * (35.0 + 190.0 * rough) * (1.0 + tension)).min(900.0),
            impulse: drive * (0.2 + 0.6 * tension),
            noise_gain: drive * rough * 0.35,
            band_hz: 200.0 + 300.0 * speed + 2400.0 * rough + 1100.0 * tension,
            body_pitch: 1.0 + 0.45 * tension,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowKind {
    Water,
    Wind,
    AirJet,
}

#[derive(Debug, Clone, Copy)]
pub struct FlowParams {
    pub kind: FlowKind,
    pub flow_lps: f32,
    /// One-shot volume, consumed once at the scheduled start.
    pub splash_litres: f32,
    pub nozzle_pressure_kpa: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct FlowDrive {
    pub bubbles_hz: f32,
    pub burst_count: u8,
    pub turbulence_gain: f32,
    pub pink_mix: f32,
    pub band_hz: f32,
}

impl FlowParams {
    pub fn drive(self) -> Option<FlowDrive> {
        if ![self.flow_lps, self.splash_litres, self.nozzle_pressure_kpa]
            .iter()
            .all(|v| v.is_finite())
        {
            return None;
        }
        let flow = (self.flow_lps / 20.0).clamp(0.0, 1.0).sqrt();
        let splash = (self.splash_litres / 8.0).clamp(0.0, 1.0).sqrt();
        let pressure = (self.nozzle_pressure_kpa / 600.0).clamp(0.0, 1.0).sqrt();
        let (pink_mix, base) = match self.kind {
            FlowKind::Water => (0.55, 370.0),
            FlowKind::Wind => (0.18, 160.0),
            FlowKind::AirJet => (0.9, 1800.0),
        };
        let water = self.kind == FlowKind::Water;
        Some(FlowDrive {
            bubbles_hz: if water { 88.0 * flow } else { 0.0 },
            burst_count: if water {
                (16.0 * splash).ceil() as u8
            } else {
                0
            },
            turbulence_gain: flow * (0.18 + 0.4 * pressure),
            pink_mix,
            band_hz: base * (1.0 + flow + 2.0 * pressure),
        })
    }
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reaction {
    Aha = 0,
    Hm = 1,
    UhOh = 2,
    /// Rust extension. IDs 0 through 2 retain their original ABI meaning.
    Hey = 3,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emotion {
    Neutral = 0,
    Excited = 1,
    Weary = 2,
}

impl Reaction {
    pub fn contour(self, emotion: Emotion) -> [f32; 3] {
        let st = match self {
            Self::Aha => [0.0, 5.0, 2.0],
            Self::Hm => [-2.0, 0.0, 7.0],
            Self::UhOh => [3.0, -1.0, -6.0],
            Self::Hey => [-1.0, 6.0, 3.0],
        };
        let shift = match emotion {
            Emotion::Neutral => 0.0,
            Emotion::Excited => 3.0,
            Emotion::Weary => -3.0,
        };
        st.map(|value| value + shift)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct GibberishParams {
    pub reaction: Reaction,
    pub base_pitch_hz: f32,
    pub syllables_per_s: f32,
    /// Three pitch knots in semitones relative to the glottal fundamental.
    pub contour_st: [f32; 3],
}

#[derive(Debug, Clone, Copy)]
pub struct FormantFrame {
    pub pitch_hz: f32,
    pub formants_hz: [f32; 3],
    pub duration_s: f32,
}

fn trajectory([a, b, c]: [f32; 3], u: f32) -> f32 {
    let (start, end, t) = if u <= 0.5 {
        (a, b, u * 2.0)
    } else {
        (b, c, u * 2.0 - 1.0)
    };
    start + (end - start) * (t * t * (3.0 - 2.0 * t))
}

impl GibberishParams {
    pub fn frame(self, elapsed_s: f32) -> Option<FormantFrame> {
        if !elapsed_s.is_finite()
            || !self.base_pitch_hz.is_finite()
            || !self.syllables_per_s.is_finite()
            || !self.contour_st.iter().all(|v| v.is_finite())
        {
            return None;
        }
        let (syllables, tracks) = match self.reaction {
            Reaction::Hey => (
                1.0,
                [
                    [640.0, 540.0, 320.0],
                    [1540.0, 1930.0, 2260.0],
                    [2530.0, 2750.0, 2940.0],
                ],
            ),
            Reaction::Aha => (
                2.0,
                [
                    [780.0, 490.0, 830.0],
                    [1220.0, 1680.0, 1320.0],
                    [2680.0, 2460.0, 2840.0],
                ],
            ),
            Reaction::Hm => (
                1.0,
                [
                    [270.0, 320.0, 390.0],
                    [980.0, 1080.0, 1420.0],
                    [2150.0, 2230.0, 2400.0],
                ],
            ),
            Reaction::UhOh => (
                2.0,
                [
                    [540.0, 430.0, 360.0],
                    [1340.0, 1060.0, 840.0],
                    [2520.0, 2360.0, 2260.0],
                ],
            ),
        };
        let duration_s = syllables / self.syllables_per_s.clamp(1.0, 12.0);
        let u = (elapsed_s / duration_s).clamp(0.0, 1.0);
        let st = trajectory(self.contour_st.map(|v| v.clamp(-24.0, 24.0)), u);
        Some(FormantFrame {
            pitch_hz: (self.base_pitch_hz * (st / 12.0).exp2()).clamp(65.0, 640.0),
            formants_hz: tracks.map(|track| trajectory(track, u)),
            duration_s,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn hit(target: Material) -> ModalTrigger {
        let striker = Material::WoodHard;
        ModalTrigger {
            pair: MaterialPair {
                striker,
                target,
                modifier: SurfaceModifier::Dry,
            },
            mass_kg: target.preset().reference_mass_kg,
            velocity_mps: 2.0,
            position: 0.5,
            wetness: 0.0,
            striker_hardness: striker.preset().hardness,
        }
    }

    #[test]
    fn presets_cover_every_id_and_have_valid_bands_and_modes() {
        for (i, material) in Material::ALL.into_iter().enumerate() {
            let p = material.preset();
            assert_eq!(i, material as usize);
            assert_eq!(p.material, material);
            for value in [p.hardness, p.scattering, p.absorption[0], p.absorption[1]] {
                assert!((0.0..=1.0).contains(&value));
            }
            assert!(p.reference_mass_kg > 0.0);
            assert!(
                p.transmission_loss_db[0] > 0.0
                    && p.transmission_loss_db[1] >= p.transmission_loss_db[0]
            );
            assert!(p.modes.windows(2).all(|w| w[0].hz < w[1].hz));
            assert!(p.modes.iter().all(|m| (20.0..14_400.0).contains(&m.hz)
                && m.gain > 0.0
                && m.gain <= 1.0
                && (0.01..=4.0).contains(&m.t60_s)));
        }
    }

    #[test]
    fn every_mode_reproduces_its_frequency_and_minus_sixty_db_radius() {
        for material in Material::ALL {
            let plan = hit(material).plan(48_000).unwrap();
            for (pole, mode) in plan.poles.iter().zip(material.preset().modes) {
                let hz = pole.im.atan2(pole.re) * 48_000.0 / TAU;
                assert!((hz - mode.hz).abs() < 0.003);
                let radius = f64::from(pole.re).hypot(f64::from(pole.im));
                let db = 20.0 * radius.log10() * 48_000.0 * f64::from(mode.t60_s);
                assert!((db + 60.0).abs() < 0.15, "{material:?} {hz} Hz {db} dB");
                assert!(pole.gain > 0.0);
            }
        }
    }

    #[test]
    fn hero_fundamentals_and_dominant_mode_tails_are_distinct() {
        use Material::*;
        for (material, hz, decay) in [
            (ClaySkinSlap, 156.0, 0.094),
            (EnamelPot, 391.0, 1.54),
            (PlasticHard, 246.0, 0.34),
            (ThinTin, 537.0, 0.74),
            (HollowPlank, 93.0, 0.73),
            (CeramicGlass, 482.0, 2.4),
            (HeavySteel, 164.0, 3.25),
            (Rubber, 85.0, 0.195),
        ] {
            let modes = material.preset().modes;
            assert_eq!(modes[0].hz, hz);
            assert!(modes.iter().any(|m| m.gain == 1.0 && m.t60_s == decay));
        }
    }

    #[test]
    fn matrix_indices_are_dense_and_three_layers_are_bounded() {
        use SurfaceModifier::*;
        let mut expected = 0;
        for modifier in [Dry, Wet, Gravel, Snow, Grass, Dust] {
            for striker in Material::ALL {
                for target in Material::ALL {
                    let pair = MaterialPair {
                        striker,
                        target,
                        modifier,
                    };
                    assert_eq!(pair.index(), expected);
                    expected += 1;
                    let p = ModalTrigger {
                        pair,
                        velocity_mps: 6.0,
                        wetness: 1.0,
                        striker_hardness: striker.preset().hardness,
                        ..hit(target)
                    }
                    .plan(48_000)
                    .unwrap();
                    assert!(p.layers.iter().sum::<f32>() <= 1.0);
                    assert_eq!(p.layers[2] == 0.0, modifier == Dry);
                }
            }
        }
        assert_eq!(expected, 1536);
    }

    #[test]
    fn mass_brightness_position_and_alias_guard() {
        let strike = hit(Material::CeramicGlass);
        let base = strike.plan(48_000).unwrap();
        let heavy = ModalTrigger {
            mass_kg: strike.mass_kg * 8.0,
            ..strike
        }
        .plan(48_000)
        .unwrap();
        let angle = |p: Pole| p.im.atan2(p.re);
        assert!((angle(heavy.poles[0]) * 2.0 - angle(base.poles[0])).abs() < 1e-5);
        let fast = ModalTrigger {
            velocity_mps: 6.0,
            ..strike
        }
        .plan(48_000)
        .unwrap();
        assert!(fast.contact_s < base.contact_s && fast.poles[6].gain > base.poles[6].gain);
        let soft = ModalTrigger {
            striker_hardness: 0.05,
            ..strike
        }
        .plan(48_000)
        .unwrap();
        assert!(soft.exciter_cutoff_hz < base.exciter_cutoff_hz);
        let off = ModalTrigger {
            position: 0.25,
            ..strike
        }
        .plan(48_000)
        .unwrap();
        assert!(off.poles[1].gain > 5.0 * base.poles[1].gain);
        let tiny = ModalTrigger {
            mass_kg: 0.01,
            ..strike
        }
        .plan(32_000)
        .unwrap();
        assert_eq!(tiny.poles[7].gain, 0.0);
        assert!(
            ModalTrigger {
                mass_kg: f32::NAN,
                ..strike
            }
            .plan(48_000)
            .is_none()
        );
        assert!(strike.plan(0).is_none());
    }

    #[test]
    fn phase_shoe_wetness_skid_and_load_are_independent() {
        let step = FootstepParams {
            shoe: Shoe::LeatherBoot,
            phase: FootPhase::HeelStrike,
            target: Material::HollowPlank,
            modifier: SurfaceModifier::Grass,
            wetness: 0.1,
            speed_mps: 2.0,
            supported_mass_kg: 70.0,
            squat: 0.0,
            slip_mps: 0.0,
        };
        let heel = step.plan().unwrap();
        assert_eq!(heel.trigger.velocity_mps, 1.5);
        assert_eq!(heel.trigger.pair.modifier, SurfaceModifier::Grass);
        let toe = FootstepParams {
            phase: FootPhase::ToeOff,
            ..step
        }
        .plan()
        .unwrap();
        assert!(toe.trigger.velocity_mps < heel.trigger.velocity_mps);
        assert!(toe.trigger.striker_hardness < heel.trigger.striker_hardness);
        let heavy = FootstepParams {
            shoe: Shoe::RubberSole,
            wetness: 0.2,
            slip_mps: 0.8,
            supported_mass_kg: 140.0,
            squat: 1.0,
            ..step
        }
        .plan()
        .unwrap();
        assert!(heavy.skid && heavy.thud_gain > 1.0 && heavy.transient_pitch < 1.0);
        assert_eq!(heavy.trigger.pair.striker, Material::Rubber);
        assert_eq!(heavy.trigger.pair.modifier, SurfaceModifier::Wet);
        assert_eq!(heavy.trigger.mass_kg, heel.trigger.mass_kg);
    }

    #[test]
    fn friction_releases_without_contact_or_motion() {
        let drag = FrictionParams {
            slide_speed_mps: 0.4,
            normal_force_n: 80.0,
            roughness: 0.65,
            tension: 0.8,
        };
        let d = drag.drive().unwrap();
        assert!(d.impulse > 0.0 && d.noise_gain > 0.0 && d.body_pitch > 1.0);
        for idle in [
            FrictionParams {
                slide_speed_mps: 0.0,
                ..drag
            },
            FrictionParams {
                normal_force_n: 0.0,
                ..drag
            },
        ] {
            let f = idle.drive().unwrap();
            assert_eq!((f.impulse, f.noise_gain), (0.0, 0.0));
        }
    }

    #[test]
    fn splash_is_bounded_and_air_has_no_bubbles() {
        let flow = FlowParams {
            kind: FlowKind::Water,
            flow_lps: 4.0,
            splash_litres: 90.0,
            nozzle_pressure_kpa: 420.0,
        };
        assert_eq!(flow.drive().unwrap().burst_count, 16);
        for kind in [FlowKind::Wind, FlowKind::AirJet] {
            let d = FlowParams { kind, ..flow }.drive().unwrap();
            assert_eq!((d.bubbles_hz, d.burst_count), (0.0, 0));
            assert!(d.turbulence_gain > 0.0);
        }
    }

    #[test]
    fn phase_one_phrase_and_emotion_controls() {
        assert_eq!(Reaction::Aha.contour(Emotion::Excited), [3.0, 8.0, 5.0]);
        assert_eq!(Reaction::Hm.contour(Emotion::Neutral), [-2.0, 0.0, 7.0]);
        assert_eq!(Reaction::UhOh.contour(Emotion::Weary), [0.0, -4.0, -9.0]);
    }

    #[test]
    fn three_formants_track_syllables_and_pitch_knots() {
        for reaction in [Reaction::Hm, Reaction::Aha, Reaction::UhOh] {
            let v = GibberishParams {
                reaction,
                base_pitch_hz: 180.0,
                syllables_per_s: 4.0,
                contour_st: [0.0, 12.0, -12.0],
            };
            let start = v.frame(0.0).unwrap();
            assert_eq!(
                start.duration_s,
                if reaction == Reaction::Hm { 0.25 } else { 0.5 }
            );
            assert_eq!(v.frame(start.duration_s * 0.5).unwrap().pitch_hz, 360.0);
            let end = v.frame(start.duration_s).unwrap();
            assert_eq!(end.pitch_hz, 90.0);
            assert_ne!(start.formants_hz, end.formants_hz);
            for i in 0..=100 {
                let f = v
                    .frame(start.duration_s * i as f32 / 100.0)
                    .unwrap()
                    .formants_hz;
                assert!(f[0] < f[1] && f[1] < f[2]);
            }
        }
    }
}
