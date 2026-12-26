#nullable enable
using System;
using System.Collections.Generic;
using System.IO;
using System.Text.RegularExpressions;
using Klang.Authoring;
using Klang.Editor.Studio;
using Klang.Native;
using NUnit.Framework;
using UnityEditor;
using UnityEngine;
using UnityEngine.TestTools;
using Object = UnityEngine.Object;

namespace Klang.Tests
{
    /// <summary>
    /// One path from content to sound: authored assets, baked files, live edits and Klang Studio all end up in the same
    /// tables, and here all of them are heard through the native library.
    /// </summary>
    public sealed class KlangBankPlaybackTests
    {
        private const int Rate = 48000, Block = Rate / 60;
        private readonly List<Object> _assets = new List<Object>();
        private readonly List<KlangEngine> _engines = new List<KlangEngine>();
        private readonly float[] _block = new float[Block * 2];

        [SetUp]
        public void SetUp()
        {
            KlangError probe = KlangNativeBackend.Instance.Probe();
            if (probe == KlangError.NativeLibraryMissing) Assert.Ignore("audioplugin_klang is not built with klang-ffi for this Editor: run scripts/build-native.sh, then restart the Editor.");
            Assert.That(probe, Is.EqualTo(KlangError.None));
        }

        [TearDown]
        public void TearDown()
        {
            foreach (KlangEngine engine in _engines) engine.Dispose();
            _engines.Clear();
            foreach (Object asset in _assets) if (asset != null) Object.DestroyImmediate(asset);
            _assets.Clear();
        }

        // ---- content ----------------------------------------------------------------------------------------------

        private T New<T>(string key) where T : KlangAssetSO
        {
            var asset = ScriptableObject.CreateInstance<T>();
            asset.name = key;
            asset.SetKey(key);
            _assets.Add(asset);
            return asset;
        }

        private AudioClip Tone(string name, float hertz, float seconds, int rate = Rate)
        {
            var samples = new float[(int)(seconds * rate)];
            for (int i = 0; i < samples.Length; i++) samples[i] = 0.3f * Mathf.Sin(2f * Mathf.PI * hertz * i / rate) * Mathf.Min(1f, Mathf.Min(i, samples.Length - 1 - i) / (0.002f * rate));
            AudioClip clip = AudioClip.Create(name, samples.Length, 1, rate, false);
            clip.SetData(samples, 0);
            _assets.Add(clip);
            return clip;
        }

        private KlangEventSO Event(string key, params KlangNode[] nodes)
        {
            var asset = New<KlangEventSO>(key);
            asset.nodes.AddRange(nodes);
            asset.rootId = nodes[0].id;
            return asset;
        }

        private static KlangRtpcCurve Curve(string parameter, KlangRtpcCurve.Target target, float from, float to)
            => new KlangRtpcCurve { parameter = parameter, target = target, curve = AnimationCurve.EaseInOut(0f, from, 1f, to) };

