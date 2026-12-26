#nullable enable
using System;
using System.Collections.Generic;
using System.Linq;
using Klang.Authoring;
using Klang.Editor.Studio;
using NUnit.Framework;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;
using Is = NUnit.Framework.Is;
using Object = UnityEngine.Object;

namespace Klang.Tests
{
    /// <summary>
    /// The editors for shuffle, modulators, parameters, limits, HDR, groups and clip storage, and what Studio's own preview
    /// makes of them. The numbers are those of SPEC_04, sections 3 to 5 and 8.1.
    /// </summary>
    [TestFixture]
    public sealed class KlangV02StudioAuthoringTests
    {
        private const int Rate = 48000;
        private readonly List<Object> _objects = new List<Object>();
        private StudioSample _sample = null!;

        [OneTimeSetUp] public void CreateSample() { StudioStateStore.Persist = false; _sample = new StudioSample(); }
        [OneTimeTearDown] public void DeleteSample() { _sample.Dispose(); StudioStateStore.Persist = true; }
        [TearDown] public void TearDown() { foreach (Object item in _objects) if (item != null) Object.DestroyImmediate(item); _objects.Clear(); }

        private T New<T>(string key = "Test/Asset") where T : KlangAssetSO
        {
            T asset = ScriptableObject.CreateInstance<T>();
            asset.SetKey(key);
            _objects.Add(asset);
            return asset;
        }

        private AudioClip Sine(float amplitude, float hz = 1000f)
        {
            var samples = new float[Rate];
            for (int i = 0; i < samples.Length; i++) samples[i] = amplitude * Mathf.Sin(2f * Mathf.PI * hz * i / Rate);
            AudioClip clip = AudioClip.Create("Sine", samples.Length, 1, Rate, false);
            clip.SetData(samples, 0);
            _objects.Add(clip);
            return clip;
        }

        private KlangEventSO ToneEvent(float amplitude = 0.1f, float hz = 1000f)
        {
            var e = New<KlangEventSO>("Test/Tone");
            e.nodes.Add(new KlangSampleNode { id = 1, clip = Sine(amplitude, hz), loop = true });
            e.gainDb = e.pitchSemitones = new KlangRange(0f, 0f);
            e.reverbSendDb = -80f; // the preview has a room, and the levels are compared here
            return e;
        }

        private static void PerformUndo() { Undo.FlushUndoRecordObjects(); Undo.PerformUndo(); }

        // ---- shuffle ----

        [TestCase(2, 1), TestCase(5, 2), TestCase(8, 7), TestCase(4, 0), TestCase(3, 8)]
        public void Shuffle_PlaysEverythingOnce_AndNothingTwiceInARow(int children, int noRepeat)
        {
            var e = New<KlangEventSO>("Test/Shuffle");
            var shuffle = new KlangShuffleNode { id = 1, noRepeat = noRepeat };
            e.nodes.Add(shuffle);
            for (int i = 0; i < children; i++) { shuffle.children.Add(i + 2); e.nodes.Add(new KlangSampleNode { id = i + 2, clip = Sine(0.02f * (i + 1)) }); }
            e.gainDb = e.pitchSemitones = new KlangRange(0f, 0f);
            e.reverbSendDb = -80f; // the preview has a room, and the levels are compared here

            using var engine = new PreviewEngine(Rate);
            engine.Register(e);
            var block = new float[PreviewEngine.BlockFrames * 2];
            var picks = new List<int>();
            for (int draw = 0; draw < children * 12; draw++)
            {
                KlangResult<KlangHandle> played = engine.Play(new KlangPlayRequest(e.Id).With(KlangPlayFlags.IgnoreCooldown));
                Assert.That(played.IsOk, played.Error.ToString());
                float peak = 0f;
                for (int b = 0; b < 2; b++) { engine.RenderBlock(block, 0); foreach (float s in block) peak = Mathf.Max(peak, Mathf.Abs(s)); }
                picks.Add(Mathf.RoundToInt(peak / 0.02f) - 1);
                engine.StopAll(0.001f);
                for (int b = 0; b < 4; b++) engine.RenderBlock(block, 0);
            }

            for (int round = 0; round < 12; round++) Assert.That(picks.Skip(round * children).Take(children).OrderBy(p => p), Is.EqualTo(Enumerable.Range(0, children)), "round " + round + ": " + string.Join(" ", picks));
            int window = Mathf.Min(noRepeat, children - 1);
            for (int i = 0; i < picks.Count; i++) for (int back = 1; back <= window && back <= i; back++) Assert.That(picks[i], Is.Not.EqualTo(picks[i - back]), "draw " + i + ": " + string.Join(" ", picks));
        }

