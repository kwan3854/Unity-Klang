# SPEC 02 · Physics, acoustics and proximity voice

**Phase 1 freeze · Unity-Klang · com.kwanjoong.klang · MIT.** The [synth](../native/klang-synth/src/lib.rs) and [spatial](../native/klang-spatial/src/lib.rs) crates define the authoritative Rust control functions and constants. The render, Unity and transport steps below are implementation requirements. SPEC 01 owns C layout, status, scheduling, voice budget, mixer and master. SPEC 03 owns C# authoring and verification. Convert by field and unit at both boundaries. Never cast one contract to another.

All times are seconds unless marked, frequencies Hz, lengths metres, pressure gains linear, dB relative to unity. `sat` clamps to [0,1]. Compute plans at control rate, validate all floats and IDs before enqueue, return an error on invalid input and retain the last valid plan. Preallocate all rings, filters, delays and voice states. No allocations, locks, waits, I/O, panics or Unity calls in render. Flush subnormals, NaN and Inf to zero on state writes and buffer exits. All sends return through the master true-peak limiter (≤ −0.3 dBTP).

## 1. Contact → three synchronous layers

`MaterialPair::index = (modifier * 16 + striker) * 16 + target`. Ordered, with modifier IDs Dry, Wet, Gravel, Snow, Grass, Dust = 0…5. Compile `KlangMaterialMatrixSO` into 1,536 fixed entries on load. Resolve exact overlay → dry pair plus procedural modifier → canonical pair defaults. The dry pair uses the striker's hardness unless an implement or shoe overrides it. Each entry stores three layer descriptors, pre-resolved clip IDs, gains and a seed. Use the same event ID, start sample, position, priority, steal fade and spatial path. A late command starts all layers together at the next writable sample. Reserve one composite voice or drop the entire contact and count it. Never queue three independent starts.

| Slot | Render rule |
|---|---|
| 0 · transient | Trimmed mono clip or filtered unit impulse. Beech mallet = WoodHard, bare hand = ClaySkinSlap, wheel = Rubber. Boot heel and toe use separate variants. |
| 1 · target | Modal sum, optionally blended with a time-aligned sample tail using `b + w*(tail-b)`. Start both cursors at sample zero, ramp w from 0 to ≤0.35 over 15–45 ms. Missing tail sets w=0. |
| 2 · surface | Dry silent. Wet = splash, Gravel = grit ticks, Snow = low crunch, Grass = rustle, Dust = short puff. One overlay per contact. Without clips use the water burst below or 8 seeded noise grains spread over 60 ms with 20 ms Hann windows, Q=1 BP at 3600/620/2300/950 Hz respectively for the four dry textures. |

`ImpactPlan.layers` scales normalized layer signals by `sqrt(v) * [0.20+0.13h, 0.35, overlay]`. Overlay weights in ID order are `[0, 0.32w, 0.26, 0.21, 0.17, 0.11]`. Seed a per-voice xorshift32 with nonzero event seed (fallback 1, shifts left 13, right 17, left 5). Choose variants by multiply-high, never by a shared RNG. Sum mono before spatialization. A mallet hitting enamel clangs, the same mallet hitting a bald clay head slaps **짝!**. Plastic hard hat **통!**, perforated tin colander **챙!**, plunger **뽁!**, plank, brick (StoneConcrete) and bottle (CeramicGlass) change the target row alone.

### Tuned material defaults

These are art-directed starting values for representative objects and assemblies. No lab measurements are claimed. `α` is absorbed energy, TL is transmission loss in dB, each at **1 kHz / 4 kHz**. Scatter is the diffuse fraction of reflected energy. Override with measured assembly data when available. Every row has eight explicit **(Hz, relative amplitude, T60 seconds)** triples in [MATERIALS](../native/klang-synth/src/lib.rs), including soft surfaces whose short modes color noise. ID order is stable.

