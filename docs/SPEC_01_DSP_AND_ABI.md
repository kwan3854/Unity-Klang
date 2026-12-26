# SPEC 01: Real-time DSP engine and C ABI

Status: **frozen for Phase 2.** The code is normative where it exists: `native/klang-ffi/include/klang.h` for the ABI, `native/klang-core/src/lib.rs` for transport and reference kernels. This document fixes what the code cannot say yet. Values marked *measured* come from the committed code or its prototype on an Apple M4 Max with rustc 1.100.1.

**Live today** (`klang_capabilities()`): engine lifecycle, render, both rings, calibrated test tone, free-running music clock with beat and bar events, master limiter, LUFS and true-peak metering.
**Not yet:** clips, voices, synths, spatial, buses, rack, snapshots, music tracks, streams. Those calls check the engine handle and required pointers, zero their out handles and counts, and return `KLANG_STATUS_NOT_IMPLEMENTED`. The default-value functions already work.

---

## 1. Real-time invariants

### 1.1 Rules for everything reachable from `klang_engine_render_interleaved_f32`

| Rule | How |
|---|---|
| No heap | All memory is created on the control thread. Memory to free goes back through the retire ring (2.5). |
| No lock, no wait | Rings, mailboxes and one atomic swap for render ownership. No retry loops. |
| No syscall | Time comes from the CPU counter (`rt::ticks`), calibrated on the control thread. |
| No panic | Total functions only. Use `get`, `split_at_mut_checked`, masks, `max().min()`. `f32::clamp` with run-time bounds is banned: it panics when min > max. |
| Bounded work | Loops are bounded by constants or by lengths read once per call. |
| No `mul_add` in portable kernels | Without FMA hardware it calls libm. Allowed only inside a `target_feature` kernel. |

### 1.2 Threads

| Thread | May call | Sync |
|---|---|---|
| Control (any non-audio thread) | everything unmarked in `klang.h` | internal mutex the audio thread never touches |
| Audio (one per engine) | render only | a second concurrent caller gets silence and `RENDER_BUSY` |
| Feeder (one per PCM stream) | `klang_pcm_stream_write_f32`, `_end` | the stream's own ring |

Destroy closes the handle, waits for a render in progress, then frees. A stale handle returns `INVALID_ENGINE` and silence. This is what makes Unity domain reloads safe; call `klang_shutdown()` before each reload.

### 1.3 Proof, not convention

| Claim | Check | State |
|---|---|---|
| No reachable panic | Link with `verify-no-panic` (command in 9.3). Any panic path leaves an undefined symbol and the link fails. A deliberately added bounds check does fail it. | passes |
| No allocator, lock or syscall | The optimised render path calls only `log10`, `log10f`, `sin` and `bzero` outside itself. | inspected on AArch64 macOS |
| No heap at run time | `render_never_allocates_in_ten_thousand_callbacks` | passes |
| No data race | ThreadSanitizer on the ring, mailbox and handle tests | clean |

Phase 2 keeps the first and third checks green on every merge.

### 1.4 Numeric hygiene

- `FpGuard` sets flush-to-zero for the call and restores the caller's mode. Wasm has no such mode, so feedback paths there add ±1e-20.
- `sanitize` runs on every voice output, every bus output and the master input. On a hit it silences the bad samples, the caller **resets the state of the module that produced them**, and `sanitized_samples` rises. Any non-zero value is a bug.
- The last operation before output is a hard limit at the ceiling. NaN cannot pass it.

### 1.5 Quantum

Work is done in quanta of at most 64 frames whose edges sit on multiples of 64 of the sample clock, not on call boundaries. Output is therefore **bit-identical for any split into calls** (tested). Control values are computed at quantum edges and interpolated per sample.

---

## 2. Transport

### 2.1 Rings

`sync::ring`: wait-free SPSC, cached indices, all-or-nothing batches published with one release store.

