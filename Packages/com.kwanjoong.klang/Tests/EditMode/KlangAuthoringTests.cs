#nullable enable
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using Klang.Authoring;
using Klang.Editor;
using Klang.Editor.Baking;
using NUnit.Framework;
using Unity.Collections.LowLevel.Unsafe;
using UnityEditor;
using UnityEngine;
using UnityEngine.TestTools;
using UnityEngine.TestTools.Constraints;
using Is = UnityEngine.TestTools.Constraints.Is;
using Mode = Klang.Authoring.KlangModalSynthNode.Mode;
using Object = UnityEngine.Object;

namespace Klang.Tests
{
    /// <summary>Works in a folder of its own, inside of Assets for assets and inside of Library for everything else.</summary>
    public abstract class KlangAuthoringFixture
    {
        protected const string Root = "Assets/KlangAuthoringTests", Output = "Library/KlangAuthoringTests";
        protected static readonly Type[] AssetTypes =
        {
            typeof(KlangEventSO), typeof(KlangMaterialMatrixSO), typeof(KlangAcousticMaterialSO), typeof(KlangAttenuationSO),
            typeof(KlangMixerSO), typeof(KlangSnapshotSO), typeof(KlangMusicTrackSO), typeof(KlangBankSO), typeof(KlangModulatorSO), typeof(KlangParametersSO),
        };

        private readonly List<Object> _memory = new List<Object>();

        [SetUp] public void CreateFolders()
        {
            Assert.That(Directory.Exists(Root), Is.False, Root + " is left over from a run that was killed; delete it");
            AssetDatabase.CreateFolder("Assets", Path.GetFileName(Root));
            if (Directory.Exists(Output)) Directory.Delete(Output, true);
            Directory.CreateDirectory(Output);
        }

        [TearDown] public void DeleteFolders()
        {
            foreach (Object item in _memory) if (item != null && !AssetDatabase.Contains(item)) Object.DestroyImmediate(item);
            _memory.Clear();
            AssetDatabase.DeleteAsset(Root);
            if (Directory.Exists(Output)) Directory.Delete(Output, true);
        }

        protected T New<T>(string key) where T : KlangAssetSO => Keep(KlangAssetFactory.Create<T>(key));
        protected T Keep<T>(T item) where T : Object { _memory.Add(item); return item; }

        protected static T Save<T>(T asset, string name) where T : Object
        {
            AssetDatabase.CreateAsset(asset, Root + "/" + name + ".asset");
            SaveAgain(asset);
            return asset;
        }

        protected static void SaveAgain(Object asset)
        {
            EditorUtility.SetDirty(asset);
            AssetDatabase.SaveAssets();
        }

        protected static byte[] FileOf(Object asset) => File.ReadAllBytes(AssetDatabase.GetAssetPath(asset));
        protected static string TextOf(Object asset) => Encoding.UTF8.GetString(FileOf(asset));

        /// <summary>A clip with a file: 16-bit mono at 8 kHz. 16,000 samples are one bar of 4/4 at 120 BPM.</summary>
        protected static AudioClip Clip(string name, int samples = 16000)
        {
            string path = Root + "/" + name + ".wav";
            if (!File.Exists(path))
            {
                using (var file = new BinaryWriter(File.Create(path)))
                {
                    file.Write(Encoding.ASCII.GetBytes("RIFF")); file.Write(36 + samples * 2); file.Write(Encoding.ASCII.GetBytes("WAVEfmt "));
                    file.Write(16); file.Write((short)1); file.Write((short)1); file.Write(8000); file.Write(16000); file.Write((short)2); file.Write((short)16);
                    file.Write(Encoding.ASCII.GetBytes("data")); file.Write(samples * 2);
                    for (int i = 0; i < samples; i++) file.Write((short)(8000 * Math.Sin(i * 0.3)));
                }

                AssetDatabase.ImportAsset(path);
            }

            return AssetDatabase.LoadAssetAtPath<AudioClip>(path);
        }

        /// <summary>One asset of the type with every field changed, every node and effect used, and lists in the wrong order.</summary>
        protected KlangAssetSO Full(Type type)
        {
            if (type == typeof(KlangEventSO)) return FullEvent("Foley/Pot/Hit");
            if (type == typeof(KlangMaterialMatrixSO)) return FullMatrix();
            if (type == typeof(KlangAcousticMaterialSO)) return FullSurface();
            if (type == typeof(KlangAttenuationSO)) return FullAttenuation();
            if (type == typeof(KlangMixerSO)) return FullMixer();
            if (type == typeof(KlangSnapshotSO)) return FullSnapshot();
            if (type == typeof(KlangModulatorSO)) return FullModulator();
            if (type == typeof(KlangParametersSO)) return FullParameters();
            return type == typeof(KlangMusicTrackSO) ? FullTrack() : (KlangAssetSO)FullBank();
        }

        protected KlangEventSO FullEvent(string key)
        {
            var asset = New<KlangEventSO>(key);
            asset.bus = KlangBusKind.Foley;
            asset.spatial = KlangSpatialMode.Hrtf;
            asset.reverbSendDb = -9.5f;
            asset.gainDb = new KlangRange(-3.25f, 0.1f);
            asset.pitchSemitones = new KlangRange(-1f, 1f / 3f);
            asset.cooldownSeconds = 0.05f;
            asset.maxInstances = 5;
            asset.steal = KlangEventSO.Steal.Farthest;
            asset.priority = 200;
            asset.virtualize = false;
            (asset.audibilityCullDb, asset.maxDistance, asset.limitPerEmitter, asset.polyphonyGroup, asset.hdrLevelDb) = (-60f, 45.5f, true, 3, 12f);
            KlangAttenuationSO attenuation = Saved(FullAttenuation(), "Attenuation");
            asset.attenuation = attenuation;

            KlangTimelineNode root = asset.AddNode(new KlangTimelineNode { label = "Root \"quoted\"\nsecond line" });
            KlangRandomNode random = asset.AddNode(new KlangRandomNode { avoidRepeats = 1, weights = new List<float> { 1f, 3f }, label = "냄비" }, root);
            random.children.Add(asset.AddNode(new KlangSampleNode { clip = Clip("a"), fadeInSeconds = 0.01f, fadeOutSeconds = 0.2f, startOffsetSeconds = 0.125f }).id);
            random.children.Add(asset.AddNode(new KlangSampleNode { clip = Clip("b"), loop = true, gainDb = -6f }).id);
            KlangSwitchNode change = asset.AddNode(new KlangSwitchNode { group = "Surface", crossfadeSeconds = 0.3f }, root);
            asset.AddNode(new KlangModalSynthNode { label = "Tile", sizeScale = 1.2f, modes = { new Mode { frequencyHz = 440f, relativeGain = 1f, t60Seconds = 0.7f } } }, change);
            asset.AddNode(new KlangContinuousSynthNode { label = "Water", model = KlangContinuousSynthNode.Model.Water, flowLitresPerSecond = 2f }, change);
            KlangBlendNode blend = asset.AddNode(new KlangBlendNode { parameter = "Velocity", linear = true }, root);
            asset.AddNode(new KlangModalSynthNode { target = KlangMaterialKind.ThinTin }, blend);
            KlangSequenceNode sequence = asset.AddNode(new KlangSequenceNode { advance = KlangSequenceNode.Advance.Continuous, restartOnStop = false }, blend);
            asset.AddNode(new KlangSampleNode { clip = Clip("a") }, sequence);
            KlangShuffleNode shuffle = asset.AddNode(new KlangShuffleNode { noRepeat = 2, sharedByAllEmitters = false }, blend);
            foreach (string name in new[] { "b", "a", "b" }) asset.AddNode(new KlangSampleNode { clip = Clip(name) }, shuffle);
            root.clips.Add(new KlangTimelineNode.Clip { nodeId = change.id, startSeconds = 0.5f, durationSeconds = 1f, fadeInSeconds = 0.1f, fadeOutSeconds = 0.2f });
            root.clips.Add(new KlangTimelineNode.Clip { nodeId = random.id, startSeconds = 0f, durationSeconds = 0.75f });
            root.clips.Add(new KlangTimelineNode.Clip { nodeId = blend.id, startSeconds = 1f, durationSeconds = 2f });
            root.loopStartSeconds = 0.5f; root.loopEndSeconds = 2.5f;
            asset.rootId = root.id;

            asset.parameters.Add(new KlangRtpcCurve { parameter = "Wetness", target = KlangRtpcCurve.Target.LowPassHz, curve = AnimationCurve.EaseInOut(0f, 22000f, 1f, 900f), smoothingSeconds = 0.1f });
            asset.parameters.Add(new KlangRtpcCurve { parameter = "Velocity", target = KlangRtpcCurve.Target.NodeWeight, nodeId = random.children[1], curve = StrangeCurve() });
            asset.parameters.Add(new KlangRtpcCurve { parameter = "Velocity", target = KlangRtpcCurve.Target.GainDb, curve = AnimationCurve.Linear(0f, -24f, 4f, 0f) });
            KlangModulatorSO wobble = Saved(FullModulator(), "Modulator");
            asset.modulators.Add(new KlangModulatorRoute { modulator = wobble, target = KlangRtpcCurve.Target.PitchSemitones, nodeId = random.id, amount = 0.25f });
            asset.modulators.Add(new KlangModulatorRoute { modulator = wobble, target = KlangRtpcCurve.Target.GainDb, amount = 1.5f });
            asset.nodes.Reverse();
            asset.Invalidate();
            return asset;
        }

        protected KlangModulatorSO FullModulator()
        {
            var asset = New<KlangModulatorSO>("Modulators/Wobble");
            (asset.wave, asset.rateHz, asset.depth, asset.phase, asset.pulseWidth) = (KlangModulatorSO.Wave.Square, 2.5f, 0.75f, 0.25f, 0.3f);
            (asset.delayMs, asset.attackMs, asset.holdMs, asset.decayMs, asset.releaseMs, asset.sustain) = (10f, 20f, 30f, 40f, 50f, 0.6f);
            asset.freeRun = true;
            return asset;
        }

        protected KlangParametersSO FullParameters()
        {
            var asset = New<KlangParametersSO>("Parameters/Main");
            asset.parameters.Add(new KlangParameterDef { name = "Wetness", max = 1f, seekUpPerSecond = 2f, seekDownPerSecond = 0.5f, perInstance = false });
            asset.parameters.Add(new KlangParameterDef { name = "Velocity", min = -1f, max = 6f, defaultValue = 0.5f });
            return asset;
        }

        /// <summary>Weighted, stepped and negative-zero keys, the cases that a naive export loses.</summary>
        protected static AnimationCurve StrangeCurve()
        {
            var curve = new AnimationCurve(
                new Keyframe(-0.5f, -0f, 0f, float.PositiveInfinity),
                new Keyframe(0.1f, 0.7f, float.PositiveInfinity, 2f, 0f, 0.25f) { weightedMode = WeightedMode.Out },
                new Keyframe(1f / 3f, 1e-20f, 0.1f, -1.5f, 0.6f, 0.4f) { weightedMode = WeightedMode.Both },
                new Keyframe(2f, 1f, 0f, 0f)) { preWrapMode = WrapMode.PingPong, postWrapMode = WrapMode.Loop };
            AnimationUtility.SetKeyBroken(curve, 1, true);
            AnimationUtility.SetKeyRightTangentMode(curve, 3, AnimationUtility.TangentMode.Constant);
            return curve;
        }

        protected KlangMaterialMatrixSO FullMatrix()
        {
            KlangMaterialMatrixSO asset = Keep(KlangAssetFactory.MaterialMatrix("Materials/Main"));
            asset.bus = KlangBusKind.Sfx;
            asset.maxInstances = 24;
            (asset.steal, asset.cooldownSeconds, asset.audibilityCullDb, asset.maxDistance, asset.hdrLevelDb) = (KlangEventSO.Steal.Quietest, 0.02f, -45f, 60f, 6f);
            asset.cells.Add(new KlangMaterialMatrixSO.Cell
            {
                striker = KlangMaterialKind.Rubber, target = KlangMaterialKind.StoneConcrete, modifier = KlangSurfaceModifier.Wet, transients = { Clip("a"), Clip("b") },
                tails = { Clip("b") }, surface = { Clip("a") }, layerGainDb = new Vector3(-1f, -2f, -3f), minSpeed = 0.3f, roughness = 0.9f, tension = 0.8f,
            });
            asset.cells.Reverse();
            asset.Invalidate();
            return asset;
        }

        protected KlangAcousticMaterialSO FullSurface()
        {
            KlangAcousticMaterialSO asset = Keep(KlangAssetFactory.AcousticMaterial(KlangMaterialKind.EnamelPot));
            asset.modifier = KlangSurfaceModifier.Wet;
            asset.overrideAcoustics = true;
            asset.absorption1k = 0.21f; asset.absorption4k = 0.31f; asset.transmissionLoss1k = 33f; asset.transmissionLoss4k = 44f; asset.scattering = 0.41f;
            asset.layers = 1 << 4 | 1 << 31;
            string path = Root + "/Slippery.asset";
            var physics = AssetDatabase.LoadAssetAtPath<PhysicsMaterial>(path);
            if (physics == null) AssetDatabase.CreateAsset(physics = new PhysicsMaterial("Slippery"), path);
            asset.physicsMaterials.Add(physics);
            return asset;
        }

        protected KlangAttenuationSO FullAttenuation()
        {
            var asset = New<KlangAttenuationSO>("Attenuation/Near");
            asset.model = KlangAttenuationSO.Model.Curve;
            asset.minDistance = 0.5f; asset.maxDistance = 25f;
            asset.gainByDistance = AnimationCurve.EaseInOut(0f, 1f, 1f, 0f);
            asset.innerCone = 90f; asset.outerCone = 200f; asset.outerConeGainDb = -18f; asset.airAbsorption = 0.5f; asset.doppler = 0.25f;
            return asset;
        }

