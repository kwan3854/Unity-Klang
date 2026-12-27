#nullable enable
using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using Klang.Authoring;
using Klang.Editor.Studio;
using NUnit.Framework;
using UnityEditor;
using UnityEngine;
using UnityEngine.TestTools;
using UnityEngine.UIElements;
using Is = NUnit.Framework.Is;

namespace Klang.Tests
{
    /// <summary>A small, complete project: one asset of every kind, with real clips, in a temporary folder.</summary>
    internal sealed class StudioSample : IDisposable
    {
        public const string Folder = "Assets/KlangStudioTemp";
        public readonly KlangEventSO Event;
        public readonly KlangMaterialMatrixSO Matrix;
        public readonly KlangMixerSO Mixer;
        public readonly KlangMusicTrackSO Track;
        public readonly KlangSnapshotSO Cave;
        public readonly List<AudioClip> Clips = new List<AudioClip>();

        public StudioSample()
        {
            if (AssetDatabase.IsValidFolder(Folder)) AssetDatabase.DeleteAsset(Folder);
            AssetDatabase.CreateFolder("Assets", "KlangStudioTemp");
            Strike("pot_soft_01", KlangMaterialKind.WoodSoft, KlangMaterialKind.EnamelPot, 1.0f); Strike("pot_soft_02", KlangMaterialKind.WoodSoft, KlangMaterialKind.EnamelPot, 1.4f);
            Strike("pot_hard_01", KlangMaterialKind.HeavySteel, KlangMaterialKind.EnamelPot, 5.5f); Strike("pot_hard_02", KlangMaterialKind.HeavySteel, KlangMaterialKind.ThinTin, 5.0f);
            Strike("clay_slap_01", KlangMaterialKind.ClaySkinSlap, KlangMaterialKind.ClaySkinSlap, 3.0f); Strike("wood_step_01", KlangMaterialKind.ClaySkinSlap, KlangMaterialKind.HollowPlank, 2.0f);
            const int rate = 24000, bar = rate * 2; // 120 BPM, 4/4: one bar is 2 s
            Wav("explore_drums", rate, bar * 2, static (t, i) => Drum(t % 0.5f, 60f) + (t % 0.25f < 0.02f ? Noise(i) * 0.15f : 0f));
            Wav("explore_bass", rate, bar * 2, static (t, i) => Tone(t, t % 2f < 1f ? 55f : 65.4f) * Mathf.Exp(-(t % 0.5f) * 3f) * 0.5f);
            Wav("explore_pads", rate, bar * 2 - 200, static (t, i) => (Tone(t, 220f) + Tone(t, 261.6f) + Tone(t, 329.6f)) * 0.12f * (0.6f + 0.4f * Mathf.Sin(t * 1.5f)));
            Wav("combat_drums", rate, bar * 2, static (t, i) => Drum(t % 0.25f, 75f) + (t % 0.5f > 0.25f ? Noise(i) * Mathf.Exp(-(t % 0.25f) * 24f) * 0.5f : 0f));
            Wav("combat_bass", rate, bar * 2, static (t, i) => Tone(t, 55f) * Mathf.Exp(-(t % 0.25f) * 6f) * 0.7f);
            Wav("combat_pads", rate, bar * 2, static (t, i) => (Tone(t, 220f) + Tone(t, 277.2f) + Tone(t, 311.1f)) * 0.16f);
            Wav("coin", rate, rate, static (t, i) => (Tone(t, t < 0.08f ? 988f : 1319f)) * Mathf.Exp(-t * 6f) * 0.5f);
            AssetDatabase.Refresh(ImportAssetOptions.ForceSynchronousImport);
            foreach (string name in _names) Clips.Add(AssetDatabase.LoadAssetAtPath<AudioClip>(Folder + "/" + name + ".wav"));

            Event = Make<KlangEventSO>("Foley/Pot/Hit", e =>
            {
                e.nodes.Add(new KlangBlendNode { id = 1, label = "Pot by strength", parameter = "Velocity", children = { 2, 3, 4 }, positions = { 0f, 1f, 0.55f } });
                e.nodes.Add(new KlangRandomNode { id = 2, label = "Soft hits", children = { 5, 6 }, weights = { 1f, 2f } });
                e.nodes.Add(new KlangRandomNode { id = 3, label = "Hard hits", children = { 7, 8 }, weights = { 1f, 1f }, gainDb = -2f });
                e.nodes.Add(new KlangModalSynthNode { id = 4, label = "Enamel ring", gainDb = -4f });
                for (int i = 0; i < 4; i++) e.nodes.Add(new KlangSampleNode { id = 5 + i, label = Clips[i].name, clip = Clips[i] });
                e.parameters.Add(new KlangRtpcCurve { parameter = "Velocity", target = KlangRtpcCurve.Target.GainDb, curve = AnimationCurve.Linear(0f, -14f, 1f, 0f) });
                e.parameters.Add(new KlangRtpcCurve { parameter = "Wetness", target = KlangRtpcCurve.Target.LowPassHz, curve = AnimationCurve.Linear(0f, 20000f, 1f, 1800f) });
                e.parameters.Add(new KlangRtpcCurve { parameter = "RoomSize", target = KlangRtpcCurve.Target.ReverbSendDb, curve = AnimationCurve.Linear(1f, -18f, 500f, 0f) });
            });
            Make<KlangEventSO>("Foley/Footstep/Wood", e => { e.nodes.Add(new KlangSequenceNode { id = 1, label = "Steps", children = { 2, 3 } }); e.nodes.Add(new KlangSampleNode { id = 2, clip = Clips[5] }); e.nodes.Add(new KlangSampleNode { id = 3, clip = Clips[4] }); });
            Make<KlangEventSO>("Foley/Rope/Creak", e => e.nodes.Add(new KlangContinuousSynthNode { id = 1, model = KlangContinuousSynthNode.Model.RopeCreak }));
            Make<KlangEventSO>("Ambience/Wind", e => e.nodes.Add(new KlangContinuousSynthNode { id = 1, model = KlangContinuousSynthNode.Model.Wind }));
            Make<KlangEventSO>("Voice/Gibberish", e => e.nodes.Add(new KlangContinuousSynthNode { id = 1, model = KlangContinuousSynthNode.Model.Gibberish }));

            Matrix = Make<KlangMaterialMatrixSO>("Materials/Default", m =>
            {
                foreach ((KlangMaterialKind s, KlangMaterialKind t) in new[]
                {
                    (KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot), (KlangMaterialKind.WoodHard, KlangMaterialKind.ClaySkinSlap), (KlangMaterialKind.HeavySteel, KlangMaterialKind.HeavySteel),
                    (KlangMaterialKind.HeavySteel, KlangMaterialKind.CeramicGlass), (KlangMaterialKind.ClaySkinSlap, KlangMaterialKind.HollowPlank), (KlangMaterialKind.ClaySkinSlap, KlangMaterialKind.GrassFoliage),
                    (KlangMaterialKind.Rubber, KlangMaterialKind.StoneConcrete), (KlangMaterialKind.PlasticHard, KlangMaterialKind.PlasticHard), (KlangMaterialKind.EnamelPot, KlangMaterialKind.StoneConcrete),
                })
                {
                    var cell = new KlangMaterialMatrixSO.Cell { striker = s, target = t };
                    cell.modes.AddRange(PreviewMaterial.Of(t).Modes);
                    m.cells.Add(cell);
                }
                m.cells[0].transients.Add(Clips[2]); m.cells[0].tails.Add(Clips[0]); m.cells[0].brightness = 1.2f;
            });

            Mixer = Make<KlangMixerSO>("Mixers/Main", MixerGraph.AddDefaultBuses);
            KlangMixerSO.Bus music = MixerGraph.Find(Mixer, KlangBusKind.Music)!, voice = MixerGraph.Find(Mixer, KlangBusKind.Voice)!, foley = MixerGraph.Find(Mixer, KlangBusKind.Foley)!;
            foley.rack.Add(new KlangEqDsp { bands = {
                new KlangEqDsp.Band { shape = KlangEqDsp.Shape.HighPass, frequencyHz = 45f, q = 0.7f }, new KlangEqDsp.Band { shape = KlangEqDsp.Shape.Peak, frequencyHz = 320f, gainDb = -3.5f, q = 1.1f },
                new KlangEqDsp.Band { shape = KlangEqDsp.Shape.Peak, frequencyHz = 2600f, gainDb = 4f, q = 0.9f }, new KlangEqDsp.Band { shape = KlangEqDsp.Shape.HighShelf, frequencyHz = 9000f, gainDb = 2f, q = 0.7f } } });
            foley.rack.Add(new KlangCompressorDsp { thresholdDb = -22f, ratio = 4f });
            foley.gainDb = -3f; music.gainDb = -8f;
            voice.rack.Add(new KlangCompressorDsp()); voice.rack.Add(new KlangRadioDsp { bypass = true });
            music.rack.Add(new KlangEqDsp { bands = { new KlangEqDsp.Band { shape = KlangEqDsp.Shape.LowShelf, frequencyHz = 120f, gainDb = 2f, q = 0.7f } } });
            foley.reverbSendDb = -14f;
            EditorUtility.SetDirty(Mixer);

            Cave = Make<KlangSnapshotSO>("Snapshots/Cave", s => { s.overrides.Add(new KlangSnapshotSO.BusOverride { bus = KlangBusKind.Foley, gainDb = -2f, lowPassHz = 6000f, reverbSendDb = -4f }); s.overrides.Add(new KlangSnapshotSO.BusOverride { bus = KlangBusKind.Music, gainDb = -14f, lowPassHz = 2500f, reverbSendDb = -80f }); });
            Make<KlangSnapshotSO>("Snapshots/Paused", s => { s.priority = 200; s.overrides.Add(new KlangSnapshotSO.BusOverride { bus = KlangBusKind.Sfx, gainDb = -30f, lowPassHz = 800f, reverbSendDb = -80f }); });
            Make<KlangSnapshotSO>("Snapshots/Underwater", s => s.overrides.Add(new KlangSnapshotSO.BusOverride { bus = KlangBusKind.Sfx, gainDb = -4f, lowPassHz = 700f, reverbSendDb = -10f }));

            Track = Make<KlangMusicTrackSO>("Music/Forest", t =>
            {
                t.bpm = 120f;
                foreach ((string name, float gain) in new[] { ("Drums", -4f), ("Bass", -2f), ("Pads", -9f) }) t.stems.Add(new KlangMusicTrackSO.Stem { name = name, gainDb = gain });
                t.segments.Add(new KlangMusicTrackSO.Segment { name = "Explore", bars = 2, clips = { Clip("explore_drums"), Clip("explore_bass"), Clip("explore_pads") }, exitBars = { 1 } });
                t.segments.Add(new KlangMusicTrackSO.Segment { name = "Combat", bars = 2, clips = { Clip("combat_drums"), Clip("combat_bass"), Clip("combat_pads") } });
                t.segments.Add(new KlangMusicTrackSO.Segment { name = "Boss", bars = 2, clips = { Clip("combat_drums"), Clip("combat_bass"), null } });
                t.transitions.Add(new KlangMusicTrackSO.Transition { from = "Explore", to = "Combat", at = KlangQuantize.NextBar, fadeSeconds = 0.02f });
                t.transitions.Add(new KlangMusicTrackSO.Transition { from = "Combat", to = "Explore", at = KlangQuantize.NextBar, fadeSeconds = 0.6f, keepPosition = true });
                t.transitions.Add(new KlangMusicTrackSO.Transition { from = "", to = "Boss", at = KlangQuantize.NextBeat, fadeSeconds = 0.01f });
                t.stingers.Add(new KlangMusicTrackSO.Stinger { name = "Coin", clip = Clip("coin"), at = KlangQuantize.NextBeat, duckDb = -4f });
                t.stingers.Add(new KlangMusicTrackSO.Stinger { name = "Slap", clip = Clip("clay_slap_01"), at = KlangQuantize.Immediate });
            });
        }

        private readonly List<string> _names = new List<string>();
        private AudioClip Clip(string name) => Clips[_names.IndexOf(name)];
        private static float Tone(float t, float hz) => Mathf.Sin(2f * Mathf.PI * hz * t);
        private static float Drum(float t, float hz) => Mathf.Sin(2f * Mathf.PI * (hz * t + 4f * (1f - Mathf.Exp(-t * 30f)))) * Mathf.Exp(-t * 14f) * 0.8f;
        private static float Noise(int i) { uint x = (uint)i * 2654435761u; x ^= x >> 15; x *= 2246822519u; x ^= x >> 13; return x / 2147483648f - 1f; }