| Ring | Entries | Entry | Slab | Reserved |
|---|---|---|---|---|
| Control → audio | 4,096 | ≤ 136 B | ≤ 557,056 B | last 256 for stop and release commands |
| Audio → control | 2,048 | 72 B | 147,456 B | last 256 for discrete events |

A full command ring returns `COMMAND_RING_FULL`; nothing is dropped silently. A full telemetry ring drops meters and envelopes first and counts them.

### 2.2 Commands (`engine::Command`)

Phase 2 adds these variants. Each stays within 136 B, enforced at compile time.

| Variant | Payload | May use reserve |
|---|---|---|
| `SetClock` (live) | `Option<MusicClock>` | no |
| `Voice` | `KlangVoiceCommand` | STOP, STOP_BUS |
| `Strike` | voice, `KlangModalTrigger` | no |
| `Graph` | parent `[u8; 32]`, order `[u8; 32]`, active mask | no |
| `Bus`, `Send`, `Dsp` | bus, slot, params struct | no |
| `Params` | up to 15 `KlangParamValue`, ramp | no |
| `SnapshotApply` | index, `KlangSnapshotTransition` | no |
| `Music` | `KlangMusicTransition` or stem gain | stop only |
| `Install` / `Retire` | slot, pointer to a control-built block (clip, patch, track, stream, curve, snapshot) | Retire |
| `StopAll` | fade | yes |

### 2.3 Mailboxes: continuous state does not go through the ring

At 144 fps with a 1,024-frame buffer, 3.07 game frames pass per block. 512 moving voices with spatial, acoustic and synth updates would need 4,719 entries; the ring has 3,840 to give. So continuous state uses `sync::mailbox` (triple buffer, newest value wins):

- per voice slot: `KlangSpatialParams`, `KlangAcousticState`, `KlangContinuousSynthParams`, each tagged with the voice generation;
- per engine: `KlangListenerParams`, listener room state, telemetry snapshot (audio → control).

Order rule: control writes the mailbox **before** pushing PLAY, so a voice never starts with stale parameters. The audio thread ignores a mailbox whose generation is not its own.

### 2.4 Telemetry

- Meters for active buses, and envelopes for voices with `EMIT_ENVELOPE`, at `telemetry_rate_hz` (default 60). Worst case 32 + 128 records × 60 = 9,600 per second, so the ring rides out a 187 ms main-thread stall before it drops any.
- Voice end is **also** stored in a per-slot atomic. Slot reuse reads that atomic, so a dropped event never leaks a voice.
- `klang_engine_update` drains the ring into control-side caches. The poll functions read those caches.

### 2.5 Retiring memory

Destroying a clip, patch, track or stream sends `Retire`. The audio thread fades its users over 5 ms, drops the last reference, and returns the pointer through a third SPSC ring sized to the sum of the configured capacities, so it cannot overflow. `klang_engine_update` frees it and, for clips, emits `CLIP_RELEASED`. Borrowed PCM may be freed only after that event.

---

## 3. Voices

### 3.1 Capacity and ids

512 virtual slots, 64 to 128 real voices, 32 extra **tail slots** that finish the fades of stolen voices. Id = generation (high 32 bits) | slot + 1. The control thread allocates ids, so `klang_voice_play` returns one at once. With all slots taken, PLAY replaces the slot with the lowest score below the new voice's, else returns `VOICE_LIMIT`.

### 3.2 States

`PENDING → REAL ⇄ VIRTUAL → ENDED`, with `PAUSED` reachable from REAL and VIRTUAL. `NEVER_VIRTUAL` voices are always real. `END_WHEN_INAUDIBLE` voices end where others would go virtual.

### 3.3 Stealing

Every 256 frames:

```
audibility_db = 20 log10(voice gain × bus gain chain × distance × occlusion × source RMS)
score         = audibility_db + 0.5 × priority + (3 if currently real)
```

