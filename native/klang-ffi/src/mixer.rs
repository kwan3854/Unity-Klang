//! Mixer.

use crate::{put, read, read_array, status, with};
use klang_core::abi::*;
use klang_core::defaults;
use klang_core::snapshots::PARAMS;

#[unsafe(no_mangle)]
pub extern "C" fn klang_bus_set_parent(
    engine: KlangEngineHandle,
    bus: KlangBusId,
    parent: KlangBusId,
) -> KlangStatus {
    with(engine, |control| control.set_bus_parent(bus, parent))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_bus_set_params(
    engine: KlangEngineHandle,
    bus: KlangBusId,
    params: *const KlangBusParams,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        control.set_bus_params(bus, unsafe { read(params) }?)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_bus_set_send(
    engine: KlangEngineHandle,
    source: KlangBusId,
    destination: KlangBusId,
    params: *const KlangSendParams,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        control.set_bus_send(source, destination, unsafe { read(params) }?)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_dsp_params_default(
    kind: u32,
    out_params: *mut KlangDspParams,
) -> KlangStatus {
    let Some(params) = defaults::dsp(kind) else {
        return KlangStatus::InvalidArgument;
    };
    // SAFETY: forwarded contract.
    status(unsafe { put(out_params, params) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_bus_set_dsp(
    engine: KlangEngineHandle,
    bus: KlangBusId,
    slot: u32,
    params: *const KlangDspParams,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        control.set_bus_dsp(bus, slot, unsafe { read(params) }?)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_set_params(
    engine: KlangEngineHandle,
    values: *const KlangParamValue,
    count: u32,
    ramp_ms: f32,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        control.set_params(
            unsafe { read_array(values, count, PARAMS as u32) }?,
            ramp_ms,
        )
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_snapshot_define(
    engine: KlangEngineHandle,
    snapshot: u32,
    values: *const KlangParamValue,
    count: u32,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        let values = unsafe { read_array(values, count, KLANG_MAX_SNAPSHOT_PARAMS) }?;
        control.define_snapshot(snapshot, values)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_snapshot_apply(
    engine: KlangEngineHandle,
    snapshot: u32,
    transition: *const KlangSnapshotTransition,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        control.apply_snapshot(snapshot, unsafe { read(transition) }?)
    })
}
