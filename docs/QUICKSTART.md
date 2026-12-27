# Quickstart

[Unity-Klang](../README.md) · [한국어 소개](../README-KR.md) · [Foley Playground](../Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/README.md) · [Architecture](ARCHITECTURE_OVERVIEW.md)

Choose the shortest path to what you want to hear.

| Goal | Start here | What you need |
|---|---|---|
| Compare two impacts | [Enamel pot](../Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/hit_enamel_pot_01.wav) and [hard hat](../Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/hit_hard_hat_01.wav) | A WAV player |
| Listen to synthesis and room changes | Run the offline example below | Repository checkout, Rust 1.90+ and Cargo |
| Hear Klang in a Unity scene | Install the package, then make a first strike | Unity 6000.0+ on macOS |
| Wire an event to gameplay | Follow the event example after the first strike | C# 9 |

## Render the offline demo

Run from the repository root in a POSIX shell. Use a fresh output directory because the program writes fixed filenames.

```sh
out=$(mktemp -d)
cargo run --locked --release --manifest-path native/Cargo.toml -p klang-bench -- --wav "$out"
printf 'Listen in %s\n' "$out"
```

The [program](../native/klang-bench/src/main.rs) plays scenes through the same C ABI that Unity uses and writes eight stereo WAVs, 48 kHz, 32-bit float. It needs neither Unity nor the sample bank. Start at a comfortable volume, because the first two files are loud, and use headphones for files 4 and 8.

| WAV | Where to listen |
|---|---|
| `1_everything_at_once.wav` · 25 s | The stress scene of the gates with 160 voices, every effect and music. Not pretty; it should stay free of crackle. |
| `2_music_transitions.wav` · 24 s | A stem joins on a bar, the tense track takes over at 10 s and the calm one returns after 15.2 s, each in time. |
| `3_room_grows.wav` · 24 s | The same clap in a cupboard, then in larger rooms from 6, 12 and 18 s. |
| `4_around_the_head.wav` · 16 s | Ticks circle the head at 1.5 m, then at 8 m. |
| `5_effects_one_by_one.wav` · 32 s | One phrase, four seconds each: dry, EQ, compressor, saturator, radio, chorus, delay, reverb. |
| `6_struck_bodies.wav` · 16 s | A new target material every second, struck softly and then hard, in the order of `KlangMaterialKind`. |
| `7_rubbed_blown_and_spoken.wav` · 28 s | Four seconds each of a crate on concrete, a rope under load, water, wind and an air jet. From 20 s, invented speech in three moods. |
| `8_through_the_house.wav` · 28 s | The same hits in a yard, from 7 s in a living room, from 14 s in a bathroom and from 21 s in a garage. The last ones in each place come through a wall. |

With Python 3.10+ you can also run `python3 tools/audio_verify.py "$out"` in the same shell. The [verifier](../tools/audio_verify.py) reports levels and checks for invalid samples and suspicious jumps. It flags files 1, 3, 4 and 5: noise bursts jump by nature, and repeated plucks and hits have a small DC offset. Listen for clicks and unnatural changes as well.

## Install in Unity