- The best N scores are real. The 3 dB bonus stops two similar voices from swapping back and forth. Ties go to the older voice.
- Below −70 dB audibility a voice is virtual even when slots are free.
- Priority spans 127.5 dB, more than the 70 dB audible range, so 255 always beats 0, while neighbouring priorities can be outweighed by loudness.
- Source RMS is the current 256-frame value for real voices and the last known value for virtual ones (clips: a per-4,096-frame RMS table built on load).

A stolen voice moves to a tail slot and fades out over **5 ms equal-power (240 frames at 48 kHz)** while its replacement starts at once. A returning voice fades in the same way. If all tail slots are busy, the quietest tail is cut to a 64-frame fade.

### 3.4 Exact virtual playhead

`dsp::Playhead` is unsigned Q32.32 with integer arithmetic only. `advance(n, delta)` is the closed form of n single steps, pitch ramps and loop wraps included, so a virtual voice resumes on **exactly** the sample and fraction a real one would have reached (tested over 100,003 steps). Range: 2³² frames, 24.9 hours at 48 kHz.

| Source | While virtual |
|---|---|
| Clip | playhead advances in closed form |
| Modal | poles advance as zⁿ, same closed form |
| Continuous | parameters keep smoothing, phase restarts |
| PCM stream | ring keeps draining at playback rate, so live voice stays live |

### 3.5 Scheduling

- `start_sample` and `stop_sample` act on the exact frame. 0 means the next rendered frame for start, never for stop.
- A late start plays at once and emits `VOICE_LATE_START`. With `CATCH_UP` it also skips into the source by the lateness.
- Every start and stop has at least a 1 ms fade, unless the clip starts at frame 0 with no fade-in requested, or `HARD_CUT` is set.
- `quantize` moves the requested time to the music clock (7.2).

### 3.6 PCM streams and proximity voice

Own SPSC ring, power-of-two capacity up to 2¹⁸ frames. Playback starts once `target_latency_ms` is buffered. On underrun: 5 ms fade out, `PCM_UNDERRUN`, wait for the same prefill, 5 ms fade in. With `VOICE_CHAT`, clock drift is absorbed by resampling:

```
e     = (fill − target) / target, low-passed with T90 = 1 s
ratio = 1 + min(max(0.002 e, −0.005), 0.005)      // at most 8.6 cents
```

After that a stream voice takes the same path as any other voice: spatializer, occlusion, sends. Voice gate, 80 Hz high-pass, soft limit and envelope are in SPEC 02.

---

## 4. Voice signal path

```
source ─► resample ─► LP/HP SVF ─► gain × fade ─► spatializer ─► bus input
                                                      ├─► reverb send
                                                      └─► delay send
```

### 4.1 Resampler

Kernel: 4-point cubic Hermite (`dsp::hermite4`). At ratio 1 it is bit-exact. Alone it is **not** alias-free, so it runs inside this chain:

| Ratio (pitch × source rate / engine rate) | Path |
|---|---|
| ≤ 1 | Hermite |
| 1 to 2 | Hermite at 2× output rate, then a 47-tap Kaiser half-band (β = 8) |
| 2 to 8, with `PITCH_MIPS` | octave level ⌊log2 ratio⌋ of the source, then the row above |
| 2 to 8, without mips | as "1 to 2"; may alias |

`HQ_2X` stores a 2× prefiltered copy, which moves the images one octave up. *Measured*, unwanted energy in dBFS for a full-scale sine, worst of ratios 0.5, 0.75, 0.94, 1.06, 1.26, 1.50 and 1.90:

| Source | 1 kHz | 2 kHz | 4 kHz | 8 kHz | 12 kHz |
|---|---|---|---|---|---|
| plain | −91.7 | −73.5 | −55.0 | −35.7 | −24.0 |
| `HQ_2X` | −109.8 | −91.7 | −73.5 | −55.0 | −43.8 |