        /// <summary>Every kind of node, synth, effect, snapshot, music and matrix cell once.</summary>
        private KlangBankSO Everything()
        {
            var bank = New<KlangBankSO>("Test/Everything");
            var curve = New<KlangAttenuationSO>("Test/Curve");
            curve.model = KlangAttenuationSO.Model.Curve;
            curve.maxDistance = 40f;
            curve.outerCone = 200f;
            curve.innerCone = 90f;

            KlangEventSO shots = Event("Test/Shots",
                new KlangRandomNode { id = 1, children = { 2, 3, 4 }, weights = { 1f, 2f, 1f } },
                new KlangSampleNode { id = 2, clip = Tone("a", 330f, 0.3f), gainDb = -3f },
                new KlangSampleNode { id = 3, clip = Tone("b", 440f, 0.2f, 44100), startOffsetSeconds = 0.01f, fadeOutSeconds = 0.05f },
                new KlangModalSynthNode { id = 4, striker = KlangMaterialKind.ThinTin, target = KlangMaterialKind.CeramicGlass,
                    modes = { new KlangModalSynthNode.Mode { frequencyHz = 731f, relativeGain = 1f, t60Seconds = 0.7f }, new KlangModalSynthNode.Mode { frequencyHz = 1980f, relativeGain = 0.4f, t60Seconds = 0.3f } } });
            shots.attenuation = curve;
            shots.gainDb = new KlangRange(-4f, 0f);
            shots.pitchSemitones = new KlangRange(-2f, 2f);
            shots.maxInstances = 8;
            shots.reverbSendDb = -9f;
            shots.parameters.Add(Curve("Velocity", KlangRtpcCurve.Target.GainDb, -12f, 0f));

            KlangEventSO motor = Event("Test/Motor",
                new KlangBlendNode { id = 1, parameter = "Rpm", children = { 2, 3, 4 }, positions = { 0f, 0.5f, 1f } },
                new KlangSampleNode { id = 2, clip = Tone("low", 110f, 0.5f), loop = true },
                new KlangSampleNode { id = 3, clip = Tone("high", 220f, 0.5f), loop = true },
                new KlangContinuousSynthNode { id = 4, model = KlangContinuousSynthNode.Model.Wind, turbulence = 0.7f });
            motor.parameters.Add(Curve("Rpm", KlangRtpcCurve.Target.PitchSemitones, -5f, 7f));
            motor.parameters.Add(Curve("Rpm", KlangRtpcCurve.Target.LowPassHz, 800f, 12000f));

            var phrase = new KlangTimelineNode { id = 1, children = { 2, 3 } };
            phrase.clips.Add(new KlangTimelineNode.Clip { nodeId = 3, startSeconds = 0.25f, durationSeconds = 0.3f, fadeOutSeconds = 0.1f });
            phrase.clips.Add(new KlangTimelineNode.Clip { nodeId = 2, startSeconds = 0f, durationSeconds = 0.4f, fadeInSeconds = 0.02f });
            KlangEventSO scene = Event("Test/Scene", phrase,
                new KlangSwitchNode { id = 2, group = "Surface", values = { "Wood", "Steel" }, children = { 4, 5 } },
                new KlangSequenceNode { id = 3, children = { 4, 5 } },
                new KlangModalSynthNode { id = 4, target = KlangMaterialKind.HollowPlank },
                new KlangContinuousSynthNode { id = 5, model = KlangContinuousSynthNode.Model.Friction, body = KlangMaterialKind.HeavySteel });
            bank.events.AddRange(new[] { shots, motor, scene });

            var matrix = New<KlangMaterialMatrixSO>("Test/Matrix");
            KlangMaterialMatrixSO.Cell cell = matrix.GetOrAddCell(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot);
            cell.transients.Add(Tone("tick", 2000f, 0.02f));
            cell.modes.Add(new KlangModalSynthNode.Mode { frequencyHz = 512f, relativeGain = 1f, t60Seconds = 0.9f });
            cell.layerGainDb = new Vector3(-3f, 0f, -6f);
            bank.materials = matrix;

            var mixer = New<KlangMixerSO>("Test/Mixer");
            foreach (KlangBusKind id in new[] { KlangBusKind.Master, KlangBusKind.Music, KlangBusKind.Sfx, KlangBusKind.Foley, KlangBusKind.Voice, KlangBusKind.ReverbSend })
                mixer.buses.Add(new KlangMixerSO.Bus { name = id.ToString(), id = id, gainDb = id == KlangBusKind.Foley ? -2f : 0f, reverbSendDb = id == KlangBusKind.Sfx ? -14f : -80f });
            mixer.buses[2].rack.Add(new KlangEqDsp { bands = { new KlangEqDsp.Band { shape = KlangEqDsp.Shape.Peak, frequencyHz = 900f, gainDb = 4f, q = 1f } } });
            mixer.buses[2].rack.Add(new KlangCompressorDsp());
            mixer.buses[5].rack.Add(new KlangReverbDsp { decaySeconds = 1.4f });
            mixer.ducking.Add(new KlangMixerSO.DuckRule { trigger = KlangBusKind.Sfx, target = KlangBusKind.Music, depthDb = -6f });
            bank.mixer = mixer;

            var muffled = New<KlangSnapshotSO>("Test/Muffled");
            muffled.overrides.Add(new KlangSnapshotSO.BusOverride { bus = KlangBusKind.Sfx, gainDb = -6f, lowPassHz = 900f, reverbSendDb = -20f });
            bank.snapshots.Add(muffled);
            bank.music.Add(Theme());
            return bank;
        }