        private void Strike(string name, KlangMaterialKind striker, KlangMaterialKind target, float speed)
        {
            var render = new PreviewRender(e => e.Strike(new KlangImpact(striker, target, Vector3.zero, speed, 1f)));
            Wav(name, 48000, Mathf.Clamp((int)(render.Seconds * 48000f) + 480, 4800, render.Mono.Length), (t, i) => render.Mono[i] * 0.9f / Mathf.Max(0.05f, render.Peak));
        }

        private void Wav(string name, int rate, int frames, Func<float, int, float> sample)
        {
            _names.Add(name);
            using var writer = new BinaryWriter(File.Create(Folder + "/" + name + ".wav"));
            writer.Write(new[] { 'R', 'I', 'F', 'F' }); writer.Write(36 + frames * 2); writer.Write(new[] { 'W', 'A', 'V', 'E', 'f', 'm', 't', ' ' });
            writer.Write(16); writer.Write((short)1); writer.Write((short)1); writer.Write(rate); writer.Write(rate * 2); writer.Write((short)2); writer.Write((short)16);
            writer.Write(new[] { 'd', 'a', 't', 'a' }); writer.Write(frames * 2);
            for (int i = 0; i < frames; i++) writer.Write((short)(Mathf.Clamp(sample(i / (float)rate, i), -1f, 1f) * 32767f));
        }

        private static T Make<T>(string key, Action<T> setup) where T : KlangAssetSO
        {
            var asset = ScriptableObject.CreateInstance<T>();
            StudioAssets.SetKey(asset, key);
            setup(asset);
            AssetDatabase.CreateAsset(asset, Folder + "/" + key.Replace('/', ' ') + ".asset");
            return asset;
        }

        public void Dispose() => AssetDatabase.DeleteAsset(Folder);
    }

    /// <summary>
    /// Draws a visual tree to a PNG without a visible window, in either theme. It uses Unity's internal editor panel, so it
    /// is a tool for reviewing the look, not a test of behaviour.
    /// </summary>
    internal sealed class StudioCamera : IDisposable
    {
        private const BindingFlags All = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static | BindingFlags.Instance | BindingFlags.DeclaredOnly;
        private sealed class Owner : ScriptableObject { }

        private readonly object _panel;
        private readonly Owner _owner;
        private readonly int _width, _height;
        private readonly float _scale;

        public StudioCamera(int width, int height, float scale, bool dark)
        {
            _width = width; _height = height; _scale = scale;
            Type panel = typeof(VisualElement).Assembly.GetType("UnityEngine.UIElements.Panel")!, utility = typeof(EditorWindow).Assembly.GetType("UnityEditor.UIElements.UIElementsEditorUtility")!;
            _owner = ScriptableObject.CreateInstance<Owner>();
            _panel = Call(null, panel, "CreateEditorPanel", _owner)!;
            Root = (VisualElement)Property(_panel.GetType(), "visualTree")!.GetValue(_panel)!;
            Call(null, utility, "AddDefaultEditorStyleSheets", Root);
            Root.styleSheets.Clear();
            Root.styleSheets.Add((StyleSheet)Call(null, utility, dark ? "GetCommonDarkStyleSheet" : "GetCommonLightStyleSheet")!);
            Property(_panel.GetType(), "scale")?.SetValue(_panel, 1f);
            if (Property(_panel.GetType(), "pixelsPerPoint") is { CanWrite: true } points) points.SetValue(_panel, scale);
            Root.style.width = width; Root.style.height = height;
            Call(Root, typeof(VisualElement), "SetSize", new Vector2(width, height));
        }

        public VisualElement Root { get; }
        public void Layout() => Call(_panel, _panel.GetType(), "ValidateLayout");

        /// <summary>The Editor binds property fields in small time slices, one slice per update of the panel.</summary>
        public void Settle()
        {
            for (int i = 0; i < 40; i++) Update();
        }

        /// <summary>What the Editor does with a visible panel every frame: scheduled work, bindings, layout.</summary>
        public void Update()
        {
            // Unity 6000.0 has no TickSchedulingUpdaters: there the panel's scheduler is updated from outside.
            if (!Tick(_panel, "TickSchedulingUpdaters"))
            {
                object? scheduler = (Property(_panel.GetType(), "timerEventScheduler") ?? Property(_panel.GetType(), "scheduler"))?.GetValue(_panel);
                if (scheduler == null || !Tick(scheduler, "UpdateScheduledEvents")) throw new MissingMethodException("This Unity version has no known way to tick a panel.");
            }
            Tick(_panel, "UpdateBindings");
            Layout();
        }

        private static bool Tick(object target, string name)
        {
            for (Type? t = target.GetType(); t != null; t = t.BaseType)
                if (t.GetMethod(name, All, null, Type.EmptyTypes, null) is { IsAbstract: false } method) { method.Invoke(target, null); return true; }
            return false;
        }

        public void Save(string path)
        {
            Settle();
            int width = Mathf.RoundToInt(_width * _scale), height = Mathf.RoundToInt(_height * _scale);
            var target = new RenderTexture(width, height, 24, RenderTextureFormat.ARGB32, RenderTextureReadWrite.sRGB);
            target.Create();
            RenderTexture previous = RenderTexture.active;
            Texture2D? image = null;
            try
            {
                for (int i = 0; i < 3; i++) // Glyphs enter the atlas during the first pass.
                {
                    RenderTexture.active = target;
                    GL.Viewport(new Rect(0, 0, width, height));
                    GL.Clear(true, true, Color.black);
                    Layout();
                    // Unity 7 dropped the Event argument from Panel.Repaint.
                    if (!Tick(_panel, "Repaint"))
                        Call(_panel, _panel.GetType(), "Repaint", new Event { type = EventType.Repaint });
                    Call(_panel, _panel.GetType(), "Render");
                }
                image = new Texture2D(width, height, TextureFormat.RGBA32, false, false);
                image.ReadPixels(new Rect(0, 0, width, height), 0, 0);
                image.Apply();
                File.WriteAllBytes(path, image.EncodeToPNG());
            }
            finally
            {
                RenderTexture.active = previous;
                if (image != null) UnityEngine.Object.DestroyImmediate(image);
                target.Release();
                UnityEngine.Object.DestroyImmediate(target);
            }
        }

        private static object? Call(object? target, Type type, string name, params object[] arguments)
        {
            for (Type? t = type; t != null; t = t.BaseType)
                foreach (MethodInfo method in t.GetMethods(All))
                    if (method.Name == name && method.GetParameters().Length == arguments.Length) return method.Invoke(target, arguments);
            throw new MissingMethodException(type.Name, name);
        }

        private static PropertyInfo? Property(Type type, string name)
        {
            for (Type? t = type; t != null; t = t.BaseType) if (t.GetProperty(name, All) is { } found) return found;
            return null;
        }

        public void Dispose() { (_panel as IDisposable)?.Dispose(); UnityEngine.Object.DestroyImmediate(_owner); }
    }

    /// <summary>
    /// An engine with scripted answers: it records every call and reports whatever a test puts into it. It stands in for
    /// the native engine, which is built in another track.
    /// </summary>
    internal class FakeEngine : IKlangEngine, IKlangFoley, IKlangMixer, IKlangMusic, IKlangTelemetry
    {
        public readonly List<string> Calls = new List<string>();
        public readonly Dictionary<KlangBusKind, KlangBusMeter> Meters = new Dictionary<KlangBusKind, KlangBusMeter>();
        public readonly List<KlangVoiceInfo> Voices = new List<KlangVoiceInfo>();
        public KlangEngineStats Stats = new KlangEngineStats { SampleRate = 48000, BlockFrames = 256, Output = KlangOutputKind.NativeMixerEffect, AudioThreadAttached = 1 };
        public KlangMusicPosition? Position;
        public KlangError Answer = KlangError.None;
        private readonly HashSet<ulong> _playing = new HashSet<ulong>();
        private int _next;

        public KlangEngineState State { get; set; } = KlangEngineState.Running;
        private KlangResult Log(string call) { Calls.Add(call); return Answer == KlangError.None ? KlangResult.Ok : Answer; }
        private KlangResult<KlangHandle> Begin(string call)
        {
            Calls.Add(call);
            if (Answer != KlangError.None) return Answer;
            KlangHandle handle = KlangHandle.Create(++_next, 1, 7);
            _playing.Add(handle.Raw);
            return handle;
        }

        public KlangResult<KlangHandle> Play(in KlangPlayRequest request) => Begin("Play " + request.Flags);
        public KlangResult Stop(KlangHandle handle, float fadeSeconds = 0.02f) { _playing.Remove(handle.Raw); return Log("Stop"); }
        public KlangResult SetPaused(KlangHandle handle, bool paused) => Log("SetPaused");
        public KlangResult SetMotion(KlangHandle handle, Vector3 position, Vector3 velocity) => Log("SetMotion");
        public KlangResult SetObstruction(KlangHandle handle, in KlangObstruction obstruction) => Log("SetObstruction");
        public KlangResult SetRtpc(KlangHandle handle, KlangRtpcId parameter, float value) => Log("SetRtpc " + parameter + " " + value.ToString("0.###", System.Globalization.CultureInfo.InvariantCulture));
        public KlangResult SetGlobalRtpc(KlangRtpcId parameter, float value) => Log("SetGlobalRtpc");
        public KlangResult SetSwitch(KlangHandle handle, KlangId group, KlangId value) => Log("SetSwitch");
        public KlangResult SetListener(in KlangListenerPose pose) => Log("SetListener");
        public KlangResult SetRoom(in KlangAcousticProbeSnapshot room) => Log("SetRoom");
        public bool IsPlaying(KlangHandle handle) => _playing.Contains(handle.Raw);
        public KlangResult<KlangHandle> Strike(in KlangImpact impact) => Begin("Strike " + impact.Striker + " " + impact.Target + " " + impact.Modifier);
        public KlangResult<KlangHandle> BeginScrape(in KlangImpact contact) => Begin("BeginScrape");
        public KlangResult UpdateScrape(KlangHandle scrape, Vector3 position, float tangentialSpeed, float normalForce) => Log("UpdateScrape");
        public KlangResult SetBusGain(KlangBusKind bus, float decibels, float fadeSeconds = 0.05f) => Log("SetBusGain " + bus + " " + decibels.ToString("0.0", System.Globalization.CultureInfo.InvariantCulture));
        public KlangResult SetBusMute(KlangBusKind bus, bool muted) => Log("SetBusMute " + bus + " " + muted);
        public KlangResult SetSnapshot(KlangId snapshot, float weight, float fadeSeconds = 0.5f) => Log("SetSnapshot " + weight.ToString("0.0", System.Globalization.CultureInfo.InvariantCulture));
        public bool TryReadMeter(KlangBusKind bus, out KlangBusMeter meter) => Meters.TryGetValue(bus, out meter);
        public KlangResult<KlangHandle> PlayTrack(KlangId track, KlangQuantize at = KlangQuantize.Immediate) => Begin("PlayTrack");
        public KlangResult TransitionTo(KlangId segment, KlangQuantize at = KlangQuantize.NextBar) => Log("TransitionTo " + at);
        public KlangResult SetStemGain(KlangId stem, float decibels, float fadeSeconds = 0.5f) => Log("SetStemGain " + decibels.ToString("0.0", System.Globalization.CultureInfo.InvariantCulture));
        public KlangResult PlayStinger(KlangId stinger, KlangQuantize at = KlangQuantize.NextBeat) => Log("PlayStinger " + at);
        public KlangResult StopTrack(float fadeSeconds = 1f, KlangQuantize at = KlangQuantize.Immediate) => Log("StopTrack");
        public bool TryReadPosition(out KlangMusicPosition position) { position = Position ?? default; return Position != null; }
        public bool TryReadStats(out KlangEngineStats stats) { stats = Stats; return true; }
        public int CopyVoices(Span<KlangVoiceInfo> destination)
        {
            int count = Math.Min(destination.Length, Voices.Count);
            for (int i = 0; i < count; i++) destination[i] = Voices[i];
            return count;
        }
    }

    /// <summary>A closed 8 x 3 x 6 m room of box colliders with a listener, one free emitter and one behind a pillar.</summary>
    internal sealed class SampleRoom : IDisposable
    {
        public readonly GameObject Root = new GameObject("Klang Sample Room"), Listener, Free, Hidden;
        private readonly List<GameObject> _others = new List<GameObject>();