        protected KlangMixerSO FullMixer()
        {
            KlangMixerSO asset = Keep(KlangAssetFactory.Mixer("Mixer/Main"));
            var custom = new KlangMixerSO.Bus { name = "발소리", id = KlangBusKind.FirstCustom, parent = KlangBusKind.Foley, gainDb = -2f, reverbSendDb = -14f };
            custom.rack.Add(new KlangEqDsp
            {
                bands =
                {
                    new KlangEqDsp.Band { shape = KlangEqDsp.Shape.HighPass, frequencyHz = 80f, q = 0.7f },
                    new KlangEqDsp.Band { shape = KlangEqDsp.Shape.Peak, frequencyHz = 2500f, gainDb = 3.5f, q = 1.1f },
                },
            });
            custom.rack.Add(new KlangSaturatorDsp { driveDb = 9f, bypass = true });
            asset.buses.Add(custom);
            asset.buses[(int)KlangBusKind.Voice].rack.Add(new KlangRadioDsp { drive = 0.5f });
            asset.ducking.Insert(0, new KlangMixerSO.DuckRule { trigger = KlangBusKind.Voice, target = KlangBusKind.Ambience, depthDb = -5f });
            asset.hdr = new KlangHdrSettings { Enabled = true, WindowTopDb = -12f, WindowSizeDb = 36f, MaxTopDb = 30f, Strength = 0.8f, AttackMs = 5f, HoldMs = 250f, ReleaseDbPerSecond = 12f, KneeDb = 4f };
            asset.polyphonyGroups.Add(new KlangMixerSO.PolyphonyGroup { id = 3, name = "파편", maxInstances = 12, steal = KlangEventSO.Steal.Farthest });
            asset.polyphonyGroups.Add(new KlangMixerSO.PolyphonyGroup { id = 1, name = "Guns", maxInstances = 6 });
            return asset;
        }

        protected KlangSnapshotSO FullSnapshot()
        {
            var asset = New<KlangSnapshotSO>("Snapshots/Underwater");
            asset.priority = 150; asset.fadeInSeconds = 0.25f; asset.fadeOutSeconds = 1.5f;
            asset.overrides.Add(new KlangSnapshotSO.BusOverride { bus = KlangBusKind.Sfx, gainDb = -3f, lowPassHz = 700f, reverbSendDb = -10f });
            asset.overrides.Add(new KlangSnapshotSO.BusOverride { bus = KlangBusKind.Music, gainDb = -12f, lowPassHz = 0f, reverbSendDb = -80f });
            return asset;
        }

        protected KlangMusicTrackSO FullTrack()
        {
            var asset = New<KlangMusicTrackSO>("Music/Chase");
            asset.stems.Add(new KlangMusicTrackSO.Stem { name = "Drums", gainDb = -1f, parameter = "Tension" });
            asset.stems.Add(new KlangMusicTrackSO.Stem { name = "Brass", gainDb = -4f, parameter = "" });
            foreach (string name in new[] { "Intro", "Chase", "Bridge" })
                asset.segments.Add(new KlangMusicTrackSO.Segment { name = name, bars = 1, loop = name != "Bridge", clips = { Clip("a"), Clip("b") }, exitBars = { 0 } });
            asset.transitions.Add(new KlangMusicTrackSO.Transition { from = "", to = "", via = "", at = KlangQuantize.NextBar, fadeSeconds = 1f });
            asset.transitions.Add(new KlangMusicTrackSO.Transition { from = "Intro", to = "Chase", via = "Bridge", at = KlangQuantize.NextBeat, fadeSeconds = 0.1f, keepPosition = true });
            asset.transitions.Add(new KlangMusicTrackSO.Transition { from = "", to = "Chase", via = "", at = KlangQuantize.NextMarker, fadeSeconds = 0.2f });
            asset.transitions.Add(new KlangMusicTrackSO.Transition { from = "Intro", to = "", via = "", at = KlangQuantize.NextBeat, fadeSeconds = 0.3f });
            asset.stingers.Add(new KlangMusicTrackSO.Stinger { name = "Bonk", clip = Clip("a"), at = KlangQuantize.NextBeat, duckDb = -6f });
            return asset;
        }

        protected KlangBankSO FullBank()
        {
            var bank = New<KlangBankSO>("Banks/Main");
            bank.mixer = Saved(FullMixer(), "Mixer");
            bank.materials = Saved(FullMatrix(), "Matrix");
            bank.parameters = Saved(FullParameters(), "Parameters");
            bank.events.Add(Saved(FullEvent("Foley/Pot/Hit"), "EventB"));
            bank.events.Add(Saved(FullEvent("Foley/Pan/Hit"), "EventA"));
            bank.music.Add(Saved(FullTrack(), "Track"));
            bank.snapshots.Add(Saved(FullSnapshot(), "Snapshot"));
            bank.acousticMaterials.Add(Saved(FullSurface(), "Surface"));
            bank.acousticMaterials.Add(Saved(Keep(KlangAssetFactory.AcousticMaterial(KlangMaterialKind.WoodSoft)), "Surface2"));
            return bank;
        }

        /// <summary>The asset with this key if it is saved already, otherwise this one, saved.</summary>
        private static T Saved<T>(T asset, string name) where T : KlangAssetSO
        {
            var existing = AssetDatabase.LoadAssetAtPath<T>(Root + "/" + name + ".asset");
            return existing != null ? existing : Save(asset, name);
        }

        /// <summary>Turns every list around whose order means nothing.</summary>
        protected static void Shuffle(KlangAssetSO asset)
        {
            switch (asset)
            {
                case KlangEventSO item: item.nodes.Reverse(); item.parameters.Reverse(); item.modulators.Reverse(); break;
                case KlangMaterialMatrixSO item: item.cells.Reverse(); break;
                case KlangMixerSO item: item.ducking.Reverse(); item.polyphonyGroups.Reverse(); break;
                case KlangParametersSO item: item.parameters.Reverse(); break;
                case KlangSnapshotSO item: item.overrides.Reverse(); break;
                case KlangMusicTrackSO item: item.transitions.Reverse(); break;
                case KlangBankSO item: item.events.Reverse(); item.music.Reverse(); item.snapshots.Reverse(); item.acousticMaterials.Reverse(); break;
            }

            asset.Invalidate();
        }

        protected static KlangReport Check(KlangAssetSO asset)
        {
            var report = new KlangReport();
            asset.Validate(report);
            return report;
        }

        protected static string Describe(KlangReport report) => string.Join("\n", report.Issues);

        protected static KlangCompiledBank Compile(KlangBankSO bank)
        {
            var report = new KlangReport();
            KlangResult<KlangCompiledBank> result = KlangBankCompiler.Compile(bank, report);
            Assert.That(result.IsOk && !report.HasErrors, Is.True, Describe(report));
            return result.Value;
        }

        /// <summary>Compares two assets field by field through Unity's own serialization, which knows nothing of the JSON codec.</summary>
        protected static void AssertSameData(Object expected, Object actual)
        {
            // The name belongs to the file, not to the content.
            expected.name = actual.name;
            using var a = new SerializedObject(expected);
            using var b = new SerializedObject(actual);
            SerializedProperty left = a.GetIterator(), right = b.GetIterator();
            int compared = 0;
            while (true)
            {
                bool more = left.Next(true);
                Assert.That(right.Next(true), Is.EqualTo(more), "one asset has more fields");
                if (!more) break;
                string at = left.propertyPath;
                Assert.That(right.propertyType, Is.EqualTo(left.propertyType), at);
                compared++;
                switch (left.propertyType)
                {
                    case SerializedPropertyType.Float: Assert.That(Bits(right.floatValue), Is.EqualTo(Bits(left.floatValue)), at + ": " + left.floatValue + " and " + right.floatValue); break;
                    case SerializedPropertyType.String: Assert.That(right.stringValue, Is.EqualTo(left.stringValue), at); break;
                    case SerializedPropertyType.Boolean: Assert.That(right.boolValue, Is.EqualTo(left.boolValue), at); break;
                    case SerializedPropertyType.ObjectReference: Assert.That(right.objectReferenceValue, Is.SameAs(left.objectReferenceValue), at); break;
                    case SerializedPropertyType.ManagedReference: Assert.That(right.managedReferenceFullTypename, Is.EqualTo(left.managedReferenceFullTypename), at); break;
                    case SerializedPropertyType.Integer:
                    case SerializedPropertyType.Enum:
                    case SerializedPropertyType.LayerMask:
                    case SerializedPropertyType.Character:
                    case SerializedPropertyType.ArraySize: Assert.That(right.longValue, Is.EqualTo(left.longValue), at); break;
                }
            }

            Assert.That(compared, Is.GreaterThan(5));
        }

        private static int Bits(float value) => BitConverter.SingleToInt32Bits(value);
    }

    /// <summary>Gate U6, first half: files.</summary>
    public sealed class KlangAssetFileTests : KlangAuthoringFixture
    {
        [Test] public void SavingTwiceGivesTheSameFile([ValueSource(nameof(AssetTypes))] Type type)
        {
            KlangAssetSO asset = Save(Full(type), "Subject");
            byte[] first = FileOf(asset);
            Assert.That(first.Length, Is.GreaterThan(500));

            SaveAgain(asset);
            Assert.That(FileOf(asset), Is.EqualTo(first), "second save");

            // As if the Editor had been closed in between.
            string path = AssetDatabase.GetAssetPath(asset);
            Resources.UnloadAsset(asset);
            AssetDatabase.ImportAsset(path, ImportAssetOptions.ForceUpdate);
            asset = AssetDatabase.LoadAssetAtPath<KlangAssetSO>(path);
            SaveAgain(asset);
            Assert.That(FileOf(asset), Is.EqualTo(first), "save after a reload");

            AssetDatabase.ForceReserializeAssets(new[] { path }, ForceReserializeAssetsOptions.ReserializeAssetsAndMetadata);
            Assert.That(File.ReadAllBytes(path), Is.EqualTo(first), "forced reserialization");
        }

        [Test] public void TheOrderOfUnorderedListsDoesNotReachTheFile([ValueSource(nameof(AssetTypes))] Type type)
        {
            KlangAssetSO asset = Save(Full(type), "Subject");
            byte[] first = FileOf(asset);
            Shuffle(asset);
            SaveAgain(asset);
            Assert.That(FileOf(asset), Is.EqualTo(first));

            Shuffle(asset);
            EditorUtility.SetDirty(asset);
            AssetDatabase.SaveAssetIfDirty(asset);
            Assert.That(FileOf(asset), Is.EqualTo(first), "saved on its own");
        }

        [Test] public void OrderThatMeansSomethingIsKept()
        {
            var mixer = (KlangMixerSO)Save(Full(typeof(KlangMixerSO)), "Mixer");
            mixer.buses.Reverse();
            SaveAgain(mixer);
            Assert.That(mixer.buses[0].id, Is.EqualTo(KlangBusKind.FirstCustom));

            var track = (KlangMusicTrackSO)Save(Full(typeof(KlangMusicTrackSO)), "Track");
            Assert.That(track.segments.ConvertAll(static segment => segment.name), Is.EqualTo(new[] { "Intro", "Chase", "Bridge" }));
        }

        [Test] public void AKeyIsStoredTrimmedAndComposed()
        {
            string decomposed = "발소리/나무".Normalize(NormalizationForm.FormD);
            Assert.That(decomposed, Is.Not.EqualTo("발소리/나무"));
            var asset = New<KlangSnapshotSO>("  " + decomposed + " ");
            Assert.That(asset.Key, Is.EqualTo("발소리/나무"));
            Assert.That(asset.Id, Is.EqualTo(KlangId.From("발소리/나무")));
            Assert.That(asset.Id, Is.Not.EqualTo(KlangId.From(decomposed)));

            // The Inspector writes the field directly, so the save has to do it.
            Save(asset, "Snapshot");
            using (var data = new SerializedObject(asset)) { data.FindProperty("_key").stringValue = decomposed; data.ApplyModifiedPropertiesWithoutUndo(); }
            Assert.That(Check(asset).Contains(KlangIssueCode.InvalidKey), Is.True);
            SaveAgain(asset);
            Assert.That(asset.Key, Is.EqualTo("발소리/나무"));
            Assert.That(asset.Id, Is.EqualTo(KlangId.From("발소리/나무")));
            Assert.That(Check(asset).HasErrors, Is.False);
        }

        [TestCase("", KlangIssueCode.MissingKey)]
        [TestCase("/Foley", KlangIssueCode.InvalidKey)]
        [TestCase("Foley/", KlangIssueCode.InvalidKey)]
        [TestCase("Foley//Pot", KlangIssueCode.InvalidKey)]
        [TestCase("Foley\\Pot", KlangIssueCode.InvalidKey)]
        [TestCase("Foley\tPot", KlangIssueCode.InvalidKey)]
        public void ABadKeyIsAnError(string key, KlangIssueCode code) => Assert.That(Check(New<KlangSnapshotSO>(key)).Contains(code), Is.True);

        [Test] public void TwoAssetsWithOneKeyAreReportedAtOnce()
        {
            Save(New<KlangSnapshotSO>("Same/Key"), "One");
            LogAssert.Expect(LogType.Error, new Regex(@"DuplicateKey: Same/Key.*Two\.asset|DuplicateKey: Same/Key.*One\.asset"));
            AssetDatabase.CreateAsset(New<KlangAttenuationSO>("Same/Key"), Root + "/Two.asset");
            var report = new KlangReport();
            KlangAssetIndex.Build().CheckKeys(report);
            Assert.That(report.Contains(KlangIssueCode.DuplicateKey), Is.True, Describe(report));
        }

        [Test] public void KeysThatDifferOnlyInCaseAreAWarning()
        {
            Save(New<KlangSnapshotSO>("Foley/Pot"), "One");
            Save(New<KlangSnapshotSO>("Foley/pot"), "Two");
            var report = new KlangReport();
            KlangAssetIndex.Build().CheckKeys(report);
            Assert.That(report.ErrorCount, Is.Zero, Describe(report));
            Assert.That(report.WarningCount, Is.EqualTo(1));
        }
    }

