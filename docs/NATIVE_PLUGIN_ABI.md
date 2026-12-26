# Klang native audio plugin

`audioplugin_klang` (crate `native/klang-unity-plugin`) renders Klang inside Unity's AudioMixer, on Unity's own native mixer thread. No managed code runs on that thread, so garbage collections do not interrupt the audio, as long as the rules in [section 2](#2-keep-the-mixer-thread-out-of-managed-code) are followed.

It implements Unity's Native Audio Plugin SDK, API version `0x010403`, from [`AudioPluginInterface.h`](https://github.com/Unity-Technologies/NativeAudioPlugins/blob/bc7893edbba4c8a592777e590e34f21a11d762b4/NativeCode/AudioPluginInterface.h). Unity 6000.3.30f1 reports host version `0x010402` and accepts it.

## 1. Set up a project

1. Put the library in the project ([section 5](#5-build-and-package)) and turn on **Load on startup** in its importer. In the `.meta` file that is `isPreloaded: 1`.
2. Create an Audio Mixer. On its **Master** group choose **Add Effect > Klang Master Output** and place it last, below *Attenuation*.
3. Keep a looping, silent AudioSource playing into that group. Without it Unity never starts the mixer, or suspends it, and Klang goes silent.
4. Create an engine at `AudioSettings.outputSampleRate` and attach its handle.

A complete component for steps 3 and 4:

```csharp
using System.Runtime.InteropServices;
using UnityEngine;
using UnityEngine.Audio;

public sealed class KlangMixerOutput : MonoBehaviour
{
    [DllImport("audioplugin_klang")] static extern ulong klang_unity_plugin_bind_engine(ulong engine);
    [DllImport("audioplugin_klang")] static extern int klang_unity_plugin_unbind_callback(ulong token);

    public AudioMixerGroup output; // the group that has "Klang Master Output"
    AudioSource feeder;
    ulong token;

    public bool Attach(ulong engine)
    {
        Feed();
        token = klang_unity_plugin_bind_engine(engine);
        return token != 0;
    }

    /// <summary>Destroy the engine only after this returned true.</summary>
    public bool Detach()
    {
        if (token != 0 && klang_unity_plugin_unbind_callback(token) < 0) return false;
        token = 0;
        return true;
    }

    void OnEnable() => AudioSettings.OnAudioConfigurationChanged += OnAudioReset;

    void OnDisable()
    {
        AudioSettings.OnAudioConfigurationChanged -= OnAudioReset;
        Detach();
    }

    // AudioSettings.Reset and device changes empty every clip that was created at run time.
    void OnAudioReset(bool deviceWasChanged) => Feed();

    void Feed()
    {
        if (feeder == null)
        {
            feeder = gameObject.AddComponent<AudioSource>();
            feeder.outputAudioMixerGroup = output;
            feeder.loop = true;
            feeder.priority = 0;
            feeder.spatialBlend = 0f;
            feeder.ignoreListenerPause = true;
        }
        if (feeder.clip != null) DestroyImmediate(feeder.clip);
        var rate = AudioSettings.outputSampleRate;
        feeder.clip = AudioClip.Create("Klang silence", rate, 2, rate, false);
        feeder.Play();
    }
}
```

If the output sample rate changed, create a new engine as well. `Attach` replaces the old one.

The same setup runs in Edit Mode, so Klang Studio can audition through it. Create the feeder's GameObject with `HideFlags.HideAndDontSave` there.

### Routing

- **Existing AudioSources keep working.** Klang is added to whatever already plays in the group. With *Unity Dry* at 0 dB that audio passes through bit for bit, up to the safety ceiling of -0.3 dBFS.
- **Order matters.** Effects run from top to bottom. Below *Attenuation*, the group fader does not affect Klang. Above it, the fader scales both.
- **Use one Klang Master Output in the project.** An engine can only be rendered once per mixer tick. If several effects are active, the first one Unity processes plays Klang and the others pass their input through. Child groups run before their parent, so an extra effect in a child group takes over and the *Klang Wet* fader on Master stops doing anything.

| Parameter | Range | Default | Effect |
|---|---|---|---|
| `Klang Wet` | -80 to +20 dB | 0 dB | Level of Klang |
| `Unity Dry` | -80 to +20 dB | 0 dB | Level of the Unity audio in this group |

-80 dB is silence. Changes ramp over one audio block. To control a parameter from C#, expose it in the mixer and call `AudioMixer.SetFloat`.

## 2. Keep the mixer thread out of managed code

The first managed audio callback attaches Unity's mixer thread to the scripting runtime. From then on every collection suspends it, including the native effects on it. The whole project must therefore avoid:

- `OnAudioFilterRead`, on any component
- `AudioClip.Create` with a `PCMReaderCallback` (managed audio code too, but its effect was not measured)
- `IAudioGenerator`
- a delegate or `Marshal.GetFunctionPointerForDelegate` passed to `klang_unity_plugin_bind_callback`

**Removing the component is not enough.** The thread stays attached until the audio device restarts. `AudioSettings.Reset(AudioSettings.GetConfiguration())` creates a new thread and restores the immunity.

Longest time between two audio blocks while `GC.Collect` ran 10 times (Unity 6000.3.30f1, macOS, Apple silicon, Mono):

| Case | Longest collection | Longest gap | Normal gap |
|---|---|---|---|
| Editor, Edit Mode, native effect only | 247 ms | **5.9 ms** | 5.8 ms |
| Editor, Play Mode, native effect only | 67 ms | **5.8 ms** | 5.8 ms |
| Editor, plus one `OnAudioFilterRead` | 58 ms | 63.9 ms | 5.8 ms |
| Editor, after removing that component | 61 ms | 63.9 ms | 5.8 ms |
| Player, native effect only | 172 ms | **23.4 ms** | 23.2 ms |
| Player, plus one `OnAudioFilterRead` | 224 ms | 232.2 ms | 23.2 ms |
| Player, after removing that component | 104 ms | 139.3 ms | 23.2 ms |
| Player, after also resetting the device | 101 ms | **23.5 ms** | 23.2 ms |

The Editor used 256-frame blocks and the player Unity's default of 1024. The normal gap is one block at the 44.1 kHz of the output device.

## 3. C interface

```c
/* 0 on success. Any other value makes the plugin ignore the buffer for this block. */
typedef int32_t (*KlangUnityRenderFn)(uint64_t user_data, float* out, uint32_t frames, uint32_t channels);

uint64_t klang_unity_plugin_bind_engine(uint64_t engine);                                /* C# uses this one */
uint64_t klang_unity_plugin_bind_callback(KlangUnityRenderFn render_fn, uint64_t user_data);  /* native code only */
int32_t  klang_unity_plugin_unbind_callback(uint64_t token);
float    klang_unity_plugin_take_longest_gap_us(void);                                   /* dropout meter */
```

**`bind_engine`** takes a `KlangEngineHandle` and returns 0 for a handle that names no running engine.

**`bind_callback`** is for native code. `klang_engine_render_interleaved_f32` has exactly this signature, so it can be passed directly with the engine handle as `user_data`. The callback:
- writes `frames * channels` interleaved samples. `channels` is that of Unity's speaker mode, at most 8. In a 12-channel layout Klang plays in the first 8;
- is never called concurrently with itself, and at most 4096 stereo frames are requested at once;
- must not bind or unbind.

Both return a token, or 0 if nothing was attached. A new binding replaces the previous one, after the previous engine's last render call has returned.

**`unbind_callback`** works for both kinds of token:

| Result | Meaning | May the engine be freed? |
|---|---|---|
| 0 | Detached | Yes |
| 1 | The token was already detached or replaced | Yes |
| -1 | A render call is still running after 2 seconds | **No.** Keep the engine alive and call again |

**`take_longest_gap_us`** returns the longest time between two mixer callbacks since the last call or the last binding, in microseconds, and starts over. A steady mixer gives one buffer period. The mixer thread takes the times itself, so the meter keeps working while a garbage collection stops every C# thread. Gate U4 reads it.

Klang fades in over one block when it attaches and fades out over a few milliseconds when it detaches.

### When to detach

| Event | What to do |
|---|---|
| Leaving Play Mode, quitting | `Detach`, then destroy the engine |
| Domain reload | Do the same in `AssemblyReloadEvents.beforeAssemblyReload`. If that was missed, nothing breaks: the old engine keeps playing until the next bind replaces it, but it is leaked |
| `AudioSettings.Reset`, device change | Rebuild the silent clip. The binding survives. Create a new engine if the sample rate changed |

## 4. Behaviour on the mixer thread

- **Real-time safe.** The process callback does not allocate, lock, make system calls or panic. Attaching and detaching never make it wait. The bookkeeping costs under 1 µs per 256-frame stereo block on an M4 Max.
- **Safe output.** NaN, infinities and denormals become silence, and samples are clamped to -0.3 dBFS. This is a last resort that clips. The true-peak limiter is in the engine.
- **Pause.** The plugin stops the engine clock when Unity sets `IsPaused`. Unity 6000.3.30f1 set it neither for `AudioListener.pause` nor for the Editor's pause button, so Klang must pause its voices itself.
- **Mute.** Muting the mixer group stops the effect callback, and with it the engine clock.
- **Suspend.** With *Auto Mixer Suspend* on, which is the default, a mixer without a playing source stops after about a second of silence. A suspended mixer does not wake up when Klang starts a sound. The silent AudioSource prevents this.

**Klang Spatializer** can already be selected in Project Settings > Audio, but it is a placeholder. A spatialized AudioSource keeps Unity's distance attenuation and loses its panning.

## 5. Build and package

`scripts/build-native.sh` builds, signs and imports the desktop libraries. By hand, `cargo build --release -p klang-unity-plugin` in `native` creates:

| Platform | Cargo output | In the Unity project |
|---|---|---|
| macOS | `libaudioplugin_klang.dylib` | `Plugins/macOS/libaudioplugin_klang.dylib`, or a bundle |
| Windows | `audioplugin_klang.dll` | `Plugins/Windows/audioplugin_klang.dll` |
| Linux | `libaudioplugin_klang.so` | `Plugins/Linux/libaudioplugin_klang.so` |

**The file name is part of the contract.** Unity only looks for audio effects in libraries whose name starts with `audioplugin`, ignoring case and a leading `lib`. `DllImport("audioplugin_klang")` must find the same file, because the engine slot is a static inside it. Ship exactly one copy. Two enabled copies, such as a `.dylib` and a `.bundle`, have two slots, and the effect may read the one C# did not fill.

### macOS

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo build --release -p klang-unity-plugin --target aarch64-apple-darwin
cargo build --release -p klang-unity-plugin --target x86_64-apple-darwin
lipo -create target/{aarch64,x86_64}-apple-darwin/release/libaudioplugin_klang.dylib -output libaudioplugin_klang.dylib
install_name_tool -id @rpath/libaudioplugin_klang.dylib libaudioplugin_klang.dylib   # drops the build machine's path
codesign --force --sign - libaudioplugin_klang.dylib
nm -gU libaudioplugin_klang.dylib | grep UnityGetAudioEffectDefinitions
```

Sign with your Developer ID instead of `-` for a notarized game. A bundle uses its own name in `DllImport`:

```
AudioPluginKlang.bundle/Contents/Info.plist             CFBundleExecutable = AudioPluginKlang, CFBundlePackageType = BNDL
AudioPluginKlang.bundle/Contents/MacOS/AudioPluginKlang the .dylib, renamed
```

### Windows and Linux

```sh
cargo build --release -p klang-unity-plugin --target x86_64-pc-windows-msvc      # on Windows
dumpbin /exports audioplugin_klang.dll

cargo build --release -p klang-unity-plugin --target x86_64-unknown-linux-gnu    # on Linux
nm -D --defined-only libaudioplugin_klang.so
```

On Windows, `RUSTFLAGS="-C target-feature=+crt-static"` removes the dependency on the Visual C++ runtime. On Linux, build on the oldest distribution you support, because the library needs at least that glibc.

### Mobile

- **Android**: `libaudioplugin_klang.so` per ABI, under `Plugins/Android/libs/<abi>/`.
- **iOS**: plugins are linked statically. Build with `cargo rustc --release -p klang-unity-plugin --lib --crate-type staticlib --target aarch64-apple-ios`, use `DllImport("__Internal")`, and call `UnityRegisterAudioPlugin(UnityGetAudioEffectDefinitions)` in the Xcode project before Unity starts.

## 6. One library

`klang-ffi` is linked into this library, so `DllImport("audioplugin_klang")` finds both the effect and the engine. For each architecture the library exports 57 functions:

| Exports | Count |
|---|---|
| Engine (`klang.h`) | 52 |
| Bridge ([section 3](#3-c-interface)) | 4 |
| `UnityGetAudioEffectDefinitions` | 1 |

`scripts/build-native.sh` fails if an export is missing. **Do not ship a separate `klang_ffi` library.** It has its own engine table and rejects this library's handles.

## 7. What was tested

| | Status |
|---|---|
| Struct layouts against the official C++ header | Identical on macOS, Windows, Linux, Android and iOS, 64-bit. 32-bit sizes match on Windows and Android |
| Unity 6000.3.30f1 Editor on macOS arm64: discovery, both faders, Edit and Play Mode, domain reload, `AudioSettings.Reset`, spatializer selection | Run in the live Editor |
| Real engine linked and attached with `bind_engine`, from a `.bundle` | Run in the live Editor |
| Mono player on macOS arm64 with the real engine, a baked bank and forced collections | Built and run, gates U1, U4 and U5 |
| Universal macOS library, iOS static library | Built. The Intel half and iOS were **not run** |
| Windows, Linux, Android | The Rust code type-checks. **Not linked and not run in Unity** |
| Unity 6000.0.85f2 and 7000.0.0b2 (CoreCLR) on macOS arm64 | All EditMode tests; on 7000.0.0b2 also the PlayMode gates |
| IL2CPP | **Not tested** |

On 64-bit ARM Linux and Android without LSE atomics, entering the engine slot is a retry loop instead of one instruction. It is then lock-free, not wait-free.

## 8. Troubleshooting

| Symptom | Cause |
|---|---|
| *Klang Master Output* is missing from the effect menu | The file name does not start with `audioplugin`, or *Load on startup* is off. Restart the Editor after replacing a library, because it never unloads one |
| Bound, but silent | No source plays into the mixer, the silent clip was emptied by `AudioSettings.Reset`, the group is muted, or two copies of the library are enabled |
| *Klang Wet* does nothing | A second Klang Master Output in a child group plays the engine |
| Dropouts during collections | A managed audio callback ran since the device started, see section 2 |
| Wrong pitch | The engine was not created at `AudioSettings.outputSampleRate` |