        public SampleRoom()
        {
            // The scene of a test run may have a camera with ears of its own.
            foreach (AudioListener other in UnityEngine.Object.FindObjectsByType<AudioListener>(FindObjectsSortMode.None)) { _others.Add(other.gameObject); other.gameObject.SetActive(false); }
            Wall("Floor", new Vector3(0f, -0.1f, 0f), new Vector3(8.4f, 0.2f, 6.4f)); Wall("Ceiling", new Vector3(0f, 3.1f, 0f), new Vector3(8.4f, 0.2f, 6.4f));
            Wall("East", new Vector3(4.1f, 1.5f, 0f), new Vector3(0.2f, 3f, 6.4f)); Wall("West", new Vector3(-4.1f, 1.5f, 0f), new Vector3(0.2f, 3f, 6.4f));
            Wall("North", new Vector3(0f, 1.5f, 3.1f), new Vector3(8.4f, 3f, 0.2f)); Wall("South", new Vector3(0f, 1.5f, -3.1f), new Vector3(8.4f, 3f, 0.2f));
            Wall("Pillar", new Vector3(1.5f, 1.5f, 1.2f), new Vector3(0.8f, 3f, 0.8f));
            Listener = Child("Listener", new Vector3(-1f, 1.5f, 0f));
            Listener.AddComponent<AudioListener>();
            Free = Child("Radio", new Vector3(-3f, 1.5f, 2f));
            Hidden = Child("Generator", new Vector3(3.5f, 1.5f, 2.16f));
        }

        private GameObject Child(string name, Vector3 position) { var child = new GameObject(name); child.transform.SetParent(Root.transform, false); child.transform.position = position; return child; }
        private void Wall(string name, Vector3 center, Vector3 size) => Child(name, center).AddComponent<BoxCollider>().size = size;

        public void Dispose()
        {
            UnityEngine.Object.DestroyImmediate(Root);
            foreach (GameObject other in _others) if (other != null) other.SetActive(true);
        }
    }

    /// <summary>Renders the tabs with the sample project. Called by the capture test and from the command line.</summary>
    public static class StudioCapture
    {
        /// <param name="tabs">Tab numbers to draw, for example "125".</param>
        public static string Run(string folder, string tabs, bool dark, int width, int height, float scale)
        {
            Directory.CreateDirectory(folder);
            var log = new System.Text.StringBuilder();
            using var sample = new StudioSample();
            var state = new StudioState { openEvent = sample.Event, matrix = sample.Matrix, mixer = sample.Mixer, track = sample.Track };
            foreach (char digit in tabs)
            {
                using SampleRoom? room = digit == '5' ? new SampleRoom() : null;
                FakeEngine? fake = room != null ? Simulated(sample, room) : null;
                double now = 100.0;
                state.tab = digit - '1';
                using var session = new StudioSession(() => now, silent: true, engine: fake);
                using var root = new StudioRoot(session, state, dark);
                using var camera = new StudioCamera(width, height, scale, dark);
                camera.Root.Add(root);
                root.SetFindings(StudioDoctor.Run());
                camera.Layout();
                root.SetWidth(width);
                void Step(int frames) { for (int i = 0; i < frames; i++) { now += 1.0 / 60.0; if (fake != null) fake.Stats.BlockMicrosLast = Micros((int)(now * 60.0)); session.Pump(); root.Tick(now); if (i % 30 == 0) camera.Layout(); } }
                root.Current.Audition();
                if (room != null) Selection.activeGameObject = null;
                Step(room != null ? 3000 : 24);
                Prepare(root, session, sample);
                Step(12);
                string path = folder + "/tab" + digit + (dark ? "_dark" : "_light") + "_" + width + ".png";
                camera.Save(path);
                log.Append(path).Append('\n');
            }
            return log.ToString();
        }

        /// <summary>The Scene view overlay over the sample room, drawn the way the Scene view does it: camera first, handles on top.</summary>
        public static string Scene(string folder, int width, int height, float scale)
        {
            Directory.CreateDirectory(folder);
            using var room = new SampleRoom();
            var paint = new Material(Shader.Find("Standard")) { color = new Color(0.42f, 0.44f, 0.47f) };
            foreach (BoxCollider wall in room.Root.GetComponentsInChildren<BoxCollider>())
            {
                if (wall.name == "Ceiling" || wall.name == "South") continue;
                GameObject visible = GameObject.CreatePrimitive(PrimitiveType.Cube);
                UnityEngine.Object.DestroyImmediate(visible.GetComponent<Collider>());
                visible.transform.SetParent(wall.transform, false);
                visible.transform.localScale = wall.size;
                visible.GetComponent<Renderer>().sharedMaterial = paint;
            }
            var light = new GameObject("Light").AddComponent<Light>();
            light.type = LightType.Directional; light.intensity = 0.6f; light.transform.SetParent(room.Root.transform); light.transform.rotation = Quaternion.Euler(55f, 25f, 0f);
            var eye = new GameObject("Eye").AddComponent<Camera>();
            eye.transform.SetParent(room.Root.transform);
            eye.transform.position = new Vector3(-1.5f, 8.5f, -9.5f); eye.transform.LookAt(new Vector3(0.2f, 0.9f, 0.2f));
            eye.fieldOfView = 46f; eye.clearFlags = CameraClearFlags.SolidColor; eye.backgroundColor = new Color(0.16f, 0.17f, 0.19f); eye.enabled = false;

            var probe = new AcousticProbe();
            probe.Scan(room.Listener.transform.position, room.Listener.transform, new (string, Vector3, Transform?)[] { ("Foley/Pot/Hit", room.Free.transform.position, null), ("Ambience/Wind", room.Hidden.transform.position, null), ("Voice/Gibberish", new Vector3(3f, 1.5f, 1.05f), null) });
            var overlay = new AcousticOverlay(probe);
            using var camera = new StudioCamera(width, height, scale, dark: true);
            var picture = new RenderTexture((int)(width * scale), (int)(height * scale), 24);
            eye.targetTexture = picture;
            eye.Render();
            var view = new IMGUIContainer(() =>
            {
                if (Event.current.type != EventType.Repaint) return;
                GUI.DrawTexture(new Rect(0, 0, width, height), picture);
                Handles.SetCamera(eye);
                GL.Viewport(new Rect(0, 0, width * scale, height * scale));
                overlay.Draw();
            });
            view.style.width = width; view.style.height = height;
            camera.Root.Add(view);
            string path = folder + "/scene_overlay.png";
            camera.Save(path);
            UnityEngine.Object.DestroyImmediate(paint);
            eye.targetTexture = null;
            picture.Release();
            UnityEngine.Object.DestroyImmediate(picture);
            return path;
        }

        /// <summary>Preview cost in milliseconds per second of sound, after a warm-up. For the report, not a gate.</summary>
        public static string Cost()
        {
            using var sample = new StudioSample();
            var log = new System.Text.StringBuilder();
            void Measure(string name, Action<PreviewEngine> start)
            {
                using var engine = new PreviewEngine();
                engine.Mixer = sample.Mixer; engine.Matrix = sample.Matrix;
                var block = new float[PreviewEngine.BlockFrames * 2];
                start(engine);
                for (int i = 0; i < 190; i++) engine.RenderBlock(block, 0);
                start(engine);
                // The fastest of many short runs: other programs can only make a run slower, never faster.
                double best = double.MaxValue;
                var clock = new System.Diagnostics.Stopwatch();
                for (int run = 0; run < 60; run++)
                {
                    clock.Restart();
                    for (int i = 0; i < 6; i++) engine.RenderBlock(block, 0);
                    best = Math.Min(best, clock.Elapsed.TotalMilliseconds);
                }
                log.AppendLine(name + ": " + (best / (6 * PreviewEngine.BlockFrames / 48000.0)).ToString("0.0") + " ms per second");
            }
            Measure("silence", static _ => { });
            Measure("strike", static e => e.Strike(new KlangImpact(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot, Vector3.zero, 4f, 1f)));
            Measure("event", e => { e.Register(sample.Event); e.Play(new KlangPlayRequest(sample.Event.Id).With(KlangPlayFlags.IgnoreCooldown)); });
            Measure("music", e => { e.Music.Register(sample.Track); e.PlayTrack(sample.Track.Id); });
            return log.ToString();
        }

        /// <summary>Script time and garbage of one interface frame per tab while sound plays. For the report, not a gate.</summary>
        public static string FrameCost()
        {
            using var sample = new StudioSample();
            var log = new System.Text.StringBuilder();
            for (int tab = 1; tab <= StudioRoot.TabCount; tab++)
            {
                using SampleRoom? room = tab == 5 ? new SampleRoom() : null;
                using var host = new StudioHost(tab, room != null ? Simulated(sample, room) : null, sample);
                host.Root.Current.Audition();
                host.Step(60);
                var times = new List<double>();
                var clock = new System.Diagnostics.Stopwatch();
                long bytes = 0;
                for (int i = 0; i < 240; i++)
                {
                    host.Now += 1.0 / 60.0;
                    host.Session.Pump();
                    long before = UnityEngine.Profiling.Profiler.GetMonoUsedSizeLong();
                    clock.Restart();
                    host.Root.Tick(host.Now);
                    times.Add(clock.Elapsed.TotalMilliseconds);
                    bytes += Math.Max(0, UnityEngine.Profiling.Profiler.GetMonoUsedSizeLong() - before);
                }
                times.Sort();
                log.AppendLine("tab " + tab + ": median " + times[120].ToString("0.000") + " ms, p95 " + times[228].ToString("0.000") + " ms, " + (bytes / 240 / 1024.0).ToString("0.0") + " KB per frame");
            }
            return log.ToString();
        }

        /// <summary>A plausible block time with a few spikes, for the look of the graph only.</summary>
        private static float Micros(int i)
        {
            uint x = (uint)i * 2654435761u; x ^= x >> 15; x *= 2246822519u; x ^= x >> 13;
            float noise = x / 4294967296f;
            return 190f + 45f * Mathf.Sin(i * 0.004f) + 70f * noise + (i % 977 == 0 ? 640f : i % 211 == 0 ? 230f : 0f);
        }

        private static FakeEngine Simulated(StudioSample sample, SampleRoom room)
        {
            var fake = new FakeEngine();
            fake.Stats.RealVoices = 41; fake.Stats.VirtualVoices = 87; fake.Stats.VoicesStolen = 3; fake.Stats.CpuLoad = 0.043f; fake.Stats.NativeBytes = 13002342; fake.Stats.SampleBytes = 66060288; fake.Stats.BlockMicrosPeak = 912f;
            fake.Meters[KlangBusKind.Master] = new KlangBusMeter { PeakL = 0.35f, PeakR = 0.31f, RmsL = 0.12f, RmsR = 0.11f, LufsMomentary = -18f, LufsShortTerm = -19.4f, LufsIntegrated = -20.1f, TruePeakL = 0.71f, TruePeakR = 0.66f };
            string[] keys = { "Foley/Pot/Hit", "Ambience/Wind", "Foley/Rope/Creak", "Voice/Gibberish", "Foley/Footstep/Wood" };
            KlangBusKind[] buses = { KlangBusKind.Foley, KlangBusKind.Ambience, KlangBusKind.Foley, KlangBusKind.Voice, KlangBusKind.Foley };
            for (int i = 0; i < 24; i++)
                fake.Voices.Add(new KlangVoiceInfo
                {
                    Handle = KlangHandle.Create(i + 1, 1, 7), Event = KlangId.From(keys[i % 5]), Bus = buses[i % 5], Audibility = 0.8f * Mathf.Pow(0.78f, i), Occlusion = i == 1 ? 0.99f : 0f, IsVirtual = (byte)(i > 13 ? 1 : 0),
                    Position = i == 0 ? room.Free.transform.position : i == 1 ? room.Hidden.transform.position : Vector3.zero,
                });
            return fake;
        }

        private static void Prepare(StudioRoot root, StudioSession session, StudioSample sample)
        {
            if (root.Current is EventsTab events) { events.Select(3); events.Audition(); }
            if (root.Current is MatrixTab matrix) matrix.Audition();
            if (root.Current is MixerTab mixer) { session.PlayEvent(sample.Event, new Dictionary<string, float> { ["Velocity"] = 0.9f }); mixer.Side.Activate(sample.Cave); }
            if (root.Current is MusicTab music) music.TransitionTo(1, KlangQuantize.NextBar);
        }
    }

