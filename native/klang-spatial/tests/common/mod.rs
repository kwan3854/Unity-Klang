use klang_spatial::*;
use klang_synth::*;

pub fn hit() -> ModalTrigger {
    ModalTrigger {
        pair: MaterialPair {
            striker: Material::WoodHard,
            target: Material::EnamelPot,
            modifier: SurfaceModifier::Dry,
        },
        mass_kg: 0.85,
        velocity_mps: 5.2,
        position: 0.37,
        wetness: 0.,
        striker_hardness: 0.78,
    }
}

pub fn pose(angle: f32) -> HrtfParams {
    HrtfParams {
        azimuth_deg: angle,
        elevation_deg: 17.,
        distance_m: 2.,
        head_radius_m: 0.0875,
    }
}

pub fn room(x: f32) -> Option<KlangAcousticProbeData> {
    ProbeInput {
        walls: [Some(WallHit {
            distance_m: 3.,
            absorption_1k: 0.12,
            scattering: 0.23,
        }); 6],
        source_m: [x, 0.2, 1.],
        listener_right: AXES[0],
        rays: [RayLoss::default(); 5],
    }
    .estimate()
}

pub fn propagation() -> Option<PropagationProcessor> {
    let mut p = PropagationProcessor::new(48000)?;
    p.set_params(
        DistanceParams {
            near_m: 1.,
            far_m: 60.,
            curve: Rolloff::InverseSquare,
            air_loss_db_per_m_at_8k: 0.04,
        },
        2.,
        Occlusion {
            factor: 0.1,
            lpf_hz: 12000.,
        },
    )?;
    Some(p)
}
