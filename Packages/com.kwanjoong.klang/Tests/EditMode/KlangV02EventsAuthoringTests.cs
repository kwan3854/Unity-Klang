#nullable enable
using System;
using System.Collections.Generic;
using System.IO;
using System.Text.RegularExpressions;
using Klang.Authoring;
using Klang.Editor.Baking;
using NUnit.Framework;
using UnityEditor;
using UnityEngine;

namespace Klang.Tests
{
    /// <summary>Gate U8, parts 1 and 2: what v0.2 adds to events, mixers and the material matrix as files.</summary>
    public sealed class KlangV02EventsAuthoringTests : KlangAuthoringFixture
    {
        /// <summary>Every field that v0.2 adds, with the indentation it has in a file.</summary>
        private static readonly Dictionary<Type, string[]> NewFields = new Dictionary<Type, string[]>
        {
            [typeof(KlangEventSO)] = new[] { "  audibilityCullDb", "  maxDistance", "  limitPerEmitter", "  polyphonyGroup", "  hdrLevelDb", "  modulators", "        linear" },
            [typeof(KlangMaterialMatrixSO)] = new[] { "  steal", "  cooldownSeconds", "  audibilityCullDb", "  maxDistance", "  hdrLevelDb" },
            [typeof(KlangMixerSO)] = new[] { "  hdr", "  polyphonyGroups" },
            [typeof(KlangBankSO)] = new[] { "  parameters", "  media" },
        };

        /// <summary>The file as v0.1 wrote it: without the fields it did not know, each with all lines that belong to it.</summary>
        private static string AsVersion01(string text, Type type)
        {
            if (!NewFields.TryGetValue(type, out string[]? fields)) return text;
            foreach (string field in fields)
            {
                int indent = field.Length - field.TrimStart().Length;
                text = Regex.Replace(text, "^" + field + @":[^\n]*\n(?: {" + indent + @"}(?: +|- )[^\n]*\n)*", "", RegexOptions.Multiline);
            }

            return text;
        }

        private static IEnumerable<string> EventsOfVersion01()
        {
            yield return "Sample";
            yield return "Containers";
            yield return "Timeline";
        }

        [Test] public void U8_AnAssetOfVersion01GetsTheNewFieldsOnceAndNothingElse()
        {
            // The samples of v0.1 have no asset files; the starter set is what they and every new project begin with.
            KlangBankSO bank = KlangStarterSet.Create(Root + "/Starter");
            foreach (string kind in EventsOfVersion01()) bank.events.Add(Save(OldEvent(kind), "Event" + kind));
            SaveAgain(bank);
            string[] files = Directory.GetFiles(Root, "*.asset", SearchOption.AllDirectories);
            Assert.That(files.Length, Is.GreaterThan(20));
            int upgraded = 0;
            foreach (string file in files)
            {
                string path = file.Replace('\\', '/');
                Type type = AssetDatabase.GetMainAssetTypeAtPath(path);
                string old = AsVersion01(File.ReadAllText(path), type);
                File.WriteAllText(path, old);
                AssetDatabase.ImportAsset(path, ImportAssetOptions.ForceUpdate);
                var asset = AssetDatabase.LoadAssetAtPath<ScriptableObject>(path);
                Assert.That(File.ReadAllText(path), Is.EqualTo(old), path + ": opening it wrote the file");

                SaveAgain(asset);
                string first = File.ReadAllText(path);
                Assert.That(AsVersion01(first, type), Is.EqualTo(old), path + ": a line of v0.1 changed");
                if (first != old) upgraded++;
                SaveAgain(asset);
                Assert.That(File.ReadAllText(path), Is.EqualTo(first), path + ": the second save");
            }

            Assert.That(upgraded, Is.GreaterThanOrEqualTo(6), "matrix, mixer, bank and three events have new fields");
        }

        private KlangEventSO OldEvent(string kind)
        {
            var asset = New<KlangEventSO>("Old/" + kind);
            switch (kind)
            {
                case "Sample": asset.AddNode(new KlangSampleNode { clip = Clip("a") }); break;
                case "Containers":
                    KlangBlendNode blend = asset.AddNode(new KlangBlendNode());
                    asset.AddNode(new KlangSampleNode { clip = Clip("a"), loop = true }, blend);
                    KlangRandomNode random = asset.AddNode(new KlangRandomNode(), blend);
                    asset.AddNode(new KlangModalSynthNode(), random);
                    asset.parameters.Add(new KlangRtpcCurve { parameter = "Velocity", target = KlangRtpcCurve.Target.GainDb });
                    break;
                default:
                    KlangTimelineNode timeline = asset.AddNode(new KlangTimelineNode());
                    timeline.clips.Add(new KlangTimelineNode.Clip { nodeId = asset.AddNode(new KlangSampleNode { clip = Clip("a") }, timeline).id, durationSeconds = 1f });
                    asset.rootId = timeline.id;
                    break;
            }

            asset.Invalidate();
            return asset;
        }