    /// <summary>The whole interface in an off-screen panel, on a clock the test moves by hand.</summary>
    internal sealed class StudioHost : IDisposable
    {
        public double Now = 100.0;
        public readonly StudioState State = new StudioState();
        public readonly StudioSession Session;
        public readonly StudioRoot Root;
        public readonly StudioCamera Camera;
        private readonly List<UnityEngine.Object> _copies = new List<UnityEngine.Object>();
        private readonly Func<IKlangEngine?>? _createEngine = KlangStudioBridge.CreatePreviewEngine;

        /// <param name="sample">Opens copies of these assets, so a test can edit them.</param>
        public StudioHost(int tab = 1, FakeEngine? engine = null, StudioSample? sample = null, bool dark = true, int width = 1440, int height = 860, float scale = 1f)
        {
            if (sample != null) { State.openEvent = Copy(sample.Event); State.matrix = Copy(sample.Matrix); State.mixer = Copy(sample.Mixer); State.track = Copy(sample.Track); }
            State.tab = tab - 1;
            KlangStudioBridge.CreatePreviewEngine = null; // these tests are about the window and its built-in preview
            Session = new StudioSession(() => Now, silent: true, engine: engine, state: State);
            Root = new StudioRoot(Session, State, dark);
            Camera = new StudioCamera(width, height, scale, dark);
            Camera.Root.Add(Root);
            Camera.Layout();
            Root.SetWidth(width);
            Camera.Layout();
        }

        public T Tab<T>() where T : StudioTab { Assert.That(Root.Current, Is.InstanceOf<T>()); return (T)Root.Current; }

        public void Step(int frames = 1)
        {
            for (int i = 0; i < frames; i++) { Now += 1.0 / 60.0; Session.Pump(); Root.Tick(Now); }
            Camera.Update();
        }

        public void Press(string name)
        {
            Camera.Layout();
            StudioButton button = Root.Current.Q<StudioButton>(name) ?? Root.Q<StudioButton>(name);
            Assert.That(button, Is.Not.Null, "no button named " + name);
            Assert.That(button.enabledInHierarchy, Is.True, name + " is disabled");
            button.Press();
        }

        public void Key(KeyCode key, EventModifiers modifiers = EventModifiers.None, VisualElement? target = null)
        {
            using KeyDownEvent e = KeyDownEvent.GetPooled('\0', key, modifiers);
            e.target = target ?? Root;
            (target ?? Root).SendEvent(e);
        }

        public void Click(VisualElement target)
        {
            Vector2 at = target.worldBound.center;
            foreach (EventType type in new[] { EventType.MouseDown, EventType.MouseUp })
            {
                var system = new Event { type = type, button = 0, clickCount = 1, mousePosition = at };
                using EventBase e = type == EventType.MouseDown ? (EventBase)PointerDownEvent.GetPooled(system) : PointerUpEvent.GetPooled(system);
                e.target = target;
                target.SendEvent(e);
            }
        }

        private T Copy<T>(T asset) where T : ScriptableObject { T copy = UnityEngine.Object.Instantiate(asset); copy.name = asset.name; _copies.Add(copy); return copy; }

        public void Dispose()
        {
            Root.Dispose();
            Session.Dispose();
            Camera.Dispose();
            KlangStudioBridge.CreatePreviewEngine = _createEngine;
            foreach (UnityEngine.Object copy in _copies) { Undo.ClearUndo(copy); UnityEngine.Object.DestroyImmediate(copy); }
        }
    }

    /// <summary>The window without any asset: it must open, explain itself and react to keys.</summary>
    [TestFixture]
    public sealed class KlangStudioShellTests
    {
        [SetUp] public void SetUp() => StudioStateStore.Persist = false;
        [TearDown] public void TearDown() => StudioStateStore.Persist = true;

        [Test]
        public void EveryTab_MountsAndRuns_WithoutAnyAsset([NUnit.Framework.Range(1, 5)] int tab, [Values] bool dark)
        {
            using var host = new StudioHost(tab, dark: dark);
            Assert.That(host.Root.TabIndex, Is.EqualTo(tab - 1));
            host.Step(3);
            Assert.DoesNotThrow(() => host.Root.Current.Audition());
            host.Step(15);
            host.Root.RefreshAll();
            host.Session.StopAll();
            host.Step(3);
            LogAssert.NoUnexpectedReceived();
        }

        [TestCase(1, "new-event")]
        [TestCase(3, "new-mixer")]
        [TestCase(4, "new-track")]
        public void EmptyTab_SaysWhatToDo_AndOffersIt(int tab, string button)
        {
            using var host = new StudioHost(tab);
            VisualElement empty = host.Root.Current.Q(className: "klang-empty");
            Assert.That(empty, Is.Not.Null);
            Assert.That(empty.Q<Label>(className: "klang-empty__hint").text, Is.Not.Empty);
            Assert.That(empty.Q<StudioButton>(button), Is.Not.Null);
        }

        [Test]
        public void MaterialsTab_WorksWithoutAMatrix()
        {
            using var host = new StudioHost(2);
            Assert.That(host.Root.Query(className: "klang-cell").ToList().Count, Is.EqualTo(256));
            Assert.That(host.Root.Current.Audition(), Is.True, "every pair has a built-in default");
            host.Step(3);
            Assert.That(host.Session.IsAuditioning, Is.True);
        }

        [Test]
        public void Shortcuts_FollowTheMap()
        {
            Assert.That(StudioShortcuts.Map(KeyCode.Space, false, false, false), Is.EqualTo(StudioKey.Audition));
            Assert.That(StudioShortcuts.Map(KeyCode.L, false, false, false), Is.EqualTo(StudioKey.Loop));
            Assert.That(StudioShortcuts.Map(KeyCode.Escape, false, false, false), Is.EqualTo(StudioKey.Cancel));
            Assert.That(StudioShortcuts.Map(KeyCode.F, true, false, false), Is.EqualTo(StudioKey.Search));
            for (int i = 0; i < 5; i++)
            {
                Assert.That(StudioShortcuts.Map(KeyCode.Alpha1 + i, false, false, false), Is.EqualTo(StudioKey.Tab1 + i));
                Assert.That(StudioShortcuts.Map(KeyCode.Keypad1 + i, false, false, false), Is.EqualTo(StudioKey.Tab1 + i));
            }
        }

        [Test]
        public void Shortcuts_StayOutOfTheWay_WhileTyping([Values(KeyCode.Space, KeyCode.Alpha1, KeyCode.Alpha5, KeyCode.L, KeyCode.Escape)] KeyCode key)
        {
            Assert.That(StudioShortcuts.Map(key, action: false, shiftOrAlt: false, typing: true), Is.EqualTo(StudioKey.None));
            Assert.That(StudioShortcuts.Map(key, action: false, shiftOrAlt: true, typing: false), Is.EqualTo(StudioKey.None));
            var field = new TextField();
            Assert.That(StudioShortcuts.IsTyping(field.Q(className: "unity-base-text-field__input") ?? field), Is.True);
            Assert.That(StudioShortcuts.IsTyping(new Button()), Is.False);
        }

        [Test]
        public void Keys_SwitchTabs_AndSpaceStartsAndStops()
        {
            using var host = new StudioHost();
            for (int i = 4; i >= 0; i--)
            {
                host.Key(KeyCode.Alpha1 + i);
                Assert.That(host.Root.TabIndex, Is.EqualTo(i));
                Assert.That(host.State.tab, Is.EqualTo(i), "the window remembers the tab");
            }
            host.Key(KeyCode.Alpha2);
            host.Key(KeyCode.Space);
            host.Step();
            Assert.That(host.Session.IsAuditioning, Is.True);
            Assert.That(host.Root.Q<StudioButton>("play").Text, Is.EqualTo("Stop"));
            host.Key(KeyCode.Space);
            host.Step(6);
            Assert.That(host.Session.IsAuditioning, Is.False);
            Assert.That(host.Root.Q<StudioButton>("play").Text, Is.EqualTo("Play"));
        }

        [Test]
        public void Space_InATextField_DoesNotAudition()
        {
            using var host = new StudioHost(2);
            var field = new TextField();
            host.Root.Current.Add(field);
            host.Camera.Layout();
            host.Key(KeyCode.Space, target: field.Q(className: "unity-base-text-field__input"));
            host.Key(KeyCode.Alpha5, target: field.Q(className: "unity-base-text-field__input"));
            Assert.That(host.Session.IsAuditioning, Is.False);
            Assert.That(host.Root.TabIndex, Is.EqualTo(1));
        }

        [Test]
        public void Loop_StartsAgain_UntilStopped()
        {
            using var host = new StudioHost(2);
            host.Key(KeyCode.L);
            Assert.That(host.Session.Loop, Is.True);
            host.Session.Strike(null, new KlangImpact(KlangMaterialKind.ClothWool, KlangMaterialKind.ClothWool, Vector3.zero, 2f, 0.5f));
            KlangHandle first = host.Session.Current;
            host.Step(240);
            Assert.That(host.Session.Current, Is.Not.EqualTo(first));
            host.Session.StopAll();
            host.Step(60);
            Assert.That(host.Session.IsAuditioning, Is.False);
        }

        [Test]
        public void Layout_AdaptsToTheWidth()
        {
            using var host = new StudioHost();
            foreach ((int width, bool compact, bool narrow) in new[] { (1440, false, false), (1000, true, false), (720, true, true) })
            {
                host.Root.SetWidth(width);
                Assert.That(host.Root.ClassListContains("klang-compact"), Is.EqualTo(compact), width + " px");
                Assert.That(host.Root.ClassListContains("klang-narrow"), Is.EqualTo(narrow), width + " px");
            }
        }

        [Test]
        public void EveryTab_FitsTheMinimumWidth([NUnit.Framework.Range(1, 5)] int tab)
        {
            using var host = new StudioHost(tab, width: 720);
            host.Step(2);
            foreach (string name in new[] { "play", "stop-all", "loop", "tab-1", "tab-5", "mute", "solo-clear" })
            {
                Rect at = host.Root.Q<StudioButton>(name).worldBound;
                Assert.That(at.xMin >= 0f && at.xMax <= 720f && at.width > 10f, Is.True, name + " at " + at);
            }
            Rect last = host.Root.Q<StudioButton>("tab-5").worldBound, strip = host.Root.Q(className: "klang-tabs").worldBound;
            Assert.That(last.xMax, Is.LessThanOrEqualTo(strip.xMax + 0.5f), "no tab is cut off");
        }

        [Test]
        public void Materials_LeaveRoomForTheInspector_InASmallWindow()
        {
            using var host = new StudioHost(2, width: 720, height: 560);
            Rect page = host.Root.Current.worldBound, side = host.Tab<MatrixTab>().Inspector.worldBound, grid = host.Tab<MatrixTab>().Grid.worldBound;
            Assert.That(side.height, Is.GreaterThan(120f));
            Assert.That(side.yMax, Is.LessThanOrEqualTo(page.yMax + 0.5f));
            Assert.That(grid.yMax, Is.LessThanOrEqualTo(side.yMin + 0.5f), "the grid does not run under the inspector");
        }

        // ---- theme ----

        [TestCase("klang-dark", "#383838")]
        [TestCase("klang-light", "#C8C8C8")]
        public void StatusColours_HaveContrastThreeToOne(string theme, string background)
        {
            string sheet = File.ReadAllText(Path.GetFullPath(StudioTheme.StylePath));
            int start = sheet.IndexOf("." + theme + " {", StringComparison.Ordinal);
            string block = sheet.Substring(start, sheet.IndexOf('}', start) - start);
            foreach (string token in new[] { "accent", "safe", "warm", "hot", "virtual" })
            {
                System.Text.RegularExpressions.Match match = System.Text.RegularExpressions.Regex.Match(block, "--klang-" + token + @":\s*(#[0-9A-Fa-f]{6})");
                Assert.That(match.Success, Is.True, token);
                Assert.That(Contrast(match.Groups[1].Value, background), Is.GreaterThanOrEqualTo(3f), theme + " " + token);
            }
        }

        private static float Contrast(string a, string b)
        {
            float x = Luminance(a), y = Luminance(b);
            return (Mathf.Max(x, y) + 0.05f) / (Mathf.Min(x, y) + 0.05f);

            static float Luminance(string html)
            {
                ColorUtility.TryParseHtmlString(html, out Color c);
                return 0.2126f * Channel(c.r) + 0.7152f * Channel(c.g) + 0.0722f * Channel(c.b);
            }

            static float Channel(float v) => v <= 0.03928f ? v / 12.92f : Mathf.Pow((v + 0.055f) / 1.055f, 2.4f);
        }