At ratio 2.6 with mips, `HQ_2X` measures −55.9 at 4 kHz and −35.9 at 8 kHz. The prototype used ideal 2× and octave filters for the stored copies, so build those with at least 80 dB of stopband.

`HQ_2X` is therefore the import default for tonal clips; plain is for noise-like Foley. Content pushed just past Nyquist by an upshift can fold back only into the half-band's transition band, at the top of the spectrum.

- Path changes during a pitch glide crossfade linearly over one quantum. The read position runs ahead by the half-band delay (23 samples at 2×), so both paths line up.
- Clips carry 4 guard frames at each end, and a wrapped copy at the loop point, so the inner loop has no branches.

### 4.2 Fades and smoothing

- `dsp::Fade`: equal-power sin(πt/2), S-curve t²(3 − 2t), linear. Fade-out is `gain(1 − t)`. Use equal-power between unrelated signals, and S-curve or linear between correlated ones (stems, snapshots).
- Gains ramp linearly per sample. Frequencies ramp in log2, levels in dB, both computed per quantum. Q, times and ratios ramp linearly.
- **Every attack, release and smoothing time is T90**: after that time 90 % of the step is done, coefficient `1 − exp(−ln 10 / (T × fs))` (`dsp::t90_coefficient`).

### 4.3 Clip bank

F32 or I16, mono or stereo, any rate from 8 to 192 kHz. I16 stays I16 in memory. `HQ_2X` doubles memory; `PITCH_MIPS` adds 87.5 % (½ + ¼ + ⅛). Long music and ambience stream through PCM streams.

---

## 5. Mixer and rack

### 5.1 Graph

32 buses. 0 to 7 are fixed: Master, Music, SFX, Foley, Voice, Ambience, ReverbSend, DelaySend. All fixed buses feed Master. Per bus:

```
Σ inputs ─► rack slot 0..7 ─► width/balance ─► fader ─► parent
                           └─ pre-fader sends      └─ post-fader sends (4 sends in total)
```

- Parent links, sends **and sidechain keys** form one graph. The control thread rejects cycles, sorts it, and ships parents and order in one command, so the audio thread switches at a quantum edge and never sees a half-built graph. Keys therefore have zero latency.
- Solo: when any bus is soloed, a bus is audible if it, an ancestor or a descendant is soloed. Return buses (6, 7) are always audible. Mute and solo ramp over 10 ms.
- Module memory is pooled at creation: 32 EQs, 32 dynamics (compressor, gate, ducker), 16 saturators or radios, 8 choruses, 4 delays, 4 reverbs. Beyond that: `CAPACITY_EXCEEDED`.
- Changing a slot's kind crossfades old and new over 20 ms. Bypass is a 10 ms wet ramp.

### 5.2 Parameters and snapshots

Every automatable value has one address: `KLANG_PARAM(target, bus, slot, index)`. RTPC curves run in C#, which sends results through `klang_engine_set_params`.

Active snapshots with weights wᵢ, W = Σ wᵢ (if W > 1, divide every wᵢ by W and set W = 1):

```
value = (1 − W) × base + Σ wᵢ × snapshotᵢ      // dB values in dB, Hz in log2, the rest linear
```

RTPC writes change `base`. A parameter that a snapshot does not list is untouched by it. Weights move along the S-curve or linear fade from the exact `start_sample`.

### 5.3 EQ4

Trapezoidal (zero-delay-feedback) SVF, `dsp::SvfCoefficients` and `dsp::Svf`. With g = tan(π f / fs), k = 1/Q, A = 10^(dB/40):

```
a1 = 1/(1 + g(g + k))   a2 = g a1   a3 = g a2
v3 = x − s2   v1 = a1 s1 + a2 v3   v2 = s2 + a2 s1 + a3 v3
s1 = 2 v1 − s1   s2 = 2 v2 − s2   y = m0 x + m1 v1 + m2 v2
```