| ID | Material | α | TL | Scatter | kg ref | Hardness | Mode Hz in order |
|---:|---|---|---|---:|---:|---:|---|
| 0 | WoodSoft | 0.16/0.24 | 18/24 | 0.3 | 1.2 | 0.44 | 128 312 566 895 1310 1855 2470 3360 |
| 1 | WoodHard | 0.09/0.13 | 24/31 | 0.19 | 1.5 | 0.78 | 224 493 842 1285 1870 2630 3645 4920 |
| 2 | HollowPlank | 0.14/0.18 | 15/21 | 0.35 | 2.4 | 0.6 | 93 205 361 587 944 1450 2112 3025 |
| 3 | EnamelPot | 0.04/0.06 | 12/18 | 0.27 | 0.85 | 0.9 | 391 622 933 1447 2206 3165 4528 6470 |
| 4 | ThinTin | 0.06/0.09 | 8/13 | 0.52 | 0.32 | 0.83 | 537 875 1308 1930 2702 3788 5140 7235 |
| 5 | HeavySteel | 0.025/0.035 | 42/49 | 0.12 | 8 | 0.98 | 164 369 712 1268 2141 3507 5280 7872 |
| 6 | PlasticHard | 0.08/0.12 | 16/23 | 0.24 | 0.42 | 0.71 | 246 424 718 1110 1674 2410 3460 4852 |
| 7 | Rubber | 0.21/0.34 | 20/28 | 0.28 | 0.55 | 0.16 | 85 172 289 443 695 1060 1618 2510 |
| 8 | ClaySkinSlap | 0.32/0.46 | 14/22 | 0.38 | 1.8 | 0.31 | 156 323 634 1065 1720 2690 4010 5840 |
| 9 | ClothWool | 0.68/0.85 | 4/9 | 0.64 | 0.2 | 0.06 | 75 159 304 561 950 1540 2400 3700 |
| 10 | PlasterWall | 0.07/0.09 | 35/44 | 0.18 | 12 | 0.72 | 104 211 413 701 1146 1852 2952 4510 |
| 11 | StoneConcrete | 0.03/0.045 | 48/56 | 0.26 | 30 | 0.94 | 137 295 572 1024 1768 2860 4460 6690 |
| 12 | CeramicGlass | 0.035/0.05 | 27/34 | 0.1 | 0.35 | 0.96 | 482 947 1592 2396 3374 4621 6350 8622 |
| 13 | GrassFoliage | 0.49/0.72 | 3/8 | 0.83 | 0.1 | 0.12 | 119 273 510 894 1470 2224 3527 5510 |
| 14 | GravelDirt | 0.38/0.55 | 9/16 | 0.89 | 0.4 | 0.53 | 172 388 663 1104 1783 2684 3980 5960 |
| 15 | WaterSurface | 0.08/0.12 | 29/35 | 0.42 | 1 | 0.1 | 102 220 381 637 1010 1640 2765 4310 |

### Modal bank

Use 8 preset or 8–16 authored modes, zero initial states. `v = sat(max(0,−dot(relativeVelocity, outwardNormal))/6)`, wetness w and strike coordinate p are saturated. Use p from local long-axis hit position, default 0.37. Mass is the target's effective resonating mass. For static scenery use kg ref. Per hit at sample rate Fs, with zero-based mode i and count N, compute

```text
h = sqrt(strikerHardness * targetHardness)
B = (0.25 + 0.75 sqrt(v)) h (1 − 0.30 w)
contact = 0.0001 * 80^(1−B)                   fc = min(1/contact, 0.45 Fs)
a = exp(−2π fc / Fs)                         x[n] = a x[n−1] + (1−a) pulse[n]
f = f_i clamp((kgRef/clamp(kg,0.01,1000))^(1/3),0.25,4)
r = 0.001^(1/(Fs T60_i (1−0.35w)))           θ = 2π f/Fs
g = gain_i (0.15+0.85 |sin(π(i+1)p)|) (0.25+0.75B)^(i/(N−1))
C = r cos θ                                   S = r sin θ
u' = C u − S z + g x[n]                      z' = S u + C z
body[n] = sum(z') / max(1,sum(g))
```

Both updates read the previous pair. Built-in patch ID = 0x100 + material. Map hardness to striker_hardness. User size_scale and damping_scale divide f and T60 respectively, brightness multiplies B before saturation (all default 1). Truncate to max_modes when nonzero, using max(1,N−1) for single-mode diagnostic patches. Re-strikes add excitation without clearing the ringing bank. Pulse is δ[n] for impacts. Disable modes at or above 0.45 Fs, including after continuous pitch changes. For a dry reference pot the strongest mode is 622 Hz at 1.54 s, versus 323 Hz at 94 ms for clay. Stop after the last excitation plus 1.5 times the longest enabled T60, with a 5 ms release. Smooth continuous drive parameters over 10 ms, preserve states and ramp frequencies in log space.