        /// <summary>Two stems, 120 BPM: a bar lasts 2 s.</summary>
        private KlangMusicTrackSO Theme()
        {
            var track = New<KlangMusicTrackSO>("Test/Theme");
            track.bpm = 120f;
            track.stems.Add(new KlangMusicTrackSO.Stem { name = "Bass" });
            track.stems.Add(new KlangMusicTrackSO.Stem { name = "Lead", gainDb = -6f });
            track.segments.Add(new KlangMusicTrackSO.Segment { name = "Calm", bars = 1, loop = true, clips = { Tone("bass", 65f, 2f), Tone("lead", 523f, 2f) } });
            track.segments.Add(new KlangMusicTrackSO.Segment { name = "Fight", bars = 1, loop = true, clips = { Tone("bass2", 82f, 2f), Tone("lead2", 659f, 2f) } });
            track.transitions.Add(new KlangMusicTrackSO.Transition { from = "Calm", to = "Fight", at = KlangQuantize.NextBeat, fadeSeconds = 0.1f });
            return track;
        }

        // ---- playing ----------------------------------------------------------------------------------------------

        private static KlangEngineConfig Offline()
        {
            KlangEngineConfig config = KlangEngineConfig.Default;
            config.output = KlangOutputMode.Offline;
            config.backend = KlangBackendMode.Native;
            config.sampleRate = Rate;
            config.randomSeed = 7;
            return config;
        }

        private KlangEngine Keep(KlangResult<KlangEngine> created)
        {
            Assert.That(created.Error, Is.EqualTo(KlangError.None));
            Assert.That(created.Value.IsNative);
            _engines.Add(created.Value);
            return created.Value;
        }

        private float Run(KlangEngine engine, float seconds, List<float>? into = null)
        {
            double sum = 0.0;
            int blocks = Mathf.Max(1, Mathf.RoundToInt(seconds * Rate / Block));
            for (int i = 0; i < blocks; i++)
            {
                Assert.That(engine.RenderOffline(_block, 2).IsOk);
                foreach (float sample in _block) sum += sample * (double)sample;
                into?.AddRange(_block);
                engine.Update();
            }

            return (float)Math.Sqrt(sum / (blocks * (double)_block.Length));
        }

        private List<float> Session(KlangEngine engine)
        {
            var pcm = new List<float>();
            KlangId shots = KlangId.From("Test/Shots"), motor = KlangId.From("Test/Motor"), scene = KlangId.From("Test/Scene");
            Assert.That(engine.PlayTrack(KlangId.From("Test/Theme")).IsOk);
            KlangHandle loop = engine.Play(new KlangPlayRequest(motor).At(new Vector3(2f, 0f, 3f))).Value;
            Assert.That(loop.IsAssigned);
            for (int i = 0; i < 8; i++)
            {
                KlangHandle shot = engine.Play(new KlangPlayRequest(shots).At(new Vector3(i - 4f, 0f, 2f))).Value;
                Assert.That(shot.IsAssigned);
                engine.SetRtpc(shot, KlangRtpcId.Velocity, i / 7f);
                engine.SetRtpc(loop, KlangRtpcId.From("Rpm"), i / 7f);
                if (i == 2) Assert.That(engine.Play(new KlangPlayRequest(scene)).IsOk);
                if (i == 3) Assert.That(engine.Strike(new KlangImpact(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot, Vector3.forward, 3f, 0.4f)).IsOk);
                if (i == 4) Assert.That(engine.Strike(new KlangImpact(KlangMaterialKind.CeramicGlass, KlangMaterialKind.StoneConcrete, Vector3.forward, 4f, 0.2f, KlangSurfaceModifier.Wet)).IsOk);
                if (i == 5) Assert.That(engine.SetSnapshot(KlangId.From("Test/Muffled"), 1f, 0.2f).IsOk);
                if (i == 6) Assert.That(engine.TransitionTo(KlangId.From("Fight")).IsOk);
                Run(engine, 0.25f, pcm);
            }

            return pcm;
        }