| Type | g | k | m0, m1, m2 |
|---|---|---|---|
| Low-pass | g | k | 0, 0, 1 |
| High-pass | g | k | 1, −k, −1 |
| Band-pass (0 dB peak) | g | k | 0, k, 0 |
| Peak | g | k/A | 1, (k/A)(A² − 1), 0 |
| Low shelf | g/√A | k | 1, k(A − 1), A² − 1 |
| High shelf | g√A | k | A², k(1 − A)A, 1 − A² |

g, k and m glide per sample and a1 to a3 are recomputed per sample. That is what makes fast modulation zipper-free; it stays bounded with random cutoffs from 20 Hz to 20 kHz every quantum (tested). Cutoffs clamp to 10 Hz … 0.49 fs.

### 5.4 Compressor and gate

Detector on the key signal (own input or `key_bus`), after a key high-pass, stereo-linked by maximum. RMS mode averages power with a T90 window; peak mode uses |x|. Gain is computed every 8 samples and interpolated. With level x, threshold T, ratio R, knee W, all in dB:

```
d = x − T
reduction = 0                               if 2d < −W
          = (1/R − 1)(d + W/2)² / (2W)      if |2d| ≤ W and W > 0
          = (1/R − 1) d                     otherwise
```

Reduction is smoothed in dB: attack when it deepens, hold, then release. Output gain = reduction + makeup.
Gate: opens above the threshold, closes below threshold − hysteresis after the hold time, and rests at `range_db`.

### 5.5 Ducker

RMS (10 ms) of `key_bus` above the threshold sets the target to `duck_db` and restarts the hold timer; when the timer ends the target is 0 dB. The gain follows in dB with the attack and release T90. Default: −9 dB, 40 / 150 / 400 ms. Typical use: Voice ducks Music.

### 5.6 Reverb: FDN-8 with velvet-noise diffusion

```
in ─► low cut ─► pre-delay ─┬─► 6 early taps ─────────────────────────────► × early ─┐
                            └─► velvet L/R ─► FDN-8 ─► velvet decorrelation ► × late ─┴─► width ─► out
```

- **Lines** at 48 kHz and room size 1: `[1187, 1433, 1657, 1913, 2203, 2539, 2903, 3331]`, all prime, 17,166 samples (358 ms) in total. Scale with fs/48000 and room size 0.25 to 2.
- **Matrix**: orthonormal Hadamard (`dsp::hadamard8`), 24 additions and one scale. Left feeds the even lines and right the odd ones; outputs alternate in sign.
- **Decay per line** of length d: `y = g(1 − p)x + p y₁`, g = 10^(−3d / (fs · RT60)), and p from the closed form in `dsp::fdn_damping`, so that RT60 at 5 kHz is exactly RT60 × `HF_RATIO`. For a SPEC 02 damping frequency f_d use `HF_RATIO = 1 / (1 + (5000 / f_d)²)`, clamped to 0.1 … 1.
- *Measured* T30 against target: within 4 % at 250 Hz and 6 % at 5 kHz, for RT60 from 0.3 to 12 s.
- **Velvet noise**: 45 taps of ±1 per channel over 30 ms (1,500 per second), one per grid cell at a seeded random offset, −60 dB exponential envelope. `DIFFUSION` crossfades it with the dry feed.
- **Level**: late output × √(1 − ḡ²), with ḡ the mean line gain, keeps loudness steady as RT60 changes.
- **Moving between rooms**: gains, poles and taps ramp over `blend_ms`. A room-size change reads old and new line lengths and crossfades over 100 ms, so there is no pitch sweep. `MOD_DEPTH` moves four lines by up to 0.3 ms at 0.1 to 0.5 Hz to break up metallic tails.
- With `FOLLOW_ACOUSTICS`, RT60, pre-delay, HF ratio and the late gain come from the listener's `KlangAcousticState`. The six early taps of the reverb are off then: every spatial voice brings the reflections of its own place (`SPEC_02` section 3).