    /// <summary>Gate U6, second half: JSON.</summary>
    public sealed class KlangJsonTests : KlangAuthoringFixture
    {
        private static string Export(KlangAssetSO asset)
        {
            var report = new KlangReport();
            KlangResult<string> json = KlangJsonCodec.Export(asset, report);
            Assert.That(json.IsOk, Is.True, Describe(report));
            return json.Value;
        }

        private static KlangAssetSO Import(string json, string folder = Root + "/Imported")
        {
            var report = new KlangReport();
            KlangResult<KlangAssetSO> asset = KlangJsonCodec.Import(json, folder, report);
            Assert.That(asset.IsOk, Is.True, Describe(report));
            return asset.Value;
        }

        [Test] public void ExportThenImportIsIdentical([ValueSource(nameof(AssetTypes))] Type type)
        {
            KlangAssetSO original = Save(Full(type), "Subject");
            string json = Export(original);
            Assert.That(Export(original), Is.EqualTo(json), "exporting has no side effect");

            // The copy has to be made from the JSON alone, so the original must not be found under its key.
            KlangAssetSO reference = Keep(Object.Instantiate(original));
            AssetDatabase.DeleteAsset(AssetDatabase.GetAssetPath(original));
            KlangAssetSO copy = Import(json);
            AssertSameData(reference, copy);
            Assert.That(Export(copy), Is.EqualTo(json));
            Assert.That(copy.Id, Is.EqualTo(reference.Id));
            byte[] file = FileOf(copy);
            SaveAgain(copy);
            Assert.That(FileOf(copy), Is.EqualTo(file), "the first file of an import is final");

            // Another person who imports the same JSON gets the same file, random reference ids included.
            AssetDatabase.DeleteAsset(AssetDatabase.GetAssetPath(copy));
            Assert.That(FileOf(Import(json)), Is.EqualTo(file));
        }

        [Test] public void ImportingWhatIsThereAlreadyDoesNotTouchTheFile([ValueSource(nameof(AssetTypes))] Type type)
        {
            KlangAssetSO asset = Save(Full(type), "Subject");
            string path = AssetDatabase.GetAssetPath(asset), json = Export(asset);
            byte[] before = FileOf(asset);
            var old = new DateTime(2020, 1, 1, 0, 0, 0, DateTimeKind.Utc);
            File.SetLastWriteTimeUtc(path, old);
            Assert.That(Import(json), Is.SameAs(asset));
            AssetDatabase.SaveAssets();
            Assert.That(FileOf(asset), Is.EqualTo(before));
            Assert.That(File.GetLastWriteTimeUtc(path), Is.EqualTo(old), "not even written");
        }

        [Test] public void ChangingOneValueInTheJsonChangesOneLineOfTheFile()
        {
            var asset = (KlangEventSO)Save(Full(typeof(KlangEventSO)), "Subject");
            string guid = AssetDatabase.AssetPathToGUID(AssetDatabase.GetAssetPath(asset));
            string[] before = TextOf(asset).Split('\n');
            string json = Export(asset), changed = json.Replace("\"cooldownSeconds\": 0.05", "\"cooldownSeconds\": 0.075");
            Assert.That(changed, Is.Not.EqualTo(json));
            Assert.That(Import(changed), Is.SameAs(asset));

            string[] after = TextOf(asset).Split('\n');
            Assert.That(after.Length, Is.EqualTo(before.Length));
            int lines = 0;
            for (int i = 0; i < after.Length; i++) if (after[i] != before[i]) lines++;
            Assert.That(lines, Is.EqualTo(1));
            Assert.That(asset.cooldownSeconds, Is.EqualTo(0.075f));
            Assert.That(asset.name, Is.EqualTo("Subject"));
            Assert.That(AssetDatabase.AssetPathToGUID(AssetDatabase.GetAssetPath(asset)), Is.EqualTo(guid));
        }

        [Test] public void ANewNodeInTheJsonLeavesTheOtherNodesAlone()
        {
            var asset = (KlangEventSO)Save(Full(typeof(KlangEventSO)), "Subject");
            var before = new HashSet<string>(TextOf(asset).Split('\n'));
            var edited = (KlangEventSO)Keep(Object.Instantiate(asset));
            edited.AddNode(new KlangSampleNode { clip = Clip("a"), label = "New" }, edited.FindNode(edited.rootId));
            Import(Export(edited));
            int added = 0;
            foreach (string line in TextOf(asset).Split('\n')) if (!before.Contains(line)) added++;
            Assert.That(asset.nodes.Count, Is.EqualTo(edited.nodes.Count));
            // The node has 11 lines, and three more hold its id: the list, the parent and the next free id.
            Assert.That(added, Is.LessThanOrEqualTo(14));
        }

        [Test] public void EveryFloatSurvives()
        {
            var asset = New<KlangAttenuationSO>("Floats");
            float[] values = { 0f, -0f, 1f / 3f, 0.1f, float.Epsilon, -float.Epsilon, 1.17549435e-38f, float.MaxValue, float.MinValue, 16777217f, 1e-7f, 123456.789f };
            foreach (float value in values)
            {
                asset.doppler = value;
                asset.gainByDistance = new AnimationCurve(new Keyframe(0f, value));
                string json = Export(asset);
                var copy = (KlangAttenuationSO)Import(json);
                Assert.That(BitConverter.SingleToInt32Bits(copy.doppler), Is.EqualTo(BitConverter.SingleToInt32Bits(value)), value.ToString("R", CultureInfo.InvariantCulture));
                Assert.That(BitConverter.SingleToInt32Bits(copy.gainByDistance[0].value), Is.EqualTo(BitConverter.SingleToInt32Bits(value)));
                AssetDatabase.DeleteAsset(AssetDatabase.GetAssetPath(copy));
            }
        }

        [Test] public void TheFormatDoesNotDependOnTheLanguageOfTheComputer()
        {
            KlangAssetSO asset = Full(typeof(KlangEventSO));
            asset.Canonicalize();
            string json = Export(asset);
            CultureInfo before = CultureInfo.CurrentCulture;
            try
            {
                CultureInfo.CurrentCulture = new CultureInfo("de-DE");
                Assert.That(Export(asset), Is.EqualTo(json));
                AssertSameData(asset, Import(json));
            }
            finally { CultureInfo.CurrentCulture = before; }
        }

        [Test] public void AShortHandWrittenFileIsEnough()
        {
            var asset = (KlangEventSO)Import(@"{
                ""klang"": 1, ""type"": ""Event"", ""key"": ""Foley/Bonk"",
                ""nodes"": [ { ""type"": ""ModalSynth"", ""id"": 1, ""striker"": ""WoodHard"", ""target"": ""ClaySkinSlap"" } ],
                ""parameters"": [ { ""parameter"": ""Velocity"", ""target"": ""GainDb"", ""curve"": { ""keys"": [ { ""time"": 0, ""value"": -30 }, { ""time"": 2, ""value"": 0 } ] } } ] }");
            Assert.That(AssetDatabase.GetAssetPath(asset), Is.EqualTo(Root + "/Imported/Foley/Bonk.asset"));
            Assert.That(asset.bus, Is.EqualTo(KlangBusKind.Sfx), "what is left out keeps its default");
            Assert.That(asset.parameters[0].curve.Evaluate(1f), Is.EqualTo(-15f).Within(1e-4f), "without tangents the line is straight");
            Assert.That(Check(asset).Issues, Is.Empty, Describe(Check(asset)));
        }

        [TestCase("{ \"klang\": 1, \"type\": \"Snapshot\", \"key\": \"X\", }", KlangIssueCode.JsonSyntax, "line 1")]
        [TestCase("{ \"klang\": 1, \"type\": \"Snapshot\", \"key\": \"X\" } 1", KlangIssueCode.JsonSyntax, "line 1")]
        [TestCase("{ \"klang\": 1, \"klang\": 1, \"type\": \"Snapshot\", \"key\": \"X\" }", KlangIssueCode.JsonSyntax, "klang")]
        [TestCase("", KlangIssueCode.JsonSyntax, "line 1")]
        [TestCase("[]", KlangIssueCode.JsonSchema, "Snapshot")]
        [TestCase("{ \"klang\": 2, \"type\": \"Snapshot\", \"key\": \"X\" }", KlangIssueCode.JsonSchema, "version 1")]
        [TestCase("{ \"klang\": 1, \"type\": \"Transform\", \"key\": \"X\" }", KlangIssueCode.JsonSchema, "Snapshot")]
        [TestCase("{ \"klang\": 1, \"type\": \"Snapshot\" }", KlangIssueCode.InvalidKey, "empty")]
        [TestCase("{ \"klang\": 1, \"type\": \"Snapshot\", \"key\": \"X\", \"prio\": 1 }", KlangIssueCode.JsonSchema, "priority")]
        [TestCase("{ \"klang\": 1, \"type\": \"Snapshot\", \"key\": \"X\", \"priority\": 1.5 }", KlangIssueCode.JsonSchema, "whole number")]
        [TestCase("{ \"klang\": 1, \"type\": \"Snapshot\", \"key\": \"X\", \"fadeInSeconds\": \"1\" }", KlangIssueCode.JsonSchema, "a number")]
        [TestCase("{ \"klang\": 1, \"type\": \"Snapshot\", \"key\": \"X\", \"fadeInSeconds\": NaN }", KlangIssueCode.JsonSyntax, "line 1")]
        [TestCase("{ \"klang\": 1, \"type\": \"Snapshot\", \"key\": \"X\", \"overrides\": [ { \"bus\": \"Kitchen\" } ] }", KlangIssueCode.JsonSchema, "Foley")]
        [TestCase("{ \"klang\": 1, \"type\": \"Event\", \"key\": \"X\", \"nodes\": [ { \"type\": \"Kitchen\" } ] }", KlangIssueCode.JsonSchema, "Sample")]
        [TestCase("{ \"klang\": 1, \"type\": \"Event\", \"key\": \"X\", \"attenuation\": \"No/Such\" }", KlangIssueCode.UnresolvedReference, "No/Such")]
        [TestCase("{ \"klang\": 1, \"type\": \"Event\", \"key\": \"X\", \"nodes\": [ { \"type\": \"Sample\", \"clip\": \"Assets/no.wav\" } ] }", KlangIssueCode.UnresolvedReference, "Assets/no.wav")]
        public void AMistakeIsRefusedAndNamed(string json, KlangIssueCode code, string hint)
        {
            var report = new KlangReport();
            Assert.That(KlangJsonCodec.Import(json, Root, report).IsError, Is.True);
            Assert.That(report.Contains(code), Is.True, Describe(report));
            Assert.That(Describe(report), Does.Contain(hint));
            Assert.That(AssetDatabase.FindAssets("t:KlangAssetSO", new[] { Root }), Is.Empty, "nothing was created");
        }

        [Test] public void AFailedImportLeavesTheAssetAsItWas()
        {
            KlangAssetSO asset = Save(Full(typeof(KlangSnapshotSO)), "Subject");
            byte[] before = FileOf(asset);
            string broken = Export(asset).Replace("\"priority\": 150", "\"priority\": 90, \"nope\": 1");
            Assert.That(KlangJsonCodec.Import(broken, Root).IsError, Is.True);
            Assert.That(KlangJsonCodec.ImportInto(asset, broken).IsError, Is.True);
            Assert.That(((KlangSnapshotSO)asset).priority, Is.EqualTo(150));
            Assert.That(FileOf(asset), Is.EqualTo(before));
        }

        [Test] public void AKeyOfAnotherTypeIsNotOverwritten()
        {
            Save(New<KlangSnapshotSO>("Same/Key"), "One");
            var report = new KlangReport();
            Assert.That(KlangJsonCodec.Import("{ \"klang\": 1, \"type\": \"Attenuation\", \"key\": \"Same/Key\" }", Root, report).IsError, Is.True);
            Assert.That(report.Contains(KlangIssueCode.DuplicateKey), Is.True, Describe(report));
        }

        [Test] public void ADeletedClipIsAnErrorAndAnEmptySlotIsNot()
        {
            var asset = New<KlangEventSO>("Event");
            KlangSampleNode node = asset.AddNode(new KlangSampleNode());
            Save(asset, "Event");
            Assert.That(Export(asset), Does.Contain("\"clip\": null"));

            node.clip = Clip("gone");
            SaveAgain(asset);
            string path = AssetDatabase.GetAssetPath(asset);
            AssetDatabase.DeleteAsset(Root + "/gone.wav");
            AssetDatabase.ImportAsset(path, ImportAssetOptions.ForceUpdate);
            var report = new KlangReport();
            Assert.That(KlangJsonCodec.Export(AssetDatabase.LoadAssetAtPath<KlangEventSO>(path), report).IsError, Is.True);
            Assert.That(report.Contains(KlangIssueCode.MissingClip), Is.True, Describe(report));
        }

        [Test] public void ExportRefusesToLoseAReference()
        {
            var asset = New<KlangEventSO>("Event");
            asset.AddNode(new KlangSampleNode { clip = Keep(AudioClip.Create("memory only", 8, 1, 8000, false)) });
            var report = new KlangReport();
            Assert.That(KlangJsonCodec.Export(asset, report).IsError, Is.True);
            Assert.That(report.Contains(KlangIssueCode.UnresolvedReference), Is.True, Describe(report));

            asset.nodes.Clear();
            asset.reverbSendDb = float.NaN;
            Assert.That(KlangJsonCodec.Export(asset, report).IsError, Is.True);
            Assert.That(report.Contains(KlangIssueCode.NotFinite), Is.True, Describe(report));
        }
    }