        [Test]
        public void AuthoredAndBakedBanksRenderTheSameSamples()
        {
            KlangBankSO bank = Everything();
            var report = new KlangReport();
            bank.Validate(report);
            byte[] bytes = KlangBankCompiler.Compile(bank, report).Value.ToBytes();
            Assert.That(report.HasErrors, Is.False, string.Join("\n", report.Issues));
            string path = Path.Combine(Path.GetTempPath(), "klang-test-" + Guid.NewGuid().ToString("N") + KlangBankFiles.Extension);
            KlangResult<KlangCompiledBank> baked;
            try
            {
                File.WriteAllBytes(path, bytes);
                baked = KlangBankFiles.Read(path, bank);
                var other = New<KlangBankSO>("Test/Other");
                Assert.That(KlangBankFiles.Read(path, other).Error, Is.EqualTo(KlangError.CorruptAsset), "the file of another bank");
            }
            finally { File.Delete(path); }

            Assert.That(baked.Error, Is.EqualTo(KlangError.None));
            Assert.That(KlangBankFiles.Read(path, bank).Error, Is.EqualTo(KlangError.AssetNotBaked), "no file");
            KlangEngine first = Keep(KlangEngine.Create(Offline(), bank)), second = Keep(KlangEngine.Create(Offline(), baked.Value));
            Assert.That((first.BankId, second.BankId), Is.EqualTo((bank.Id, bank.Id)));
            List<float> authored = Session(first), played = Session(second);

            float peak = 0f;
            double sum = 0.0;
            for (int i = 0; i < authored.Count; i++)
            {
                if (authored[i] != played[i]) Assert.Fail("sample " + i + ": " + authored[i] + " and " + played[i]);
                Assert.That(float.IsFinite(authored[i]));
                peak = Mathf.Max(peak, Mathf.Abs(authored[i]));
                sum += authored[i] * (double)authored[i];
            }

            double rms = Math.Sqrt(sum / authored.Count);
            TestContext.WriteLine("identical samples: " + authored.Count + ", RMS " + (20.0 * Math.Log10(rms)).ToString("F1") + " dBFS, peak " + (20.0 * Math.Log10(peak)).ToString("F2") + " dBFS");
            Assert.That(rms, Is.GreaterThan(0.01), "the session must be audible");
            Assert.That(peak, Is.LessThanOrEqualTo(KlangUnits.Gain(-0.3f) + 1e-4f));

            // A running engine changes from one to the other as well.
            Assert.That(first.LoadBank(baked.Value).IsOk);
            Assert.That((first.Bank, first.HasEvent(KlangId.From("Test/Shots"))), Is.EqualTo(((KlangBankSO?)null, true)));
            Assert.That(first.Play(new KlangPlayRequest(KlangId.From("Test/Motor"))).IsOk);
            Assert.That(Run(first, 0.3f), Is.GreaterThan(0.01f));
        }

        // ---- live edits -------------------------------------------------------------------------------------------

        [Test]
        public void EditingAPlayingTrackKeepsTheBeatAndLeaksNothing()
        {
            KlangMusicTrackSO track = Theme();
            KlangEngine engine = Keep(KlangEngine.Create(Offline()));
            Assert.That(engine.LoadAsset(track).IsOk);
            KlangHandle music = engine.PlayTrack(track.Id).Value;
            float level = Run(engine, 2.6f);
            Assert.That(level, Is.GreaterThan(0.05f));
            for (int edit = 0; edit < 70; edit++) // two segments each time, and the engine has room for 64 tracks
            {
                track.stems[1] = new KlangMusicTrackSO.Stem { name = "Lead", gainDb = -6f - edit * 0.1f };
                Assert.That(engine.LoadAsset(track).IsOk, "edit " + edit);
                Run(engine, 0.02f);
            }

            Assert.That(engine.IsPlaying(music), "the handle stays good");
            Assert.That(engine.TryReadPosition(out KlangMusicPosition position));
            // 2.6 s + 70 x 1/60 s = 3.77 s: 1.77 s x 2 beats/s = 3.5 beats into the second pass of the one-bar loop. A track
            // that is entered in the middle counts its bars from the start of the clip.
            Assert.That((position.Segment, position.Bar, position.Beat), Is.EqualTo((KlangId.From("Calm"), 0, 3)));
            Assert.That(position.BeatPhase, Is.EqualTo(0.53f).Within(0.05f));
            Assert.That(Run(engine, 0.5f), Is.GreaterThan(level * 0.5f), "and the sound goes on");

            track.segments.RemoveAt(0);
            track.transitions.Clear();
            Assert.That(engine.LoadAsset(track).IsOk);
            Assert.That(engine.IsPlaying(music), Is.False, "the segment that played is gone");
        }