### 5.7 Delay

Up to 2 s per side, feedback ≤ 0.98. The feedback path is high-pass → low-pass → soft clip (5.8), so it cannot run away. Ping-pong crosses the feedback. Stereo and ping-pong modes crossfade time changes over 50 ms; tape mode glides the read head (T90 = 200 ms) with audible pitch bend, plus wow. `SYNC_BEATS` > 0 takes the time from the music clock.

### 5.8 Saturator, radio, chorus

- **Soft clip**: `x(27 + x²)/(27 + 9x²)`, limited to ±1 beyond |x| = 3. Runs at 2× with the resampler's half-band. Bias is added before the curve and its DC removed after.
- **Radio**: 4th-order SVF band-pass (300 to 3,400 Hz) → drive → sample-hold and bit reduction with dither → noise.
- **Chorus**: two Hermite-read taps per side around 12 ms, sine LFO, right side offset by `PHASE_DEG`.

### 5.9 Master limiter (`dsp::Limiter`, live)

```
true peak (8×, 32 taps) ─► required gain ─► sliding minimum ─► release ─► box ─► box ─► × delayed audio ─► hard limit
```

- Both box averages see only values at or below the gain the peak needs, so the ceiling holds by construction. Box sums are integers and cannot drift. Below the ceiling the limiter is bit-exact (tested).
- Latency 90 frames at 48 kHz (1.875 ms), reported by `klang_engine_get_info`.
- The detector aims 0.75 dB under the promised ceiling. *Measured* with an independent 32×, 128-tap meter, ceiling −0.3 dBTP, input 6 to 20 dB too hot:

| Input | 48 kHz | 96 kHz |
|---|---|---|
| White noise +12 dB | −0.50 dBTP | −0.68 |
| Sine 0.45 fs | −0.87 | −0.87 |
| Sine 0.4 fs | −1.00 | −1.00 |
| fs/4 at 45°, square, impulses | −1.04 or lower | −1.04 or lower |

  A common 4×, 16-tap detector with a 0.3 dB guard let the same noise through at **+0.95 dBTP**. Do not go back to it.

---

## 6. Metering

- `dsp::LoudnessMeter`: BS.1770 K-weighting computed for any sample rate. At 48 kHz it matches the published coefficients to 1e-8. Momentary 400 ms, short-term 3 s, integrated with the −70 LUFS and −10 LU gates in 1,000 fixed bins of 0.1 LU. A −23 dBFS stereo 1 kHz sine reads −23.0 ± 0.1 LUFS (EBU Tech 3341, case 1).
- `dsp::TruePeakDetector` measures after the limiter.
- Other buses report RMS, sample peak and gain reduction only. Loudness and true peak are Master only and read as silence elsewhere.
- Silence is −144 dB everywhere.

---

## 7. Interactive music

### 7.1 Clock (`music::MusicClock`, live)

BPM always counts **quarter notes**; a beat is one `beat_unit` note. Tick n starts at `origin + round(n × samples_per_tick)`, computed from n and never accumulated, so it does not drift (tested at bar 1,000,000). Bars, beats and subdivisions count from 0. Each tick is one event with its exact sample time: BAR, BEAT or SUBDIVISION, never two for the same tick.

### 7.2 Quantization

| Value | Takes effect at |
|---|---|
| `IMMEDIATE` | the next rendered frame |
| `NEXT_BEAT`, `NEXT_BAR` | the first boundary at or after the next rendered frame; exactly on a boundary counts |
| `NEXT_MARKER` | the next marker of the playing track, `exit_marker` if set |

Without a running clock every value acts as `IMMEDIATE`.

### 7.3 Tracks and transitions