        [Test] public void Shuffle_IsAKindOfLayer_WithItsOwnPictureAndFields()
        {
            using var host = new StudioHost(1, sample: _sample);
            var tab = host.Tab<EventsTab>();
            tab.AddLayer(1, typeof(KlangShuffleNode));
            var node = (KlangShuffleNode)tab.Asset!.nodes[tab.Asset.nodes.Count - 1];
            tab.DropClips(node.id, new List<AudioClip> { _sample.Clips[0], _sample.Clips[1], _sample.Clips[2] });
            tab.Select(node.id);
            host.Step(3);
            Assert.That(node.children.Count, Is.EqualTo(3));
            Assert.That(tab.Query<Label>().ToList().Exists(l => l.text.StartsWith("Shuffle, 3 layers", StringComparison.Ordinal)), Is.True);
            host.Camera.Settle();
            Assert.That(tab.Q("unity-input-nodes.Array.data[" + (tab.Asset.nodes.IndexOf(node)) + "].noRepeat") ?? tab.Query<IntegerField>().ToList().Find(f => f.bindingPath != null && f.bindingPath.EndsWith(".noRepeat", StringComparison.Ordinal)) as VisualElement
                ?? tab.Query<SliderInt>().ToList().Find(f => f.bindingPath != null && f.bindingPath.EndsWith(".noRepeat", StringComparison.Ordinal)), Is.Not.Null, "the number that must not repeat can be edited");
        }

        // ---- blend ----

        [Test] public void Blend_CanCrossfadeInAStraightLine()
        {
            var blend = new KlangBlendNode { id = 1, parameter = "Velocity", children = { 2, 3 }, positions = { 0f, 1f } };
            foreach (float x in new[] { 0f, 0.25f, 0.5f, 1f })
            {
                blend.linear = false;
                float a = EventGraph.BlendWeight(blend, 0, x), b = EventGraph.BlendWeight(blend, 1, x);
                Assert.That(a * a + b * b, Is.EqualTo(1f).Within(1e-5f), "equal power");
                blend.linear = true;
                Assert.That(EventGraph.BlendWeight(blend, 0, x) + EventGraph.BlendWeight(blend, 1, x), Is.EqualTo(1f).Within(1e-6f), "equal gain, for loops in step");
                Assert.That(EventGraph.BlendWeight(blend, 1, x), Is.EqualTo(x).Within(1e-6f));
            }
        }

        // ---- modulators ----

        [Test] public void Modulator_NumbersAreThoseOfSplitMix64()
        {
            Assert.That(ModulatorShape.Mix(0UL), Is.EqualTo(0xE220A8397B1DCDAFUL), "the published first output for seed 0");
            float low = 1f, high = -1f, sum = 0f;
            for (ulong i = 0; i < 4096; i++) { float h = ModulatorShape.Hash(99UL, i); low = Mathf.Min(low, h); high = Mathf.Max(high, h); sum += h; }
            Assert.That(low, Is.EqualTo(-1f).Within(0.01f));
            Assert.That(high, Is.EqualTo(1f).Within(0.01f).And.LessThan(1f));
            Assert.That(sum / 4096f, Is.EqualTo(0f).Within(0.05f));
        }