    public sealed class KlangMatrixTests : KlangAuthoringFixture
    {
        /// <summary>The rule of SPEC_02 written as slowly and plainly as possible: exact cell, else the Dry cell, else the default.</summary>
        private static KlangMaterialMatrixSO.Cell? Slow(KlangMaterialMatrixSO matrix, int striker, int target, int modifier, out KlangMatrixSource source)
        {
            KlangMaterialMatrixSO.Cell? dry = null;
            foreach (KlangMaterialMatrixSO.Cell cell in matrix.cells)
            {
                if ((int)cell.striker != striker || (int)cell.target != target) continue;
                if ((int)cell.modifier == modifier) { source = KlangMatrixSource.ExactCell; return cell; }
                if (cell.modifier == KlangSurfaceModifier.Dry) dry = cell;
            }

            source = dry == null ? KlangMatrixSource.PairDefault : KlangMatrixSource.DryCell;
            return dry;
        }

        [Test] public void EveryOneOf1536LookupsMatchesTheRule()
        {
            var matrix = New<KlangMaterialMatrixSO>("Random");
            var random = new System.Random(7);
            for (int i = 0; i < 400; i++)
            {
                KlangMaterialMatrixSO.Cell cell = matrix.GetOrAddCell((KlangMaterialKind)random.Next(16), (KlangMaterialKind)random.Next(16), (KlangSurfaceModifier)random.Next(6));
                cell.sizeScale = 0.5f + (float)random.NextDouble();
                cell.layerGainDb = new Vector3(random.Next(-20, 6), random.Next(-20, 6), random.Next(-20, 6));
                if (random.Next(3) == 0) cell.modes = new List<Mode> { new Mode { frequencyHz = random.Next(100, 5000), relativeGain = 1f, t60Seconds = 0.2f } };
            }

            KlangMatrixTable table = matrix.Table;
            Assert.That(table.Entries.Length, Is.EqualTo(1536));
            var seen = new HashSet<int>();
            var sources = new int[3];
            for (int modifier = 0; modifier < 6; modifier++)
            for (int striker = 0; striker < 16; striker++)
            for (int target = 0; target < 16; target++)
            {
                KlangMaterialMatrixSO.Cell? cell = Slow(matrix, striker, target, modifier, out KlangMatrixSource source);
                ref readonly KlangMatrixEntry entry = ref table.Get((KlangMaterialKind)striker, (KlangMaterialKind)target, (KlangSurfaceModifier)modifier);
                string at = (KlangMaterialKind)striker + " x " + (KlangMaterialKind)target + " " + (KlangSurfaceModifier)modifier;
                Assert.That(seen.Add(KlangMatrixTable.Index((KlangMaterialKind)striker, (KlangMaterialKind)target, (KlangSurfaceModifier)modifier)), Is.True, at);
                Assert.That(((int)entry.Striker, (int)entry.Target, (int)entry.Modifier, entry.Source), Is.EqualTo((striker, target, modifier, source)), at);
                Assert.That(entry.SizeScale, Is.EqualTo(cell == null ? 1f : cell.sizeScale), at);
                Assert.That(entry.TransientGain, Is.EqualTo(Mathf.Pow(10f, (cell == null ? 0f : cell.layerGainDb.x) / 20f)).Within(1e-5f), at);
                Assert.That(entry.StrikerHardness, Is.EqualTo(KlangMaterialPresets.Get((KlangMaterialKind)striker).Hardness), at);
                Assert.That(entry.Seed, Is.Not.Zero, at);
                ReadOnlySpan<Mode> modes = table.Modes(entry.Modes);
                Assert.That(modes.Length, Is.EqualTo(cell != null && cell.modes.Count > 0 ? 1 : 8), at);
                Assert.That(modes[0].frequencyHz, Is.EqualTo(cell != null && cell.modes.Count > 0 ? cell.modes[0].frequencyHz : KlangMaterialPresets.Modes((KlangMaterialKind)target)[0].frequencyHz), at);
                sources[(int)source]++;
            }

            Assert.That(sources, Has.All.GreaterThan(50), "the test covers all three sources");
        }

        [Test] public void AContactIsOrdered()
        {
            KlangMatrixTable table = Keep(KlangAssetFactory.MaterialMatrix()).Table;
            Assert.That(table.Get(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot).Source, Is.EqualTo(KlangMatrixSource.ExactCell));
            Assert.That(table.Get(KlangMaterialKind.EnamelPot, KlangMaterialKind.WoodHard).Source, Is.EqualTo(KlangMatrixSource.PairDefault));
        }

        [Test] public void UnknownNumbersReadTheUntaggedSurface()
        {
            KlangMatrixTable table = Keep(KlangAssetFactory.MaterialMatrix()).Table;
            ref readonly KlangMatrixEntry entry = ref table.Get((KlangMaterialKind)255, (KlangMaterialKind)16, (KlangSurfaceModifier)6);
            Assert.That((entry.Striker, entry.Target, entry.Modifier), Is.EqualTo((KlangMaterialKind.StoneConcrete, KlangMaterialKind.StoneConcrete, KlangSurfaceModifier.Dry)));
            Assert.That(table.Clip(-1), Is.Null);
            Assert.That(table.Clip(int.MaxValue), Is.Null);
        }

        [Test] public void AWetContactReadsTheWetCell()
        {
            KlangMatrixTable table = FullMatrix().Table;
            static KlangImpact Contact(float wetness) => new KlangImpact(KlangMaterialKind.Rubber, KlangMaterialKind.StoneConcrete, Vector3.zero, 1f, 1f, KlangSurfaceModifier.Dry, wetness);
            Assert.That(table.Get(Contact(0.19f)).Source, Is.EqualTo(KlangMatrixSource.PairDefault));
            Assert.That(table.Get(Contact(float.NaN)).Source, Is.EqualTo(KlangMatrixSource.PairDefault));
            KlangMatrixEntry wet = table.Get(Contact(0.2f));
            Assert.That(wet.Source, Is.EqualTo(KlangMatrixSource.ExactCell));
            Assert.That(table.ClipRows(wet.Transients).Length, Is.EqualTo(2));
            Assert.That(table.Clip(table.ClipRows(wet.Transients)[1])!.name, Is.EqualTo("b"));
        }

        [Test] public void AnEditIsSeenAfterInvalidate()
        {
            var matrix = New<KlangMaterialMatrixSO>("Edit");
            Assert.That(matrix.Table.Get(KlangMaterialKind.Rubber, KlangMaterialKind.Rubber).Source, Is.EqualTo(KlangMatrixSource.PairDefault));
            matrix.GetOrAddCell(KlangMaterialKind.Rubber, KlangMaterialKind.Rubber).brightness = 2f;
            Assert.That(matrix.Table.Get(KlangMaterialKind.Rubber, KlangMaterialKind.Rubber).Brightness, Is.EqualTo(2f));
        }

        [Test] public void AnEntryHas88Bytes() => Assert.That(UnsafeUtility.SizeOf<KlangMatrixEntry>(), Is.EqualTo(88));
    }

    public sealed class KlangRuntimeAllocationTests : KlangAuthoringFixture
    {
        private static float _sink;

        [Test] public void ReadingACompiledBankAllocatesNothing()
        {
            KlangCompiledBank bank = Compile(FullBank());
            KlangId hit = KlangId.From("Foley/Pot/Hit"), chase = KlangId.From("Chase"), track = KlangId.From("Music/Chase"), snapshot = KlangId.From("Snapshots/Underwater");
            var impact = new KlangImpact(KlangMaterialKind.Rubber, KlangMaterialKind.StoneConcrete, Vector3.zero, 1f, 1f, KlangSurfaceModifier.Dry, 1f);
            void Read()
            {
                float sum = 0f;
                for (int modifier = 0; modifier < 6; modifier++)
                for (int striker = 0; striker < 16; striker++)
                for (int target = 0; target < 16; target++)
                {
                    ref readonly KlangMatrixEntry entry = ref bank.Materials.Get((KlangMaterialKind)striker, (KlangMaterialKind)target, (KlangSurfaceModifier)modifier);
                    sum += entry.BodyGain + bank.Materials.Modes(entry.Modes)[0].frequencyHz;
                }

                sum += bank.Materials.ClipRows(bank.Materials.Get(impact).Transients).Length;
                ref readonly KlangCompiledEvent sound = ref bank.Events[bank.FindEvent(hit)];
                for (int i = 0; i < sound.Rtpcs.Count; i++) sum += bank.Evaluate(bank.Rtpcs[sound.Rtpcs.First + i], 0.37f * i);
                for (int i = 0; i < 64; i++) sum += bank.DistanceGain(bank.Attenuations[sound.Attenuation], i * 0.5f);
                ref readonly KlangCompiledTrack music = ref bank.Tracks[bank.FindTrack(track)];
                if (bank.TryGetTransition(music, -1, bank.FindSegment(music, chase), out KlangCompiledTransition transition)) sum += transition.FadeSeconds;
                sum += bank.FindSnapshot(snapshot) + (bank.Clip(0) == null ? 1f : 0f);
                _sink = sum;
            }

            Read();
            Assert.That(Read, Is.Not.AllocatingGCMemory());
            Assert.That(float.IsNaN(_sink), Is.False);
            // The constraint has to be able to fail.
            Assert.That(static () => { _sink = new float[8].Length; }, Is.AllocatingGCMemory());
        }

        [Test] public void AssetLookupsAllocateNothing()
        {
            KlangMaterialMatrixSO matrix = FullMatrix();
            KlangAcousticMaterialSO surface = FullSurface();
            void Read() => _sink = matrix.Table.Get(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot).BodyGain + surface.Acoustics.Scattering + matrix.Id.Value
                + KlangRoomPresets.Get(KlangRoomPreset.Hallway).Doorway(KlangRoomPresets.Get(KlangRoomPreset.AtticWood), 0.3f).Rt60Seconds;
            Read();
            Assert.That(Read, Is.Not.AllocatingGCMemory());
        }
    }

    public sealed class KlangCurveTests : KlangAuthoringFixture
    {
        private static float[] Points(AnimationCurve? curve, float neutral, out float min, out float max)
        {
            var points = new float[KlangCurveTable.RtpcPoints];
            KlangCurveTable.Bake(curve, points, neutral, out min, out max);
            return points;
        }

        [Test] public void ABakedCurveFollowsTheAuthoredOne()
        {
            var curve = new AnimationCurve(new Keyframe(-2f, -24f, 0f, 3f), new Keyframe(1f, -3f, 5f, 5f), new Keyframe(6f, 2f, 0f, 0f));
            float[] points = Points(curve, 0f, out float min, out float max);
            Assert.That((min, max), Is.EqualTo((-2f, 6f)));
            // 63 straight pieces over 8 units. The error of one is at most h * h / 8 * |f''|, and |f''| is largest at the first key:
            // (6 * 21 / 3 - 4 * 3 - 2 * 5) / 3 = 6.67.
            float bound = (8f / 63f) * (8f / 63f) / 8f * 6.67f + 1e-4f, worst = 0f;
            for (int i = 0; i <= 5000; i++)
            {
                float x = Mathf.Lerp(-2f, 6f, i / 5000f);
                worst = Mathf.Max(worst, Mathf.Abs(KlangCurveTable.Sample(points, min, max, x) - curve.Evaluate(x)));
            }

            Assert.That(worst, Is.LessThan(bound));
            Assert.That(KlangCurveTable.Sample(points, min, max, -2f), Is.EqualTo(-24f));
            Assert.That(KlangCurveTable.Sample(points, min, max, 6f), Is.EqualTo(2f));
        }

        [TestCase(-1000f, -24f)]
        [TestCase(float.NegativeInfinity, -24f)]
        [TestCase(1000f, 0f)]
        [TestCase(float.PositiveInfinity, 0f)]
        [TestCase(float.NaN, -24f)]
        public void OutsideOfItsKeysACurveHolds(float x, float expected)
        {
            float[] points = Points(AnimationCurve.Linear(0f, -24f, 4f, 0f), 0f, out float min, out float max);
            Assert.That(KlangCurveTable.Sample(points, min, max, x), Is.EqualTo(expected));
        }

        [Test] public void WithoutKeysACurveIsNeutral([Values] KlangRtpcCurve.Target target)
        {
            float neutral = KlangRtpcCurve.Neutral(target);
            foreach (AnimationCurve? curve in new[] { null, new AnimationCurve() })
                Assert.That(KlangCurveTable.Sample(Points(curve, neutral, out float min, out float max), min, max, 0.5f), Is.EqualTo(neutral));
            float[] one = Points(new AnimationCurve(new Keyframe(3f, 5f)), neutral, out float low, out float high);
            Assert.That(KlangCurveTable.Sample(one, low, high, -10f), Is.EqualTo(5f));
            Assert.That(KlangCurveTable.Sample(default, 0f, 1f, 0f), Is.Zero);
        }

        [Test] public void AnEventEvaluatesItsParameters()
        {
            var bank = New<KlangBankSO>("Bank");
            bank.events.Add(FullEvent("Event"));
            KlangCompiledBank compiled = Compile(bank);
            bool found = false;
            foreach (KlangCompiledRtpc rtpc in compiled.Rtpcs)
            {
                if (rtpc.Target != KlangRtpcCurve.Target.GainDb) continue;
                found = true;
                Assert.That(rtpc.Parameter, Is.EqualTo(KlangRtpcId.Velocity));
                Assert.That(rtpc.Node, Is.EqualTo(-1));
                for (int i = 0; i <= 100; i++) Assert.That(compiled.Evaluate(rtpc, i * 0.04f), Is.EqualTo(-24f + i * 0.24f).Within(1e-4f));
            }

            Assert.That(found, Is.True);
        }

        [Test] public void ARolloffStartsAtOneEndsAtZeroAndNeverRises()
        {
            var points = new float[KlangCurveTable.RolloffPoints];
            Assert.That(KlangCurveTable.BakeRolloff(AnimationCurve.EaseInOut(0f, 1f, 1f, 0f), points), Is.False, "a valid curve is not changed");
            Assert.That(KlangCurveTable.BakeRolloff(new AnimationCurve(new Keyframe(0f, 0.5f), new Keyframe(0.5f, 2f), new Keyframe(1f, 0.3f)), points), Is.True);
            Assert.That((points[0], points[31]), Is.EqualTo((1f, 0f)));
            for (int i = 1; i < 32; i++) Assert.That(points[i], Is.LessThanOrEqualTo(points[i - 1]));
        }

