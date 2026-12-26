# Unity-Klang

**Open-source, next-generation native audio middleware for Unity 6 — built to rival and surpass commercial audio engines.**

> Package ID: `com.kwanjoong.klang` · License: MIT · Native Core: Rust SIMD (`klang-native`) · Authoring: Native Unity 6 UI Toolkit Studio

## Architecture Goals
- **Lock-free, zero-allocation real-time Rust DSP core** (`cdylib` / C ABI, SIMD-friendly, 512+ virtual voices, 64–128 active voices, `< 0.8 ms` @ 48 kHz / 256 samples).
- **Physical modeling & procedural Foley built in**: Modal resonator banks (material × material impacts: wood, enamel pot, bald head, hard hat, glass, steel), continuous stick-slip scrape & rope creak, water/wind shapers, formant character gibberish.
- **Real-time 3D acoustics & binaural spatialization**: ITD/ILD/elevation HRTF, distance/air absorption/Doppler, Unity Burst multi-ray occlusion, transmission & early-reflection tap matrix + FDN-8 algorithmic room reverb + 3D spatialized proximity voice-chat pipe.
- **Commercial-grade authoring inside Unity 6**: Git-friendly ScriptableObjects (`KlangEventSO`, `KlangMaterialMatrixSO`, `KlangMixerSO`, `KlangSnapshotSO`, `KlangMusicTrackSO`), sample-accurate quantized interactive music, live RTPC auditioning, live mixer meters & 3D acoustic profiler — zero external proprietary desktop app, zero opaque `.bank` lock-in, zero royalties.

*Active architecture & implementation swarm in progress — see `docs/` for frozen specifications.*