        [TestCase(KlangModulatorSO.Wave.Sine, 0f, 1f, 0f, -1f)]
        [TestCase(KlangModulatorSO.Wave.Triangle, 0f, 1f, 0f, -1f)]
        [TestCase(KlangModulatorSO.Wave.Square, 1f, 1f, -1f, -1f)]
        [TestCase(KlangModulatorSO.Wave.Saw, -1f, -0.5f, 0f, 0.5f)]
        public void Modulator_WaveAtTheQuartersOfAPeriod(KlangModulatorSO.Wave wave, float a, float b, float c, float d)
        {
            var m = New<KlangModulatorSO>();
            m.wave = wave; m.rateHz = 2f; m.depth = 0.5f;
            float[] expected = { a, b, c, d };
            for (int i = 0; i < 8; i++) Assert.That(ModulatorShape.At(m, i * 0.125), Is.EqualTo(0.5f * expected[i % 4]).Within(1e-5f), "quarter " + i);
            m.phase = 0.25f;
            Assert.That(ModulatorShape.At(m, 0.0), Is.EqualTo(0.5f * b).Within(1e-5f), "the start of the phase");
        }

        [Test] public void Modulator_RandomShapes_StayOrGlide()
        {
            var m = New<KlangModulatorSO>();
            m.rateHz = 10f; m.wave = KlangModulatorSO.Wave.SampleHold;
            Assert.That(ModulatorShape.At(m, 0.11, 5), Is.EqualTo(ModulatorShape.At(m, 0.19, 5)));
            Assert.That(ModulatorShape.At(m, 0.11, 5), Is.Not.EqualTo(ModulatorShape.At(m, 0.21, 5)));
            float held = ModulatorShape.At(m, 0.10001, 5);
            m.wave = KlangModulatorSO.Wave.SmoothRandom;
            Assert.That(ModulatorShape.At(m, 0.10001, 5), Is.EqualTo(held).Within(1e-3f), "both start a step at the same value");
            for (double t = 0.0; t < 1.0; t += 0.001) Assert.That(Mathf.Abs(ModulatorShape.At(m, t + 0.001, 5) - ModulatorShape.At(m, t, 5)), Is.LessThan(0.04f), "no jump");
            m.kind = KlangModulatorSO.Kind.Random;
            Assert.That(ModulatorShape.At(m, 0.0, 5), Is.EqualTo(ModulatorShape.At(m, 9.0, 5)), "one value for the life of a sound");
            Assert.That(ModulatorShape.At(m, 0.0, 5), Is.Not.EqualTo(ModulatorShape.At(m, 0.0, 6)), "and another one for the next");
        }

        [Test] public void Modulator_EnvelopeRunsThroughItsParts()
        {
            var m = New<KlangModulatorSO>();
            m.kind = KlangModulatorSO.Kind.Envelope;
            m.delayMs = 100f; m.attackMs = 100f; m.holdMs = 100f; m.decayMs = 100f; m.sustain = 0.5f; m.releaseMs = 200f;
            foreach ((double at, float value) in new[] { (0.05, 0f), (0.15, 0.5f), (0.25, 1f), (0.35, 0.75f), (0.45, 0.5f), (9.0, 0.5f) }) Assert.That(ModulatorShape.At(m, at), Is.EqualTo(value).Within(1e-4f), at + " s");
            Assert.That(ModulatorShape.At(m, 1.1, released: 1.0), Is.EqualTo(0.25f).Within(1e-4f), "half way down");
            Assert.That(ModulatorShape.At(m, 1.3, released: 1.0), Is.Zero);
            Assert.That(ModulatorShape.At(m, 0.25, released: 0.15), Is.EqualTo(0.25f).Within(1e-4f), "a stop during the attack starts from there");
        }

        private static float Rms(float[] mono, double from, double to)
        {
            double sum = 0.0;
            int a = (int)(from * Rate), b = (int)(to * Rate);
            for (int i = a; i < b; i++) sum += mono[i] * mono[i];
            return (float)Math.Sqrt(sum / (b - a));
        }