        [Test] public void DistanceGainRunsFromOneToZero([Values] KlangAttenuationSO.Model model)
        {
            KlangAttenuationSO attenuation = FullAttenuation();
            attenuation.model = model;
            KlangEventSO sound = New<KlangEventSO>("Event");
            sound.AddNode(new KlangModalSynthNode());
            sound.attenuation = attenuation;
            var bank = New<KlangBankSO>("Bank");
            bank.events.Add(sound);
            KlangCompiledBank compiled = Compile(bank);
            ref readonly KlangCompiledAttenuation row = ref compiled.Attenuations[0];
            float previous = 1f;
            for (int i = 0; i <= 400; i++)
            {
                float gain = compiled.DistanceGain(row, i * 0.1f);
                Assert.That(gain, Is.InRange(0f, previous + 1e-6f), "at " + i * 0.1f + " m");
                previous = gain;
            }

            Assert.That(compiled.DistanceGain(row, 0.5f), Is.EqualTo(1f).Within(1e-6f));
            Assert.That(compiled.DistanceGain(row, 25f), Is.EqualTo(0f).Within(1e-6f));
            Assert.That(compiled.DistanceGain(row, float.NaN), Is.EqualTo(1f).Within(1e-6f));
        }
    }

    public sealed class KlangPresetTests : KlangAuthoringFixture
    {
        /// <summary>A file of the repository around the package, or null when only the package is installed.</summary>
        private static string? Native(string path)
        {
            string root = UnityEditor.PackageManager.PackageInfo.FindForAssembly(typeof(KlangAssetSO).Assembly)?.resolvedPath ?? ".";
            string file = Path.Combine(root, "../../native", path);
            return File.Exists(file) ? File.ReadAllText(file) : null;
        }

        private static float Number(string text) => float.Parse(text, CultureInfo.InvariantCulture);

        [Test] public void The16MaterialsAreThoseOfTheNativeLibrary()
        {
            string? source = Native("klang-synth/src/lib.rs");
            if (source == null) Assert.Ignore("not inside of the repository");
            string[] blocks = source!.Substring(source.IndexOf("pub static MATERIALS", StringComparison.Ordinal)).Split(new[] { "MaterialPreset {" }, StringSplitOptions.None);
            int materials = 0;
            foreach (string block in blocks)
            {
                Match name = Regex.Match(block, @"material: Material::(\w+),");
                if (!name.Success) continue;
                var kind = (KlangMaterialKind)materials++;
                Assert.That(name.Groups[1].Value, Is.EqualTo(kind.ToString()));
                ref readonly KlangMaterialPreset preset = ref KlangMaterialPresets.Get(kind);
                Match numbers = Regex.Match(block, @"absorption: \[([\d.]+), ([\d.]+)\],\s*transmission_loss_db: \[([\d.]+), ([\d.]+)\],\s*scattering: ([\d.]+),\s*reference_mass_kg: ([\d.]+),\s*hardness: ([\d.]+)");
                var expected = new float[7];
                for (int i = 0; i < 7; i++) expected[i] = Number(numbers.Groups[i + 1].Value);
                Assert.That(new[]
                {
                    preset.Acoustics.Absorption1k, preset.Acoustics.Absorption4k, preset.Acoustics.TransmissionLossDb1k, preset.Acoustics.TransmissionLossDb4k,
                    preset.Acoustics.Scattering, preset.ReferenceMassKg, preset.Hardness,
                }, Is.EqualTo(expected), kind.ToString());

                MatchCollection modes = Regex.Matches(block, @"mode\(([\d.]+), ([\d.]+), ([\d.]+)\)");
                Assert.That(modes.Count, Is.EqualTo(8), kind.ToString());
                for (int i = 0; i < 8; i++)
                {
                    Mode mode = KlangMaterialPresets.Modes(kind)[i];
                    Assert.That((mode.frequencyHz, mode.relativeGain, mode.t60Seconds),
                        Is.EqualTo((Number(modes[i].Groups[1].Value), Number(modes[i].Groups[2].Value), Number(modes[i].Groups[3].Value))), kind + " mode " + i);
                }
            }

            Assert.That(materials, Is.EqualTo(16));
        }

        [Test] public void The6RoomsAreThoseOfTheNativeLibrary()
        {
            string? source = Native("klang-spatial/src/lib.rs");
            if (source == null) Assert.Ignore("not inside of the repository");
            MatchCollection rows = Regex.Matches(source!, @"Self::(\w+) => \(([\d.]+), ([\d.]+), ([\d.]+), ([\d.]+), ([\d.]+)\)");
            Assert.That(rows.Count, Is.EqualTo(KlangRoomPresets.Count));
            for (int i = 0; i < rows.Count; i++)
            {
                KlangRoomSettings room = KlangRoomPresets.Get((KlangRoomPreset)i);
                Assert.That(((KlangRoomPreset)i).ToString(), Is.EqualTo(rows[i].Groups[1].Value));
                Assert.That(new[] { room.Rt60Seconds, room.PreDelaySeconds, room.DampingHz, room.LateSend, room.EarlyGain }, Is.EqualTo(new[]
                {
                    Number(rows[i].Groups[2].Value), Number(rows[i].Groups[3].Value), Number(rows[i].Groups[4].Value), Number(rows[i].Groups[5].Value), Number(rows[i].Groups[6].Value),
                }), rows[i].Value);
            }
        }

        [Test] public void TheEffectNumbersAreThoseOfTheHeader()
        {
            string? header = Native("klang-ffi/include/klang.h");
            if (header == null) Assert.Ignore("klang.h is not in this checkout");
            foreach ((string name, uint value) in new (string, uint)[]
            {
                ("KLANG_DSP_EQ4", KlangMixerCompiler.Eq4), ("KLANG_DSP_COMPRESSOR", KlangMixerCompiler.Compressor), ("KLANG_DSP_DUCKER", KlangMixerCompiler.Ducker),
                ("KLANG_DSP_REVERB", KlangMixerCompiler.Reverb), ("KLANG_DSP_DELAY", KlangMixerCompiler.Delay), ("KLANG_DSP_SATURATOR", KlangMixerCompiler.Saturator),
                ("KLANG_DSP_RADIO", KlangMixerCompiler.Radio), ("KLANG_ROLLOFF_CURVES", KlangAttenuationSO.MaxCurves), ("KLANG_ROLLOFF_CURVE_POINTS", KlangCurveTable.RolloffPoints),
                ("KLANG_COMP_P_RELEASE_MS", 5), ("KLANG_COMP_P_MAKEUP_DB", 6), ("KLANG_DUCK_P_DUCK_DB", 1), ("KLANG_DUCK_P_RELEASE_MS", 4), ("KLANG_REVERB_P_HF_RATIO", 3),
                ("KLANG_DELAY_P_FEEDBACK", 2), ("KLANG_DELAY_P_SYNC_BEATS", 8), ("KLANG_SAT_P_OUTPUT_DB", 2), ("KLANG_SAT_P_TONE_HZ", 3), ("KLANG_RADIO_P_NOISE_DB", 4), ("KLANG_RADIO_P_DRIVE_DB", 5),
            }) Assert.That(Regex.IsMatch(header!, @"\b" + name + @"\s*=\s*" + value + @"\b"), Is.True, name);
            Assert.That(header, Does.Match(@"KLANG_BUS_NONE = 0x7FFFFFFF"));
        }

        [Test] public void EveryFactoryAssetIsValid()
        {
            for (int i = 0; i < 16; i++)
            {
                var kind = (KlangMaterialKind)i;
                KlangAcousticMaterialSO asset = Keep(KlangAssetFactory.AcousticMaterial(kind));
                Assert.That(Check(asset).Issues, Is.Empty, Describe(Check(asset)));
                Assert.That(asset.Key, Is.EqualTo("Acoustics/" + kind));
                KlangSurfaceAcoustics before = asset.Acoustics;
                asset.overrideAcoustics = true;
                Assert.That(asset.Acoustics, Is.EqualTo(before), "switching the override on starts from the table");
            }

            Assert.That(Check(Keep(KlangAssetFactory.MaterialMatrix())).Issues, Is.Empty);
            Assert.That(Check(Keep(KlangAssetFactory.Mixer())).Issues, Is.Empty);
        }

        [TestCase(KlangHeroPair.MalletOnHead, KlangMaterialKind.WoodHard, KlangMaterialKind.ClaySkinSlap)]
        [TestCase(KlangHeroPair.MalletOnPot, KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot)]
        [TestCase(KlangHeroPair.MalletOnHardHat, KlangMaterialKind.WoodHard, KlangMaterialKind.PlasticHard)]
        [TestCase(KlangHeroPair.MalletOnColander, KlangMaterialKind.WoodHard, KlangMaterialKind.ThinTin)]
        [TestCase(KlangHeroPair.PlungerOnHead, KlangMaterialKind.Rubber, KlangMaterialKind.ClaySkinSlap)]
        public void AHeroContactIsAuthoredAndUsedOnEverySurface(KlangHeroPair pair, KlangMaterialKind striker, KlangMaterialKind target)
        {
            KlangMatrixTable table = Keep(KlangAssetFactory.MaterialMatrix()).Table;
            KlangMaterialMatrixSO.Cell cell = KlangAssetFactory.HeroCell(pair);
            Assert.That((cell.striker, cell.target), Is.EqualTo((striker, target)));
            ref readonly KlangMatrixEntry dry = ref table.Get(striker, target), wet = ref table.Get(striker, target, KlangSurfaceModifier.Wet);
            Assert.That((dry.Source, wet.Source), Is.EqualTo((KlangMatrixSource.ExactCell, KlangMatrixSource.DryCell)));
            Assert.That((dry.Brightness, wet.Brightness), Is.EqualTo((cell.brightness, cell.brightness)));
            Assert.That(cell.brightness, Is.Not.EqualTo(1f));
        }

        [Test] public void ADoorwayIsContinuousAndTheSameBothWays()
        {
            for (int a = 0; a < 6; a++)
            for (int b = 0; b < 6; b++)
            {
                KlangRoomSettings here = KlangRoomPresets.Get((KlangRoomPreset)a), there = KlangRoomPresets.Get((KlangRoomPreset)b);
                Assert.That(here.Doorway(there, -1f).Rt60Seconds, Is.EqualTo(here.Rt60Seconds).Within(1e-5f));
                Assert.That(here.Doorway(there, 1f), Is.EqualTo(there));
                Assert.That(here.Doorway(there, float.NaN), Is.EqualTo(here));
                Assert.That(here.Doorway(there, 0f).Rt60Seconds, Is.EqualTo(Mathf.Sqrt(here.Rt60Seconds * there.Rt60Seconds)).Within(1e-5f));
                Assert.That(here.Doorway(there, 0.4f).DampingHz, Is.EqualTo(there.Doorway(here, -0.4f).DampingHz).Within(0.05f));
            }
        }

        [Test] public void ARoomBecomesAProbeAndAReverb([Values] KlangRoomPreset preset)
        {
            KlangRoomSettings room = KlangRoomPresets.Get(preset);
            KlangAcousticProbeSnapshot probe = room.ToProbe(7);
            Assert.That((probe.StructSize, probe.Sequence, probe.Rt60Mid, probe.LateGain), Is.EqualTo((128, 7u, room.Rt60Seconds, room.LateSend)));
            Assert.That(probe.Rt60High, Is.InRange(room.Rt60Seconds * 0.1f, room.Rt60Seconds));
            KlangMixerSO mixer = Keep(KlangAssetFactory.Mixer());
            mixer.buses[(int)KlangBusKind.ReverbSend].rack[0] = KlangAssetFactory.RoomReverb(preset);
            Assert.That(Check(mixer).Issues, Is.Empty, Describe(Check(mixer)));
        }

        [Test] public void TheStarterSetIsCompleteAndRepeatable()
        {
            KlangBankSO bank = KlangStarterSet.Create(Root);
            Assert.That(bank.acousticMaterials.Count, Is.EqualTo(16));
            Assert.That(bank.materials!.cells.Count, Is.EqualTo(5));
            var report = new KlangReport();
            KlangProjectValidator.ValidateProject(report);
            Assert.That(report.HasErrors, Is.False, Describe(report));
            int files = Directory.GetFiles(Root, "*.asset", SearchOption.AllDirectories).Length;
            Assert.That(KlangStarterSet.Create(Root), Is.SameAs(bank));
            Assert.That(Directory.GetFiles(Root, "*.asset", SearchOption.AllDirectories).Length, Is.EqualTo(files));
        }
    }

    public sealed class KlangValidationTests : KlangAuthoringFixture
    {
        [Test] public void AFullAssetHasNoIssues([ValueSource(nameof(AssetTypes))] Type type)
        {
            KlangAssetSO asset = Full(type);
            if (asset is KlangEventSO sound)
            {
                // The JSON tests need the wrap modes; for a sound they are a likely mistake, and the only one in here.
                KlangReport report = Check(sound);
                Assert.That((report.Issues.Count, report.Issues[0].Code), Is.EqualTo((1, KlangIssueCode.InvalidCurve)), Describe(report));
                AnimationCurve curve = sound.parameters.Find(static item => item.nodeId != 0)!.curve;
                curve.preWrapMode = curve.postWrapMode = WrapMode.ClampForever;
            }

            Assert.That(Check(asset).Issues, Is.Empty, Describe(Check(asset)));
        }

        private static KlangNode Node<T>(KlangEventSO asset) where T : KlangNode => asset.nodes.Find(static node => node is T)!;