        [Test]
        public void EditingTheMixerSnapshotsAndMatrixIsHeardAtOnce()
        {
            KlangBankSO bank = Everything();
            KlangEngine engine = Keep(KlangEngine.Create(Offline(), bank));
            KlangHandle motor = engine.Play(new KlangPlayRequest(KlangId.From("Test/Motor"))).Value;
            float loud = Run(engine, 0.5f);

            KlangMixerSO.Bus sfx = bank.mixer!.buses[2];
            sfx.gainDb = -80f;
            sfx.reverbSendDb = -80f;
            Assert.That(engine.LoadAsset(bank.mixer).IsOk);
            Run(engine, 3f); // the reverb rings out
            Assert.That(Run(engine, 0.3f), Is.LessThan(loud * 0.01f), "the bus went down");
            sfx.gainDb = 0f;
            sfx.rack.RemoveAt(0);
            // Now music ducks effects instead of the other way round: legal at the end, a loop on the way.
            (bank.mixer.ducking[0].trigger, bank.mixer.ducking[0].target) = (KlangBusKind.Music, KlangBusKind.Sfx);
            Assert.That(engine.LoadAsset(bank.mixer).IsOk);
            Run(engine, 0.3f);
            float open = Run(engine, 0.3f);
            Assert.That(open, Is.GreaterThan(loud * 0.3f), "and came back");

            Assert.That(engine.SetSnapshot(KlangId.From("Test/Muffled"), 1f, 0f).IsOk);
            Run(engine, 0.2f);
            float muffled = Run(engine, 0.3f);
            Assert.That(muffled, Is.LessThan(open * 0.8f));
            KlangSnapshotSO snapshot = bank.snapshots[0];
            snapshot.overrides[0] = new KlangSnapshotSO.BusOverride { bus = KlangBusKind.Sfx, gainDb = -40f, lowPassHz = 900f, reverbSendDb = -80f };
            Assert.That(engine.LoadAsset(snapshot).IsOk);
            Run(engine, 0.3f);
            Assert.That(Run(engine, 0.3f), Is.LessThan(muffled * 0.1f), "an applied snapshot follows its asset");
            Assert.That(engine.SetSnapshot(snapshot.Id, 0f, 0f).IsOk);
            Assert.That(engine.Stop(motor).IsOk);
            Run(engine, 3f);

            var knock = new KlangImpact(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot, Vector3.zero, 3f, 0.4f);
            Assert.That(engine.Strike(knock).IsOk);
            float before = Run(engine, 0.3f);
            Run(engine, 2f);
            bank.materials!.cells[0].layerGainDb = new Vector3(-80f, -80f, -80f);
            Assert.That(engine.LoadAsset(bank.materials).IsOk);
            Assert.That(engine.Strike(knock).IsOk);
            Assert.That(Run(engine, 0.3f), Is.LessThan(before * 0.05f), "the edited cell");
            LogAssert.NoUnexpectedReceived();
        }

        [Test]
        public void EditingABodyAThousandTimesReusesItsPlace()
        {
            var node = new KlangModalSynthNode { id = 1, modes = { new KlangModalSynthNode.Mode { frequencyHz = 400f, relativeGain = 1f, t60Seconds = 0.5f } } };
            KlangEventSO bell = Event("Test/Bell", node);
            KlangEngine engine = Keep(KlangEngine.Create(Offline()));
            for (int edit = 0; edit < 1000; edit++) // the engine has room for 512 bodies
            {
                node.modes[0] = new KlangModalSynthNode.Mode { frequencyHz = 400f + edit, relativeGain = 1f, t60Seconds = 0.5f };
                Assert.That(engine.LoadEvent(bell).IsOk);
                if (edit % 100 == 0) Assert.That(engine.Play(new KlangPlayRequest(bell.Id)).IsOk);
                Run(engine, 0.01f);
            }

            LogAssert.NoUnexpectedReceived();
        }