        /// <summary>The round trips of KlangJsonTests use assets with every new field changed. This makes sure that they do.</summary>
        [Test] public void U8_TheRoundTripsCoverEveryNewField([ValueSource(nameof(TypesWithNewFields))] Type type)
        {
            using var full = new SerializedObject(Save(Full(type), type.Name));
            using var neutral = new SerializedObject(Keep(ScriptableObject.CreateInstance(type)));
            foreach (string field in NewFields[type])
            {
                if (field.StartsWith("   ", StringComparison.Ordinal) || field == "  media") continue; // inside of a node; and a table of the media track
                Assert.That(SerializedProperty.DataEquals(full.FindProperty(field.Trim()), neutral.FindProperty(field.Trim())), Is.False, field.Trim() + " has its default");
            }
        }

        private static IEnumerable<Type> TypesWithNewFields => NewFields.Keys;

        [Test] public void U8_TheRoundTripsCoverTheNewNodes()
        {
            var sound = (KlangEventSO)Full(typeof(KlangEventSO));
            Assert.That(sound.nodes.Exists(static node => node is KlangBlendNode { linear: true }));
            Assert.That(sound.nodes.Exists(static node => node is KlangShuffleNode { noRepeat: 2, sharedByAllEmitters: false }));
        }

        [Test] public void AnHdrWindowKeepsTheDefaultsThatTheJsonLeavesOut()
        {
            var report = new KlangReport();
            KlangResult<KlangAssetSO> read = KlangJsonCodec.Import(@"{ ""klang"": 1, ""type"": ""Mixer"", ""key"": ""Loud"", ""hdr"": { ""Enabled"": true, ""WindowTopDb"": -10 } }", Root + "/Imported", report);
            Assert.That(read.IsOk, Is.True, Describe(report));
            KlangHdrSettings expected = KlangHdrSettings.Default;
            (expected.Enabled, expected.WindowTopDb) = (true, -10f);
            Assert.That(((KlangMixerSO)read.Value).hdr, Is.EqualTo(expected));
        }

        /// <summary>Unity finds the script of an asset by the file of its class, so a class in the wrong file loads as null.</summary>
        [Test] public void AnAssetOfEveryTypeFindsItsScript([ValueSource(nameof(AssetTypes))] Type type)
        {
            string path = AssetDatabase.GetAssetPath(Save(Full(type), "Subject"));
            Assert.That(File.ReadAllText(path), Does.Not.Contain("m_Script: {fileID: 0}"));
            Resources.UnloadAsset(AssetDatabase.LoadAssetAtPath<ScriptableObject>(path));
            AssetDatabase.ImportAsset(path, ImportAssetOptions.ForceUpdate);
            Assert.That(AssetDatabase.LoadAssetAtPath<ScriptableObject>(path), Is.InstanceOf(type));
            Assert.That(AssetDatabase.GetMainAssetTypeAtPath(path), Is.EqualTo(type));
        }

        [Test] public void AMixerNamesWhatIsWrongWithItsWindowAndGroups()
        {
            KlangMixerSO mixer = FullMixer();
            mixer.hdr.WindowTopDb = 3f;
            Assert.That(Check(mixer).Contains(KlangIssueCode.OutOfRange), Is.True, "a window above full scale");
            mixer = FullMixer();
            mixer.polyphonyGroups.Add(new KlangMixerSO.PolyphonyGroup { id = 3 });
            Assert.That(Check(mixer).Contains(KlangIssueCode.DuplicateEntry), Is.True, "two groups 3");
            mixer = FullMixer();
            mixer.polyphonyGroups[0].id = 0;
            Assert.That(Check(mixer).Contains(KlangIssueCode.OutOfRange), Is.True, "group 0 means none");

            KlangBankSO bank = FullBank();
            Assert.That(Describe(Check(bank)), Does.Not.Contain("polyphony group"));
            bank.mixer!.polyphonyGroups.Clear();
            Assert.That(Describe(Check(bank)), Does.Contain("polyphony group 3"), "the events count in a group without a limit");
        }