        private sealed class Probe : StudioCanvas
        {
            public StudioPalette Colours => Palette;
            protected override void Draw(MeshGenerationContext context, Rect area) { }
        }

        [Test]
        public void DrawnElements_GetTheirColours_FromTheTheme()
        {
            StudioPalette[] palettes = new StudioPalette[2];
            for (int i = 0; i < 2; i++)
            {
                using var host = new StudioHost(dark: i == 0);
                var probe = new Probe();
                host.Root.Add(probe);
                host.Camera.Layout();
                palettes[i] = probe.Colours;
                foreach (Color c in new[] { probe.Colours.Accent, probe.Colours.Safe, probe.Colours.Warm, probe.Colours.Hot, probe.Colours.Virtual, probe.Colours.Text, probe.Colours.Well, probe.Colours.RampLow, probe.Colours.RampHigh })
                    Assert.That(c.a, Is.GreaterThan(0.5f), "every token resolves");
            }
            Assert.That(palettes[0].Accent, Is.Not.EqualTo(palettes[1].Accent));
            Assert.That(palettes[0].Text.grayscale, Is.GreaterThan(palettes[1].Text.grayscale));
        }

        // ---- badges and status ----

        [TestCase((byte)0, "GC unknown")]
        [TestCase((byte)1, "GC-safe")]
        [TestCase((byte)2, "GC can interrupt")]
        public void GcBadge_ClaimsSafety_OnlyWhenTheEngineSaysSo(byte attached, string expected)
        {
            var engine = new FakeEngine();
            engine.Stats.AudioThreadAttached = attached;
            using var host = new StudioHost(5, engine);
            host.Step();
            VisualElement badge = host.Root.Q("gc-badge");
            Assert.That(badge.Q<Label>().text, Is.EqualTo(expected));
            Assert.That(badge.ClassListContains("klang-badge--safe"), Is.EqualTo(attached == 1));
            Assert.That(badge.ClassListContains("klang-badge--hot"), Is.EqualTo(attached == 2));
            Assert.That(host.Tab<ProfilerTab>().GcText, Is.EqualTo(expected));
        }

        [Test]
        public void Doctor_RunsAndPutsWarningsFirst()
        {
            List<StudioFinding> findings = StudioDoctor.Run();
            for (int i = 1; i < findings.Count; i++) Assert.That(findings[i].IsWarning && !findings[i - 1].IsWarning, Is.False);
            foreach (StudioFinding finding in findings) Assert.That(finding.Detail, Is.Not.Empty, finding.Message);
        }

        [Test]
        public void StatusBar_HidesNotesAboutThePreview_WhileAnotherEnginePlays()
        {
            var findings = new[] { new StudioFinding(true, "A warning", "", null), new StudioFinding(false, "A note about the preview", "", null) };
            foreach (bool preview in new[] { true, false })
            {
                using var host = new StudioHost(engine: preview ? null : new FakeEngine());
                host.Root.SetFindings(findings);
                host.Step();
                Assert.That(host.Root.Q<Label>("doctor").text, Is.EqualTo("A warning"));
                host.Root.SetFindings(new[] { findings[1] });
                host.Step(20);
                Assert.That(host.Root.Q<Label>("doctor").text, Is.EqualTo(preview ? "A note about the preview" : "No problems found"));
            }
        }

        [Test]
        public void Window_CreateGUI_BuildsAndRebuildsTheInterface()
        {
            var window = ScriptableObject.CreateInstance<KlangStudioWindow>();
            try
            {
                MethodInfo create = typeof(KlangStudioWindow).GetMethod("CreateGUI", BindingFlags.Instance | BindingFlags.NonPublic)!;
                create.Invoke(window, null);
                Assert.That(window.Root, Is.Not.Null);
                Assert.That(window.rootVisualElement.childCount, Is.EqualTo(1));
                create.Invoke(window, null);
                Assert.That(window.rootVisualElement.childCount, Is.EqualTo(1), "a second call replaces the first interface");
                Assert.That(window.titleContent.text, Is.EqualTo("Klang Studio"));
            }
            finally { UnityEngine.Object.DestroyImmediate(window); }
            LogAssert.NoUnexpectedReceived();
        }

        [UnityTest]
        public System.Collections.IEnumerator Window_OpensShowsEveryTabAndCloses()
        {
            if (SystemInfo.graphicsDeviceType == UnityEngine.Rendering.GraphicsDeviceType.Null) Assert.Ignore("A window can only be shown with a graphics device: run without -nographics.");
            int tab = StudioStateStore.instance.state.tab;
            KlangStudioWindow window = KlangStudioWindow.Open();
            try
            {
                for (int i = 0; i < 30 && window.Root == null; i++) yield return null;
                Assert.That(window.Root, Is.Not.Null, "CreateGUI built the interface");
                Assert.That(window.titleContent.text, Is.EqualTo("Klang Studio"));
                for (int i = 0; i < StudioRoot.TabCount; i++)
                {
                    window.Root!.SelectTab(i);
                    yield return null;
                    yield return null;
                    Assert.That(window.Root!.TabIndex, Is.EqualTo(i));
                    Assert.That(window.Root.Current.panel, Is.Not.Null);
                }
            }
            finally { window.Close(); StudioStateStore.instance.state.tab = tab; }
            LogAssert.NoUnexpectedReceived();
        }
    }

    /// <summary>Writes pictures for review. A fixture of its own, because it builds and deletes the sample assets itself.</summary>
    public sealed class KlangStudioCaptureTests
    {
        /// <summary>Writes the review pictures. Run it by name; the folder comes from KLANG_STUDIO_CAPTURE_DIR.</summary>
        [Test, Explicit("Writes pictures for a visual review")]
        public void CaptureEveryTab([Values] bool dark)
        {
            string folder = Environment.GetEnvironmentVariable("KLANG_STUDIO_CAPTURE_DIR") ?? "Logs/Klang/StudioCapture";
            foreach (string path in StudioCapture.Run(folder, "12345", dark, 1440, 860, 1.25f).Split('\n')) if (path.Length > 0) Assert.That(new FileInfo(path).Length, Is.GreaterThan(10000));
        }
    }

    /// <summary>Every tab with a real project open, against the built-in preview and against a scripted engine.</summary>
    [TestFixture]
    public sealed class KlangStudioTabTests
    {
        private StudioSample _sample = null!;

        [OneTimeSetUp] public void CreateSample() { StudioStateStore.Persist = false; _sample = new StudioSample(); }
        [OneTimeTearDown] public void DeleteSample() { _sample.Dispose(); StudioStateStore.Persist = true; }

        [Test]
        public void EveryTab_MountsPlaysAndStops_WithAssetsOpen([NUnit.Framework.Range(1, 5)] int tab, [Values] bool dark)
        {
            using var host = new StudioHost(tab, sample: _sample, dark: dark);
            host.Step(3);
            Assert.That(host.Root.Current.Audition(), Is.True);
            host.Step(20);
            Assert.That(host.Session.IsAuditioning, Is.True);
            host.Root.RefreshAll();
            host.Session.StopAll();
            host.Step(6);
            Assert.That(host.Session.IsAuditioning, Is.False);
            LogAssert.NoUnexpectedReceived();
        }

        [Test]
        public void EveryTab_SurvivesALostAsset_AndAnEngineThatRefuses([NUnit.Framework.Range(1, 5)] int tab)
        {
            var engine = new FakeEngine { Answer = KlangError.EngineNotRunning };
            using var host = new StudioHost(tab, engine, _sample);
            host.Step(2);
            Assert.DoesNotThrow(() => host.Root.Current.Audition());
            host.Step(2);
            Assert.That(host.Session.IsAuditioning, Is.False);
            foreach (UnityEngine.Object? asset in new UnityEngine.Object?[] { host.State.openEvent, host.State.matrix, host.State.mixer, host.State.track }) UnityEngine.Object.DestroyImmediate(asset);
            host.State.openEvent = null; host.State.matrix = null; host.State.mixer = null; host.State.track = null;
            Assert.DoesNotThrow(() => { host.Root.RefreshAll(); host.Step(8); host.Root.Current.Audition(); });
        }

        // ---- events ----

        [Test]
        public void Events_ListLayers_InTreeOrder()
        {
            using var host = new StudioHost(1, sample: _sample);
            var tab = host.Tab<EventsTab>();
            var ids = new List<int>();
            foreach (EventNodeRow row in tab.Rows) ids.Add(row.NodeId);
            Assert.That(ids, Is.EqualTo(new[] { 1, 2, 5, 6, 3, 7, 8, 4 }));
            tab.Select(7);
            Assert.That(tab.SelectedNode, Is.EqualTo(7));
        }

        [Test]
        public void Events_AddEveryKindOfLayer_AndUndoIt()
        {
            using var host = new StudioHost(1, sample: _sample);
            var tab = host.Tab<EventsTab>();
            int before = tab.Asset!.nodes.Count;
            foreach (Type type in EventGraph.NodeTypes)
            {
                Undo.IncrementCurrentGroup();
                tab.AddLayer(1, type);
                host.Step();
                Assert.That(tab.Asset.nodes.Count, Is.EqualTo(before + 1), type.Name);
                Assert.That(tab.Asset.nodes[before].GetType(), Is.EqualTo(type));
                Assert.That(tab.Rows.Count, Is.EqualTo(before + 1));
                Undo.PerformUndo();
                host.Step();
                Assert.That(tab.Asset.nodes.Count, Is.EqualTo(before), "Undo removes the " + type.Name);
                Assert.That(tab.Rows.Count, Is.EqualTo(before), "Undo refreshes the list");
            }
        }

        [Test]
        public void Events_ChildLists_StayInStep_WhenLayersMove()
        {
            using var host = new StudioHost(1, sample: _sample);
            KlangEventSO asset = host.State.openEvent!;
            var soft = (KlangRandomNode)EventGraph.Find(asset, 2)!;
            var blend = (KlangBlendNode)EventGraph.Find(asset, 1)!;
            Assert.That(EventGraph.Move(asset, 6, -1), Is.True);
            Assert.That(soft.children, Is.EqualTo(new[] { 6, 5 }));
            Assert.That(soft.weights, Is.EqualTo(new[] { 2f, 1f }), "the weight travels with its layer");
            KlangNode copy = EventGraph.Duplicate(asset, 6)!;
            Assert.That(soft.children, Has.Member(copy.id));
            Assert.That(soft.weights.Count, Is.EqualTo(soft.children.Count));
            EventGraph.Remove(asset, 3);
            Assert.That(blend.children, Is.EqualTo(new[] { 2, 4 }));
            Assert.That(blend.positions, Is.EqualTo(new[] { 0f, 0.55f }));
            Assert.That(EventGraph.Find(asset, 7), Is.Null, "children go with their parent");
        }

        [Test]
        public void Events_PitchAndDelay_AreStoredInTheAssetFormat()
        {
            using var host = new StudioHost(1, sample: _sample);
            KlangEventSO asset = host.State.openEvent!;
            EventGraph.SetPitch(asset, 4, 3f);
            Assert.That(EventGraph.PitchOf(asset, 4), Is.EqualTo(3f));
            Assert.That(asset.parameters.Exists(c => c.nodeId == 4 && c.target == KlangRtpcCurve.Target.PitchSemitones), Is.True);
            EventGraph.SetPitch(asset, 4, 0f);
            Assert.That(asset.parameters.Exists(c => c.nodeId == 4), Is.False, "zero leaves nothing behind");
            Assert.That(EventGraph.TryGetDelay(asset, 4, out _), Is.False);
            EventGraph.SetDelay(asset, 4, 0.25f);
            Assert.That(EventGraph.TryGetDelay(asset, 4, out float delay), Is.True);
            Assert.That(delay, Is.EqualTo(0.25f));
            Assert.That(EventGraph.ParentOf(asset, 4, out _), Is.InstanceOf<KlangTimelineNode>());
        }

        [Test]
        public void Events_DroppedClips_BecomeOneLayerEach()
        {
            using var host = new StudioHost(1, sample: _sample);
            var tab = host.Tab<EventsTab>();
            tab.DropClips(3, new List<AudioClip> { _sample.Clips[4], _sample.Clips[5] });
            host.Step();
            Assert.That(((KlangRandomNode)EventGraph.Find(tab.Asset!, 3)!).children.Count, Is.EqualTo(4));
            Assert.That(tab.Rows.Count, Is.EqualTo(10));
        }

