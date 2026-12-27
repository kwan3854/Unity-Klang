# Foley Playground

[Quickstart](https://github.com/kwan3854/Unity-Klang/blob/v0.2.0/docs/QUICKSTART.md) · [Service contracts](https://github.com/kwan3854/Unity-Klang/blob/v0.2.0/Packages/com.kwanjoong.klang/Runtime/Core/IKlangEngine.cs) · [Audio manifest](Audio/CORPUS_MANIFEST.json)

A mallet, six walking surfaces and four connected rooms. The sample pairs **57 CC0 WAVs** with three C# 9 examples. Listen to [boots on wet ground](Audio/foot_puddle_02.wav), [a hammer striking a colander](Audio/hit_colander_02.wav) or [a hemp rope under tension](Audio/loop_rope_creak.wav). Each sound comes from a microphone recording.

## Set up

1. In Package Manager, open **Klang Audio → Samples → Foley Playground** and choose **Import**. The sample contains scripts and recordings for your own scene.
2. Import the 16-bit PCM WAVs at 48 kHz. Preserve mono for positioned clips and stereo for music, [room tone](Audio/loop_room_tone_warm.wav) and [flowing water](Audio/loop_water_flow.wav). Keep stem lengths and gains unchanged.
3. Build the bank described below. The asset keys are **example conventions**. The package does not register them for you.
4. In your scene controller, construct the classes once using services from one running engine. They are plain C# objects. Call their methods from the main thread and inspect every result. If your assembly uses an asmdef, reference `Klang.Runtime`.

```csharp
using Klang;
using Klang.Samples.FoleyPlayground;

public sealed class Playground
{
    public readonly FoleySurfaceWalkSample Left, Right;
    public readonly SlapstickImpactMatrixSample Props;
    public readonly AcousticRoomWalkthroughSample Tour;

    public Playground(IKlangEngine engine, IKlangFoley foley, IKlangMusic music)
    {
        Left = new FoleySurfaceWalkSample(engine);
        Right = new FoleySurfaceWalkSample(engine);
        Props = new SlapstickImpactMatrixSample(engine, foley);
        Tour = new AcousticRoomWalkthroughSample(engine, music);
    }

    public KlangResult Stop()
    {
        Left.Reset();
        Right.Reset();
        KlangResult props = Props.Stop();
        KlangResult tour = Tour.Stop();
        return props.IsError ? props : tour;
    }
}
```

Call `Stop()` before unloading the bank. On `CommandQueueFull` retry on a later frame. A one-shot ends on its own. The controller owns both sustained contacts, the moving emitter and the active music track, so give it exclusive control of that track.

## 1 · Walk from wood into water

[FoleySurfaceWalkSample.cs](Scripts/FoleySurfaceWalkSample.cs) chooses a shoe sample at contact. Create one event per row with a random root over the four matching mono takes (`01` through `04`). Set pitch and gain variance to zero while comparing load. Use the Foley bus and HRTF for headphones.

| Support material | Event key | First take |
|---|---|---|
| `WoodSoft` | `Steps/Wood` | [Wood](Audio/foot_wood_01.wav) |
| `HollowPlank` | `Steps/Stairs` | [Stairs](Audio/foot_stairs_01.wav) |
| `GrassFoliage` | `Steps/Grass` | [Grass](Audio/foot_grass_01.wav) |
| `GravelDirt` | `Steps/Gravel` | [Gravel](Audio/foot_gravel_01.wav) |
| `StoneConcrete` | `Steps/Concrete` | [Concrete](Audio/foot_concrete_01.wav) |
| `WaterSurface` | `Steps/Puddle` | [Puddle](Audio/foot_puddle_01.wav) |

**Drive the contacts.** After IK in `LateUpdate`, cast 12 cm downward at each sole point, excluding the character. Build a `FoleySurfaceWalkSample.Probe` per point from the hit position, signed clearance in metres, normal velocity in m/s (negative on approach) and resolved material. For a miss, pass the sole position, its vertical velocity and a null material. The sample uses 12 cm clearance for a miss. Reset the foot on teleport or support destruction.

For a static test lane, put each surface on its own layer. Pass a 32-entry layer-to-material table prepared once during setup. Initialize unmapped entries to `StoneConcrete`. Give the water surface a solid query collider. This helper starts 2 cm above the sole to tolerate small penetrations.

```csharp
using Klang;
using UnityEngine;
using Probe = Klang.Samples.FoleyPlayground.FoleySurfaceWalkSample.Probe;

public static class SoleProbe
{
    public static Probe Read(Vector3 sole, Vector3 velocity, int groundMask, KlangMaterialKind[] byLayer)
    {
        if (!Physics.Raycast(sole + Vector3.up * 0.02f, Vector3.down, out var hit,
            0.14f, groundMask, QueryTriggerInteraction.Ignore))
            return new Probe(sole, 0.12f, velocity.y, null);
        float clearance = Vector3.Dot(sole - hit.point, hit.normal);
        float normalSpeed = Vector3.Dot(velocity, hit.normal);
        return new Probe(hit.point, clearance, normalSpeed, byLayer[hit.collider.gameObject.layer]);
    }
}
```

Call `Left.AfterIk(heel, toe, horizontalSpeed, carriedKg, squat)` each frame and repeat with independent right-foot probes. Both points above 35 mm arm a step. Crossing down through 15 mm at 0.05 m/s or faster triggers the heel or leading toe. A toe rising through 25 mm plays a softer release on the original material. Exclude duplicate collision audio from the feet.

**Try it.** Keep horizontal speed at 2 m/s and squat at 0. Compare a 70 kg actor carrying 0 kg and 70 kg. Doubling the load lowers the shoe by two semitones under the [SPEC 02 formula](../../../../docs/SPEC_02_PHYSICS_ACOUSTICS_VOICE.md). The script pitches the recorded shoe event and approximates toe-off with a quieter take. It does not retune a floor resonator or schedule a sub-frame contact.

## 2 · Compare impacts and sustained motion

[SlapstickImpactMatrixSample.cs](Scripts/SlapstickImpactMatrixSample.cs) sends `KlangImpact` values to `IKlangFoley.Strike`. Use a `WoodHard` mallet and the dry cells below. The WAVs are listening references or optional layers. A procedural target can use the default modes.

| `Props.Hit(index, point)` | Target | Reference |
|---|---|---|
| 0–2 | `ClaySkinSlap` | [Bald slap](Audio/hit_bald_slap_01.wav) |
| 3–5 | `EnamelPot` | [Pot clang](Audio/hit_enamel_pot_01.wav) |
| 6–8 | `PlasticHard` | [Hard hat](Audio/hit_hard_hat_01.wav) |
| 9–11 | `ThinTin` | [Colander](Audio/hit_colander_01.wav) |
| 12–14 | `Rubber` | [Plunger](Audio/hit_plunger_pop_01.wav) |

Each row steps through **0.6, 2 and 5.2 m/s**. Compare indices 1, 4, 7, 10 and 13 to hold speed constant. The matrix is ordered, so keep the resonating material in the target column.

For sustained contacts, set the following dry cells in the [material matrix](../../Runtime/Authoring/KlangMaterialMatrixSO.cs). The rope uses a high-tension friction contact against a wooden pulley.

| Call each frame | Striker → resonating target | Roughness / tension | Reference |
|---|---|---:|---|
| `Props.DragPlank(point, speed, force)` | `StoneConcrete` → `HollowPlank` | 0.65 / 0.1 | [Scrape](Audio/loop_wood_scrape.wav) |
| `Props.PullRope(point, speed, force)` | `ClothWool` → `WoodHard` | 0.35 / 0.9 | [Creak](Audio/loop_rope_creak.wav) |

Sweep absolute tangential speed in m/s while holding normal force in newtons constant. Each contact starts once, updates its own handle and fades out when either input reaches zero.

## 3 · Walk through the doors

[AcousticRoomWalkthroughSample.cs](Scripts/AcousticRoomWalkthroughSample.cs) uses world Z in metres. Start at Z = −2. Set `Walkthrough/Pulley` to loop the mono [rope clip](Audio/loop_rope_creak.wav) in `Hrtf` mode with a room send. Enable a room-following reverb on the return bus. Keep one listener and avoid applying another spatializer.

Pass the listener pose, emitter position and velocity, door closure (0 open to 1 shut) and frame time in seconds to `Tour.Tick`. Here is a main-thread orbit you can call from `LateUpdate`. Accumulate `seconds` from zero. Supply the listener's actual world velocity.

```csharp
using Klang;
using UnityEngine;

public static class PulleyOrbit
{
    public static KlangResult Step(Playground scene, Transform head, Vector3 listenerVelocity,
        float seconds, float closure, float deltaSeconds)
    {
        var pose = new KlangListenerPose
        {
            Position = head.position, Forward = head.forward, Up = head.up, Velocity = listenerVelocity
        };
        float s = Mathf.Sin(seconds), c = Mathf.Cos(seconds);
        var point = new Vector3(2f * s, 1.6f + 0.5f * s, -3f + 2f * c);
        var velocity = new Vector3(2f * c, 0.5f * c, -2f * s);
        return scene.Tour.Tick(pose, point, velocity, closure, deltaSeconds);
    }
}
```

Walk past Z = 0, 6 and 12. The script blends presets over two metres around each doorway. Closing the door muffles the source only when it is in another zone. This is an authored control. Pass the latest completed scanner snapshot as the optional final argument to retain measured wall geometry. Without it, the example supplies room settings alone. It uses the preset RT60 for all three bands.

### Four stems on one clock

Create a [music track](../../Runtime/Authoring/KlangMusicTrackSO.cs) keyed `Music/Walkthrough` at **120 BPM, 4/4** with the stems in this order. Start with bass at 0 dB and the others at −80 dB.

1. [bass](Audio/music_120_stem_bass.wav) · plucked double bass
2. [drums](Audio/music_120_stem_drums.wav) · frame drum, congas, shaker and claves
3. [chords](Audio/music_120_stem_chords.wav) · Steinway B grand piano
4. [melody](Audio/music_120_stem_melody.wav) · pizzicato violin and vibraphone

The original arrangement is in C major. At unity gain the four stems together measure −16 LUFS integrated.

Create four looping, four-bar segments in the order below. Give each the same four aligned clips, each exactly 384,000 frames. Set a transition rule for any pair with `NextBar` and `keepPosition`. Use the segment and stem names exactly as shown.

| Listener Z | Segment | RT60 preset | Audible stems |
|---|---|---:|---|
| Below 0 | `OutdoorYard` | 0.20 s | bass |
| 0 to below 6 | `TimberLivingRoom` | 0.52 s | + drums |
| 6 to below 12 | `ConcreteGarage` | 2.15 s | + chords |
| 12 and above | `TiledBathroom` | 1.38 s | + melody |

`TransitionTo` requests the next bar once. When `TryReadPosition` confirms the segment, `SetStemGain` fades the four stems. The fades follow the reported boundary on the main thread. Only the segment change is quantized. Leave the [win stinger](Audio/music_120_stinger_win.wav) out of the loop.

## 4 · Try a door, HDR and a streamed bank

1. Put adjacent `KlangRoomZone` volumes on the living room and garage. At Z = 6, centre a `KlangPortal` on the doorway with its local XY plane in the opening. Assign both rooms and the door hinge. Play the rope loop on the other side, then close the door and inspect the path in Studio.
2. Set a polyphony limit of eight and a 20 ms cooldown on the colander event. Repeat the same burst of impacts with the mixer’s HDR window off and on. Watch the window and listen for the room tone between impacts.
3. The music stems are eight seconds long. To test streaming, explicitly select Vorbis or 48 kHz Opus on a stem in the bank’s media rules. Bake and copy the bank and media together. Load this additional bank with `KlangDirectBankLoader.Begin`, call `Poll` each frame and start the track once the state is `Ready`. Call `Release` when leaving the scene and keep the engine updating through `Released`.

## Asset provenance

The 24 footsteps, 24 impacts and four texture loops use 25 Freesound recordings from 18 contributors, sourced as high-quality Ogg Vorbis previews. The gravel steps layer two recordings to bring out the crunch of loose stones. Wood impacts combine knocks and falling planks.

The prop names describe the game events. A hollow plastic bowl stands in for the hard hat, three pan strikes for the enamel pot and stick strikes on pillows for cloth thumps. The three colander variations use different channel mixes and playback speeds from one stereo hammer strike.

The four music stems and win stinger use 39 instrument recordings from [VS Chamber Orchestra 2 Community Edition](https://github.com/sgossner/VSCO-2-CE) and the [Versilian Community Sample Library](https://github.com/sgossner/VCSL). All recordings and WAV edits are [CC0-1.0](https://creativecommons.org/publicdomain/zero/1.0/). Code is [MIT](https://github.com/kwan3854/Unity-Klang/blob/v0.2.0/LICENSE).

See [Third-Party Notices](https://github.com/kwan3854/Unity-Klang/blob/v0.2.0/Third-Party%20Notices.txt) for credits and the [manifest](Audio/CORPUS_MANIFEST.json) for each file’s sources, SHA-256 hashes, format and loop flags. The legacy procedural generator overwrites the recordings if run against this folder. To verify the recorded set, run this command from the repository root.

```sh
python3 tools/audio_verify.py Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio --peak -1 --seam -60
```