        [Test] public void Preview_PlaysTremolo_WithTheDepthOfItsAmount()
        {
            KlangEventSO e = ToneEvent();
            var m = New<KlangModulatorSO>("Test/Tremolo");
            m.wave = KlangModulatorSO.Wave.Square; m.rateHz = 2f;
            e.modulators.Add(new KlangModulatorRoute { modulator = m, target = KlangRtpcCurve.Target.GainDb, amount = 6f });
            float[] mono = RtpcPanel.Render(e, new Dictionary<string, float>()).Mono;
            Assert.That(PreviewMath.ToDb(Rms(mono, 0.05, 0.2)) - PreviewMath.ToDb(Rms(mono, 0.3, 0.45)), Is.EqualTo(12f).Within(0.3f), "+6 dB, then -6 dB");
            m.depth = 0f;
            mono = RtpcPanel.Render(e, new Dictionary<string, float>()).Mono;
            Assert.That(PreviewMath.ToDb(Rms(mono, 0.05, 0.2)) - PreviewMath.ToDb(Rms(mono, 0.3, 0.45)), Is.EqualTo(0f).Within(0.05f));
        }

        [Test] public void Preview_MovesFiltersInOctaves_AndWeightsWithoutPassingOne()
        {
            var envelope = New<KlangModulatorSO>("Test/Fall");
            envelope.kind = KlangModulatorSO.Kind.Envelope;
            envelope.delayMs = 400f; envelope.sustain = 1f;
            KlangEventSO e = ToneEvent(hz: 4000f);
            e.modulators.Add(new KlangModulatorRoute { modulator = envelope, target = KlangRtpcCurve.Target.LowPassHz, amount = -5f });
            float[] mono = RtpcPanel.Render(e, new Dictionary<string, float>()).Mono;
            Assert.That(PreviewMath.ToDb(Rms(mono, 0.1, 0.35)) - PreviewMath.ToDb(Rms(mono, 0.6, 0.9)), Is.GreaterThan(12f), "from 20 kHz to 625 Hz");

            e.modulators.Clear();
            e.modulators.Add(new KlangModulatorRoute { modulator = envelope, target = KlangRtpcCurve.Target.NodeWeight, nodeId = 1, amount = 4f });
            mono = RtpcPanel.Render(e, new Dictionary<string, float>()).Mono;
            Assert.That(PreviewMath.ToDb(Rms(mono, 0.6, 0.9)) - PreviewMath.ToDb(Rms(mono, 0.1, 0.35)), Is.EqualTo(0f).Within(0.05f), "a weight is never more than 1");
            e.modulators[0].amount = -1f;
            mono = RtpcPanel.Render(e, new Dictionary<string, float>()).Mono;
            Assert.That(Rms(mono, 0.6, 0.9), Is.LessThan(1e-3f));
        }

        [Test] public void Events_AModulatorIsAdded_Changed_AndUndone()
        {
            using var host = new StudioHost(1, sample: _sample);
            var tab = host.Tab<EventsTab>();
            KlangEventSO asset = tab.Asset!;
            var m = New<KlangModulatorSO>("Test/Vibrato");
            Undo.IncrementCurrentGroup();
            tab.Q<ModulatorPanel>().AddRoute(m);
            host.Step(3);
            Assert.That((asset.modulators.Count, asset.modulators[0].modulator, asset.modulators[0].amount), Is.EqualTo((1, m, 3f)));
            Undo.IncrementCurrentGroup();
            tab.Q<ValueBar>("modulator-amount").Value = -9f;
            Assert.That(asset.modulators[0].amount, Is.EqualTo(-9f));
            tab.Q<EnumField>("modulator-target").value = KlangRtpcCurve.Target.PitchSemitones;
            Assert.That((asset.modulators[0].target, asset.modulators[0].amount), Is.EqualTo((KlangRtpcCurve.Target.PitchSemitones, -4.5f)), "9 of 24 dB becomes 4.5 of 12 semitones");
            tab.Q<ValueBar>("shape-rateHz").Value = 6f;
            Assert.That(m.rateHz, Is.EqualTo(6f).Within(1e-4f));

            int layer = EventGraph.Find(asset, 4)!.id;
            EventGraph.Edit(asset, "Route", () => asset.modulators.Add(new KlangModulatorRoute { modulator = m, nodeId = layer }));
            EventGraph.Remove(asset, layer);
            Assert.That(asset.modulators.Count, Is.EqualTo(1), "the modulator of a deleted layer goes with it");
        }