- A track is 1 to 8 stems of equal length and rate, started on the same frame and driven by **one** playhead, so stems cannot drift apart. Stems use `NEVER_VIRTUAL` voices.
- Vertical mix: `klang_music_set_stem_gain`, S-curve, optionally quantized.
- Horizontal: at the transition point the old track fades out and the new one fades in, equal-power by default. `sync_position` enters at the same bar and beat (modulo the new track's length), otherwise at `entry_marker`. The new track's clock takes over at that frame.
- A stinger starts at the transition point, on the Music bus, outside both fades.
- A new request replaces one that has not started. Each started transition emits `MUSIC_TRANSITION`.

---

## 8. C ABI rules

1. **Major version** changes when an existing struct, value or signature changes. **Minor** changes when functions, enum values or uses of reserved fields are added. `klang_engine_create` rejects a different major.
2. Structs are pointer-free with no implicit padding, so the layout is the same on 32-bit ARM, wasm, Windows and Unix. PCM and arrays are passed as arguments.
3. Enum fields are `uint32_t`, validated on entry. Every float must be finite and inside the range documented in the header; anything else returns `INVALID_ARGUMENT`, it is not clamped.
4. Start from the `_default` functions. A zeroed struct is not a valid default.
5. At start-up C# compares `klang_abi_version()`, and `klang_struct_size(i)` for every struct in header order, with its own.
6. Out handles and counts are zeroed before anything can fail.
7. **One binary per process.** The engine table is a static inside `klang-ffi`. `audioplugin_klang` links that crate and re-exports all 52 functions (checked), and C# imports from it. If `klang_ffi` is loaded as well, it has its own table and rejects the plug-in's handles.

Tests compile the header with the system C compiler and compare every constant, offset and size with Rust, and compare all 52 signatures.

**C# signature pattern**: ids are `ulong`, bus ids `uint`, status `int`. Pass arrays as pinned pointers. Do not use `SuppressGCTransition` on render or update.

**Mapping to SPEC 02**

| ABI | Rust | Conversion |
|---|---|---|
| `KLANG_MATERIAL_*` | `klang_synth::Material` | same numbers |
| `KlangModalTrigger.surface_modifier` | `SurfaceModifier` | Dry, Wet, Gravel, Snow, Grass, Dust = 0 … 5 |
| `KlangAcousticState.tap_delay_ms` | `EarlyReflection.delay_s` | × 1000 |
| `source` 0x100 + material | `Material::preset` | built-in patches |

---

## 9. Budgets and gates

### 9.1 CPU: 256 frames at 48 kHz, one Apple M4 Max core

Gate: 64 real of 512 virtual spatialized voices, one reverb, 8 buses with EQ, master stage: **p99 < 800 µs** (15 % of the 5,333 µs block).

| Stage | Budget µs | Basis |
|---|---|---|
| 64 × resample | 90 | Hermite alone *measured* 0.34 each = 22; rest is for 2× and half-band |
| 64 × (low-pass + high-pass) | 130 | *measured* 0.98 per filter = 125, scalar |
| 64 × spatializer | 256 | 4.0 each, SPEC 02 |
| Gain, fades, sends, mixing | 40 | estimate |
| Voice scoring, 512 | 20 | estimate |
| 8 × stereo EQ4 | 65 | *measured* 0.98 per band and channel = 63, scalar |
| Dynamics on 8 buses | 24 | estimate |
| FDN-8 reverb | 25 | estimate |
| Master stage | 30 | *measured* p50 19.8, p99 24.5 |
| **Total** | **680** | 120 in reserve |

SIMD: `std::simd` is still unstable on 1.100.1. Kernels use `[f32; 4]` or `[f32; 8]` lanes that LLVM vectorises, with `core::arch` only where a benchmark shows a gain. Voices are processed as structure-of-arrays in groups of 8, which should cut the two filter rows most. x86-64 builds target x86-64-v2; AVX2 kernels are chosen once, at engine creation.

### 9.2 Memory at 48 kHz, without clips and per-voice state

| Block | Bytes |
|---|---|
| 4 delays (2 s stereo) | 4,194,304 |
| 4 reverbs (lines at size 2, 250 ms pre-delay) | 1,572,864 |
| Rings and event queue | 835,584 |
| Voice mailboxes (512 × 3 × 336 B) | 516,096 |
| 8 choruses | 262,144 |
| Snapshots (64 × 256 × 8 B) | 131,072 |
| **Total** | **7,512,064 (7.2 MiB)** |

Gate: under 12 MiB including per-voice state. `klang_engine_get_info` reports the real figure.

### 9.3 Commands

```sh
cd native
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --release -p klang-bench master_stage -- --nocapture      # block time

# Panic-freedom proof: a failed link means a reachable panic.
cargo rustc --release -p klang-ffi --crate-type cdylib --features verify-no-panic \
  --config 'profile.release.panic="unwind"'

# Data races (nightly with rust-src)
RUSTFLAGS=-Zsanitizer=thread cargo +nightly test -Zbuild-std --target aarch64-apple-darwin \
  -p klang-core -p klang-ffi --lib -- ring_ mailbox_ handles_
```

### 9.4 Gates for Phase 2

| Area | Gate |
|---|---|
| Transport | 0 heap operations in 10,000 callbacks with 64 voices; panic-free link; TSan clean |
| Determinism | same seed and commands: bit-identical for any call split |
| Resampler | `HQ_2X` meets the table in 4.1 within 1 dB; ratio 1 bit-exact |
| Virtual voices | steal and return lands on the reference playhead exactly |
| Clicks | start, stop, steal, seek and bypass on a 100 Hz sine: `AudioReport::max_step` ≤ 2 × that of the steady sine |
| Reverb | T30 within 10 % of target at 250 Hz and 5 kHz, RT60 0.3 to 12 s |
| Master | ≤ −0.3 dBTP on every signal in 5.9; `sanitized_samples` = 0 |
| Music | events and stem starts on the exact sample for 1 h; stems bit-aligned |
| Listening | a person listens to the rendered WAVs (`klang_bench::write_wav`). Nobody has yet: today there is only the test tone. |

---

## 10. Crates and Phase 2 split

```
klang-synth ─┐
klang-spatial ┴─► klang-core ─► klang-ffi ─► klang-unity-plugin (audioplugin_klang)
                                    └─► klang-bench
```

`klang-synth` and `klang-spatial` stay leaf crates without knowledge of the engine. `klang-core` calls them through a closed `enum Source { Clip, Modal, Continuous, Stream }`: static dispatch, no `dyn`. Conversions from ABI structs live in `klang-core`.

**Do first, as one small commit:** split the inline modules of `klang-core/src/lib.rs` into files with the same names (`abi`, `rt`, `sync`, `defaults`, `dsp`, `music`, `engine`), and move `klang-ffi` exports into one file per header section. Otherwise every track edits the same two files. The signature test reads `lib.rs`, so point it at the new files.

| Track | Owns | Sections |
|---|---|---|
| A Voices and clips | `voice.rs`, `clip.rs`, `resample.rs` | 3.1 to 3.5, 4 |
| B Mixer, snapshots, dynamics | `mixer.rs`, `dynamics.rs`, `params.rs` | 5.1 to 5.5 |
| C Reverb, delay, colour | `reverb.rs`, `delay.rs`, `colour.rs` | 5.6 to 5.8 |
| D Music | `music.rs`, `music_player.rs` | 7 |
| E Synth and spatial | `source.rs`, `spatial_stage.rs` | SPEC 02 |
| F Streams and proximity voice | `stream.rs` | 3.6, SPEC 02 |

Each track sets its capability bit in the commit that makes the feature work and passes its gate, not before.

**Not verified yet:** run-time behaviour on Windows, Linux, Android, iOS or wasm. The Rust code type-checks for Windows x64, Android ARM64 and wasm32, and the full test suite passes on x86-64 macOS under Rosetta.
