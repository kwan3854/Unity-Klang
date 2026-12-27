//! SPEC 04 §10.3: all feature allocations in one engine, excluding clip and head data.
#![allow(clippy::unwrap_used)]
use klang_core::{abi::*, defaults, engine};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

static LIVE: AtomicIsize = AtomicIsize::new(0);
struct Bytes;
// SAFETY: the original layouts and addresses go to the system allocator unchanged.
unsafe impl GlobalAlloc for Bytes {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: caller supplies a valid layout.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size() as isize, Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as isize, Relaxed);
        // SAFETY: caller supplies a live allocation with this layout.
        unsafe { System.dealloc(p, layout) };
    }
}
#[global_allocator]
static HEAP: Bytes = Bytes;

#[test]
fn all_features_in_one_engine_fit_16_mib() {
    let portal = KlangPortalDesc {
        id: 1,
        room_a: 1,
        room_b: 2,
        right: [1., 0., 0.],
        up: [0., 1., 0.],
        half_width_m: 0.85,
        half_height_m: 1.2,
        openness: 1.,
        loss_db: [15., 24., 33.],
        ..Default::default()
    };
    let route = KlangModRoute {
        source: KLANG_MOD_SOURCE_MODULATOR << 24,
        target: KLANG_MOD_GAIN_DB,
        layer_mask: u32::MAX,
        curve: KLANG_CURVE_LINEAR,
        curve_max: 1.,
        scale: 1.,
        ..Default::default()
    };
    let streaming = defaults::streaming();
    assert_eq!((streaming.max_streams, streaming.ring_frames), (16, 16_384));
    let before = LIVE.load(Relaxed);
    let (mut c, mut r) = engine::create(&engine::default_config()).unwrap();
    let base = c.info().memory_bytes;
    c.feature(|f, d| {
        f.field.configure(&defaults::soundfield(), d).unwrap();
        f.hdr.configure(&defaults::hdr(), d).unwrap();
        f.modulation
            .define_modulator(0, &defaults::modulator(KLANG_MODULATOR_LFO).unwrap(), d)
            .unwrap();
        f.instances
            .define_event(
                0,
                Some(&defaults::event_rules()),
                &[route],
                &mut f.modulation,
                d,
            )
            .unwrap();
        f.media.configure(&streaming, d).unwrap();
        f.paths.update_portals(&[portal], d).unwrap();
        f.paths.set_listener_room(1, d).unwrap();
        f.live
            .configure(
                KLANG_LIVE_FLAG_VOICES | KLANG_LIVE_FLAG_STAGES | KLANG_LIVE_FLAG_PATHS,
                d,
            )
            .unwrap();
    });
    for _ in 0..64 {
        r.render_interleaved(&mut [0.; 512], 2);
        c.update();
    }
    let info = c.info();
    let measured = LIVE.load(Relaxed) - before;
    let inline = size_of_val(&c) + size_of_val(&r);
    let total = measured + inline as isize;
    println!(
        "48 kHz, {} real / {} total voices, 16 × 16384 stereo frames. Base {base} B, engine info {} B, live Rust heap {measured} B + inline {inline} B = {total} B",
        info.max_real_voices, info.max_virtual_voices, info.memory_bytes
    );
    assert_eq!(info.capabilities & 0x07ff_0000, 0x07ff_0000);
    assert!(info.memory_bytes <= 16 << 20 && total > 0 && total <= 16 << 20);
}
