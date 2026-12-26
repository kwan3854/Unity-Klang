# Competitive matrix

Checked on 2026-12-27. **Klang is not a released product.** Everything in its column is a design target from `SPEC_01` to `SPEC_03` until the gate named in `SPEC_03` section 9 passes. The other columns describe products you can use today.

How sure each fact is:
- No mark: read on the linked page or measured by us.
- `~`: from a search excerpt of the vendor's page, because fmod.com and audiokinetic.com refuse automated reading. Check the page before you quote it.
- `†`: general product knowledge, not checked against a source for this document.

## 1. Summary

| | Klang (target) | FMOD Studio | Wwise | Unity built-in audio | Steam Audio |
|---|---|---|---|---|---|
| What it is | Middleware inside the Unity Editor | Middleware with its own desktop app | Middleware with its own desktop app | Engine feature | Spatial-audio SDK, used with another engine |
| Status | **Specification** | Shipping, mature | Shipping, mature | Shipping | Shipping, v4.8.1 |
| Licence | MIT, source open | Commercial | Commercial | Part of Unity | [Apache-2.0](https://github.com/ValveSoftware/steam-audio) |
| Engines | Unity 6 only | Unity, Unreal, own engines † | Unity, Unreal, own engines † | Unity | Unity, Unreal, FMOD, Wwise |
| Consoles | **No** | Yes † | Yes † | Yes † | Not listed |

## 2. Cost

| | Free tier | Paid | Royalty |
|---|---|---|---|
| Klang | Everything | None | None |
| FMOD | `~` [Indie](https://www.fmod.com/licensing): budget under $600k; free when yearly revenue is also [under $200k](https://www.fmod.com/legal), otherwise $2,000 per game | `~` Basic $6,000 (budget $600k to $1.8M), Premium $18,000 (above) | None found on the licensing page |
| Wwise | `~` [Indie](https://www.audiokinetic.com/en/wwise/pricing/for-games/): budget up to $250k | `~` First platform: Pro $7,000 or $8,000, Premium $22,000 or $25,000, Platinum $40,000 or $45,000. Two Audiokinetic pages disagree. More platforms cost extra | `~` Optional: 1 % of gross sales instead |
| Unity built-in | Included | None beyond the Unity plan | None |
| Steam Audio | Everything | None | None |

For a small studio FMOD, Wwise and Klang may all cost nothing. Klang's difference is then the open source code and no budget limit, not the price.

## 3. Features

| | Klang (target) | FMOD Studio | Wwise | Unity built-in | Steam Audio |
|---|---|---|---|---|---|
| **Source files in Git** | One text asset per event, sorted, no view state | A project folder you can version, with [Perforce and SVN support](https://www.fmod.com/docs/2.03/studio/using-source-control.html) `~` | [Work Units are XML and can be merged](https://www.audiokinetic.com/en/version-control-a-wwise-project) `~` | Text assets and scenes; mixer assets are hard to merge † | Text assets; baked probe data is binary † |
| **Built output** | Baked at build time, never committed | `.bank` files | SoundBanks | Inside the player | Baked data where used |
| **Scripting and AI agents** | Batch-mode CLI: validate, JSON import and export, render to WAV with metrics | [JavaScript API and TCP/IP terminal](https://www.fmod.com/docs/2.03/studio/scripting-terminal-reference.html) `~` | [WAAPI](https://www.audiokinetic.com/en/blog/introducing-the-wwise-authoring-api) `~`; several [community MCP servers](https://glama.ai/mcp/servers/integrations/wwise) exist already | Editor scripting in C# | Editor scripting in C# |
| **Physical modelling** | Modal impacts, friction, rope, water, wind, gibberish, all built in | Not found built in | [SoundSeed Impact](https://www.audiokinetic.com/products/plugins/soundseed-impact/) (modal), [Impacter](https://www.audiokinetic.com/products/plugins/impacter/) (labelled prototype), SoundSeed Air and Grain `~` | None | None |
| **Material-pair Foley** | 16 x 16 pairs x 6 surfaces, one-click audition | Build it with parameters † | Build it with switches † | Write it yourself | None |
| **HRTF** | Built in, generic head model | Through plug-ins, e.g. [Resonance Audio](https://www.fmod.com/docs/2.04/studio/advanced-topics.html) `~` | Through plug-ins † | [Through plug-ins](https://docs.unity.com/en-us/engine/6000.3/manual/audio/mixer-native-audio-plugin/spatializer-sdk) | Built in, plus custom SOFA files |
| **Room acoustics** | 6-ray box room, direct occlusion and transmission, no baking | [Polygon occlusion](https://fmod.com/resources/documentation-api?page=content%2Fgenerated%2FFMOD_System_Release.html&version=1.10) in the core API (1.10 documentation) `~` | [Rooms and portals, diffraction, transmission](https://www.audiokinetic.com/en/products/wwise-spatial-audio/); Reflect is a separate plug-in `~` | Reverb zones † | [Real-time or baked reflections](https://valvesoftware.github.io/steam-audio/doc/unity/guide.html), baked pathing, optional GPU |
| **Proximity voice** | Stream input with occlusion, room, radio FX, lip-sync levels. No network transport | Feed PCM through the API † | Feed PCM through a plug-in † | `AudioClip` streaming; Vivox is a separate service † | Spatializes the source it is on |
| **Interactive music** | Beat, bar and marker transitions, 8 stems, stingers | Yes, mature † | Yes, the deepest of the five † | [Random containers](https://docs.unity.com/en-us/engine/6000.3/manual/audio/random-container); no music system † | None |
| **Live tuning** | Same Editor window, in Edit and Play Mode; read-only for players | Live update to a running game † | Profiler and remote connection, including consoles † | Mixer edits in Play Mode † | Inspector in Play Mode † |
| **C# garbage per frame** | 0 B, gate U1 | Not measured | Not measured | Not measured | Not measured |

## 4. Performance

We do not print competitor CPU or memory numbers: no vendor figure we found uses the same voices, effects, buffer and machine, and an unequal comparison would mislead.

| | Documented defaults |
|---|---|
| Klang | Target: 512 virtual and 64 real voices with reverb, EQ and limiter, p99 under 0.8 ms per 256 frames at 48 kHz (15 % of 5.33 ms) on Apple Silicon; at most 32 MB native memory without samples |
| FMOD | `~` [64 software channels, 1024-frame buffer, 4 buffers](https://www.fmod.com/docs/api/content/generated/FMOD_System_SetDSPBufferSize.html); the [macOS page](https://www.fmod.com/docs/2.04/api/platforms-mac.html) says 512 |
| Wwise | `~` 1024 samples per frame, according to a [third-party binding](https://docs.rs/crate/rrise/0.2.3/source/src/settings.rs) |
| Unity | [512 virtual and 32 real voices](https://docs.unity.com/en-us/engine/6000.3/manual/unity-editor/editor-settings-reference/comp-manager-group/class-audio-manager); "Best Performance" is 1024 frames |
| Steam Audio | Depends on rays, sources and order; none stated |

A fair comparison needs one scene, one machine and one buffer size, built once per engine. Until Klang runs that, it must not claim to be faster than any of them.

What we did measure (`SPEC_03` section 4): on Unity 6000.3, managed audio callbacks drop out during a full garbage collection, and a native mixer effect does not. FMOD and Wwise run their own native mixers, so this is **parity with them, not an advantage**. It is an advantage only over C# audio code.

## 5. Where Klang loses

- **It does not exist yet.** The others have shipped in many games.
- **Consoles, Unreal, custom engines:** none.
- **Acoustics:** no diffraction, no pathing, no higher-order reflections. Steam Audio and Wwise go further.
- **HRTF:** one generic model, no custom SOFA files, no listening tests so far.
- **Sound designers know FMOD and Wwise.** Klang needs the Unity Editor, and has no import from either.
- **Plug-ins, support, certification, documentation:** no ecosystem and no paid support.
- **Voice chat:** Klang places a voice in the world; it does not transport it or cancel echo.

## 6. Which one to choose

| Situation | Choice |
|---|---|
| Console release, or a dedicated audio team | Wwise or FMOD |
| A sound designer works outside Unity | FMOD or Wwise |
| Best possible acoustics in Unity, today | Steam Audio, alone or with FMOD or Wwise |
| Few sounds, no middleware wanted | Unity built-in |
| Unity 6 on desktop, physical Foley, everything in one repository, agents author the audio, source access matters | Klang, once the gates in `SPEC_03` have passed |