        [Test]
        public void ABrokenEditIsRefusedAndTheOldSoundStays()
        {
            KlangEventSO tone = Event("Test/Tone", new KlangSampleNode { id = 1, clip = Tone("t", 440f, 0.5f), loop = true });
            KlangEngine engine = Keep(KlangEngine.Create(Offline()));
            Assert.That(engine.LoadAsset(tone).IsOk);
            KlangHandle handle = engine.Play(new KlangPlayRequest(tone.Id)).Value;
            tone.rootId = 9;
            LogAssert.Expect(LogType.Warning, new Regex("MissingRoot.*Test/Tone"));
            Assert.That(engine.LoadAsset(tone).Error, Is.EqualTo(KlangError.AssetNotBaked));
            Assert.That(engine.IsPlaying(handle));
            Assert.That(engine.Play(new KlangPlayRequest(tone.Id)).IsOk);
            Assert.That(engine.LoadAsset(New<KlangAttenuationSO>("Test/Alone")).Error, Is.EqualTo(KlangError.InvalidArgument), "it only plays as part of an event");
            tone.SetKey("");
            Assert.That(engine.LoadAsset(tone).Error, Is.EqualTo(KlangError.InvalidId));
        }

        // ---- limits of an instance --------------------------------------------------------------------------------

        /// <summary>A chain of containers with a sound at the end; <paramref name="levels"/> nodes from top to bottom.</summary>
        private KlangEventSO Chain(int levels, bool twoWays)
        {
            var nodes = new List<KlangNode>();
            for (int i = 1; i < levels; i++)
            {
                var node = new KlangSequenceNode { id = i, children = { i + 1 } };
                // A short cut that is walked first: the longest way still counts.
                if (twoWays && i == 1) node.children.Insert(0, levels - 1);
                nodes.Add(node);
            }

            nodes.Add(new KlangSampleNode { id = levels, clip = Tone("end", 440f, 0.2f) });
            return Event("Test/Chain" + levels + twoWays, nodes.ToArray());
        }

        [Test]
        public void AGraphDeeperThanAVoiceCanFollowIsRefused([Values] bool twoWays)
        {
            KlangEngine engine = Keep(KlangEngine.Create(Offline()));
            KlangEventSO deepest = Chain(KlangVoicePath.MaxDepth, twoWays), deeper = Chain(KlangVoicePath.MaxDepth + 1, twoWays), absurd = Chain(300, twoWays);
            Assert.That(engine.LoadEvent(deepest).IsOk);
            for (int i = 0; i < 4; i++) Assert.That(engine.Play(new KlangPlayRequest(deepest.Id)).IsOk);
            Assert.That(Run(engine, 0.1f), Is.GreaterThan(0.01f));
            foreach (KlangEventSO asset in new[] { deeper, absurd })
            {
                LogAssert.Expect(LogType.Warning, new Regex("CapacityExceeded.*" + asset.Key));
                Assert.That(engine.LoadEvent(asset).Error, Is.EqualTo(KlangError.AssetNotBaked));
                Assert.That(engine.Play(new KlangPlayRequest(asset.Id)).Error, Is.EqualTo(KlangError.AssetNotBaked));
            }
        }

        [Test]
        public void MoreInputsThanAnInstanceHoldsAreReported()
        {
            KlangEventSO tone = Event("Test/Inputs", new KlangSampleNode { id = 1, clip = Tone("t", 440f, 0.1f) });
            for (int i = 0; i < 16; i++) tone.parameters.Add(Curve("P" + i, KlangRtpcCurve.Target.GainDb, 0f, 0f));
            Assert.That(Issues(tone).Contains(KlangIssueCode.CapacityExceeded), Is.False, "16 fit");
            tone.parameters.Add(Curve("P16", KlangRtpcCurve.Target.GainDb, 0f, 0f));
            Assert.That(Issues(tone).Contains(KlangIssueCode.CapacityExceeded));
            tone.parameters.RemoveRange(13, 4);
            tone.nodes[0] = new KlangModalSynthNode { id = 1 };
            Assert.That(Issues(tone).Contains(KlangIssueCode.CapacityExceeded), "13 and the four inputs of a synth");

            KlangEventSO groups = Event("Test/Groups", new KlangSequenceNode { id = 1 }, new KlangSampleNode { id = 2, clip = Tone("g", 440f, 0.1f) });
            for (int i = 0; i < 4; i++) Add(i);
            Assert.That(Issues(groups).Contains(KlangIssueCode.CapacityExceeded), Is.False, "4 fit");
            Add(4);
            Assert.That(Issues(groups).Contains(KlangIssueCode.CapacityExceeded));

            void Add(int i)
            {
                groups.nodes.Add(new KlangSwitchNode { id = 10 + i, group = "G" + i, values = { "On" }, children = { 2 } });
                groups.nodes[0].children.Add(10 + i);
            }

            static KlangReport Issues(KlangAssetSO asset)
            {
                var report = new KlangReport();
                asset.Validate(report);
                return report;
            }
        }