### IK-synced feet

Keep fixed state per foot. Sample heel/toe signed clearance and normal velocity after IK against a 12 cm downward sole cast excluding self. Arm on both points above 35 mm. **HeelStrike** fires once on heel crossing down through 15 mm with normal speed ≤−0.05 m/s and a valid support. For forefoot gait use the first toe crossing if heel remains raised. Latch support, shoe and contact ID. **ToeOff** fires once while planted on toe crossing up through 25 mm with speed ≥0.05 m/s. Use latched surface on loss of the cast. A teleport or destroyed support cancels the latch. Convert crossing fraction `sat((threshold−previous)/(current−previous))` to the interpolated audio sample on the host clock plus the host scheduling lead. Animation hints can supply a missed crossing only in the same state and contact ID. No duplicate collision audio from the foot collider.

`FootstepParams::plan` uses horizontal speed → effective strike m/s, piecewise linear through (0,0), (0.5,0.30) tiptoe, (2,1.5) walk, (6,4.5) run, clamped. Multiply by heel/toe 1/0.48 and by `1+0.25q` for carry squat q. Position 0.32/0.69. At planted slip ≥0.8 m/s start continuous friction, end below 0.45 m/s or on release. Use `load=clamp((actorKg+carriedKg)/70,0.2,4)`. Pitch the shoe by `clamp(load^(−1/6)(1−0.10q),0.7,1.4)`, scale its sub-180 Hz component by `min(2,sqrt(load)(1+0.4q))`. Keep the target mass fixed.

| Shoe | Striker | Heel / toe hardness |
|---|---|---|
| Bare | ClaySkinSlap | 0.32 / 0.21 |
| LeatherBoot | WoodSoft | 0.74 / 0.46 |
| RubberSole | Rubber | 0.40 / 0.28 |
| WoodClog | WoodHard | 0.90 / 0.78 |

Cross every shoe with every support row. Resolve collider override → physics material → layer → StoneConcrete. Default GrassFoliage to Grass, GravelDirt to Gravel, WaterSurface to Wet with w=1, otherwise Dry unless tagged. Wetness ≥0.2 selects Wet over the tagged modifier. Always apply w to B and T60.

## 2. Continuous and character sources

