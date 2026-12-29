use super::*;
use klang_core::{abi::*, defaults, engine as core_engine};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::process::Command;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

const HEADER: &str = include_str!("../include/klang.h");

fn header_without_comments() -> String {
    let mut text = String::new();
    let mut rest = HEADER;
    while let Some((before, after)) = rest.split_once("/*") {
        text.push_str(before);
        rest = after.split_once("*/").unwrap().1;
    }
    text + rest
}

/// Compiles klang.h with the system C compiler and compares every constant, offset and size.
#[test]
fn header_and_rust_agree_on_layout_and_constants() {
    let mut program = String::from(
        "#include <stddef.h>\n#include <stdio.h>\n#include \"klang.h\"\nint main(void) {\n",
    );
    let mut expected = String::new();
    for (name, value) in ABI_CONSTANTS {
        writeln!(program, "printf(\"{name} %lld\\n\", (long long){name});").unwrap();
        writeln!(expected, "{name} {value}").unwrap();
    }
    for item in ABI_STRUCTS {
        let name = item.name;
        writeln!(program, "printf(\"{name} %zu\\n\", sizeof({name}));").unwrap();
        writeln!(expected, "{name} {}", item.size).unwrap();
        for field in item.fields {
            let f = field.name;
            writeln!(
                program,
                "printf(\"{name}.{f} %zu %zu\\n\", offsetof({name}, {f}), sizeof((({name}*)0)->{f}));"
            )
            .unwrap();
            writeln!(expected, "{name}.{f} {} {}", field.offset, field.size).unwrap();
        }
    }
    program.push_str("return 0; }\n");

    let dir = std::env::temp_dir().join(format!("klang-abi-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (source, binary) = (dir.join("abi.c"), dir.join("abi"));
    std::fs::write(&source, program).unwrap();
    let include = concat!(env!("CARGO_MANIFEST_DIR"), "/include");
    let built = Command::new("cc")
        .args([
            "-std=c11", "-Wall", "-Wextra", "-Werror", "-I", include, "-o",
        ])
        .args([&binary, &source])
        .status();
    let Ok(built) = built else {
        eprintln!("skipped: no C compiler named cc");
        return;
    };
    assert!(built.success());
    let output = Command::new(&binary).output().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let actual = String::from_utf8(output.stdout)
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(actual, expected);
}

#[test]
fn header_has_nothing_rust_lacks() {
    let header = header_without_comments();
    let known: Vec<&str> = ABI_CONSTANTS.iter().map(|(name, _)| *name).collect();
    for line in header.split([',', '{', '\n']) {
        if let Some((name, _)) = line.trim().split_once(" = ")
            && name.starts_with("KLANG_")
            && !name.starts_with("KLANG_STATUS_")
        {
            assert!(known.contains(&name), "{name} is missing in Rust");
        }
    }
    assert_eq!(
        header.matches("typedef struct Klang").count(),
        ABI_STRUCTS.len()
    );
    let statuses: Vec<i32> = header
        .lines()
        .filter_map(|line| line.trim().strip_prefix("KLANG_STATUS_")?.split_once(" = "))
        .filter_map(|(_, value)| value.trim_end_matches(',').parse().ok())
        .collect();
    assert_eq!(statuses, (0..14).map(|code| -code).collect::<Vec<i32>>());
    assert_eq!(KlangStatus::NotImplemented as i32, -13);
}

fn c_signatures() -> BTreeMap<String, String> {
    let c_type = |text: &str| {
        let base = text
            .replace("const ", "")
            .replace('*', "")
            .trim()
            .to_owned();
        let base = match base.as_str() {
            "uint32_t" => "u32",
            "uint64_t" => "u64",
            "int32_t" => "i32",
            "float" => "f32",
            "void" => "c_void",
            "char" => "c_char",
            other => other,
        }
        .to_owned();
        match (text.contains('*'), text.contains("const ")) {
            (true, true) => format!("*const {base}"),
            (true, false) => format!("*mut {base}"),
            _ => base,
        }
    };
    header_without_comments()
        .lines()
        .filter_map(|line| line.strip_prefix("KLANG_API "))
        .map(|line| {
            let (left, args) = line.trim_end_matches(");").split_once('(').unwrap();
            let (result, name) = left.rsplit_once(' ').unwrap();
            let args: Vec<String> = args
                .split(", ")
                .filter(|arg| *arg != "void")
                .map(|arg| {
                    let (kind, name) = arg.rsplit_once(' ').unwrap();
                    format!("{name}: {}", c_type(kind))
                })
                .collect();
            let result = if result == "void" {
                String::new()
            } else {
                c_type(result)
            };
            (
                name.to_owned(),
                format!("({}) {result}", args.join(", ")).trim().to_owned(),
            )
        })
        .collect()
}

fn rust_signatures() -> BTreeMap<String, String> {
    let source = [
        include_str!("acoustics.rs"),
        include_str!("assets.rs"),
        include_str!("engine.rs"),
        include_str!("library.rs"),
        include_str!("mixer.rs"),
        include_str!("music.rs"),
        include_str!("telemetry.rs"),
        include_str!("voices.rs"),
        include_str!("exports/admission.rs"),
        include_str!("exports/live.rs"),
        include_str!("exports/media.rs"),
        include_str!("exports/modulation.rs"),
        include_str!("exports/portals.rs"),
        include_str!("exports/soundfield.rs"),
    ]
    .concat();
    // Independent of line breaks, so rustfmt may wrap signatures as it likes.
    let source = source.split_whitespace().collect::<Vec<_>>().join(" ");
    source
        .split("extern \"C\" fn ")
        .skip(1)
        .filter(|text| text.starts_with("klang_"))
        .map(|text| {
            let (name, rest) = text.split_once('{').unwrap().0.split_once('(').unwrap();
            let (args, result) = rest.rsplit_once(')').unwrap();
            let args: Vec<&str> = args
                .split(',')
                .map(|arg| arg.trim().trim_start_matches('_'))
                .filter(|arg| !arg.is_empty())
                .collect();
            let result = result.trim().trim_start_matches("-> ");
            (
                name.to_owned(),
                format!("({}) {result}", args.join(", ")).trim().to_owned(),
            )
        })
        .collect()
}

#[test]
fn header_and_rust_agree_on_every_signature() {
    let (c, rust) = (c_signatures(), rust_signatures());
    assert_eq!(c, rust);
    assert_eq!(c.len(), 81);
    assert!(c.contains_key("klang_engine_set_output_rate"));
    assert_eq!(ABI_STRUCTS.len(), 41);
}

fn new_engine() -> KlangEngineHandle {
    let mut handle = 0;
    // SAFETY: valid locals.
    let status = unsafe { klang_engine_create(&core_engine::default_config(), &mut handle) };
    assert_eq!(status, KlangStatus::Ok);
    handle
}

fn render_block(handle: KlangEngineHandle) -> (KlangStatus, [f32; 128]) {
    let mut out = [f32::NAN; 128];
    // SAFETY: 64 stereo frames.
    let status = unsafe { klang_engine_render_interleaved_f32(handle, out.as_mut_ptr(), 64, 2) };
    (status, out)
}

/// The slot table is shared by the whole process, so tests with engines take turns.
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    // Whatever a failed test left behind.
    klang_shutdown();
    turn
}

#[test]
fn tiers_validate_wire_values_and_share_the_existing_config_layout() {
    let _turn = turn();
    assert_eq!(size_of::<KlangEngineConfig>(), 96);
    assert_eq!(core::mem::offset_of!(KlangEngineConfig, tier), 64);
    assert_ne!(klang_capabilities() & u64::from(KLANG_CAP_TIERS), 0);
    let mut config = core_engine::default_config();
    assert_eq!(config.tier, KLANG_TIER_FULL);
    config.tier = 3;
    let mut engine = 42;
    assert_eq!(
        // SAFETY: both pointers refer to live, correctly aligned locals.
        unsafe { klang_engine_create(&config, &mut engine) },
        KlangStatus::InvalidArgument
    );
    assert_eq!(engine, 0);
    config.tier = KLANG_TIER_HANDHELD_LITE;
    for version in [0x0001_0000, 0x0001_0001] {
        config.abi_version = version;
        // The first reserved word still has to be zero for these hosts.
        assert_eq!(core_engine::validate(&config), KlangStatus::InvalidArgument);
    }
    config.abi_version = KLANG_ABI_VERSION;
    // SAFETY: same locals.
    ok(unsafe { klang_engine_create(&config, &mut engine) });
    assert_eq!(
        klang_engine_set_tier(engine, u32::MAX),
        KlangStatus::InvalidArgument
    );
    for raw in [
        KLANG_TIER_HANDHELD_LITE,
        KLANG_TIER_ULTRA_COMPACT,
        KLANG_TIER_FULL,
    ] {
        ok(klang_engine_set_tier(engine, raw));
        ok(render_block(engine).0);
        assert_eq!(
            slots::with_controller(engine, |c| Ok(c.tier() as u32)),
            Ok(raw)
        );
    }
    ok(klang_engine_destroy(engine));
    assert_eq!(klang_engine_set_tier(engine, 3), KlangStatus::InvalidEngine);
}

#[test]
fn device_rate_requires_a_live_engine_and_idle_renderer() {
    let _turn = turn();
    let engine = new_engine();
    assert_ne!(klang_capabilities() & u64::from(KLANG_CAP_OUTPUT_RATE), 0);
    assert_ne!(klang_capabilities() & u64::from(KLANG_CAP_CLIP_END_FADE), 0);
    assert_eq!(
        klang_engine_set_output_rate(engine, 0),
        KlangStatus::InvalidArgument
    );
    let (slot, version) = slots::resolve(engine).unwrap();
    let busy = slot
        .renderer
        .enter(u64::from(version), |_| {
            klang_engine_set_output_rate(engine, 44100)
        })
        .unwrap();
    assert_eq!(busy, KlangStatus::RenderBusy);
    ok(klang_engine_set_output_rate(engine, 44100));
    ok(render_block(engine).0);
    ok(klang_engine_destroy(engine));
    assert_eq!(
        klang_engine_set_output_rate(engine, 48000),
        KlangStatus::InvalidEngine
    );
}

#[test]
fn handles_survive_misuse() {
    let _turn = turn();
    // Stale and made-up handles give silence and an error.
    let first = new_engine();
    assert_eq!(render_block(first), (KlangStatus::Ok, [0.0; 128]));
    assert_eq!(klang_engine_destroy(first), KlangStatus::Ok);
    assert_eq!(klang_engine_destroy(first), KlangStatus::InvalidEngine);
    for stale in [first, 0, 1, u64::MAX, 9 << 32 | 99] {
        assert_eq!(
            render_block(stale),
            (KlangStatus::InvalidEngine, [0.0; 128])
        );
        assert_eq!(klang_engine_update(stale), KlangStatus::InvalidEngine);
    }

    // Slot reuse does not revive the old handle.
    let second = new_engine();
    assert_ne!(first, second);
    assert_eq!(render_block(first).0, KlangStatus::InvalidEngine);

    // Null and out-of-range arguments.
    // SAFETY: null pointers are part of the contract under test.
    unsafe {
        let render = klang_engine_render_interleaved_f32;
        assert_eq!(
            render(second, core::ptr::null_mut(), 64, 2),
            KlangStatus::NullPointer
        );
        let mut sample = 0.0;
        assert_eq!(
            render(second, &mut sample, 1, 0),
            KlangStatus::InvalidArgument
        );
        assert_eq!(
            render(second, &mut sample, 1, 9),
            KlangStatus::InvalidArgument
        );
        let mut voice = 7;
        let command = defaults::voice_command();
        let none = core::ptr::null();
        assert_eq!(
            klang_voice_play(second, &command, none, &mut voice),
            KlangStatus::InvalidHandle,
            "the default command names no clip"
        );
        assert_eq!(voice, 0);
        assert_eq!(
            klang_voice_play(second, core::ptr::null(), none, &mut voice),
            KlangStatus::NullPointer
        );
    }

    // The table is finite, and shutdown empties it.
    let more: Vec<_> = (1..KLANG_MAX_ENGINES).map(|_| new_engine()).collect();
    let mut extra = 7;
    // SAFETY: valid locals.
    let status = unsafe { klang_engine_create(&core_engine::default_config(), &mut extra) };
    assert_eq!((status, extra), (KlangStatus::CapacityExceeded, 0));
    klang_shutdown();
    assert!(
        more.iter()
            .all(|handle| render_block(*handle).0 == KlangStatus::InvalidEngine)
    );

    // Destroying while another thread renders is safe and ends in a clean error.
    for _ in 0..50 {
        let handle = new_engine();
        let audio = std::thread::spawn(move || {
            let mut blocks = 0;
            while render_block(handle).0 == KlangStatus::Ok {
                blocks += 1;
            }
            blocks
        });
        std::thread::sleep(std::time::Duration::from_micros(200));
        assert_eq!(klang_engine_destroy(handle), KlangStatus::Ok);
        audio.join().unwrap();
    }
}

#[track_caller]
fn ok(status: KlangStatus) {
    assert_eq!(status, KlangStatus::Ok);
}

fn play_command(source_kind: u32, source: u64) -> KlangVoiceCommand {
    KlangVoiceCommand {
        source_kind,
        source,
        ..defaults::voice_command()
    }
}

fn strike() -> KlangModalTrigger {
    KlangModalTrigger {
        striker_material: KLANG_MATERIAL_WOOD_HARD,
        target_material: KLANG_MATERIAL_HEAVY_STEEL,
        velocity_mps: 3.0,
        mass_kg: 0.5,
        hardness: 0.7,
        strike_position: 0.3,
        size_scale: 1.0,
        damping_scale: 1.0,
        brightness: 1.0,
        gain: 1.0,
        ..Default::default()
    }
}

fn stream(handle: KlangEngineHandle, channels: u32) -> KlangPcmStreamId {
    let desc = KlangPcmStreamDesc {
        struct_size: size_of::<KlangPcmStreamDesc>() as u32,
        sample_rate: 48_000,
        channels,
        capacity_frames: 4_096,
        target_latency_ms: 10.0,
        ..Default::default()
    };
    let mut id = 0;
    // SAFETY: valid locals.
    ok(unsafe { klang_pcm_stream_create(handle, &desc, &mut id) });
    id
}

/// Every function that takes an engine, with sound arguments if `good`, otherwise null ones.
/// Returns its name and answer. `ids` are clip, patch, stream, voice and track.
fn call_everything(
    engine: KlangEngineHandle,
    good: bool,
    ids: [u64; 5],
) -> Vec<(&'static str, KlangStatus)> {
    fn pick<T>(good: bool, value: &T) -> *const T {
        if good { value } else { null() }
    }
    fn pick_mut<T>(good: bool, value: &mut T) -> *mut T {
        if good { value } else { null_mut() }
    }
    let [clip, patch, stream, voice, track] = ids;
    let pcm = [0.0f32; 64];
    let clip_desc = KlangClipDesc {
        struct_size: size_of::<KlangClipDesc>() as u32,
        format: KLANG_FORMAT_F32,
        channels: 1,
        sample_rate: 48_000,
        frame_count: 64,
        ..Default::default()
    };
    let stream_desc = KlangPcmStreamDesc {
        struct_size: size_of::<KlangPcmStreamDesc>() as u32,
        sample_rate: 48_000,
        channels: 1,
        capacity_frames: 1_024,
        ..Default::default()
    };
    let mut patch_desc = KlangSynthPatchDesc {
        struct_size: size_of::<KlangSynthPatchDesc>() as u32,
        mode_count: 1,
        base_material: KLANG_MATERIAL_HEAVY_STEEL,
        ..Default::default()
    };
    patch_desc.freq_hz[0] = 440.0;
    patch_desc.t60_s[0] = 0.5;
    patch_desc.gain[0] = 1.0;
    patch_desc.reference_mass_kg = 1.0;
    let track_desc = KlangMusicTrackDesc {
        struct_size: size_of::<KlangMusicTrackDesc>() as u32,
        stem_count: 1,
        marker_count: 1,
        bus: KLANG_BUS_MUSIC,
        bpm: 120.0,
        beats_per_bar: 4,
        beat_unit: 4,
        subdivisions: 1,
        stems: [clip, 0, 0, 0, 0, 0, 0, 0],
        stem_gain: [1.0; 8],
        ..Default::default()
    };
    let marker = KlangMusicMarker {
        marker_id: 1,
        ..Default::default()
    };
    let spatial = defaults::spatial();
    let trigger = strike();
    let continuous = KlangContinuousSynthParams {
        model: KLANG_CONTINUOUS_WIND,
        flow_rate_lps: 10.0,
        gain: 0.5,
        ..Default::default()
    };
    let play_clip = play_command(KLANG_SOURCE_CLIP, clip);
    let play_modal = play_command(KLANG_SOURCE_MODAL, patch);
    let play_continuous = play_command(KLANG_SOURCE_CONTINUOUS, 0);
    let mut stop = KlangVoiceCommand {
        kind: KLANG_VOICE_CMD_STOP,
        voice,
        ..defaults::voice_command()
    };
    let listener = KlangListenerParams {
        forward: [0.0, 0.0, 1.0],
        up: [0.0, 1.0, 0.0],
        head_radius_m: 0.0875,
        ..Default::default()
    };
    let room = KlangAcousticState {
        rt60_s: 1.0,
        hf_ratio: 0.5,
        transmission_lpf_hz: 20_000.0,
        ..Default::default()
    };
    let curve = [1.0f32; KLANG_ROLLOFF_CURVE_POINTS as usize];
    let bus = KlangBusParams {
        gain: 1.0,
        width: 1.0,
        ..Default::default()
    };
    let send = KlangSendParams {
        gain: 0.5,
        ..Default::default()
    };
    let effect = defaults::dsp(KLANG_DSP_DELAY).unwrap();
    let value = KlangParamValue {
        param: KLANG_TARGET_BUS << 24 | KLANG_BUS_SFX << 16 | KLANG_BUS_P_GAIN,
        value: 0.5,
    };
    let snapshot = KlangSnapshotTransition {
        weight: 1.0,
        duration_ms: 10.0,
        curve: KLANG_FADE_S_CURVE,
        ..Default::default()
    };
    let clock = KlangMusicClockDesc {
        bpm: 120.0,
        beats_per_bar: 4,
        beat_unit: 4,
        subdivisions: 1,
        ..Default::default()
    };
    let transition = KlangMusicTransition {
        track,
        ..Default::default()
    };
    let (mut id, mut count, mut sample) = (7u64, 7u32, 0u64);
    let mut info = KlangEngineInfo::default();
    let mut state = KlangVoiceState::default();
    let mut position = KlangMusicPosition::default();
    let mut telemetry = KlangTelemetrySnapshot::default();
    let mut event = KlangEvent::default();
    let mut meter = KlangMeterFrame::default();
    let mut envelope = KlangVoiceEnvelope::default();
    let mut answers = Vec::new();
    macro_rules! call {
        ($name:ident($($arg:expr),*)) => {{
            #[allow(unused_unsafe)]
            // SAFETY: every pointer is null or a valid local of the stated length.
            let status = unsafe { $name(engine, $($arg),*) };
            answers.push((stringify!($name), status));
        }};
    }
    let g = good;
    call!(klang_engine_get_info(pick_mut(g, &mut info)));
    call!(klang_engine_get_sample_clock(pick_mut(g, &mut sample)));
    let pcm_pointer = if g { pcm.as_ptr() } else { null() };
    call!(klang_clip_create(
        pick(g, &clip_desc),
        pcm_pointer.cast(),
        pick_mut(g, &mut id)
    ));
    call!(klang_synth_patch_create(
        pick(g, &patch_desc),
        pick_mut(g, &mut id)
    ));
    call!(klang_pcm_stream_create(
        pick(g, &stream_desc),
        pick_mut(g, &mut id)
    ));
    call!(klang_pcm_stream_write_f32(
        stream,
        pcm_pointer,
        32,
        pick_mut(g, &mut count)
    ));
    call!(klang_voice_play(
        pick(g, &play_clip),
        pick(g, &spatial),
        pick_mut(g, &mut id)
    ));
    call!(klang_voice_play_modal(
        pick(g, &play_modal),
        null(),
        pick(g, &trigger),
        pick_mut(g, &mut id)
    ));
    call!(klang_voice_play_continuous(
        pick(g, &play_continuous),
        null(),
        pick(g, &continuous),
        pick_mut(g, &mut id)
    ));
    call!(klang_voice_strike_modal(voice, pick(g, &trigger)));
    call!(klang_voice_set_spatial(
        pick(g, &voice),
        pick(g, &spatial),
        1
    ));
    call!(klang_voice_get_state(voice, pick_mut(g, &mut state)));
    call!(klang_voice_submit(
        pick_mut(g, &mut stop),
        1,
        pick_mut(g, &mut count)
    ));
    call!(klang_engine_set_listener(pick(g, &listener)));
    call!(klang_engine_set_acoustic_state(0, pick(g, &room)));
    call!(klang_engine_set_rolloff_curve(
        0,
        if g { curve.as_ptr() } else { null() },
        KLANG_ROLLOFF_CURVE_POINTS
    ));
    call!(klang_bus_set_params(KLANG_BUS_SFX, pick(g, &bus)));
    call!(klang_bus_set_send(
        KLANG_BUS_SFX,
        KLANG_BUS_REVERB_SEND,
        pick(g, &send)
    ));
    call!(klang_bus_set_dsp(KLANG_BUS_DELAY_SEND, 0, pick(g, &effect)));
    call!(klang_engine_set_params(pick(g, &value), 1, 10.0));
    call!(klang_snapshot_define(3, pick(g, &value), 1));
    call!(klang_snapshot_apply(3, pick(g, &snapshot)));
    if g {
        call!(klang_music_set_clock(&clock));
        call!(klang_music_set_clock(null()));
        call!(klang_bus_set_parent(9, KLANG_BUS_SFX));
        call!(klang_engine_update());
    }
    call!(klang_music_track_create(
        pick(g, &track_desc),
        pick(g, &marker),
        pick_mut(g, &mut id)
    ));
    call!(klang_music_transition(pick(g, &transition)));
    call!(klang_music_get_position(pick_mut(g, &mut position)));
    call!(klang_engine_get_telemetry(pick_mut(g, &mut telemetry)));
    call!(klang_engine_poll_events(
        pick_mut(g, &mut event),
        1,
        pick_mut(g, &mut count)
    ));
    call!(klang_engine_read_meters(
        pick_mut(g, &mut meter),
        1,
        pick_mut(g, &mut count)
    ));
    call!(klang_engine_read_voice_envelopes(
        pick_mut(g, &mut envelope),
        1,
        pick_mut(g, &mut count)
    ));
    if g {
        // These take ids from the caller away again.
        call!(klang_music_set_stem_gain(track, 0, 0.5, 5.0, 0));
        call!(klang_pcm_stream_end(stream));
        call!(klang_music_track_destroy(track));
        call!(klang_pcm_stream_destroy(stream));
        call!(klang_synth_patch_destroy(patch));
        call!(klang_clip_destroy(clip));
        call!(klang_engine_stop_all(5.0));
    }
    answers
}

/// A clip, a patch, a stream, a ringing modal voice and a track.
fn furnish(engine: KlangEngineHandle) -> [u64; 5] {
    let pcm = [0.1f32; 4_800];
    let clip_desc = KlangClipDesc {
        struct_size: size_of::<KlangClipDesc>() as u32,
        format: KLANG_FORMAT_F32,
        channels: 1,
        sample_rate: 48_000,
        frame_count: pcm.len() as u64,
        ..Default::default()
    };
    let mut patch_desc = KlangSynthPatchDesc {
        struct_size: size_of::<KlangSynthPatchDesc>() as u32,
        mode_count: 1,
        base_material: KLANG_MATERIAL_HEAVY_STEEL,
        ..Default::default()
    };
    patch_desc.freq_hz[0] = 440.0;
    patch_desc.t60_s[0] = 0.5;
    patch_desc.gain[0] = 1.0;
    patch_desc.reference_mass_kg = 1.0;
    let [mut clip, mut patch, mut voice, mut track] = [0; 4];
    // SAFETY: valid locals.
    unsafe {
        ok(klang_clip_create(
            engine,
            &clip_desc,
            pcm.as_ptr().cast(),
            &mut clip,
        ));
        ok(klang_synth_patch_create(engine, &patch_desc, &mut patch));
        ok(klang_voice_play_modal(
            engine,
            &play_command(KLANG_SOURCE_MODAL, patch),
            null(),
            &strike(),
            &mut voice,
        ));
        let track_desc = KlangMusicTrackDesc {
            struct_size: size_of::<KlangMusicTrackDesc>() as u32,
            stem_count: 1,
            bus: KLANG_BUS_MUSIC,
            bpm: 120.0,
            beats_per_bar: 4,
            beat_unit: 4,
            subdivisions: 1,
            stems: [clip, 0, 0, 0, 0, 0, 0, 0],
            stem_gain: [1.0; 8],
            ..Default::default()
        };
        ok(klang_music_track_create(
            engine,
            &track_desc,
            null(),
            &mut track,
        ));
    }
    [clip, patch, stream(engine, 1), voice, track]
}

#[test]
fn every_function_works_and_refuses_null_and_dead_engines() {
    let _turn = turn();
    let engine = new_engine();
    let ids = furnish(engine);
    // Null first, because that must change nothing.
    for (name, status) in call_everything(engine, false, ids) {
        assert_eq!(status, KlangStatus::NullPointer, "{name}");
    }
    for (name, status) in call_everything(engine, true, ids) {
        assert_eq!(status, KlangStatus::Ok, "{name}");
    }
    ok(render_block(engine).0);
    ok(klang_engine_destroy(engine));
    for (name, status) in call_everything(engine, true, ids) {
        assert_eq!(status, KlangStatus::InvalidEngine, "{name}");
    }
    // Ids of another engine are stale in this one.
    let other = new_engine();
    let mut state = KlangVoiceState::default();
    // SAFETY: valid locals.
    let status = unsafe { klang_voice_get_state(other, ids[3], &mut state) };
    assert_eq!(status, KlangStatus::InvalidHandle);
    ok(klang_engine_destroy(other));
}

/// Every function of ABI 1.1 that takes an engine, as in [`call_everything`], with the capability bit
/// that switches it on. `voice` is a live voice.
fn call_v11(
    engine: KlangEngineHandle,
    good: bool,
    voice: KlangVoiceId,
) -> Vec<(&'static str, u32, KlangStatus)> {
    fn pick<T>(good: bool, value: &T) -> *const T {
        if good { value } else { null() }
    }
    fn pick_mut<T>(good: bool, value: &mut T) -> *mut T {
        if good { value } else { null_mut() }
    }
    let g = good;
    let soundfield = defaults::soundfield();
    let coefficients = vec![0.0f32; 9 * 128];
    let table = KlangHrtfTableDesc {
        struct_size: size_of::<KlangHrtfTableDesc>() as u32,
        sample_rate: 48_000,
        order: 2,
        taps: 128,
        flags: KLANG_HRTF_FLAG_SYMMETRIC,
        latency_frames: 40.0,
        head_radius_m: 0.0875,
        reserved: 0,
    };
    let hdr = defaults::hdr();
    let rules = defaults::event_rules();
    let route = KlangModRoute {
        source: mod_source(KLANG_MOD_SOURCE_CONSTANT, 0),
        target: KLANG_MOD_GAIN_DB,
        layer_mask: 1,
        curve: KLANG_CURVE_LINEAR,
        ..Default::default()
    };
    let instance = KlangInstanceDesc {
        struct_size: size_of::<KlangInstanceDesc>() as u32,
        source_kind: KLANG_SOURCE_MODAL,
        bus: KLANG_BUS_SFX,
        gain: 1.0,
        ..Default::default()
    };
    let spatial = defaults::spatial();
    let value = KlangParamValue {
        param: 0,
        value: 0.5,
    };
    let points = [1.0f32; KLANG_CURVE_POINTS as usize];
    let rtpc = KlangRtpcDesc {
        struct_size: size_of::<KlangRtpcDesc>() as u32,
        max_value: 1.0,
        ..Default::default()
    };
    let modulator = defaults::modulator(KLANG_MODULATOR_LFO).unwrap();
    let streaming = defaults::streaming();
    let encoded = |storage| KlangEncodedClipDesc {
        struct_size: size_of::<KlangEncodedClipDesc>() as u32,
        storage,
        channels: 1,
        sample_rate: 48_000,
        rms_db: -20.0,
        frame_count: 505,
        ..Default::default()
    };
    let (block, file) = (
        encoded(KLANG_STORAGE_ADPCM_RAM),
        encoded(KLANG_STORAGE_VORBIS_STREAM),
    );
    let adpcm = [0u8; 256];
    let path = c"/klang/there/is/no/such/file.ogg";
    let portal = KlangPortalDesc {
        id: 1,
        room_a: 1,
        room_b: 2,
        right: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        half_width_m: 0.5,
        half_height_m: 1.0,
        openness: 1.0,
        ..Default::default()
    };
    let (portal_id, openness, room) = (1u32, 0.5f32, 1u32);
    let (mut id, mut count) = (7u64, 7u32);
    let mut admission = KlangAdmission::default();
    let mut path_info = KlangPathInfo::default();
    let mut stats = KlangEngineStats::default();
    let mut record = KlangVoiceRecord::default();
    let mut answers = Vec::new();
    macro_rules! call {
        ($bit:ident, $name:ident($($arg:expr),*)) => {{
            #[allow(unused_unsafe)]
            // SAFETY: every pointer is null or a valid local of the stated length.
            let status = unsafe { $name(engine, $($arg),*) };
            answers.push((stringify!($name), $bit, status));
        }};
    }
    call!(
        KLANG_CAP_SOUNDFIELD,
        klang_engine_set_soundfield(pick(g, &soundfield))
    );
    call!(
        KLANG_CAP_HRTF_TABLE,
        klang_engine_set_hrtf_table(
            &table,
            if g { coefficients.as_ptr() } else { null() },
            coefficients.len() as u32
        )
    );
    call!(KLANG_CAP_HDR, klang_engine_set_hdr(pick(g, &hdr)));
    call!(
        KLANG_CAP_EVENT_INSTANCES,
        klang_event_define(0, pick(g, &rules), pick(g, &route), 1)
    );
    call!(
        KLANG_CAP_EVENT_INSTANCES,
        klang_instance_begin(
            pick(g, &instance),
            pick(g, &spatial),
            pick_mut(g, &mut id),
            pick_mut(g, &mut admission)
        )
    );
    call!(
        KLANG_CAP_MODULATION,
        klang_instance_set_rtpcs(id, pick(g, &value), 1)
    );
    call!(
        KLANG_CAP_MODULATION,
        klang_curve_define(
            0,
            if g { points.as_ptr() } else { null() },
            KLANG_CURVE_POINTS
        )
    );
    call!(KLANG_CAP_MODULATION, klang_rtpc_define(0, pick(g, &rtpc)));
    call!(
        KLANG_CAP_MODULATION,
        klang_modulator_define(0, pick(g, &modulator))
    );
    call!(
        KLANG_CAP_ENCODED_CLIPS,
        klang_engine_set_streaming(pick(g, &streaming))
    );
    call!(
        KLANG_CAP_ENCODED_CLIPS,
        klang_clip_create_encoded(
            pick(g, &block),
            if g { adpcm.as_ptr().cast() } else { null() },
            adpcm.len() as u64,
            pick_mut(g, &mut id)
        )
    );
    call!(
        KLANG_CAP_ENCODED_CLIPS,
        klang_clip_create_file(
            pick(g, &file),
            if g { path.as_ptr() } else { null() },
            0,
            0,
            pick_mut(g, &mut id)
        )
    );
    call!(KLANG_CAP_PORTALS, klang_portal_update(pick(g, &portal), 1));
    call!(
        KLANG_CAP_PORTALS,
        klang_portal_set_openness(pick(g, &portal_id), pick(g, &openness), 1)
    );
    call!(
        KLANG_CAP_PORTALS,
        klang_voice_set_room(pick(g, &voice), pick(g, &room), 1)
    );
    call!(
        KLANG_CAP_PORTALS,
        klang_voice_get_paths(
            voice,
            pick_mut(g, &mut path_info),
            1,
            pick_mut(g, &mut count)
        )
    );
    call!(
        KLANG_CAP_LIVE_TELEMETRY,
        klang_engine_get_stats(pick_mut(g, &mut stats))
    );
    call!(
        KLANG_CAP_LIVE_TELEMETRY,
        klang_engine_read_voices(pick_mut(g, &mut record), 1, pick_mut(g, &mut count))
    );
    if g {
        // Nothing here could be null.
        call!(
            KLANG_CAP_EVENT_INSTANCES,
            klang_polyphony_group_define(1, 4, KLANG_STEAL_OLDEST)
        );
        call!(
            KLANG_CAP_EVENT_INSTANCES,
            klang_instance_stop(u64::MAX, 5.0)
        );
        call!(KLANG_CAP_PORTALS, klang_listener_set_room(1));
        call!(
            KLANG_CAP_LIVE_TELEMETRY,
            klang_engine_set_live_telemetry(KLANG_LIVE_FLAG_STAGES)
        );
    }
    answers
}

/// The answer of a function of ABI 1.1 to a sound call depends on its capability bit alone.
#[track_caller]
fn assert_matches_capability(name: &str, bit: u32, status: KlangStatus) {
    let there = klang_capabilities() & u64::from(bit) != 0;
    assert_eq!(
        status != KlangStatus::NotImplemented,
        there,
        "{name}: {status:?}"
    );
}

#[test]
fn functions_of_v11_answer_as_their_capability_says() {
    let _turn = turn();
    let engine = new_engine();
    let voice = furnish(engine)[3];
    for (name, _, status) in call_v11(engine, false, voice) {
        assert_eq!(status, KlangStatus::NullPointer, "{name}");
    }
    let answers = call_v11(engine, true, voice);
    assert_eq!(answers.len() + 5, 79 - 52, "one more for every default");
    for (name, bit, status) in answers {
        assert_matches_capability(name, bit, status);
    }
    ok(render_block(engine).0);
    ok(klang_engine_update(engine));
    ok(klang_engine_destroy(engine));
    for (name, _, status) in call_v11(engine, true, voice) {
        assert_eq!(status, KlangStatus::InvalidEngine, "{name}");
    }

    macro_rules! default_of {
        ($bit:ident, $name:ident($($arg:expr),*), $type:ty) => {{
            let mut value = <$type>::default();
            // SAFETY: null or a valid local.
            let (null, status) = unsafe { ($name($($arg,)* null_mut()), $name($($arg,)* &mut value)) };
            assert_eq!(null, KlangStatus::NullPointer);
            assert_matches_capability(stringify!($name), $bit, status);
        }};
    }
    default_of!(
        KLANG_CAP_SOUNDFIELD,
        klang_soundfield_config_default(),
        KlangSoundfieldConfig
    );
    default_of!(KLANG_CAP_HDR, klang_hdr_config_default(), KlangHdrConfig);
    default_of!(
        KLANG_CAP_EVENT_INSTANCES,
        klang_event_rules_default(),
        KlangEventRules
    );
    default_of!(
        KLANG_CAP_MODULATION,
        klang_modulator_desc_default(KLANG_MODULATOR_LFO),
        KlangModulatorDesc
    );
    default_of!(
        KLANG_CAP_ENCODED_CLIPS,
        klang_streaming_config_default(),
        KlangStreamingConfig
    );
}

/// Rules 7 and 8 of SPEC 04 section 1.1.
#[test]
fn hosts_get_what_their_version_promised() {
    let _turn = turn();
    let create = |abi_version, max_real_voices| {
        let config = KlangEngineConfig {
            abi_version,
            max_real_voices,
            ..core_engine::default_config()
        };
        let mut engine = 0;
        // SAFETY: valid locals.
        let status = unsafe { klang_engine_create(&config, &mut engine) };
        if status == KlangStatus::Ok {
            ok(render_block(engine).0);
            ok(klang_engine_destroy(engine));
        }
        status
    };
    let (ok, refused) = (KlangStatus::Ok, KlangStatus::InvalidArgument);
    let mismatch = KlangStatus::AbiMismatch;
    assert_eq!(klang_abi_version(), 0x0001_0002);
    for (version, real_voices, expected) in [
        (0x0001_0000, 64, ok),
        (0x0001_0000, 128, ok),
        (0x0001_0000, 129, refused),
        (0x0001_0001, 129, ok),
        (0x0001_0001, 256, ok),
        (0x0001_0001, 257, refused),
        (0x0001_0002, 64, ok),
        (0x0001_0003, 64, mismatch),
        (0x0002_0000, 64, mismatch),
        (0x0000_0001, 64, mismatch),
    ] {
        let status = create(version, real_voices);
        assert_eq!(status, expected, "{version:#x} with {real_voices}");
    }
}

#[test]
fn render_by_handle_fills_or_silences() {
    let _turn = turn();
    let config = KlangEngineConfig {
        flags: KLANG_ENGINE_FLAG_TEST_TONE,
        ..core_engine::default_config()
    };
    let mut engine = 0;
    // SAFETY: valid locals.
    ok(unsafe { klang_engine_create(&config, &mut engine) });
    let mut out = [f32::NAN; 1_024];
    // More room than asked for: the rest is left alone.
    assert!(render_by_handle(engine, &mut out, 500, 2));
    assert!(out[..1_000].iter().any(|x| x.abs() > 0.05));
    assert!(out[1_000..].iter().all(|x| x.is_nan()));
    for (handle, frames, channels) in [
        (engine, 513, 2),
        (engine, usize::MAX, 2),
        (engine, 8, 0),
        (engine, 8, 9),
        (0, 512, 2),
        (engine + (1 << 32), 512, 2),
        (u64::MAX, 512, 2),
    ] {
        out.fill(f32::NAN);
        assert!(!render_by_handle(handle, &mut out, frames, channels));
        assert_eq!(out, [0.0; 1_024], "{handle} {frames} {channels}");
    }
    assert!(render_by_handle(engine, &mut [], 0, 2));
    ok(klang_engine_destroy(engine));
}

/// A feeder thread writes noise while the audio thread plays it: every sample arrives once.
#[test]
fn feeder_thread_reaches_the_speakers() {
    const FRAMES: usize = 200_000;
    let _turn = turn();
    let engine = new_engine();
    let id = stream(engine, 1);
    let mut voice = 0;
    let command = play_command(KLANG_SOURCE_PCM_STREAM, id);
    // SAFETY: valid locals.
    ok(unsafe { klang_voice_play(engine, &command, null(), &mut voice) });
    let pcm: Vec<f32> = (0..FRAMES as u32)
        .map(|i| (i.wrapping_mul(0x9E37_79B9) >> 16) as f32 / 262_144.0 + 0.01)
        .collect();
    let sent = AtomicUsize::new(0);
    let mut heard = Vec::new();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut rest = &pcm[..];
            while !rest.is_empty() {
                let (mut written, frames) = (0, rest.len().min(777) as u32);
                // SAFETY: `frames` samples are readable.
                ok(unsafe {
                    klang_pcm_stream_write_f32(engine, id, rest.as_ptr(), frames, &mut written)
                });
                rest = &rest[written as usize..];
                sent.store(FRAMES - rest.len(), Ordering::Release);
                std::hint::spin_loop();
            }
            ok(klang_pcm_stream_end(engine, id));
        });
        while heard.len() < FRAMES + 2_000 {
            // Never ahead of the feeder, because an underrun would fade.
            if sent.load(Ordering::Acquire) < (heard.len() + 1_024).min(FRAMES) {
                std::hint::spin_loop();
                continue;
            }
            let (status, block) = render_block(engine);
            ok(status);
            heard.extend(block.as_chunks::<2>().0.iter().map(|frame| frame[0]));
        }
    });
    // The voice fades in at first, so its beginning is found by a later sample.
    let start = heard.iter().position(|x| *x == pcm[1_000]).unwrap() - 1_000;
    let differing = (500..FRAMES)
        .filter(|i| heard[start + i] != pcm[*i])
        .count();
    assert_eq!(differing, 0);
    assert!(
        heard[start + FRAMES + 500..].iter().all(|x| *x == 0.0),
        "ends"
    );
    ok(klang_engine_destroy(engine));
}