        // ---- Klang Studio -----------------------------------------------------------------------------------------

        [Test]
        public void StudioAuditionsEditsThroughTheNativeEngine()
        {
            Assert.That(KlangStudioBridge.CreatePreviewEngine, Is.Not.Null, "connected when the Editor starts");
            Assert.That(KlangStudioBridge.LoadAsset, Is.Not.Null);
            KlangBankSO bank = Everything();
            KlangEngine engine = Keep(KlangEngine.Create(Offline())); // with an empty bank: everything comes from Studio
            using var session = new StudioSession(static () => 0.0, silent: true, engine: engine);
            Assert.That(session.UsesPreview, Is.False);
            var none = new Dictionary<string, float>();

            KlangEventSO shots = bank.events[0];
            Assert.That(session.PlayEvent(shots, none, seed: 3).Error, Is.EqualTo(KlangError.None));
            Assert.That(Run(engine, 0.2f), Is.GreaterThan(0.005f), "the event");
            session.StopAll();
            Run(engine, 1.5f);
            shots.gainDb = new KlangRange(-80f, -80f);
            shots.reverbSendDb = -80f;
            EditorUtility.SetDirty(shots);
            Assert.That(session.PlayEvent(shots, none, seed: 3).IsOk);
            Assert.That(Run(engine, 0.2f), Is.LessThan(0.001f), "the edit is heard without saving");

            KlangEventSO motor = bank.events[1];
            Assert.That(session.PlayEvent(motor, none, layerId: 2).IsOk, "one layer alone");
            Run(engine, 0.1f);
            engine.TryReadStats(out KlangEngineStats stats);
            Assert.That(stats.RealVoices + stats.VirtualVoices, Is.EqualTo(1));
            Assert.That(engine.HasEvent(motor.Id), Is.False, "the event itself was not touched");
            session.StopAll();

            Assert.That(session.Strike(bank.materials, new KlangImpact(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot, Vector3.zero, 3f, 0.4f)).IsOk);
            Assert.That(Run(engine, 0.2f), Is.GreaterThan(0.005f), "the matrix");
            Assert.That(session.SetSnapshot(bank.snapshots[0], 1f, 0f).IsOk);
            Assert.That(session.SetSnapshot(bank.snapshots[0], 0f, 0f).IsOk);
            Assert.That(session.PlayTrack(bank.music[0]).IsOk);
            float music = Run(engine, 1f);
            Assert.That(music, Is.GreaterThan(0.05f), "the music");

            // A running engine keeps its mixer until the open one is edited.
            session.SetMixer(bank.mixer);
            bank.mixer!.buses[1].gainDb = -80f;
            session.Pump();
            Run(engine, 0.2f);
            Assert.That(Run(engine, 0.5f), Is.GreaterThan(music * 0.5f));
            EditorUtility.SetDirty(bank.mixer);
            session.Pump();
            Run(engine, 0.2f);
            Assert.That(Run(engine, 0.5f), Is.LessThan(music * 0.01f), "the edited mixer");
        }

        [Test]
        public void StudioGetsARealPreviewEngine()
        {
            if (KlangEngineRegistry.Realtime != null) Assert.Ignore("an engine of the Editor is in use");
            if (Application.isBatchMode) Assert.That(KlangStudioBridge.CreatePreviewEngine!(), Is.Null, "a batch run must not take the audio device by itself");
            var engine = (KlangEngine?)StudioEngineConnector.CreatePreview();
            Assert.That(engine, Is.Not.Null);
            _engines.Add(engine!);
            Assert.That((engine!.IsNative, engine.IsPreview, engine.State), Is.EqualTo((true, true, KlangEngineState.Running)));
            Assert.That(StudioEngineConnector.CreatePreview(), Is.SameAs(engine), "all Editor tools share it");
        }
    }
}