        [Test] public void AModulatorAndAParameterNameTheirMistakes()
        {
            KlangModulatorSO modulator = FullModulator();
            modulator.audioRate = true;
            Assert.That(Check(modulator).HasErrors, Is.True, "a square cannot run at audio rate");
            modulator = FullModulator();
            modulator.rateHz = 50f;
            Assert.That(Check(modulator).HasErrors, Is.True, "above 20 Hz only at audio rate");
            KlangParametersSO parameters = FullParameters();
            parameters.parameters[0].defaultValue = 9f;
            Assert.That(Check(parameters).HasErrors, Is.True, "a default outside of the range");
            parameters = FullParameters();
            parameters.parameters.Add(new KlangParameterDef { name = "Velocity" });
            Assert.That(Check(parameters).Contains(KlangIssueCode.DuplicateEntry), Is.True, "two definitions of one parameter");
        }

        [Test] public void EveryNewFieldReachesTheBakedBank()
        {
            KlangResult<KlangCompiledBank> read = KlangCompiledBank.FromBytes(Compile(FullBank()).ToBytes(), null);
            Assert.That(read.Error, Is.EqualTo(KlangError.None));
            KlangCompiledBank bank = read.Value;
            KlangCompiledEvent sound = bank.Events[0];
            Assert.That((sound.AudibilityCullDb, sound.MaxDistance, sound.LimitPerEmitter, sound.PolyphonyGroup, sound.HdrLevelDb), Is.EqualTo((-60f, 45.5f, 1, 3, 12f)));
            Assert.That(bank.Shuffles.Length, Is.EqualTo(2), "one per event");
            Assert.That((bank.Shuffles[0].NoRepeat, bank.Shuffles[0].SharedByAllEmitters), Is.EqualTo((2, 0)));
            Assert.That(sound.Routes.Count, Is.EqualTo(2));
            KlangCompiledRoute whole = default, branch = default;
            foreach (KlangCompiledRoute route in bank.Routes.Slice(sound.Routes.First, sound.Routes.Count))
                if (route.Node < 0) whole = route;
                else branch = route;
            Assert.That((whole.Target, whole.Amount, branch.Target, branch.Amount), Is.EqualTo((KlangRtpcCurve.Target.GainDb, 1.5f, KlangRtpcCurve.Target.PitchSemitones, 0.25f)));
            Assert.That(bank.Nodes[branch.Node].Kind, Is.EqualTo(KlangCompiledNodeKind.Random));

            Assert.That(bank.Modulators.Length, Is.EqualTo(1), "both events share it");
            KlangCompiledModulator wobble = bank.Modulators[whole.Modulator];
            Assert.That((wobble.Wave, wobble.RateHz, wobble.Depth, wobble.Phase, wobble.PulseWidth, wobble.FreeRun), Is.EqualTo((KlangModulatorSO.Wave.Square, 2.5f, 0.75f, 0.25f, 0.3f, (byte)1)));
            Assert.That((wobble.DelayMs, wobble.AttackMs, wobble.HoldMs, wobble.DecayMs, wobble.ReleaseMs, wobble.Sustain), Is.EqualTo((10f, 20f, 30f, 40f, 50f, 0.6f)));
            Assert.That(bank.Parameters.Length, Is.EqualTo(2));
            foreach (KlangCompiledParameter row in bank.Parameters)
                Assert.That((row.Min, row.Max, row.Default, row.SeekUpPerSecond, row.SeekDownPerSecond, row.PerInstance), Is.EqualTo(row.Id == KlangRtpcId.From("Wetness") ? (0f, 1f, 0f, 2f, 0.5f, 0) : (-1f, 6f, 0.5f, 0f, 0f, 1)));

            Assert.That(bank.Hdr.Length, Is.EqualTo(1));
            Assert.That((bank.Hdr[0].WindowTopDb, bank.Hdr[0].WindowSizeDb, bank.Hdr[0].HoldMs), Is.EqualTo((-12f, 36f, 250f)));
            Assert.That(bank.PolyphonyGroups.Length, Is.EqualTo(2));
            Assert.That((bank.PolyphonyGroups[0].Id, bank.PolyphonyGroups[1].Id, bank.PolyphonyGroups[1].MaxInstances, bank.PolyphonyGroups[1].Steal), Is.EqualTo((1, 3, 12, KlangEventSO.Steal.Farthest)));
            KlangBankInfo limits = bank._info[0];
            Assert.That((limits.FoleyMaxInstances, limits.FoleySteal, limits.FoleyCooldownSeconds, limits.FoleyCullDb, limits.FoleyMaxDistance, limits.FoleyHdrLevelDb), Is.EqualTo((24, (int)KlangEventSO.Steal.Quietest, 0.02f, -45f, 60f, 6f)));
        }
    }
}
