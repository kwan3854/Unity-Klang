# Quickstart

[Unity-Klang](../README.md) · [한국어 소개](../README-KR.md) · [Foley Playground](../Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/README.md) · [Architecture](ARCHITECTURE_OVERVIEW.md)

Choose the shortest path to what you want to hear.

| Goal | Start here | What you need |
|---|---|---|
| Compare two impacts | [Enamel pot](../Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/hit_enamel_pot_01.wav) and [hard hat](../Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/hit_hard_hat_01.wav) | A WAV player |
| Listen to synthesis and room changes | Run the offline example below | Repository checkout, Rust 1.90+ and Cargo |
| Wire an event to gameplay | Install the package, then follow the event example | Unity 6000.0+, C# 9, an engine implementation for playback |

## Render the offline demo

Run from the repository root in a POSIX shell. Use a fresh output directory because the example writes fixed filenames.

```sh
out=$(mktemp -d)
cargo run --locked --release --manifest-path native/klang-spatial/Cargo.toml --example audition -- "$out"
printf 'Listen in %s\n' "$out"
```

The [example](../native/klang-spatial/examples/audition.rs) creates two stereo 48 kHz, 16-bit WAVs from Rust DSP. It needs neither Unity nor the sample bank. Start at a comfortable volume and keep the stereo channels separate for the second file.

| WAV | Where to listen |
|---|---|
| `klang_p2_synth_demo.wav` · 13.5 s | Compare the slap at 0.20 s, pot at 1.04 s, hard hat at 2.82 s, colander at 3.68 s and plunger at 4.98 s. A scrape, pulley, splash and voice follow. |
| `klang_p2_spatial_demo.wav` · 23 s | Follow the orbit and elevation sweep. A wall closes and opens at 9–11.6 s. Compare the same short sequence at 12.18 s outdoors, 14.58 s in timber, 16.98 s in the garage and 19.38 s in tile. |

With Python 3.10+ you can also run `python3 tools/audio_verify.py "$out"` in the same shell. The [verifier](../tools/audio_verify.py) reports levels and checks for invalid samples and suspicious jumps. Listen for clicks and unnatural changes as well.

## Install in Unity

In **Window → Package Manager → + → Install package from git URL**, enter

```text
https://github.com/kwan3854/Unity-Klang.git?path=/Packages/com.kwanjoong.klang
```

For local development, open `unity-test-project` in Unity 6000.3.30f1. Its [manifest](../unity-test-project/Packages/manifest.json) already references the sibling package. In another project, **Install package from disk** can point to [package.json](../Packages/com.kwanjoong.klang/package.json). Use one installation method per project.

A custom assembly definition needs a reference to `Klang.Runtime`. Its public namespace is `Klang`. The [authoring types](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangEventSO.cs) live in `Klang.Authoring`.

> **Preview boundary.** Installing the package gives you contracts, authoring types and source examples. This revision does not bundle a ready-to-play engine, populated bank or Unity scene. To hear the current DSP without a host, use the offline demo above. For a host build, check [the output requirements](ARCHITECTURE_OVERVIEW.md) before routing audio.

## Set up a pot hit

1. Copy the playground's [pot WAV](../Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/hit_enamel_pot_01.wav) into your project's `Assets` folder. Select it and audition it in the Inspector to check the import.
2. Use **Assets → Create → Klang → Event**. Set **Key** to `Foley/Pot/Hit`, **Bus** to `Foley` and **Spatial** to `Hrtf` for headphones or `StereoPan` for speakers. Set gain and pitch ranges to zero for a repeatable first test.
3. Set `rootId` to 1 and give the event a single [KlangSampleNode](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangNodes.cs) with `id = 1`, the imported clip and looping off. If your Inspector lacks a managed-reference picker, the editor helper below creates this node.
4. Create **Klang → Bank**. Give it a unique key, for example `Banks/Playground`. Add the event to `events`. Supply this bank and a mixer with a Foley bus to your host's loader. The readable key is the lookup name, independent of the asset filename.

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

Save this as `Pot.cs` in a runtime assembly. Inject the running [IKlangEngine](../Packages/com.kwanjoong.klang/Runtime/Core/IKlangEngine.cs) from the same host that loaded the bank.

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