        [Test] public void Events_ANewModulatorIsAnAssetOfItsOwn()
        {
            Object[] selected = Selection.objects;
            Selection.activeObject = _sample.Event;
            try
            {
                KlangModulatorSO made = ModulatorPanel.Create(KlangModulatorSO.Kind.Envelope);
                Assert.That(AssetDatabase.GetAssetPath(made), Does.StartWith(StudioSample.Folder + "/"));
                Assert.That((made.kind, made.sustain), Is.EqualTo((KlangModulatorSO.Kind.Envelope, 0.6f)));
                Assert.That(made.Key, Is.Not.Empty);
            }
            finally { Selection.objects = selected; }
        }

        // ---- limits, groups and HDR ----

        [Test] public void Events_LimitsAreEdited()
        {
            using var host = new StudioHost(1, sample: _sample);
            var tab = host.Tab<EventsTab>();
            VisualElement limits = tab.Q("limits");
            limits.Q<ValueBar>("audibilityCullDb").Value = -50f;
            limits.Q<ValueBar>("maxDistance").Value = 80f;
            limits.Q<ValueBar>("hdrLevelDb").Value = 24f;
            KlangEventSO asset = tab.Asset!;
            Assert.That((asset.audibilityCullDb, asset.maxDistance, asset.hdrLevelDb), Is.EqualTo((-50f, 80f, 24f)));
            Assert.That(limits.Query<Label>().ToList().Exists(l => l.text.StartsWith("HDR loudness is off", StringComparison.Ordinal)), Is.True, "Studio says when a value has no effect");
        }

        [Test] public void Mixer_AGroupIsMade_AndAnEventJoinsIt()
        {
            using var host = new StudioHost(3, sample: _sample);
            KlangMixerSO mixer = host.State.mixer!;
            Undo.IncrementCurrentGroup();
            host.Press("add-group");
            host.Press("add-group");
            Assert.That(mixer.polyphonyGroups.Select(g => g.id), Is.EqualTo(new[] { 1, 2 }));
            host.Root.Current.Q<ValueBar>("group-limit").Value = 5f;
            Assert.That(mixer.polyphonyGroups[0].maxInstances, Is.EqualTo(5));

            host.Root.SelectTab(0);
            host.Step(2);
            var group = host.Root.Current.Q<PopupField<int>>("group");
            Assert.That(group.choices, Is.EqualTo(new[] { 0, 1, 2 }));
            group.value = 2;
            Assert.That(host.State.openEvent!.polyphonyGroup, Is.EqualTo(2));
        }

        [Test] public void Mixer_HdrIsSwitchedOn_Edited_AndUndone()
        {
            using var host = new StudioHost(3, sample: _sample);
            KlangMixerSO mixer = host.State.mixer!;
            Assert.That(host.Root.Current.Q<ValueBar>("hdr-WindowTopDb"), Is.Null, "off: nothing to set");
            host.Press("hdr-on");
            Assert.That(mixer.hdr.Enabled, Is.True);
            foreach ((string field, float value) in new[] { ("WindowTopDb", -20f), ("WindowSizeDb", 50f), ("MaxTopDb", 30f), ("Strength", 0.5f), ("AttackMs", 25f), ("HoldMs", 300f), ("ReleaseDbPerSecond", 40f), ("KneeDb", 9f) })
            {
                Undo.IncrementCurrentGroup();
                host.Root.Current.Q<ValueBar>("hdr-" + field).Value = value;
                Assert.That((float)typeof(KlangHdrSettings).GetField(field)!.GetValue(mixer.hdr), Is.EqualTo(value).Within(1e-4f), field);
            }

            PerformUndo();
            Assert.That(mixer.hdr.KneeDb, Is.EqualTo(6f));
            Assert.That(host.Root.Current.Q<ValueBar>("hdr-KneeDb").Value, Is.EqualTo(6f), "Undo is seen, too");
            host.Step(3);
        }

