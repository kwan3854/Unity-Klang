//! RTPCs, curves and modulators. Track G2.

use crate::{put, read, read_array, status, with};
use klang_core::abi::*;
use klang_core::defaults;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_instance_set_rtpcs(
    engine: KlangEngineHandle,
    instance: KlangInstanceId,
    values: *const KlangParamValue,
    count: u32,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        let values = unsafe { read_array(values, count, KLANG_MAX_RTPCS) }?;
        control.feature(|features, desk| {
            let modulation = &features.modulation;
            features
                .instances
                .set_rtpcs(instance, values, modulation, desk)
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_curve_define(
    engine: KlangEngineHandle,
    curve: u32,
    points: *const f32,
    count: u32,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        let points = unsafe { read_array(points, count, KLANG_CURVE_POINTS) }?;
        control.feature(|features, desk| features.modulation.define_curve(curve, points, desk))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_rtpc_define(
    engine: KlangEngineHandle,
    rtpc: u32,
    desc: *const KlangRtpcDesc,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        let desc = unsafe { read(desc) }?;
        control.feature(|features, desk| features.modulation.define_rtpc(rtpc, desc, desk))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_modulator_desc_default(
    kind: u32,
    out_desc: *mut KlangModulatorDesc,
) -> KlangStatus {
    let desc = defaults::modulator(kind);
    // SAFETY: forwarded contract.
    let written = unsafe { put(out_desc, desc.unwrap_or_default()) };
    status(written.and(desc.map(|_| ()).ok_or(KlangStatus::InvalidArgument)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_modulator_define(
    engine: KlangEngineHandle,
    modulator: u32,
    desc: *const KlangModulatorDesc,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        let desc = unsafe { read(desc) }?;
        control
            .feature(|features, desk| features.modulation.define_modulator(modulator, desc, desk))
    })
}