        [Test]
        public void Events_LiveParameters_ReachTheSoundingInstance()
        {
            var engine = new FakeEngine();
            using var host = new StudioHost(1, engine, _sample);
            var tab = host.Tab<EventsTab>();
            foreach (string name in new[] { "Velocity", "Mass", "Wetness", "Tension", "RoomSize", "Chaos" }) Assert.That(tab.Parameters.Bar(name), Is.Not.Null, name);
            Assert.That(tab.Parameters.Bar("Mass")!.Caption!.text, Is.EqualTo("MassKg"));
            Assert.That(tab.Audition(), Is.True);
            engine.Calls.Clear();
            tab.Parameters.Bar("Velocity")!.Value = 0.9f;
            tab.Parameters.Bar("Chaos")!.Value = 0.5f;
            Assert.That(engine.Calls.Count, Is.EqualTo(2));
            Assert.That(engine.Calls[0], Does.StartWith("SetRtpc").And.EndsWith("0.9"));
            Assert.That(engine.Calls[1], Does.EndWith("0.5"));
            Assert.That(tab.Parameters.Values.ContainsKey("Mass"), Is.False, "'auto' sends nothing");
        }

        [Test]
        public void Events_Velocity_MakesThePreviewLouder()
        {
            float soft = RtpcPanel.Render(_sample.Event, new Dictionary<string, float> { ["Velocity"] = 0.2f }).Peak, hard = RtpcPanel.Render(_sample.Event, new Dictionary<string, float> { ["Velocity"] = 1f }).Peak;
            Assert.That(PreviewMath.ToDb(hard) - PreviewMath.ToDb(soft), Is.GreaterThan(6f));
        }

        [Test]
        public void Blend_NeighboursKeepEqualPower()
        {
            var blend = new KlangBlendNode { children = { 1, 2, 3 }, positions = { 0f, 1f, 0.5f } };
            for (float v = 0f; v <= 1f; v += 0.05f)
            {
                float power = 0f;
                for (int c = 0; c < 3; c++) power += Mathf.Pow(EventGraph.BlendWeight(blend, c, v), 2f);
                Assert.That(power, Is.EqualTo(1f).Within(1e-4f), "at " + v);
            }
        }

        // ---- materials ----

        [Test]
        public void Matrix_ClickingACell_SelectsAndStrikesIt()
        {
            var engine = new FakeEngine();
            using var host = new StudioHost(2, engine, _sample);
            var tab = host.Tab<MatrixTab>();
            host.Step();
            int cell = (int)KlangMaterialKind.HeavySteel * 16 + (int)KlangMaterialKind.Rubber;
            host.Click(tab.Query(className: "klang-cell").ToList()[cell]);
            Assert.That(tab.Key.Striker, Is.EqualTo(KlangMaterialKind.HeavySteel));
            Assert.That(tab.Key.Target, Is.EqualTo(KlangMaterialKind.Rubber));
            Assert.That(engine.Calls, Has.Member("Strike HeavySteel Rubber Dry"));
        }

        [Test]
        public void Matrix_EverySurface_HasAButtonThatPlaysIt()
        {
            var engine = new FakeEngine();
            using var host = new StudioHost(2, engine, _sample);
            Array surfaces = Enum.GetValues(typeof(KlangSurfaceModifier));
            Assert.That(surfaces.Length, Is.EqualTo(6));
            foreach (KlangSurfaceModifier surface in surfaces)
            {
                host.Press("modifier-" + surface);
                Assert.That(host.Tab<MatrixTab>().Key.Modifier, Is.EqualTo(surface));
                Assert.That(engine.Calls[engine.Calls.Count - 1], Does.EndWith(surface.ToString()));
            }
        }

        [Test]
        public void Matrix_Arrows_MoveTheSelection_AndStopAtTheEdge()
        {
            using var host = new StudioHost(2, sample: _sample);
            var tab = host.Tab<MatrixTab>();
            tab.SelectCell(0, 0);
            host.Key(KeyCode.LeftArrow, target: tab.Grid);
            Assert.That(tab.Key.Target, Is.EqualTo((KlangMaterialKind)0));
            host.Key(KeyCode.RightArrow, target: tab.Grid);
            host.Key(KeyCode.DownArrow, target: tab.Grid);
            Assert.That((host.State.striker, host.State.target), Is.EqualTo((1, 1)));
        }

        [Test]
        public void Matrix_AuthorCopyPasteMirrorRemove()
        {
            using var host = new StudioHost(2, sample: _sample);
            var tab = host.Tab<MatrixTab>();
            KlangMaterialMatrixSO matrix = tab.Matrix!;
            int authored = matrix.cells.Count;
            tab.SelectCell((int)KlangMaterialKind.WoodHard, (int)KlangMaterialKind.EnamelPot);
            Assert.That(tab.Command("Copy", true), Is.True);
            tab.SelectCell((int)KlangMaterialKind.Rubber, (int)KlangMaterialKind.ThinTin);
            var key = tab.Key;
            Assert.That(MatrixEdit.Find(matrix, key), Is.Null);
            Assert.That(tab.Command("Paste", true), Is.True);
            KlangMaterialMatrixSO.Cell pasted = MatrixEdit.Find(matrix, key)!;
            Assert.That(pasted.brightness, Is.EqualTo(1.2f));
            Assert.That(pasted.modes.Count, Is.EqualTo(8));
            Assert.That(pasted.modes, Is.Not.SameAs(MatrixEdit.Find(matrix, new MatrixKey(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot, KlangSurfaceModifier.Dry))!.modes));
            Assert.That(MatrixEdit.Mirror(matrix, key), Is.True);
            Assert.That(MatrixEdit.Find(matrix, key.Mirrored), Is.Not.Null);
            MatrixEdit.Remove(matrix, key);
            Assert.That(MatrixEdit.Find(matrix, key), Is.Null);
            Assert.That(matrix.cells.Count, Is.EqualTo(authored + 1), "only the mirrored cell is left");
        }

        [Test]
        public void Matrix_ModalPreset_CanBeTakenFromAnotherMaterial()
        {
            using var host = new StudioHost(2, sample: _sample);
            var tab = host.Tab<MatrixTab>();
            tab.SelectCell((int)KlangMaterialKind.WoodHard, (int)KlangMaterialKind.ClothWool);
            tab.Inspector.TakeModes(KlangMaterialKind.HeavySteel);
            List<KlangModalSynthNode.Mode> modes = MatrixEdit.Find(tab.Matrix, tab.Key)!.modes;
            Assert.That(modes[0].frequencyHz, Is.EqualTo(PreviewMaterial.Of(KlangMaterialKind.HeavySteel).Modes[0].frequencyHz));
            Assert.That(MatrixTone.CentroidHz(tab.Matrix, tab.Key), Is.GreaterThan(MatrixTone.CentroidHz(null, tab.Key) * 2f), "the cell gets a brighter colour");
        }

        // ---- mixer ----

        [Test]
        public void Mixer_HasOneStripPerBus_MasterLast()
        {
            using var host = new StudioHost(3, sample: _sample);
            IReadOnlyList<MixerStrip> strips = host.Tab<MixerTab>().Strips;
            Assert.That(strips.Count, Is.EqualTo(8));
            Assert.That(strips[7].Id, Is.EqualTo(KlangBusKind.Master));
        }

        [Test]
        public void Mixer_Meters_FollowTheEngine()
        {
            var engine = new FakeEngine();
            engine.Meters[KlangBusKind.Foley] = new KlangBusMeter { PeakL = 1f, PeakR = 0.5f, RmsL = 0.25f, RmsR = 0.1f, LufsMomentary = -14.2f, GainReductionDb = 3f };
            using var host = new StudioHost(3, engine, _sample);
            host.Step(12);
            MixerStrip foley = Strip(host, KlangBusKind.Foley), voice = Strip(host, KlangBusKind.Voice);
            Assert.That(foley.Left.PeakDb, Is.EqualTo(0f).Within(0.01f));
            Assert.That(foley.Right.PeakDb, Is.EqualTo(-6.02f).Within(0.01f));
            Assert.That(foley.Left.RmsDb, Is.EqualTo(-12.04f).Within(0.01f));
            Assert.That(foley.Clipped, Is.True, "0 dBFS latches the clip mark");
            Assert.That(voice.Left.IsSilent, Is.True);
            Assert.That(foley.Query<Label>().ToList().Exists(l => l.text == "-14.2 LUFS"), Is.True);

            engine.Meters.Clear();
            host.Step(30);
            Assert.That(foley.Left.PeakDb, Is.EqualTo(-10f).Within(0.5f), "20 dB per second for half a second");
            Assert.That(foley.Left.HoldDb, Is.EqualTo(0f).Within(0.01f), "the hold mark stays for 1.5 s");
            Assert.That(foley.Clipped, Is.True);
        }

        [Test]
        public void MeterBallistics_DependOnTime_NotOnTheRedrawRate()
        {
            float[] results = new float[2];
            for (int i = 0; i < 2; i++)
            {
                var meter = new MeterBallistics();
                meter.Feed(1f, 1f, 0.0);
                int rate = i == 0 ? 60 : 10;
                for (int f = 1; f <= rate; f++) meter.Feed(0f, 0f, f / (double)rate);
                results[i] = meter.PeakDb;
            }
            Assert.That(results[0], Is.EqualTo(-20f).Within(0.01f));
            Assert.That(results[1], Is.EqualTo(results[0]).Within(0.01f));
            var broken = new MeterBallistics();
            broken.Feed(float.NaN, float.NaN, 0.0);
            Assert.That(broken.PeakDb, Is.EqualTo(PreviewMath.SilenceDb));
        }

        [Test]
        public void Mixer_Fader_EditsTheAsset_TellsTheEngine_AndUndoes()
        {
            var engine = new FakeEngine();
            using var host = new StudioHost(3, engine, _sample);
            KlangMixerSO mixer = host.State.mixer!;
            Undo.IncrementCurrentGroup();
            Strip(host, KlangBusKind.Music).Fader.Db = -20f;
            Assert.That(MixerGraph.Find(mixer, KlangBusKind.Music)!.gainDb, Is.EqualTo(-20f));
            Assert.That(engine.Calls, Has.Member("SetBusGain Music -20.0"));
            Undo.FlushUndoRecordObjects();
            Undo.PerformUndo();
            Assert.That(MixerGraph.Find(mixer, KlangBusKind.Music)!.gainDb, Is.EqualTo(-8f));
            Assert.That(engine.Calls[engine.Calls.Count - 1], Is.EqualTo("SetBusGain Music -8.0"), "Undo is audible too");
        }

        [Test]
        public void Mixer_MuteAndSolo_AreForListening_AndEndWithTheWindow()
        {
            var engine = new FakeEngine();
            string saved;
            using (var host = new StudioHost(3, engine, _sample))
            {
                saved = EditorJsonUtility.ToJson(host.State.mixer);
                host.Session.SetSolo(KlangBusKind.Foley, true);
                Assert.That(engine.Calls, Has.Member("SetBusMute Music True").And.Member("SetBusMute Voice True"));
                Assert.That(engine.Calls, Has.No.Member("SetBusMute Foley True").And.No.Member("SetBusMute ReverbSend True"));
                Assert.That(host.Root.Q<StudioButton>("solo-clear").Text, Is.EqualTo("Solo 1"));
                host.Press("solo-clear");
                Assert.That(host.Session.SoloCount, Is.Zero);
                Assert.That(engine.Calls, Has.Member("SetBusMute Music False"));
                host.Session.SetMute(KlangBusKind.Voice, true);
                host.Session.MasterMute = true;
                Assert.That(EditorJsonUtility.ToJson(host.State.mixer), Is.EqualTo(saved), "nothing of this is written to the asset");
                engine.Calls.Clear();
            }
            Assert.That(engine.Calls, Has.Member("SetBusMute Voice False").And.Member("SetBusMute Master False"));
        }

        [Test]
        public void Mixer_Snapshot_FadesOverItsTime()
        {
            var engine = new FakeEngine();
            using var host = new StudioHost(3, engine, _sample);
            MixerSide side = host.Tab<MixerTab>().Side;
            Assert.That(side.SnapshotCount, Is.GreaterThanOrEqualTo(3));
            host.Step();
            side.Activate(_sample.Cave);
            Assert.That(engine.Calls, Has.Member("SetSnapshot 1.0"));
            int half = Mathf.RoundToInt(_sample.Cave.fadeInSeconds * 30f);
            host.Step(half);
            Assert.That(side.WeightOf(_sample.Cave), Is.EqualTo(0.5f).Within(0.06f));
            host.Step(half + 3);
            Assert.That(side.WeightOf(_sample.Cave), Is.EqualTo(1f));
            side.Activate(null);
            Assert.That(engine.Calls, Has.Member("SetSnapshot 0.0"));
        }

