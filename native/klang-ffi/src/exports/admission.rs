//! Event rules, instances and HDR. Track G2.

use crate::{put, read, read_array, status, with};
use klang_core::abi::*;
use klang_core::defaults;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_hdr_config_default(out_config: *mut KlangHdrConfig) -> KlangStatus {
    // SAFETY: forwarded contract.
    status(unsafe { put(out_config, defaults::hdr()) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_engine_set_hdr(
    engine: KlangEngineHandle,
    config: *const KlangHdrConfig,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract.
        let config = unsafe { read(config) }?;
        control.feature(|features, desk| features.hdr.configure(config, desk))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_event_rules_default(out_rules: *mut KlangEventRules) -> KlangStatus {
    // SAFETY: forwarded contract.
    status(unsafe { put(out_rules, defaults::event_rules()) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_event_define(
    engine: KlangEngineHandle,
    event: u32,
    rules: *const KlangEventRules,
    routes: *const KlangModRoute,
    route_count: u32,
) -> KlangStatus {
    with(engine, |control| {
        // SAFETY: forwarded contract; null removes the event.
        let rules = unsafe { rules.as_ref() };
        // SAFETY: forwarded contract.
        let routes = unsafe { read_array(routes, route_count, KLANG_MAX_ROUTES) }?;
        control.feature(|features, desk| {
            let modulation = &mut features.modulation;
            features
                .instances
                .define_event(event, rules, routes, modulation, desk)
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_polyphony_group_define(
    engine: KlangEngineHandle,
    group: u32,
    max_instances: u32,
    steal_policy: u32,
) -> KlangStatus {
    with(engine, |control| {
        control.feature(|features, desk| {
            features
                .instances
                .define_group(group, max_instances, steal_policy, desk)
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn klang_instance_begin(
    engine: KlangEngineHandle,
    desc: *const KlangInstanceDesc,
    spatial: *const KlangSpatialParams,
    out_instance: *mut KlangInstanceId,
    out_admission: *mut KlangAdmission,
) -> KlangStatus {
    // SAFETY: forwarded contract.
    let zeroed = unsafe { put(out_instance, 0) };
    // SAFETY: forwarded contract.
    let zeroed = zeroed.and(unsafe { put(out_admission, KlangAdmission::default()) });
    with(engine, |control| {
        zeroed?;
        // SAFETY: forwarded contract.
        let desc = unsafe { read(desc) }?;
        // SAFETY: forwarded contract; null means a sound without a place.
        let spatial = unsafe { spatial.as_ref() };
        let (instance, admission) = control.feature(|features, desk| {
            let hdr = &features.hdr;
            features.instances.begin(desc, spatial, hdr, desk)
        })?;
        // SAFETY: forwarded contract.
        unsafe { put(out_instance, instance) }?;
        // SAFETY: forwarded contract.
        unsafe { put(out_admission, admission) }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn klang_instance_stop(
    engine: KlangEngineHandle,
    instance: KlangInstanceId,
    fade_ms: f32,
) -> KlangStatus {
    with(engine, |control| {
        control.feature(|features, desk| features.instances.stop(instance, fade_ms, desk))
    })
}