        private static IEnumerable<TestCaseData> BrokenEvents()
        {
            static TestCaseData Case(string name, KlangIssueCode code, KlangSeverity severity, Action<KlangEventSO> change) => new TestCaseData(code, severity, change).SetName("AnEventWith" + name);
            yield return Case("NoNodes", KlangIssueCode.EmptyGraph, KlangSeverity.Error, static e => e.nodes.Clear());
            yield return Case("NoRoot", KlangIssueCode.MissingRoot, KlangSeverity.Error, static e => e.rootId = 99);
            yield return Case("ANullNode", KlangIssueCode.MissingNode, KlangSeverity.Error, static e => e.nodes.Add(null!));
            yield return Case("AMissingChild", KlangIssueCode.MissingNode, KlangSeverity.Error, static e => Node<KlangSequenceNode>(e).children.Add(77));
            yield return Case("TwoEqualIds", KlangIssueCode.DuplicateNodeId, KlangSeverity.Error, static e => e.nodes.Add(new KlangModalSynthNode { id = e.rootId }));
            yield return Case("ACycle", KlangIssueCode.GraphCycle, KlangSeverity.Error, static e => Node<KlangSequenceNode>(e).children.Add(e.rootId));
            yield return Case("ALooseNode", KlangIssueCode.UnreachableNode, KlangSeverity.Warning, static e => e.nodes.Add(new KlangModalSynthNode { id = 50 }));
            yield return Case("ASharedNode", KlangIssueCode.SharedNode, KlangSeverity.Warning, static e => Node<KlangSequenceNode>(e).children.Add(Node<KlangContinuousSynthNode>(e).id));
            yield return Case("AnEmptyContainer", KlangIssueCode.EmptyContainer, KlangSeverity.Warning, static e => Node<KlangSequenceNode>(e).children.Clear());
            yield return Case("NoClip", KlangIssueCode.MissingClip, KlangSeverity.Error, static e => ((KlangSampleNode)Node<KlangSampleNode>(e)).clip = null);
            yield return Case("TooFewWeights", KlangIssueCode.CountMismatch, KlangSeverity.Error, static e => ((KlangRandomNode)Node<KlangRandomNode>(e)).weights.RemoveAt(0));
            yield return Case("OnlyZeroWeights", KlangIssueCode.OutOfRange, KlangSeverity.Error, static e => ((KlangRandomNode)Node<KlangRandomNode>(e)).weights = new List<float> { 0f, 0f });
            yield return Case("ATwiceUsedSwitchValue", KlangIssueCode.DuplicateEntry, KlangSeverity.Error, static e => ((KlangSwitchNode)Node<KlangSwitchNode>(e)).values = new List<string> { "A", "A" });
            yield return Case("AForeignTimelineClip", KlangIssueCode.MissingNode, KlangSeverity.Error, static e => ((KlangTimelineNode)Node<KlangTimelineNode>(e)).clips.Add(new KlangTimelineNode.Clip { nodeId = 98, durationSeconds = 1f }));
            yield return Case("SeventeenModes", KlangIssueCode.CapacityExceeded, KlangSeverity.Error, static e =>
                ((KlangModalSynthNode)Node<KlangModalSynthNode>(e)).modes = new List<Mode>(System.Linq.Enumerable.Repeat(new Mode { frequencyHz = 100f, relativeGain = 1f, t60Seconds = 1f }, 17)));
            yield return Case("ANaN", KlangIssueCode.NotFinite, KlangSeverity.Error, static e => e.reverbSendDb = float.NaN);
            yield return Case("TurnedVariance", KlangIssueCode.OutOfRange, KlangSeverity.Warning, static e => e.gainDb = new KlangRange(0f, -3f));
            yield return Case("ANamelessParameter", KlangIssueCode.InvalidName, KlangSeverity.Error, static e => e.parameters[0].parameter = "");
            yield return Case("TooManyShuffledChildren", KlangIssueCode.CapacityExceeded, KlangSeverity.Error, static e => { while (Node<KlangShuffleNode>(e).children.Count < 65) Node<KlangShuffleNode>(e).children.Add(Node<KlangShuffleNode>(e).children[0]); });
            yield return Case("ALongShuffleMemory", KlangIssueCode.OutOfRange, KlangSeverity.Error, static e => ((KlangShuffleNode)Node<KlangShuffleNode>(e)).noRepeat = 9);
            yield return Case("NoModulator", KlangIssueCode.MissingReference, KlangSeverity.Error, static e => e.modulators[0].modulator = null);
            yield return Case("AModulatorOnNoNode", KlangIssueCode.MissingNode, KlangSeverity.Error, static e => e.modulators[0].nodeId = 98);
            yield return Case("AModulatedWeightOfTheWholeEvent", KlangIssueCode.MissingNode, KlangSeverity.Error, static e => e.modulators.Add(new KlangModulatorRoute { modulator = e.modulators[0].modulator, target = KlangRtpcCurve.Target.NodeWeight }));
            yield return Case("AModulatedHardness", KlangIssueCode.OutOfRange, KlangSeverity.Error, static e => e.modulators[0].target = KlangRtpcCurve.Target.SynthBrightness);
            yield return Case("ThirtyThreeModulators", KlangIssueCode.CapacityExceeded, KlangSeverity.Error, static e => { while (e.modulators.Count < 33) e.modulators.Add(e.modulators[0]); });
            yield return Case("AGroupThatCannotBe", KlangIssueCode.OutOfRange, KlangSeverity.Error, static e => e.polyphonyGroup = 64);
            yield return Case("ACullLevelAboveFullScale", KlangIssueCode.OutOfRange, KlangSeverity.Error, static e => e.audibilityCullDb = 3f);
        }

        [TestCaseSource(nameof(BrokenEvents))] public void Broken(KlangIssueCode code, KlangSeverity severity, Action<KlangEventSO> change)
        {
            KlangEventSO asset = FullEvent("Broken");
            change(asset);
            var report = Check(asset);
            Assert.That(report.Contains(code), Is.True, Describe(report));
            Assert.That(report.HasErrors, Is.EqualTo(severity == KlangSeverity.Error), Describe(report));

            // Whatever is wrong, a game that loads the bank goes on.
            var bank = New<KlangBankSO>("Bank");
            bank.events.Add(asset);
            bank.events.Add(FullEvent("Healthy"));
            KlangResult<KlangCompiledBank> compiled = KlangBankCompiler.Compile(bank);
            Assert.That(compiled.IsOk, Is.True);
            Assert.That(compiled.Value.FindEvent(KlangId.From("Healthy")), Is.GreaterThanOrEqualTo(0));
            bool plays = severity == KlangSeverity.Warning || code == KlangIssueCode.MissingClip;
            Assert.That(compiled.Value.FindEvent(KlangId.From("Broken")) >= 0, Is.EqualTo(plays));
        }

        [Test] public void AMatrixCellMustBeUniqueAndKnown()
        {
            KlangMaterialMatrixSO matrix = FullMatrix();
            matrix.cells.Add(KlangAssetFactory.HeroCell(KlangHeroPair.MalletOnPot));
            Assert.That(Check(matrix).Contains(KlangIssueCode.DuplicateEntry), Is.True);
            matrix = FullMatrix();
            matrix.cells[0].striker = (KlangMaterialKind)16;
            Assert.That(Check(matrix).Contains(KlangIssueCode.OutOfRange), Is.True);
            Assert.That(matrix.Table.Entries.Length, Is.EqualTo(1536), "the table still works");
        }

        [Test] public void AMixerMustNotFeedItself()
        {
            KlangMixerSO mixer = FullMixer();
            mixer.buses[(int)KlangBusKind.ReverbSend].reverbSendDb = -20f;
            Assert.That(Check(mixer).Contains(KlangIssueCode.GraphCycle), Is.True, "a reverb that feeds itself");

            mixer = FullMixer();
            mixer.buses[(int)KlangBusKind.Sfx].parent = KlangBusKind.Ambience;
            mixer.buses[(int)KlangBusKind.Ambience].parent = KlangBusKind.Sfx;
            Assert.That(Check(mixer).Contains(KlangIssueCode.GraphCycle), Is.True, "two parents of each other");

            mixer = FullMixer();
            mixer.ducking.Add(new KlangMixerSO.DuckRule { trigger = KlangBusKind.Music, target = KlangBusKind.Voice });
            Assert.That(Check(mixer).Contains(KlangIssueCode.GraphCycle), Is.True, "two buses that duck each other");
        }

        [Test] public void AMixerFitsTheNativePools()
        {
            KlangMixerSO mixer = FullMixer();
            for (int i = 0; i < 4; i++) mixer.buses[(int)KlangBusKind.Sfx].rack.Add(new KlangReverbDsp());
            Assert.That(Check(mixer).Contains(KlangIssueCode.CapacityExceeded), Is.True, "five reverbs");

            mixer = FullMixer();
            for (int i = 0; i < 8; i++) mixer.buses[(int)KlangBusKind.Music].rack.Add(new KlangEqDsp());
            Assert.That(Check(mixer).Contains(KlangIssueCode.CapacityExceeded), Is.True, "eight effects and a duck rule");
        }

        [Test] public void ATrackMustFitItsBarGrid()
        {
            KlangMusicTrackSO track = FullTrack();
            track.segments[0].clips[0] = Clip("short", 15999);
            KlangReport report = Check(track);
            Assert.That(report.Contains(KlangIssueCode.ClipLength), Is.True);
            Assert.That(Describe(report), Does.Contain("1 samples too short"));
            Assert.That(report.HasErrors, Is.False);

            track = FullTrack();
            track.transitions.Add(new KlangMusicTrackSO.Transition { from = "Intro", to = "Nowhere", via = "" });
            Assert.That(Check(track).Contains(KlangIssueCode.MissingReference), Is.True);
        }

        [Test] public void ValidatingChangesNothing([ValueSource(nameof(AssetTypes))] Type type)
        {
            KlangAssetSO asset = Full(type);
            string before = EditorJsonUtility.ToJson(asset);
            Check(asset);
            Assert.That(EditorJsonUtility.ToJson(asset), Is.EqualTo(before));
        }

        [Test] public void TheDoctorNamesABadSetting()
        {
            bool before = Physics.reuseCollisionCallbacks;
            try
            {
                Physics.reuseCollisionCallbacks = true;
                Assert.That(Count(), Is.Zero);
                Physics.reuseCollisionCallbacks = false;
                Assert.That(Count(), Is.EqualTo(1));
            }
            finally { Physics.reuseCollisionCallbacks = before; }

            static int Count()
            {
                var report = new KlangReport();
                KlangDoctor.Check(report);
                Assert.That(report.HasErrors, Is.False, "settings are warnings");
                int found = 0;
                foreach (KlangIssue issue in report.Issues) if (issue.Code == KlangIssueCode.ProjectSetting && issue.Message.Contains("Reuse Collision Callbacks")) found++;
                return found;
            }
        }
    }

    public sealed class KlangCompiledBankTests : KlangAuthoringFixture
    {
        [Test] public void TheOrderOfListsDoesNotChangeOneByte()
        {
            KlangBankSO bank = FullBank();
            byte[] first = Compile(bank).ToBytes();
            Shuffle(bank);
            foreach (KlangEventSO asset in bank.events) Shuffle(asset);
            Shuffle(bank.materials!); Shuffle(bank.mixer!); Shuffle(bank.music[0]); Shuffle(bank.snapshots[0]); Shuffle(bank.parameters!);
            Assert.That(Compile(bank).ToBytes(), Is.EqualTo(first));
            Assert.That(Compile(bank).ToBytes(), Is.EqualTo(first));
        }

        [Test] public void ABakedFileReadsBackAsTheSameTables()
        {
            KlangBankSO bank = FullBank();
            KlangCompiledBank compiled = Compile(bank);
            byte[] bytes = compiled.ToBytes();
            AudioClip?[] clips = KlangBankCompiler.CollectClips(bank);
            Assert.That(clips, Is.EqualTo(compiled.Clips.ToArray()), "both walks number the clips alike");
            Assert.That(clips.Length, Is.EqualTo(2));

            KlangResult<KlangCompiledBank> read = KlangCompiledBank.FromBytes(bytes, clips);
            Assert.That(read.IsOk, Is.True, read.ToString());
            Assert.That(read.Value.ToBytes(), Is.EqualTo(bytes));
            Assert.That(read.Value.Id, Is.EqualTo(bank.Id));
            Assert.That(read.Value.Events.Length, Is.EqualTo(2));
            Assert.That(read.Value.Clip(0), Is.SameAs(compiled.Clip(0)));
            Assert.That(read.Value.Materials.Get(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot).Brightness, Is.EqualTo(1.15f));
            Assert.That(KlangCompiledBank.FromBytes(bytes, new AudioClip?[1]).Error, Is.EqualTo(KlangError.CorruptAsset), "clips of another bank");
        }

        [Test] public void ADamagedFileIsRefusedAndNeverThrows()
        {
            byte[] bytes = Compile(FullBank()).ToBytes();
            Assert.That(KlangCompiledBank.FromBytes(default, null).IsError, Is.True);
            for (int length = 0; length < bytes.Length; length += Math.Max(1, bytes.Length / 200)) Assert.That(KlangCompiledBank.FromBytes(new ReadOnlySpan<byte>(bytes, 0, length), null).IsError, Is.True);

            var random = new System.Random(3);
            for (int i = 0; i < 300; i++)
            {
                // The first 200 rounds hit the header and the table list, the rest any byte.
                int at = i < 200 ? random.Next(540) : random.Next(bytes.Length);
                byte old = bytes[at];
                bytes[at] ^= (byte)(1 << random.Next(8));
                Assert.That(KlangCompiledBank.FromBytes(bytes, null).IsError, Is.True, "byte " + at);
                bytes[at] = old;
            }

            Assert.That(KlangCompiledBank.FromBytes(bytes, null).IsOk, Is.True);
            bytes[4]++;
            Assert.That(KlangCompiledBank.FromBytes(bytes, null).Error, Is.EqualTo(KlangError.UnsupportedFormat));
        }