        [Test]
        public void Mixer_EveryEffect_GetsACard_AndTheRackHasALimit()
        {
            using var host = new StudioHost(3, sample: _sample);
            var tab = host.Tab<MixerTab>();
            tab.Select(KlangBusKind.Ambience);
            foreach ((string title, Func<KlangDsp> create) in DspKinds.All)
            {
                KlangDsp effect = create();
                tab.AddEffect(effect);
                Assert.That(tab.Cards[tab.Cards.Count - 1].Dsp, Is.SameAs(effect), title);
                Assert.That(tab.Cards[tab.Cards.Count - 1].Q<Label>().text, Is.EqualTo(DspKinds.Name(effect)));
            }
            Assert.That(tab.Cards.Count, Is.EqualTo(DspKinds.All.Length));
            while (tab.Cards.Count < DspKinds.MaxSlots) tab.AddEffect(new KlangDelayDsp());
            tab.AddEffect(new KlangDelayDsp());
            Assert.That(tab.Cards.Count, Is.EqualTo(DspKinds.MaxSlots));
            tab.Audition();
            host.Step(5);
        }

        [Test]
        public void Fader_ScaleIsReversible()
        {
            for (float db = -78f; db <= 12f; db += 1.5f) Assert.That(MixerGraph.ToDb(MixerGraph.ToHeight(db)), Is.EqualTo(db).Within(0.01f));
            Assert.That(MixerGraph.ToHeight(float.NaN), Is.Zero);
        }

        [Test]
        public void Equalizer_CurveMatchesTheFilter()
        {
            Biquad peak = Biquad.Design(KlangEqDsp.Shape.Peak, 1000f, 6f, 1f, 48000f), highPass = Biquad.Design(KlangEqDsp.Shape.HighPass, 100f, 0f, 0.7071f, 48000f);
            Assert.That(peak.MagnitudeDb(1000f, 48000f), Is.EqualTo(6f).Within(0.01f));
            Assert.That(peak.MagnitudeDb(30f, 48000f), Is.EqualTo(0f).Within(0.05f));
            Assert.That(highPass.MagnitudeDb(100f, 48000f), Is.EqualTo(-3.01f).Within(0.05f));
            Assert.That(highPass.MagnitudeDb(50f, 48000f), Is.EqualTo(-12.3f).Within(0.3f));
        }

        private static MixerStrip Strip(StudioHost host, KlangBusKind bus)
        {
            foreach (MixerStrip strip in host.Tab<MixerTab>().Strips) if (strip.Id == bus) return strip;
            throw new AssertionException("no strip for " + bus);
        }

        // ---- music ----

        [TestCase(120f, 4, 4, 96000)] // 4 beats of 0.5 s
        [TestCase(90f, 3, 4, 96000)] // 3 beats of 0.667 s
        [TestCase(120f, 6, 8, 72000)] // 6 eighths of 0.25 s: BPM counts quarter notes
        public void Music_BarLength(float bpm, int beats, int unit, int samples)
        {
            using var host = new StudioHost(4, sample: _sample);
            KlangMusicTrackSO track = host.State.track!;
            track.bpm = bpm; track.beatsPerBar = beats; track.beatUnit = unit;
            Assert.That(MusicMath.BarSamples(track, 48000), Is.EqualTo(samples).Within(0.01));
        }

        [TestCase(300f, 300f)]
        [TestCase(20f, 20f)]
        [TestCase(1000f, 400f)]
        public void Music_Tempo_TakesTheWholeRangeOfTheAsset(float typed, float stored)
        {
            using var host = new StudioHost(4, sample: _sample);
            host.Tab<MusicTab>().Q<ValueBar>("bpm").Value = typed;
            Assert.That(host.State.track!.bpm, Is.EqualTo(stored));
        }

        [Test]
        public void Music_Preview_ChangesSegment_ExactlyOnTheBar()
        {
            using var engine = new PreviewEngine();
            engine.Music.Register(_sample.Track);
            Assert.That(engine.PlayTrack(_sample.Track.Id).IsOk, Is.True);
            var block = new float[PreviewEngine.BlockFrames * 2];
            engine.RenderBlock(block, 0);
            Assert.That(engine.TransitionTo(KlangId.From("Combat"), KlangQuantize.NextBar).IsOk, Is.True);
            for (int i = 1; i < 375; i++) engine.RenderBlock(block, 0); // 375 blocks of 256 samples are 96,000: one bar.
            Assert.That(engine.TryReadPosition(out KlangMusicPosition before), Is.True);
            Assert.That(before.Segment, Is.EqualTo(KlangId.From("Explore")));
            engine.RenderBlock(block, 0);
            Assert.That(engine.TryReadPosition(out KlangMusicPosition after), Is.True);
            Assert.That(after.Segment, Is.EqualTo(KlangId.From("Combat")));
            Assert.That((after.Bar, after.Beat), Is.EqualTo((0, 0)));
        }

        [Test]
        public void Music_Preview_PlaysTheBridgeSegment_OnceOnTheWay()
        {
            KlangMusicTrackSO track = UnityEngine.Object.Instantiate(_sample.Track);
            try
            {
                // "Bridge" does not loop and "Wrong" follows it in the list: only the queued target may come next.
                track.segments.Insert(1, new KlangMusicTrackSO.Segment { name = "Bridge", bars = 1, loop = false });
                track.segments.Insert(2, new KlangMusicTrackSO.Segment { name = "Wrong", bars = 1 });
                track.transitions.Add(new KlangMusicTrackSO.Transition { from = "Explore", to = "Boss", via = "Bridge" });
                using var engine = new PreviewEngine();
                engine.Music.Register(track);
                Assert.That(engine.PlayTrack(track.Id).IsOk, Is.True);
                var block = new float[PreviewEngine.BlockFrames * 2];
                engine.RenderBlock(block, 0);
                Assert.That(engine.TransitionTo(KlangId.From("Boss"), KlangQuantize.NextBar).IsOk, Is.True);
                var heard = new List<string>();
                for (int i = 1; i < 375 * 3; i++) // Three bars.
                {
                    engine.RenderBlock(block, 0);
                    Assert.That(engine.TryReadPosition(out KlangMusicPosition position), Is.True);
                    string name = track.segments.Find(s => KlangId.From(s.name) == position.Segment)!.name;
                    if (heard.Count == 0 || heard[heard.Count - 1] != name) heard.Add(name);
                    if (name == "Bridge") Assert.That(engine.Music.PendingSegment, Is.EqualTo("Boss"), "the target stays announced");
                }
                Assert.That(heard, Is.EqualTo(new[] { "Explore", "Bridge", "Boss" }));
            }
            finally { UnityEngine.Object.DestroyImmediate(track); }
        }

        [Test]
        public void Music_TransitionButtons_AskForTheirQuantization()
        {
            var engine = new FakeEngine { Position = new KlangMusicPosition { Segment = KlangId.From("Explore"), Bpm = 120f } };
            using var host = new StudioHost(4, engine, _sample);
            host.Step(3);
            foreach (KlangQuantize at in new[] { KlangQuantize.Immediate, KlangQuantize.NextBeat, KlangQuantize.NextBar, KlangQuantize.NextMarker })
            {
                host.Press("go-" + at);
                Assert.That(engine.Calls[engine.Calls.Count - 1], Is.EqualTo("TransitionTo " + at));
            }
            Assert.That(host.Tab<MusicTab>().Queued, Is.EqualTo("Combat"));
            host.Press("stinger-0");
            Assert.That(engine.Calls[engine.Calls.Count - 1], Is.EqualTo("PlayStinger NextBeat"));
        }

        [Test]
        public void Music_StemSolo_SilencesTheOthers_AndIsNotSaved()
        {
            var engine = new FakeEngine();
            using var host = new StudioHost(4, engine, _sample);
            KlangMusicTrackSO track = host.State.track!;
            string saved = EditorJsonUtility.ToJson(track);
            host.Session.SetStemSolo(track, "Bass", true);
            Assert.That(engine.Calls, Is.EqualTo(new[] { "SetStemGain -80.0", "SetStemGain -2.0", "SetStemGain -80.0" }));
            Assert.That(EditorJsonUtility.ToJson(track), Is.EqualTo(saved));
            host.Session.ClearSolo();
            Assert.That(host.Session.IsStemAudible("Drums"), Is.True);
        }

        [Test]
        public void Music_ClipThatDoesNotFillItsBars_IsMarked()
        {
            using var host = new StudioHost(4, sample: _sample);
            IReadOnlyList<StemClip> clips = host.Tab<MusicTab>().Clips;
            Assert.That(clips.Count, Is.EqualTo(3));
            Assert.That(clips[0].Warning, Is.Empty);
            Assert.That(clips[2].Warning, Is.EqualTo("200 samples too short"));
        }

        [Test]
        public void Music_MostSpecificRuleWins()
        {
            Assert.That(MusicMath.FindRule(_sample.Track, "Explore", "Combat")?.at, Is.EqualTo(KlangQuantize.NextBar));
            Assert.That(MusicMath.FindRule(_sample.Track, "Combat", "Boss")?.at, Is.EqualTo(KlangQuantize.NextBeat), "'any' matches every segment");
            Assert.That(MusicMath.FindRule(_sample.Track, "Boss", "Explore"), Is.Null);
        }

        // ---- profiler ----

        [Test]
        public void Profiler_ShowsTelemetry_AndKeepsOneMinute()
        {
            var engine = new FakeEngine();
            using var host = new StudioHost(5, engine, _sample);
            var tab = host.Tab<ProfilerTab>();
            engine.Stats.RealVoices = 40; engine.Stats.VirtualVoices = 90; engine.Stats.SanitizedSamples = 7; engine.Stats.VoicesStolen = 1234; engine.Stats.NativeBytes = 12 << 20;
            for (int i = 0; i < 3700; i++) { engine.Stats.BlockMicrosLast = i % 100 + 1; host.Now += 1.0 / 60.0; host.Root.Tick(host.Now); }
            Assert.That(tab.History.Count, Is.EqualTo(StatsHistory.Capacity));
            Assert.That((tab.History.P50, tab.History.P95, tab.History.P99, tab.History.Peak), Is.EqualTo((50f, 95f, 99f, 100f)), "1 to 100 in equal numbers");
            foreach (string text in new[] { "Sanitized 7", "Stolen 1,234", "Underruns 0", "GC-safe", "12.0 MB", "40", "90" })
                Assert.That(tab.Query<Label>().ToList().Exists(l => l.text == text), Is.True, text);
            engine.Stats.BlockMicrosPeak = 900f;
            host.Step(12);
            Assert.That(tab.History.Peak, Is.EqualTo(900f), "the engine sees blocks between two samples");
        }

        [Test]
        public void Profiler_VoiceTable_PicksTheObjectInTheScene()
        {
            using var room = new SampleRoom();
            var engine = new FakeEngine();
            engine.Voices.Add(new KlangVoiceInfo { Handle = KlangHandle.Create(1, 1, 7), Event = _sample.Event.Id, Bus = KlangBusKind.Foley, Audibility = 0.5f, Position = room.Free.transform.position });
            engine.Voices.Add(new KlangVoiceInfo { Handle = KlangHandle.Create(2, 1, 7), Event = _sample.Event.Id, Bus = KlangBusKind.Voice, Audibility = 0.2f, IsVirtual = 1 });
            UnityEngine.Object[] selected = Selection.objects;
            using var host = new StudioHost(5, engine, _sample);
            try
            {
                host.Step(12);
                VoiceTable table = host.Tab<ProfilerTab>().Table;
                Assert.That(table.Count, Is.EqualTo(2));
                Assert.That(table.Pick(0), Is.SameAs(room.Free));
                Assert.That(Selection.activeGameObject, Is.SameAs(room.Free));
                Assert.That(table.Pick(1), Is.Null, "a 2D voice has no place");
                Assert.That(table.Pick(99), Is.Null);
            }
            finally { Selection.objects = selected; }
        }