        // ---- clip storage and parameters ----

        [TestCase(0.5f, KlangClipStorage.PcmInRam), TestCase(0.51f, KlangClipStorage.AdpcmInRam), TestCase(10f, KlangClipStorage.AdpcmInRam), TestCase(10.1f, KlangClipStorage.VorbisStream)]
        public void Storage_AutomaticGoesByLength(float seconds, KlangClipStorage expected) => Assert.That(StoragePanel.Automatic(seconds), Is.EqualTo(expected));

        [Test] public void Storage_OneRulePerClip_AndNoneForAutomatic()
        {
            var bank = New<KlangBankSO>("Test/Bank");
            AudioClip a = Sine(0.1f), b = Sine(0.2f);
            StoragePanel.Set(bank, a, KlangClipStorage.OpusStream, 96);
            StoragePanel.Set(bank, b, KlangClipStorage.PcmInRam, 128);
            StoragePanel.Set(bank, a, KlangClipStorage.VorbisStream, 160);
            Assert.That(bank.media.Select(r => (r.clip, r.storage, r.kilobitsPerSecond)), Is.EqualTo(new[] { (a, KlangClipStorage.VorbisStream, 160), (b, KlangClipStorage.PcmInRam, 128) }));
            StoragePanel.Set(bank, a, KlangClipStorage.Auto, 128);
            Assert.That(bank.media.Select(r => r.clip), Is.EqualTo(new[] { b }));
        }

        [Test] public void Storage_SaysWhatAClipCosts()
        {
            // One second of mono at 48 kHz: 96,000 B as PCM; 96 blocks of 505 frames in 256 B are 24,576 B; 128 kbit/s are 16,000 B.
            Assert.That(StoragePanel.Cost(KlangClipStorage.PcmInRam, 1f, 1, Rate, 128), Does.Contain(Units.Bytes(96000)));
            Assert.That(StoragePanel.Cost(KlangClipStorage.AdpcmInRam, 1f, 1, Rate, 128), Does.Contain(Units.Bytes(24576)));
            Assert.That(StoragePanel.Cost(KlangClipStorage.VorbisStream, 1f, 1, Rate, 128), Does.Contain(Units.Bytes(16000)));
        }

        [Test] public void Parameters_ADefinitionStartsWithTheRangeOfTheCurves_AndSetsTheSlider()
        {
            if (MonoScript.FromScriptableObject(New<KlangParametersSO>()) == null) Assert.Ignore("Unity cannot save a KlangParametersSO: the class needs a file of its own name.");
            Object[] selected = Selection.objects;
            Selection.activeObject = _sample.Event;
            KlangParametersSO? made = null;
            using var host = new StudioHost(1, sample: _sample);
            try
            {
                var tab = host.Tab<EventsTab>();
                Assume.That(StudioBank.Parameters(), Is.Null, "the test project has no definitions of its own");
                Assert.That(tab.Q<StudioButton>("define-RoomSize"), Is.Not.Null);
                host.Press("define-RoomSize");
                made = StudioBank.Parameters();
                Assert.That(made, Is.Not.Null);
                KlangParameterDef def = made!.parameters.Single();
                Assert.That((def.name, def.min, def.max), Is.EqualTo(("RoomSize", 0f, 500f)));
                tab.Q<VisualElement>("definition").Q<FloatField>("definition-max").value = 200f;
                Assert.That(def.max, Is.EqualTo(200f));
                Assert.That(RtpcPanel.RangeOf(tab.Asset!, "RoomSize"), Is.EqualTo((0f, 200f)), "a definition is worth more than a guess");
            }
            finally
            {
                Selection.objects = selected;
                if (made != null) AssetDatabase.DeleteAsset(AssetDatabase.GetAssetPath(made));
            }
        }
    }
}