        [Test] public void NoRowHasHiddenPadding()
        {
            int rows = 0;
            foreach (PropertyInfo property in typeof(KlangCompiledBank).GetProperties())
            {
                Type type = property.PropertyType;
                if (!type.IsGenericType || type.GetGenericTypeDefinition() != typeof(ReadOnlySpan<>)) continue;
                Type row = type.GetGenericArguments()[0];
                if (row.IsClass || row.IsPrimitive) continue;
                rows++;
                Assert.That(Bytes(row), Is.EqualTo(UnsafeUtility.SizeOf(row)), row.Name + ": padding would write random memory into the file");
            }

            Assert.That(rows, Is.GreaterThan(20));
            Assert.That(Bytes(typeof(KlangMatrixEntry)), Is.EqualTo(UnsafeUtility.SizeOf<KlangMatrixEntry>()));
            Assert.That(UnsafeUtility.SizeOf<KlangCompiledDsp>(), Is.EqualTo(88), "KlangDspParams in klang.h");

            static int Bytes(Type type)
            {
                if (type.IsEnum) return Bytes(Enum.GetUnderlyingType(type));
                if (type.IsPrimitive) return UnsafeUtility.SizeOf(type);
                int sum = 0;
                foreach (FieldInfo field in type.GetFields(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic))
                    sum += field.GetCustomAttribute(typeof(System.Runtime.CompilerServices.FixedBufferAttribute)) is System.Runtime.CompilerServices.FixedBufferAttribute buffer
                        ? buffer.Length * UnsafeUtility.SizeOf(buffer.ElementType) : Bytes(field.FieldType);
                return sum;
            }
        }

        [Test] public void AGraphBecomesRowsInPlayOrder()
        {
            var bank = New<KlangBankSO>("Bank");
            bank.events.Add(FullEvent("Event"));
            KlangCompiledBank compiled = Compile(bank);
            ref readonly KlangCompiledEvent sound = ref compiled.Events[compiled.FindEvent(KlangId.From("Event"))];
            Assert.That(sound.Nodes.Count, Is.EqualTo(15));
            Assert.That(compiled.Nodes[sound.Nodes.First].Kind, Is.EqualTo(KlangCompiledNodeKind.Timeline));
            Assert.That((sound.Priority, sound.MaxInstances, sound.Virtualize, sound.Bus), Is.EqualTo((200, 5, (byte)0, KlangBusKind.Foley)));
            Assert.That(sound.ReverbSend, Is.EqualTo(Mathf.Pow(10f, -9.5f / 20f)).Within(1e-6f));
            foreach (KlangCompiledNode node in compiled.Nodes)
                for (int i = 0; i < node.Children.Count; i++) Assert.That(compiled.Links[node.Children.First + i], Is.InRange(1, 14));

            KlangCompiledRandom random = compiled.Randoms[0];
            Assert.That(compiled.Values.Slice(random.Weights.First, 2).ToArray(), Is.EqualTo(new[] { 0.25f, 0.75f }), "1 and 3 become shares");
            Assert.That(compiled.Switches[0].Group, Is.EqualTo(KlangId.From("Surface")));
            Assert.That(compiled.Ids[compiled.Switches[0].Values.First], Is.EqualTo(KlangId.From("Tile")));
            Assert.That(compiled.Shuffles[0].NoRepeat, Is.EqualTo(2));
            Assert.That(compiled.Shuffles[0].SharedByAllEmitters, Is.Zero);
        }

        [Test] public void EffectsUseTheLayoutOfTheHeader()
        {
            var bank = New<KlangBankSO>("Bank");
            bank.mixer = FullMixer();
            KlangCompiledBank compiled = Compile(bank);
            Assert.That(compiled.Buses.Length, Is.EqualTo(9));
            var placed = new HashSet<int> { -1 };
            foreach (KlangCompiledBus bus in compiled.Buses) { Assert.That(placed, Does.Contain(bus.Parent), "a parent comes first"); placed.Add(bus.Id); }

            KlangCompiledDsp eq = Rack(compiled, (int)KlangBusKind.FirstCustom)[0];
            Assert.That((eq.Kind, eq.Mode), Is.EqualTo((KlangMixerCompiler.Eq4, 2u | 4u << 8)));
            Assert.That((eq.Get(0), eq.Get(2), eq.Get(4), eq.Get(5), eq.Get(6)), Is.EqualTo((80f, 0.7f, 2500f, 3.5f, 1.1f)));
            Assert.That(Rack(compiled, (int)KlangBusKind.FirstCustom)[1].Flags, Is.EqualTo(KlangMixerCompiler.Bypass));

            KlangCompiledDsp duck = Rack(compiled, (int)KlangBusKind.Music)[0];
            Assert.That((duck.Kind, duck.KeyBus, duck.Get(0), duck.Get(1), duck.Get(4)), Is.EqualTo((KlangMixerCompiler.Ducker, (uint)KlangBusKind.Voice, -30f, -9f, 400f)));
            Assert.That(Rack(compiled, (int)KlangBusKind.ReverbSend)[0].Flags & KlangMixerCompiler.FollowAcoustics, Is.Not.Zero);
        }

        [Test] public void WithoutAMixerTheBuiltInBusesExist()
        {
            KlangCompiledBank compiled = Compile(New<KlangBankSO>("Empty"));
            Assert.That(compiled.Buses.Length, Is.EqualTo(8));
            Assert.That(Rack(compiled, (int)KlangBusKind.ReverbSend)[0].Kind, Is.EqualTo(KlangMixerCompiler.Reverb));
            Assert.That(Rack(compiled, (int)KlangBusKind.DelaySend)[0].Kind, Is.EqualTo(KlangMixerCompiler.Delay));
            foreach (KlangCompiledBus bus in compiled.Buses)
                if (bus.Id == (int)KlangBusKind.ReverbSend) Assert.That(bus.ReturnGain, Is.EqualTo(Mathf.Pow(10f, -12f / 20f)).Within(1e-6f), "the wet level moved to the bus");
            Assert.That(compiled.Materials.Entries.Length, Is.EqualTo(1536));
            Assert.That(compiled.FindEvent(KlangId.From("x")), Is.EqualTo(-1));
        }

        private static KlangCompiledDsp[] Rack(KlangCompiledBank bank, int id)
        {
            foreach (KlangCompiledBus bus in bank.Buses) if (bus.Id == id) return bank.Rack.Slice(bus.Rack.First, bus.Rack.Count).ToArray();
            return Array.Empty<KlangCompiledDsp>();
        }

        // -1 is "nothing plays". The fade time names the rule: 1 any, 0.1 Intro to Chase, 0.2 to Chase, 0.3 from Intro.
        [TestCase("Intro", "Chase", 0.1f)]
        [TestCase("Bridge", "Chase", 0.2f)]
        [TestCase("Chase", "Chase", 0.2f)]
        [TestCase(null, "Chase", 0.2f)]
        [TestCase("Intro", "Bridge", 0.3f)]
        [TestCase("Chase", "Bridge", 1f)]
        [TestCase(null, "Intro", 1f)]
        public void TheMostSpecificTransitionWins(string? from, string to, float fade)
        {
            var bank = New<KlangBankSO>("Bank");
            bank.music.Add(FullTrack());
            KlangCompiledBank compiled = Compile(bank);
            ref readonly KlangCompiledTrack track = ref compiled.Tracks[0];
            int source = from == null ? -1 : compiled.FindSegment(track, KlangId.From(from)), target = compiled.FindSegment(track, KlangId.From(to));
            Assert.That(compiled.TryGetTransition(track, source, target, out KlangCompiledTransition rule), Is.True);
            Assert.That(rule.FadeSeconds, Is.EqualTo(fade));
            Assert.That(rule.Via, Is.EqualTo(fade == 0.1f ? 2 : -1));
            Assert.That(compiled.TryGetTransition(track, source, 3, out _), Is.False);
            Assert.That(track.SecondsPerBar, Is.EqualTo(2.0).Within(1e-9));
        }
    }

    public sealed class KlangBankBakerTests : KlangAuthoringFixture
    {
        private static KlangBakeResult Bake(KlangBankSO bank)
        {
            var report = new KlangReport();
            KlangResult<KlangBakeResult> result = KlangBankBaker.Bake(bank, Output, report);
            Assert.That(result.IsOk, Is.True, Describe(report));
            return result.Value;
        }

        [Test] public void ASecondBakeWritesNothing()
        {
            var bank = (KlangBankSO)Save(Full(typeof(KlangBankSO)), "Bank");
            KlangBakeResult first = Bake(bank);
            Assert.That(first.Changed, Is.True);
            Assert.That(Path.GetFileName(first.BinaryPath), Is.EqualTo(KlangId.From("Banks/Main").Value.ToString("x16") + ".klangbank"));
            byte[] binary = File.ReadAllBytes(first.BinaryPath), manifest = File.ReadAllBytes(first.ManifestPath);
            Assert.That(binary.Length, Is.EqualTo(first.Bytes));

            Assert.That(Bake(bank).Changed, Is.False);
            Shuffle(bank); Shuffle(bank.events[0]); Shuffle(bank.materials!);
            Assert.That(Bake(bank).Changed, Is.False, "another list order is the same bank");

            // From nothing, as on another computer.
            Directory.Delete(Output, true);
            KlangBakeResult again = Bake(bank);
            Assert.That(File.ReadAllBytes(again.BinaryPath), Is.EqualTo(binary));
            Assert.That(File.ReadAllBytes(again.ManifestPath), Is.EqualTo(manifest));
        }

        [Test] public void TheManifestNamesEverySourceAndNothingAboutTheComputer()
        {
            var bank = (KlangBankSO)Save(Full(typeof(KlangBankSO)), "Bank");
            KlangBakeResult result = Bake(bank);
            string manifest = File.ReadAllText(result.ManifestPath);
            var assets = new List<KlangAssetSO> { bank };
            bank.CollectAssets(assets);
            Assert.That(assets.Count, Is.EqualTo(12), "bank, mixer, matrix, two events, attenuation, modulator, parameters, track, snapshot, two materials");
            foreach (KlangAssetSO asset in assets)
            {
                Assert.That(manifest, Does.Contain("\"" + asset.Key + "\""));
                Assert.That(manifest, Does.Contain(AssetDatabase.AssetPathToGUID(AssetDatabase.GetAssetPath(asset))));
            }

            Assert.That(manifest, Does.Contain(Root + "/a.wav"));
            Assert.That(manifest, Does.Contain(result.BinaryHash).And.Contain(result.SourceHash));
            foreach (string secret in new[] { Path.GetFullPath("."), Environment.UserName, Environment.MachineName, Application.unityVersion, DateTime.Now.Year + "-" })
                Assert.That(manifest, Does.Not.Contain(secret));
        }

        [Test] public void AChangeInOneAssetChangesItsHash()
        {
            var bank = (KlangBankSO)Save(Full(typeof(KlangBankSO)), "Bank");
            KlangBakeResult before = Bake(bank);
            bank.events[0].priority--;
            KlangBakeResult after = Bake(bank);
            Assert.That(after.Changed, Is.True);
            Assert.That(after.BinaryHash, Is.Not.EqualTo(before.BinaryHash));
            Assert.That(after.SourceHash, Is.Not.EqualTo(before.SourceHash));
        }

        [Test] public void AnyErrorStopsTheBake()
        {
            var bank = (KlangBankSO)Save(Full(typeof(KlangBankSO)), "Bank");
            ((KlangSampleNode)bank.events[0].nodes.Find(static node => node is KlangSampleNode)!).clip = null;
            var report = new KlangReport();
            Assert.That(KlangBankBaker.Bake(bank, Output, report).Error, Is.EqualTo(KlangError.AssetNotBaked));
            Assert.That(report.Contains(KlangIssueCode.MissingClip), Is.True);
            Assert.That(Directory.GetFiles(Output), Is.Empty);
        }

        [Test] public void ABakedBankLoads()
        {
            var bank = (KlangBankSO)Save(Full(typeof(KlangBankSO)), "Bank");
            KlangBakeResult baked = Bake(bank);
            KlangResult<KlangCompiledBank> loaded = KlangBankBaker.Load(baked.BinaryPath, bank);
            Assert.That(loaded.IsOk, Is.True, loaded.ToString());
            Assert.That(loaded.Value.ToBytes(), Is.EqualTo(File.ReadAllBytes(baked.BinaryPath)));
            var authored = Compile(bank);
            Assert.That(loaded.Value.Media.Length, Is.EqualTo(2));
            Assert.That(loaded.Value.ToBytes().Length, Is.EqualTo(authored.ToBytes().Length + 2 * 12));
            for (int i = 0; i < 2; i++)
            {
                Assert.That(loaded.Value.Media[i].Clip, Is.EqualTo(i));
                Assert.That(loaded.Value.Media[i].Storage, Is.EqualTo(KlangClipStorage.AdpcmInRam));
            }
            // Compare every authored table, with the two storage decisions supplied by the bake.
            authored._media = loaded.Value.Media.ToArray();
            Assert.That(loaded.Value.ToBytes(), Is.EqualTo(authored.ToBytes()));
            Assert.That(KlangBankBaker.Load(Output + "/none", bank).Error, Is.EqualTo(KlangError.AssetNotBaked));
        }
    }

    public sealed class KlangAudioThreadGuardTests
    {
        private static List<KlangAudioCallback> Scan(string source, string path = "Assets/Player.cs")
        {
            var found = new List<KlangAudioCallback>();
            KlangAudioThreadGuard.ScanSource(path, source, found);
            return found;
        }