        [Test]
        public void Profiler_Recording_IsOneMinuteOfNumbers_WithoutPersonalData()
        {
            var recorder = new StatsRecorder();
            recorder.Start(10.0);
            var stats = new KlangEngineStats { SampleRate = 48000, BlockFrames = 256, AudioThreadAttached = 1, RealVoices = 12 };
            int samples = 0;
            bool full = false;
            while (!full && samples < 5000) { samples++; stats.BlockMicrosLast = samples % 100 + 1; full = recorder.Add(stats, 10.0 + samples / 60.0); }
            Assert.That(samples, Is.EqualTo(3600));
            string json = recorder.Finish("Engine", new[] { new StudioCommand { time = 5.0, call = "Old" }, new StudioCommand { time = 11.5, call = "Play", target = "Foley/Pot/Hit", result = "Ok" } });
            Assert.That(recorder.IsRecording, Is.False);
            var data = JsonUtility.FromJson<StatsRecording>(json);
            Assert.That(data.time.Count, Is.EqualTo(3600));
            Assert.That(data.blockMicros.Count, Is.EqualTo(3600));
            Assert.That(data.audioThread, Is.EqualTo("detached"));
            Assert.That(data.p99, Is.EqualTo(99f).Within(1f));
            Assert.That(data.commands.Count, Is.EqualTo(1), "commands from before the start are left out");
            Assert.That(data.commands[0].time, Is.EqualTo(1.5).Within(1e-3));
            foreach (string secret in new[] { Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), Path.GetFullPath("."), Application.productName })
                if (!string.IsNullOrEmpty(secret)) Assert.That(json, Does.Not.Contain(secret));
        }

        // ---- acoustics ----

        [Test]
        public void Acoustics_EstimateTheRoom()
        {
            using var room = new SampleRoom();
            var probe = new AcousticProbe();
            probe.Scan(room.Listener.transform.position, room.Listener.transform, Array.Empty<(string, Vector3, Transform?)>());
            Assert.That(probe.IsClosed, Is.True);
            Assert.That(probe.Volume, Is.EqualTo(8f * 3f * 6f).Within(0.1f));
            Assert.That(probe.Surface, Is.EqualTo(2f * (8f * 3f + 8f * 6f + 3f * 6f)).Within(0.1f));
            float absorption = PreviewMaterial.Of(KlangMaterialKind.StoneConcrete).Absorption1k;
            Assert.That(probe.Rt60, Is.EqualTo(0.161f * 144f / (180f * absorption)).Within(0.02f), "Sabine: all walls are stone");
            probe.Scan(new Vector3(0f, 200f, 0f), null, Array.Empty<(string, Vector3, Transform?)>());
            Assert.That(probe.IsClosed, Is.False);
        }

        [Test]
        public void Acoustics_TellClearPartialAndBlockedPathsApart()
        {
            using var room = new SampleRoom();
            room.Free.AddComponent<SphereCollider>().radius = 0.3f;
            var probe = new AcousticProbe();
            probe.Scan(room.Listener.transform.position, room.Listener.transform, new (string, Vector3, Transform?)[]
            {
                ("own collider", room.Free.transform.position, room.Free.transform), ("own collider, unknown object", room.Free.transform.position, null),
                ("behind the pillar", room.Hidden.transform.position, null), ("at its edge", new Vector3(3f, 1.5f, 1.05f), null),
            });
            Assert.That(probe.Paths[0].State, Is.EqualTo(PathState.Clear));
            Assert.That(probe.Paths[1].State, Is.EqualTo(PathState.Clear), "a voice inside a collider is not blocked by it");
            Assert.That(probe.Paths[0].Occlusion, Is.Zero);
            Assert.That(probe.Paths[2].State, Is.EqualTo(PathState.Blocked));
            Assert.That(probe.Paths[2].TransmittedDb, Is.EqualTo(-PreviewMaterial.Of(KlangMaterialKind.StoneConcrete).TransmissionLoss1k).Within(0.1f));
            Assert.That(probe.Paths[2].LowPassHz, Is.LessThan(4000f), "what comes through a wall is dull");
            Assert.That(probe.Paths[3].State, Is.EqualTo(PathState.Partial));
            Assert.That(probe.Paths[3].Occlusion, Is.GreaterThan(0f).And.LessThan(0.5f));
        }

        // ---- the built-in preview ----

        [Test]
        public void Preview_IsDeterministic()
        {
            var values = new Dictionary<string, float> { ["Velocity"] = 0.7f };
            Assert.That(RtpcPanel.Render(_sample.Event, values, 0.3f).Mono, Is.EqualTo(RtpcPanel.Render(_sample.Event, values, 0.3f).Mono));
        }

        [Test]
        public void Preview_NeverPassesTheCeiling()
        {
            using var engine = new PreviewEngine();
            var block = new float[PreviewEngine.BlockFrames * 2];
            engine.SetBusGain(KlangBusKind.Master, 12f, 0f);
            float peak = 0f;
            for (int b = 0; b < 120; b++)
            {
                if (b % 4 == 0) engine.Strike(new KlangImpact((KlangMaterialKind)(b / 4 % 16), KlangMaterialKind.HeavySteel, Vector3.zero, 12f, 5f));
                engine.RenderBlock(block, 0);
                foreach (float s in block) { Assert.That(float.IsNaN(s) || float.IsInfinity(s), Is.False); peak = Mathf.Max(peak, Mathf.Abs(s)); }
            }
            Assert.That(peak, Is.GreaterThan(0.5f).And.LessThanOrEqualTo(0.9661f), "-0.3 dBFS");
        }

        [Test]
        public void Preview_MaterialsSoundDifferent()
        {
            PreviewRender pot = Strike(KlangMaterialKind.EnamelPot), clay = Strike(KlangMaterialKind.ClaySkinSlap), wool = Strike(KlangMaterialKind.ClothWool);
            Assert.That(pot.Seconds, Is.GreaterThan(clay.Seconds * 3f), "a pot rings, clay does not");
            Assert.That(pot.Peak, Is.GreaterThan(wool.Peak));

            static PreviewRender Strike(KlangMaterialKind target) => new PreviewRender(e => e.Strike(new KlangImpact(KlangMaterialKind.WoodHard, target, Vector3.zero, 4f, PreviewMaterial.Of(target).ReferenceMassKg)));
        }

        private static class LazyHost { public static IKlangEngine? Running => null; public static IKlangEngine Engine => throw new InvalidOperationException("Looking must not start an engine."); }
        private static class PlainHost { public static IKlangEngine? Engine => null; }

        [Test]
        public void Bridge_LooksForARunningEngine_WithoutStartingOne()
        {
            Assert.That(KlangStudioBridge.HostProperty(typeof(LazyHost))!.Name, Is.EqualTo("Running"));
            Assert.That(KlangStudioBridge.HostProperty(typeof(LazyHost))!.GetValue(null), Is.Null);
            Assert.That(KlangStudioBridge.HostProperty(typeof(PlainHost))!.Name, Is.EqualTo("Engine"));
        }

        [Test]
        public void Bridge_PrefersTheGame_ThenTheNativePreview_ThenTheBuiltInOne()
        {
            Func<IKlangEngine?>? before = KlangStudioBridge.CreatePreviewEngine;
            var made = new List<FakeEngine>();
            bool works = true;
            KlangStudioBridge.CreatePreviewEngine = () => { made.Add(new FakeEngine { State = works ? KlangEngineState.Running : KlangEngineState.Stopped }); return made[made.Count - 1]; };
            var game = new FakeEngine();
            try
            {
                using var session = new StudioSession(static () => 0.0, silent: true);
                int changes = 0;
                session.BackendChanged += () => changes++;
                session.Probe(); session.Probe();
                Assert.That((session.Backend, made.Count, changes), Is.EqualTo((StudioBackend.NativePreview, 1, 1)));

                KlangStudioBridge.Attach(made[0]); // Reported as the running engine too: nothing changes.
                Assert.That((session.Backend, changes), Is.EqualTo((StudioBackend.NativePreview, 1)));

                KlangStudioBridge.Attach(game);
                Assert.That(session.Engine, Is.SameAs(game));
                Assert.That(session.Backend, Is.EqualTo(StudioBackend.RunningEngine));

                made[0].State = KlangEngineState.Stopped; // The game took the device.
                KlangStudioBridge.Detach(game);
                Assert.That(session.Engine, Is.SameAs(made[1]), "a new native preview after the game");

                works = false;
                made[1].State = KlangEngineState.Stopped;
                for (int i = 0; i < 5; i++) session.Probe();
                Assert.That(session.UsesPreview, Is.True, "the built-in preview always works");
                Assert.That(made.Count, Is.EqualTo(3), "a failing engine is not tried again and again");
            }
            finally { KlangStudioBridge.CreatePreviewEngine = before; KlangStudioBridge.Detach(game); }
        }

        [Test]
        public void Bridge_LoadsAnEditedAsset_OncePerChange()
        {
            var loads = new List<string>();
            KlangResult answer = KlangResult.Ok;
            Func<IKlangEngine, ScriptableObject, KlangResult>? before = KlangStudioBridge.LoadAsset;
            KlangStudioBridge.LoadAsset = (_, asset) => { loads.Add(asset.GetType().Name); return answer; };
            try
            {
                var engine = new FakeEngine();
                using var host = new StudioHost(1, engine, _sample);
                KlangEventSO asset = host.State.openEvent!;
                var none = new Dictionary<string, float>();
                host.Session.PlayEvent(asset, none);
                host.Session.PlayEvent(asset, none);
                Assert.That(loads, Is.EqualTo(new[] { nameof(KlangEventSO) }), "unchanged: loaded once");
                EventGraph.SetPitch(asset, 4, 5f);
                Assert.That(host.Session.PlayEvent(asset, none).IsOk, Is.True);
                Assert.That(loads.Count, Is.EqualTo(2), "edited: loaded again");
                host.Session.Strike(host.State.matrix, new KlangImpact(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot, Vector3.zero, 2f, 1f));
                Assert.That(loads[2], Is.EqualTo(nameof(KlangMaterialMatrixSO)));

                answer = KlangError.AssetNotBaked;
                EventGraph.SetPitch(asset, 4, 6f);
                int calls = engine.Calls.Count;
                Assert.That(host.Session.PlayEvent(asset, none).Error, Is.EqualTo(KlangError.AssetNotBaked), "the reason reaches the user");
                Assert.That(engine.Calls.Count, Is.EqualTo(calls), "nothing old is played instead");
            }
            finally { KlangStudioBridge.LoadAsset = before; }
        }

        [Test]
        public void Preview_AnswersBadCalls_WithAnError()
        {
            using var engine = new PreviewEngine();
            Assert.That(engine.Play(new KlangPlayRequest(KlangId.From("Nobody/Knows"))).Error, Is.EqualTo(KlangError.UnknownEvent));
            Assert.That(engine.Play(default).IsOk, Is.False);
            Assert.That(engine.Stop(default).IsOk, Is.False);
            Assert.That(engine.SetRtpc(default, KlangRtpcId.Velocity, 1f).IsOk, Is.False);
            Assert.That(engine.TransitionTo(KlangId.From("Combat")).IsOk, Is.False);
            Assert.That(engine.SetBusGain(KlangBusKind.Music, float.NaN).IsOk, Is.False);
            var block = new float[PreviewEngine.BlockFrames * 2];
            engine.RenderBlock(block, 0);
            Assert.That(block, Is.All.EqualTo(0f));
        }

        [Test]
        public void Preview_StopEndsSoftly()
        {
            using var engine = new PreviewEngine();
            var block = new float[PreviewEngine.BlockFrames * 2];
            engine.Register(_sample.Event);
            KlangHandle handle = engine.Strike(new KlangImpact(KlangMaterialKind.WoodHard, KlangMaterialKind.HeavySteel, Vector3.zero, 4f, 5f)).ValueOr(default);
            for (int i = 0; i < 40; i++) engine.RenderBlock(block, 0);
            float before = Mathf.Abs(block[block.Length - 2]), loud = 0f;
            foreach (float s in block) loud = Mathf.Max(loud, Mathf.Abs(s));
            Assert.That(loud, Is.GreaterThan(1e-3f), "it still rings");
            engine.Stop(handle, 0.02f);
            float last = block[block.Length - 2], jump = 0f, normal = loud;
            for (int b = 0; b < 8; b++)
            {
                engine.RenderBlock(block, 0);
                for (int i = 0; i < PreviewEngine.BlockFrames; i++) { jump = Mathf.Max(jump, Mathf.Abs(block[i * 2] - last)); last = block[i * 2]; }
            }
            Assert.That(jump, Is.LessThan(normal * 1.5f), "no click: no step larger than the wave itself, was " + jump + " after " + before);
            Assert.That(engine.IsPlaying(handle), Is.False);
        }

    }
}