For BP and peaking filters use the [W3C Audio EQ Cookbook](https://www.w3.org/TR/audio-eq-cookbook/) constant-0-dB-peak BPF and peakingEQ definitions, frequency clamped below 0.45 Fs. Smooth targets before updating filter coefficients. White noise ξ is uniform [−1,1] from the event RNG.

- **FrictionParams::drive** maps absolute slide m/s, normal N, roughness and tension to slip rate, impulse, noise, band and pitch. Advance phase by `slips_hz/Fs`. On wrap subtract 1 and inject `impulse*(1+0.2ξ)`, otherwise 0. Add `noise_gain*BP(ξ,band_hz,Q=1+3 tension)`, drive the contact LP and bank continuously at body_pitch. Zero motion or force stops excitation, preserving decay. Use HollowPlank (roughness 0.65, tension 0.1), WoodHard pulley (0.35, 0.9), HeavySteel drag (0.8, 0.3). Key state by ordered collider pair and contact generation.
- **FlowParams::drive** maps L/s, one-shot litres and gauge kPa to a bubble rate, burst count and turbulence. Water schedules up to 16 burst starts uniformly over 80 ms, plus continuous phase wraps. Reuse 16 slots in oldest-first order. Each impulse excites BP at `420*2^(1.5*(ξ+1))` Hz, Q=18, with a +30% frequency rise over 45 ms and 60 ms exponential T60. Sum at 1/4 gain. Wind and AirJet disable bubbles. Brown = LP(ξ,24 Hz), pink approximation = average of six unit-RMS-normalized one-pole noise bands LP(ξ, 32·3^i Hz), i=0…5. Normalize LP noise by `sqrt((1+a)/(1−a))` using pole a above. Blend normalized brown → pink by pink_mix, apply BP(band_hz,Q=0.8) and turbulence_gain. DC block at 20 Hz.
- **GibberishParams::frame** defines Aha!, Hm? and Uh-oh! as 2/1/2 syllables. Default base 180 Hz, 4 syllables/s, pitch knots in semitones [0,5,2], [−2,0,7], [3,−1,−6] respectively. ABI phrase IDs 0/1/2 follow that order. Emotion 0/1/2 = Neutral/Excited/Weary adds 0/+3/−3 semitones. Apply formant_shift to all formants and crossfade glottal source toward ξ by breathiness. Smoothstep the three pitch and F1/F2/F3 knots at 0, 0.5, 1 of utterance duration. Integrate glottal phase `φ += pitch/Fs` modulo 1. Use `sin²(πφ/0.55)` while φ<0.55, else zero, DC block at 60 Hz, feed three parallel BP filters with bandwidths 90/120/180 Hz (Q=F/BW) and gains 1/0.55/0.28. Shape each syllable with 8 ms cosine attack and 18 ms release. Publish the same envelope as live voice, using known F0 while voiced.

## 3. Shared spatial path

Every mono emitter, including chat, goes through the same distance/air → transmission → direct HRTF or speakers plus parallel six taps and FDN-8 send. Apply distance once. Split the post-transmission mono signal before HRTF. Pan taps individually and feed the late bus once, disabling duplicate synthetic early reflections. Doppler changes the source read increment before this graph.

### Head and propagation

Use listener coordinates +X right, +Y up, +Z ahead. Azimuth A = atan2(x,z), elevation E = atan2(y,hypot(x,z)), convert to degrees for `HrtfParams`. Coincident sources use front centre. For [Woodworth](https://pmc.ncbi.nlm.nih.gov/articles/PMC3985894/) use lateral sine L = sin A cos E, head radius R = 0.0875 m (0.096 m in the wide-head test, range 0.06–0.11), c=343 m/s. `ITD = clamp(R/c (asin L + L), ±0.00072)`. Positive delays left, negative delays right. Use a zeroed `ceil(0.00072 Fs)+5` ring, both ears have two samples of base latency. Read at `n−2−Fs*earDelay`, four samples from floor−1 through floor+2, cubic Hermite slopes (c−a)/2 and (d−b)/2. Smooth directions over 10 ms.

- Contralateral shelf = `k x + (1−k) LP(x,4800−3300|L|)` with k=10^(−16|L|/20), ipsilateral unity. Near boost adds `(10^(4 sat(1−d/0.75)^2/20)−1) LP(x,180)`.
- Rear factor b=max(0,−cos A) cos E. Both ears get −10 dB Q=3 at `7900+2200 sin E−850b` and +4 dB Q=1.3 at `3450+650 sin E−350b`. Full −90° to +90° sweep. This generic model requires vertical listening trials. Speaker mode skips head processing and uses [cos θ,sin θ], θ=π(1+L·sat(width))/4.
- `DistanceParams::evaluate` clamps d to [near,far], default 1…60 m. Let u=(d−near)/(far−near). InverseSquare intensity gives pressure near/d times sat(20(1−u)). Log uses 1−ln(d/near)/ln(far/near). Custom linearly interpolates 32 equally spaced monotone pressure knots from 1 to 0. Air loss at 8 kHz defaults to 0.04 dB/m beyond near. Use `r=10^(−loss/20)`, LP cutoff `clamp(8000r/sqrt(1−r²),180,20000)`, bypass at 20000. This is an [ISO 9613-1](https://committee.iso.org/standard/17426.html) inspired artistic approximation. Author the coefficient by climate.
- Project both velocities onto listener→source direction, clamp ±250 m/s. Target ratio clamp((343+listener)/(343+source),0.5,2). Smooth with `old+(target−old)(1−exp(−Δt/0.030))`. Reset to 1 on teleport. Multiply by source pitch inside SPEC 01 limits.

### Burst scanner and transport

Each simulation frame consume the newest completed batch without waiting, then schedule into the other preallocated buffer. Six listener rays along world ±X, ±Y, ±Z to 40 m, plus five per selected emitter. Prioritize active chat, then loudest moving emitters, rotating through stale IDs within the scanner budget. Ignore triggers, self and emitter. Material from collider lookup resolves α, scatter and TL. Use first hit per room ray with 5 cm minimum. Direct rays go to source centre and offsets ±0.12 m on two perpendicular axes normal to the path. Build the first axis from path cross world-up, substituting world-right near vertical. For zero length use clear. Sum TL for up to four distinct blockers per ray, cap at 80 dB per band, never count exit faces.

`ProbeInput::estimate` produces **KlangAcousticProbeData**, 136 bytes aligned to 4 per listener–emitter pair, no pointers. Axis order +X,−X,+Y,−Y,+Z,−Z. Pair handle, generation, frame sequence and sample timestamp travel in the enclosing command. Coalesce by pair before enqueue, discard stale generations, keep the previous value on overflow and count misses.

| Byte | f32 data | Meaning |
|---:|---|---|
| 0 | distance_m[6] | zero for miss |
| 24 | absorption_1k[6] | α, one for miss |
| 48,52 | volume_m3, rt60_s | open fallback 0, 0.2 |
| 56,60 | occlusion, transmission_lpf_hz | 0…1, 180…20000 |
| 64+12i | taps[i].delay_s, gain, pan | six triples, silent if all zero, pan −1 left to +1 right |

**Bridge.** Keep the listener-only `KlangAcousticProbeSnapshot` separate. Retain raw hits alongside its aggregate bands, transform source offset and right vector into the same basis as the rays, then add each source's direct paths and image taps. Map the 64-byte scalar/axis prefix to SPEC 01 `KlangAcousticState` (160 bytes). Transpose tap triples into delay, gain and pan arrays with delay ×1000 for ms. Append early gain, late send, hf_ratio=clamp(damping_hz/10000,0.1,1), predelay ×1000, blend=100 ms and zero reserved. Submit listener defaults on voice 0 and source overrides by voice ID. A listener average cannot recover the individual α or source taps. Assert canonical material IDs at import. If using the earlier Unity labels [Default, WoodMallet, WoodPlank, EnamelPot, SteelPlate, SheetMetal, Glass, Ceramic, Stone, Concrete, ClaySkinSlap, HardHatPlastic, Rubber, Cloth, SoilGravel, Water], migrate with [0,1,2,3,5,4,12,12,11,11,8,6,7,9,14,15] and preserve original sample variants. Support all canonical IDs in new assets.

- Opposite hit sums give x,y,z. V=xyz, S=2(xy+xz+yz), m=clamp(Σ faceArea·α/S,0.001,0.999). [Sabine/Eyring](https://www.angelofarina.it/Public/Acoustics-Course/Penn-State-Course/8_rooms.pdf) RT60 = clamp(0.161V/(S·loss),0.2,12) with loss=m below 0.2, otherwise −ln(1−m). Any miss selects open fallback and retains valid taps.
- At each band j combine energy `Pj=Σ weight·10^(−TLj/10)`, weights 0.5 centre, 0.125 per side. Occlusion=1−√P1, direct gain=1−occlusion. Use the air cutoff equation with 4000 replacing 8000 and r=min(1,√(P4/P1)). Smooth gain and log cutoff over 20 ms closing, 80 ms opening.
- For wall normal n pointing outward at h, source offset s, skip if gap=h−s·n≤0. Mirror i=s+2 gap n, D=|i|. Excess delay (D−|s|)/343, skip outside 1…120 ms. Gain `0.3 sqrt((1−α)(1−scatter)) (1+|s|)/(1+D)`, pan i·listenerRight/D. Use one 120 ms history per voice. Crossfade old/new reads over 25 ms, fading missing taps to zero.

### Rooms and portals

| RoomPreset | RT60 s | Predelay ms | HF damping Hz | Late send | Early gain |
|---|---:|---:|---:|---:|---:|
| OutdoorYard | 0.2 | 32 | 9000 | 0.025 | 0.18 |
| TimberLivingRoom | 0.52 | 12 | 4600 | 0.18 | 0.45 |
| TiledBathroom | 1.38 | 5 | 9200 | 0.34 | 0.68 |
| ConcreteGarage | 2.15 | 21 | 6600 | 0.31 | 0.62 |
| AtticWood | 0.37 | 8 | 3500 | 0.13 | 0.38 |
| Hallway | 1.05 | 16 | 5800 | 0.24 | 0.56 |

Without zones use measured RT60 for closed probes and OutdoorYard for open ones. Explicit zones override the late settings and scale live taps. For OutdoorYard → TimberLivingRoom → ConcreteGarage → TiledBathroom upstairs, apply `RoomSettings::doorway` at each portal. Signed distance d increases into the next zone. t=sat((d+1)/2), w=t²(3−2t). Interpolate RT60 and damping logarithmically, other fields linearly. Reversing travel is symmetric. Follow targets with 100 ms smoothing, crossfade predelay reads, preserve FDN history, set line feedback `10^(−3 delay_s/RT60)`. Never infer floor from zone only, retain actual elevation and slab TL.

## 4. Proximity voice seat

1. Network decoder or mic worker provides ordered mono f32 at 16/24/48 kHz, 10 ms = 160/240/480 frames. Network jitter, codec, echo cancellation and permissions belong upstream. Per seat use one producer and one audio consumer, 8192 reserved samples, separate cache-line wrapping u32 cursors. Producer checks free space via acquire read, writes the sanitized prefix that fits then release-publishes write. Consumer acquire-loads write, release-publishes read after copying. Report out_written and drop/count the unwritten tail on overflow. Never block or advance the other cursor.
2. Start with 30 ms buffered. Fractional input cursor step = inputHz/Fs, retained across blocks. Use four-point Hermite, two samples history and two lookahead, prefilter to 0.45·min(inputHz,Fs) when downsampling. Correct drift by multiplying step by 1+clamp(0.05·(queuedSeconds−0.030),±0.005). Above 80 ms let consumer discard to 30 ms with 5 ms crossfade. On starvation fade last output to zero over 5 ms, clear interpolation history and re-prime. Rate change or seat reuse requires a fresh generation. Default chat Doppler unity to preserve speech timing.
3. HP80 = x−LP(x,80). Optional gate from 10 ms RMS, open above −42 dBFS, close below −50 for 120 ms, 5 ms attack, 60 ms release. Apply `0.9 tanh(x/0.9)`. Clean passes through. WalkieTalkie = 300–3400 Hz band plus 2× soft drive. TinCan = 200–5000 Hz band plus +6 dB at 950 Hz Q=4 and +3 dB at 2150 Hz Q=6. Crossfade FX 10 ms. Route via the identical shared path in §3 to Voice, including occlusion, early reflections and room reverb.
4. Before FX and distance, accumulate post-gate RMS=√mean(x²), peak=max|x| each 10 ms. Low-pass to 3 kHz and decimate/resample to 8 kHz. Every 20 ms on the meter worker compute normalized autocorrelation over the latest 320 samples, lags 20…114, using overlapping-window norms. Choose the first local maximum ≥0.9 of best and ≥0.6, pitch=8000/lag, else zero including silence. Use a fixed SPSC analysis queue, never run lag search in render.
5. Publish `VoiceEnvelope {seat,generation,end_sample,rms,peak,pitch_hz,pitch_confidence,speaking}` to a 16-entry per-seat SPSC ring with the same release/acquire rules, dropping new telemetry on full. Map seat and generation to voice ID and user_data, end_sample to sample_time, confidence to selected correlation or 0, speaking to gate state. Unity drains to newest matching generation each frame into cached structs. Animate mouth by sat(6·RMS), head scale by 1+0.18·sat(4·peak), 25 ms attack/100 ms release. Decay to neutral after 100 ms stale. No managed arrays, boxing or callbacks from render.

## 5. Verification boundary

Run `cargo test` and `cargo clippy --all-targets -- -D warnings` inside each crate. Tests check 128 pole frequencies and −60 dB decay, matrix coverage, step and drive controls, spatial signs, room math, transport layout and PCM duration. These checks exercise control math only.

Phase 2 must record WAVs for all hero contacts at three velocities, walk/skid/squat on dry and wet supports, sustained scrape/jet/voice, moving talker through the four zones, above/below and front/back headphone trials and speaker fallback. Check measured T60, RMS, LUFS, ≤−0.3 dBTP, no invalid samples or onset/steal clicks, sample alignment, impulse delay, PCM loss/recovery and animation latency. Log CPU percentiles, zero allocations over 10,000 callbacks and zero GC over 1,000 Unity frames per SPEC 03. Blind-test floor and material identification with real listeners. Do not claim perceptual separation or competitive performance before those results.