        [TestCase("class A : MonoBehaviour {\n void OnAudioFilterRead(float[] data, int channels) { }\n}", 2, KlangAudioCallbackKind.FilterRead)]
        [TestCase("class A {\n\n protected override void\n  OnAudioFilterRead (float[] d, int c) { } }", 3, KlangAudioCallbackKind.FilterRead)]
        [TestCase("#if UNITY_ANDROID\nclass A { void OnAudioFilterRead(float[] d, int c) { } }\n#endif", 2, KlangAudioCallbackKind.FilterRead)]
        [TestCase("var s = $\"{F(\"}\")} {{\"; char q = '\"';\nvoid OnAudioFilterRead(float[] d, int c) { }", 2, KlangAudioCallbackKind.FilterRead)]
        [TestCase("#region Don't stop\nvoid OnAudioFilterRead(float[] d, int c) { }", 2, KlangAudioCallbackKind.FilterRead)]
        [TestCase("AudioClip.PCMReaderCallback reader = Read;", 1, KlangAudioCallbackKind.PcmReader)]
        [TestCase("var clip = AudioClip.Create(\"a, b\", F(1, 2), 1, 48000, true, Read);", 1, KlangAudioCallbackKind.PcmReader)]
        [TestCase("var clip = AudioClip.Create(name, 1, 1, 48000, true, Read, SetPosition);", 1, KlangAudioCallbackKind.PcmReader)]
        [TestCase("var clip = AudioClip\n .Create(\"a\", 1, 1, 48000, true, data => { Fill(data, 0); });", 1, KlangAudioCallbackKind.PcmReader)]
        [TestCase("using UnityEngine.Audio;\npublic sealed class Tone : ScriptableObject, IAudioGenerator { }", 2, KlangAudioCallbackKind.AudioGenerator)]
        [TestCase("class Tone<T> : Base<T>, UnityEngine.Audio.IAudioGenerator where T : struct { }", 1, KlangAudioCallbackKind.AudioGenerator)]
        public void CodeOnTheAudioThreadIsFound(string source, int line, KlangAudioCallbackKind kind)
        {
            List<KlangAudioCallback> found = Scan(source);
            Assert.That(found.Count, Is.EqualTo(1), string.Join("\n", found));
            Assert.That((found[0].Line, found[0].Kind), Is.EqualTo((line, kind)));
            KlangIssue issue = found[0].ToIssue();
            Assert.That((issue.Severity, issue.Code, issue.Source), Is.EqualTo((KlangSeverity.Warning, KlangIssueCode.ManagedAudioCallback, "Assets/Player.cs")));
            Assert.That(issue.ToString(), Does.Contain("line " + line));
        }

        [TestCase("// void OnAudioFilterRead(float[] d, int c)")]
        [TestCase("/* void OnAudioFilterRead(float[] d, int c)\n */ class A { }")]
        [TestCase("var s = \"void OnAudioFilterRead(\";")]
        [TestCase("var s = @\"\"\"void OnAudioFilterRead(\"\" \\\";")]
        [TestCase("var s = \"\"\"\n \"void OnAudioFilterRead(\" \n\"\"\";")]
        [TestCase("var s = $\"{x} void OnAudioFilterRead( {y}\";")]
        [TestCase("Send(nameof(OnAudioFilterRead));")]
        [TestCase("void OnAudioFilterReadDone() { }")]
        [TestCase("var clip = AudioClip.Create(\"a\", 1, 1, 48000, false);")]
        [TestCase("var clip = AudioClip.Create(\"a\", 1, 1, 48000, false, true);")]
        [TestCase("var clip = AudioClip.Create(\"a\", 1, 1, 48000, _3D: false, stream: isLong);")]
        [TestCase("var clip = AudioClip.Create(\"a,b,c\", F(1, 2, 3), G[1, 2], 48000, false);")]
        [TestCase("class A { IAudioGenerator current; void Play(IAudioGenerator next) { } }")]
        [TestCase("class A<T> : B where T : IAudioGenerator { }")]
        [TestCase("class A : List<IAudioGenerator> { }")]
        [TestCase("")]
        public void AMentionIsNotAFinding(string source) => Assert.That(Scan(source), Is.Empty);

        [Test] public void EveryFindingOfAFileIsListedInOrder()
        {
            List<KlangAudioCallback> found = Scan("class A : IAudioGenerator {\n AudioClip.PCMReaderCallback a, b;\n void OnAudioFilterRead(float[] d, int c) { } }\nclass B { void OnAudioFilterRead(float[] d, int c) { } }");
            Assert.That(found.ConvertAll(static item => (item.Line, item.Kind)), Is.EqualTo(new[]
            {
                (1, KlangAudioCallbackKind.AudioGenerator), (2, KlangAudioCallbackKind.PcmReader), (3, KlangAudioCallbackKind.FilterRead), (4, KlangAudioCallbackKind.FilterRead),
            }));
        }

        [TestCase("Assets/Mine/KlangFilterOutput.cs", 1)]
        [TestCase("Packages/com.other/Runtime/Output/KlangFilterOutput.cs", 1)]
        [TestCase("Packages/com.kwanjoong.klang/Runtime/Output/KlangFilterOutput.cs", 0)]
        public void OnlyTheFallbackOfKlangIsAllowed(string path, int count)
            => Assert.That(Scan("class A { void OnAudioFilterRead(float[] d, int c) { } }", path).Count, Is.EqualTo(count));

        /// <summary>SPEC_03 section 8.</summary>
        [Test] public void KlangItselfHasOneCallbackOnTheAudioThread()
        {
            string root = UnityEditor.PackageManager.PackageInfo.FindForAssembly(typeof(KlangAssetSO).Assembly)!.resolvedPath;
            var sources = new List<string>(Directory.GetFiles(root, "*.cs", SearchOption.AllDirectories));
            Assert.That(sources.Count, Is.GreaterThan(40));
            string fallback = sources.Find(KlangAudioThreadGuard.IsFallback)!;
            Assert.That(fallback, Is.Not.Null);
            Assert.That(KlangAudioThreadGuard.ScanFiles(sources), Is.Empty);
            // The scan would have seen it under any other name.
            Assert.That(Scan(File.ReadAllText(fallback)).Count, Is.EqualTo(1));
        }

        [Test] public void AProjectScanReadsPackagesToo()
        {
            foreach (KlangAudioCallback found in KlangAudioThreadGuard.ScanProject())
            {
                Assert.That(found.Path, Does.StartWith("Assets/").Or.StartWith("Packages/"));
                Assert.That(found.Path, Does.Not.Contain("com.kwanjoong.klang"));
            }
        }
    }

    public sealed class KlangCliTests : KlangAuthoringFixture
    {
        [Serializable] private sealed class Report
        {
            [Serializable] public sealed class Issue { public string severity = "", code = "", source = "", path = "", field = "", message = ""; }
            [Serializable] public sealed class Bank { public string bank = "", file = "", manifest = "", sha256 = ""; public int bytes; public bool changed; }
            [Serializable] public sealed class File { public string key = "", file = "", asset = ""; public bool changed; }
            public string command = "";
            public int errors, warnings, assets, scripts;
            public List<Issue> issues = new List<Issue>();
            public List<Bank> banks = new List<Bank>();
            public List<File> files = new List<File>(), imported = new List<File>();
            public bool Has(string source, KlangIssueCode code) => issues.Exists(issue => issue.source == source && issue.code == code.ToString());
        }

        private static int Run(out string output, params string[] words)
        {
            var text = new StringBuilder();
            int code = KlangCli.Execute(words, line => text.Append(line).Append('\n'));
            output = text.ToString();
            return code;
        }

        private static Report Run(int expected, params string[] words)
        {
            int code = Run(out string output, words);
            Assert.That(code, Is.EqualTo(expected), output);
            return JsonUtility.FromJson<Report>(output);
        }

        [Test] public void ValidateReportsAnErrorWithExitCode1()
        {
            Save(Full(typeof(KlangBankSO)), "Bank");
            Report report = Run(KlangCli.Success, "validate");
            Assert.That((report.command, report.errors), Is.EqualTo(("validate", 0)));
            Assert.That(report.assets, Is.GreaterThanOrEqualTo(10));

            Save(New<KlangEventSO>("Broken/Event"), "Broken");
            report = Run(KlangCli.Failed, "validate");
            Assert.That(report.Has("Broken/Event", KlangIssueCode.EmptyGraph), Is.True);

            string file = Output + "/deep/report.json";
            Assert.That(Run(out string output, "validate", "--out", file), Is.EqualTo(KlangCli.Failed));
            Assert.That(output, Does.Contain("1 errors").And.Contain(file));
            Assert.That(JsonUtility.FromJson<Report>(File.ReadAllText(file)).errors, Is.EqualTo(1));
        }

        [Test] public void BakeWritesTheBankOnce()
        {
            Save(Full(typeof(KlangBankSO)), "Bank");
            Report report = Run(KlangCli.Success, "bake", "Banks/Main", "--folder", Output);
            Assert.That(report.banks.Count, Is.EqualTo(1));
            Assert.That(report.banks[0].changed && File.Exists(report.banks[0].file) && File.Exists(report.banks[0].manifest), Is.True);
            Assert.That(Run(KlangCli.Success, "bake", Root + "/Bank.asset", "--folder=" + Output).banks[0].changed, Is.False, "by path, and unchanged");
            Assert.That(Run(KlangCli.Success, "bake", "--folder", Output).banks.Exists(static bank => bank.bank == "Banks/Main"), Is.True, "all banks");
            Assert.That(Run(KlangCli.Failed, "bake", "Foley/Pot/Hit", "--folder", Output).Has("Foley/Pot/Hit", KlangIssueCode.MissingReference), Is.True, "not a bank");
        }

        /// <summary>The whole project as JSON, deleted, and back: every file must be the same again.</summary>
        [Test] public void AProjectSurvivesAsJsonOnly()
        {
            Save(Full(typeof(KlangBankSO)), "Bank");
            string first = Output + "/first", second = Output + "/second";
            Report exported = Run(KlangCli.Success, "export", "--all", "--folder", first);
            List<string> mine = exported.files.ConvertAll(static file => file.file);
            Assert.That(mine.Count, Is.GreaterThanOrEqualTo(10));
            Assert.That(Run(KlangCli.Success, "export", "--all", "--folder", first).files.TrueForAll(static file => !file.changed), Is.True);

            foreach (string path in Directory.GetFiles(Root, "*.asset")) if (!path.EndsWith("Slippery.asset", StringComparison.Ordinal)) AssetDatabase.DeleteAsset(path.Replace('\\', '/'));
            Report imported = Run(KlangCli.Success, "import", first, "--folder", Root + "/Imported");
            Assert.That(imported.imported.Count, Is.EqualTo(mine.Count));
            Assert.That(imported.imported.Exists(static file => file.asset == Root + "/Imported/Foley/Pot/Hit.asset"), Is.True);

            Run(KlangCli.Success, "export", "--all", "--folder", second);
            foreach (string path in mine) Assert.That(File.ReadAllBytes(path.Replace(first, second)), Is.EqualTo(File.ReadAllBytes(path)), path);
            Run(KlangCli.Success, "bake", "Banks/Main", "--folder", Output);
        }

        [Test] public void OneAssetGoesToTheLogOrToAFile()
        {
            Save(Full(typeof(KlangSnapshotSO)), "Snapshot");
            Assert.That(Run(out string output, "export", "Snapshots/Underwater"), Is.EqualTo(KlangCli.Success));
            Assert.That(output, Does.StartWith("{").And.Contain("\"key\": \"Snapshots/Underwater\""));

            string file = Output + "/snapshot.json";
            Assert.That(Run(out _, "export", "Snapshots/Underwater", "--out", file), Is.EqualTo(KlangCli.Success));
            File.WriteAllText(file, File.ReadAllText(file).Replace("150", "151"));
            Run(KlangCli.Success, "import", file);
            Assert.That(AssetDatabase.LoadAssetAtPath<KlangSnapshotSO>(Root + "/Snapshot.asset").priority, Is.EqualTo(151));
            Assert.That(Run(KlangCli.Failed, "export", "No/Such/Key").Has("No/Such/Key", KlangIssueCode.MissingReference), Is.True);
        }

        [Test] public void ABrokenFileInABatchIsNamed()
        {
            File.WriteAllText(Output + "/good.json", "{ \"klang\": 1, \"type\": \"Snapshot\", \"key\": \"Good\" }");
            File.WriteAllText(Output + "/bad.json", "{ \"klang\": 1,");
            Report report = Run(KlangCli.Failed, "import", Output, "--folder", Root);
            Assert.That(report.imported.Count, Is.EqualTo(1));
            Assert.That(report.Has(Output + "/bad.json", KlangIssueCode.JsonSyntax), Is.True);
        }

        [Test] public void TheAuditFailsExactlyWhenSomethingIsFound()
        {
            int found = KlangAudioThreadGuard.ScanProject().Count;
            Report report = Run(found == 0 ? KlangCli.Success : KlangCli.Failed, "audit-audio-thread");
            Assert.That((report.errors, report.warnings), Is.EqualTo((0, found)));
            Assert.That(report.scripts, Is.GreaterThan(40));
        }

        [TestCase()]
        [TestCase("fly")]
        [TestCase("validate", "Some/Key")]
        [TestCase("validate", "--nope")]
        [TestCase("validate", "--out")]
        [TestCase("export")]
        [TestCase("export", "a", "b")]
        [TestCase("export", "--all")]
        [TestCase("import")]
        [TestCase("import", "x.json", "--folder", "/tmp/outside")]
        [TestCase("render", "Foley/Pot/Hit")]
        [TestCase("matrix")]
        public void AWrongCommandLineIsExitCode2(params string[] words)
        {
            Assert.That(Run(out string output, words), Is.EqualTo(KlangCli.WrongUsage), output);
            Assert.That(output, Does.StartWith("[Klang] "));
        }

        [Test] public void EveryCommandHasAnEntryPointForExecuteMethod()
        {
            foreach (string name in new[] { "Run", "Validate", "Bake", "ExportJson", "ImportJson", "AuditAudioThread" })
            {
                // Unity takes any method with this name, private ones included, and refuses it when it has parameters.
                MethodInfo[] methods = Array.FindAll(typeof(KlangCli).GetMethods(BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static), item => item.Name == name);
                Assert.That(methods.Length, Is.EqualTo(1), name);
                Assert.That((methods[0].IsPublic, methods[0].GetParameters().Length, methods[0].ReturnType), Is.EqualTo((true, 0, typeof(void))), name);
            }

            Assert.That(Run(out string help, "help"), Is.EqualTo(KlangCli.Success));
            Assert.That(help, Does.Contain("audit-audio-thread"));
        }
    }
}