/// Streams and engines may go away while a feeder is writing.
#[test]
fn feeders_lose_their_stream_cleanly() {
    let _turn = turn();
    for round in 0..50 {
        let engine = new_engine();
        let id = stream(engine, 2);
        let feeder = std::thread::spawn(move || {
            let pcm = [0.1f32; 64];
            loop {
                let mut written = 0;
                // SAFETY: 32 stereo frames.
                let status = unsafe {
                    klang_pcm_stream_write_f32(engine, id, pcm.as_ptr(), 32, &mut written)
                };
                if status != KlangStatus::Ok {
                    return status;
                }
            }
        });
        std::thread::sleep(std::time::Duration::from_micros(200));
        if round % 2 == 0 {
            ok(klang_pcm_stream_destroy(engine, id));
            assert_eq!(feeder.join().unwrap(), KlangStatus::InvalidHandle);
            // The slot comes back under a new id, and the old one stays dead.
            for _ in 0..40 {
                render_block(engine);
                ok(klang_engine_update(engine));
                let next = stream(engine, 2);
                assert_ne!(next, id);
                assert_eq!(klang_pcm_stream_end(engine, id), KlangStatus::InvalidHandle);
                ok(klang_pcm_stream_end(engine, next));
                ok(klang_pcm_stream_destroy(engine, next));
            }
            ok(klang_engine_destroy(engine));
        } else {
            ok(klang_engine_destroy(engine));
            assert_eq!(feeder.join().unwrap(), KlangStatus::InvalidEngine);
        }
    }
}