For the desktop release, select `com.kwanjoong.klang-0.2.0.tgz` from [GitHub Releases](https://github.com/kwan3854/Unity-Klang/releases) when available. Choose **Install package from tarball** in Package Manager. The [release guide](OPENUPM_RELEASE.md) explains how to verify the native plugin and editor baker.

For local development, open `unity-test-project` in Unity 6000.3.30f1. Its [manifest](../unity-test-project/Packages/manifest.json) already references the sibling package. In another project, **Install package from disk** can point to [package.json](../Packages/com.kwanjoong.klang/package.json). Use one installation method per project.

A custom assembly definition needs a reference to `Klang.Runtime`. Its public namespace is `Klang`. The [authoring types](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangEventSO.cs) live in `Klang.Authoring`.

> **Source installs.** The Git package includes the universal macOS plugin and baker. For Linux x64 or Windows x64, build the matching pair on that host with `bash scripts/build-native.sh --tools` before using the package from disk. Mac editor results do not qualify other hosts.

## Make a first strike

No audio files are needed: the pot is synthesized.

1. In the Project window, choose **Assets → Create → Klang → Starter Set**. It creates a `Klang` folder with 16 acoustic materials, the material matrix, a mixer and the bank `Banks/Main` that refers to all of them.
2. Create a folder named `Resources`, and in it **Assets → Create → Klang → Settings**. Keep the name `KlangSettings` and set **Bank** to the bank of step 1.
3. Add a **Klang Listener** component to the camera.
4. Put this script on an object two metres in front of the camera and press Play.

```csharp
using Klang;
using UnityEngine;

public sealed class FirstStrike : MonoBehaviour
{
    private void Start()
    {
        if (KlangRuntimeHost.Engine is not IKlangFoley foley) return;
        // A hard wooden mallet on an enamel pot, 3 m/s, 0.5 kg.
        var hit = new KlangImpact(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot, transform.position, 3f, 0.5f);
        KlangResult<KlangHandle> result = foley.Strike(hit);
        if (result.IsError) Debug.LogWarning(result.Error);
    }
}
```

The first use of `KlangRuntimeHost.Engine` starts the engine with the settings asset. A project with its own composition root calls `KlangEngine.Create` instead. To hear every pair of materials without entering Play Mode, open **Window → Klang → Klang Studio**.

## Set up a pot hit

1. Copy the playground's [pot WAV](../Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/hit_enamel_pot_01.wav) into your project's `Assets` folder. Select it and audition it in the Inspector to check the import.
2. Use **Assets → Create → Klang → Event**. Set **Key** to `Foley/Pot/Hit`, **Bus** to `Foley` and **Spatial** to `Hrtf` for headphones or `StereoPan` for speakers. Set gain and pitch ranges to zero for a repeatable first test.
3. Set `rootId` to 1 and give the event a single [KlangSampleNode](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangNodes.cs) with `id = 1`, the imported clip and looping off. If your Inspector lacks a managed-reference picker, the editor helper below creates this node.
4. Create **Klang → Bank**. Give it a unique key, for example `Banks/Playground`. Add the event to `events`. The bank of the starter set works as well: it already has a mixer with a Foley bus. Select the bank in `KlangSettings`. The readable key is the lookup name, independent of the asset filename.

<details>
<summary>Optional editor helper for a new, empty event</summary>

Save under `Assets/Editor/SeedPot.cs`. Select the empty Klang event and the imported AudioClip together in the Project window, then use **Assets → Klang → Set pot clip**. The helper skips existing graphs.

```csharp
using Klang.Authoring;
using UnityEditor;
using UnityEngine;

public static class SeedPot
{
    [MenuItem("Assets/Klang/Set pot clip")]
    public static void Assign()
    {
        var events = Selection.GetFiltered<KlangEventSO>(SelectionMode.Assets);
        var clips = Selection.GetFiltered<AudioClip>(SelectionMode.Assets);
        if (events.Length != 1 || clips.Length != 1 || events[0].nodes.Count != 0) return;
        var asset = events[0];
        Undo.RecordObject(asset, "Set pot clip");
        asset.rootId = 1;
        asset.nodes.Add(new KlangSampleNode { id = 1, clip = clips[0], loop = false });
        EditorUtility.SetDirty(asset);
        AssetDatabase.SaveAssetIfDirty(asset);
    }
}
```

</details>

## Send the request

Save this as `Pot.cs` in a runtime assembly. Pass it `KlangRuntimeHost.Engine`, or inject the [IKlangEngine](../Packages/com.kwanjoong.klang/Runtime/Core/IKlangEngine.cs) of your composition root.

```csharp
using Klang;
public static class Pot
{
    private static readonly KlangId Hit = KlangId.From("Foley/Pot/Hit");
    public static KlangResult Play(IKlangEngine engine, UnityEngine.Vector3 point, out KlangHandle voice)
    {
        var result = engine.Play(new KlangPlayRequest(Hit).At(point));
        return result.TryGetValue(out voice) ? KlangResult.Ok : KlangResult.Fail(result.Error);
    }
}
```

Call `Pot.Play(engine, contactPoint, out var voice)` on the main thread. On success, let the one-shot end or call `engine.Stop(voice, 0.02f)`. Keep its result too. A successful enqueue does not confirm audible output.

| Symptom or result | Check next |
|---|---|
| `UnknownEvent` or `BankNotLoaded` | Compare the key exactly, including case. Confirm the event belongs to the loaded bank. |
| `EngineNotRunning`, `NativeLibraryMissing` or `NotImplemented` | Confirm the host started, the target has the integrated native library and the required capability exists. |
| `CommandQueueFull` | Drop a nonessential one-shot. Retain pending stops and retry on a later frame. Never spin. |
| `CooldownActive` or `PolyphonyLimitReached` | Inspect the event's limits. These are normal rejection paths. |
| `StaleHandle` or `ForeignHandle` | Discard the handle. A stopped or recycled instance and a different engine cannot share it. |
| Success but silence | Check the event root, mixer routing, listener, mute state, device rate and active output. Review the [mixer checklist](MIGRATING_FROM_FMOD_WWISE.md). |

Next, [try the six-surface walk and four-room tour](../Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/README.md).
