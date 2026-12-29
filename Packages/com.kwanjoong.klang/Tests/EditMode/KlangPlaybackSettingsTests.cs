#nullable enable
using System;
using System.Collections.Generic;
using System.Reflection;
using Klang.Authoring;
using Klang.Native;
using NUnit.Framework;
using UnityEngine;

namespace Klang.Tests
{
    // Exercise the managed graph and native output without an AudioSource, asset import or device.
    public sealed unsafe class KlangPlaybackSettingsTests
    {
        private const BindingFlags Private = BindingFlags.NonPublic | BindingFlags.Instance;
        private static T Field<T>(KlangEngine engine, string name) =>
            (T)typeof(KlangEngine).GetField(name, Private)!.GetValue(engine);

        private static KlangEngine Start(KlangCompiledBank? bank = null)
        {
            var config = KlangEngineConfig.Default;
            config.backend = KlangBackendMode.Native;
            config.output = KlangOutputMode.Offline;
            config.sampleRate = 48000;
            config.randomSeed = 1979;
            var result = KlangEngine.Create(config, bank ?? KlangBankCompiler.Procedural());
            Assert.That(result.Error, Is.EqualTo(KlangError.None));
            return result.Value;
        }

        private static KlangEventData Tone(KlangEngine engine, bool loop)
        {
            var pcm = new float[48000];
            for (int i = 0; i < pcm.Length; i++) pcm[i] = 0.06f * MathF.Sin(2f * MathF.PI * 400 * i / 48000);
            var desc = new NativeClipDesc
            {
                struct_size = (uint)sizeof(NativeClipDesc), format = KlangAbi.KLANG_FORMAT_F32,
                channels = 1, sample_rate = 48000, frame_count = (ulong)pcm.Length,
            };
            ulong id;
            fixed (float* p = pcm)
                Assert.That(engine.Api.ClipCreate(engine.NativeHandle, &desc, p, out id), Is.Zero);
            var clip = new KlangClipStore.Entry { Id = id, Frames = pcm.Length, Rate = 48000, Seconds = 1 };
            Field<KlangClipStore>(engine, "_clips").Entries[0] = clip;
            var data = new KlangEventData
            {
                Id = KlangId.From("Settings/Signal"), Root = 0, Bus = KlangBusKind.Music, Priority = 128,
                ReverbSendDb = -80f, MaxInstances = 8, Virtualize = true,
                Nodes = new[] { new KlangNodeData { Kind = KlangNodeKind.Sample, Loop = loop } },
            };
            Field<Dictionary<ulong, KlangEventData>>(engine, "_events").Add(data.Id.Value, data);
            return data;
        }

        private static float Render(KlangEngine engine, int frames)
        {
            var samples = new float[frames * 2];
            engine.Update();
            Assert.That(engine.RenderOffline(samples, 2).IsOk, Is.True);
            engine.Update();
            double power = 0;
            for (int i = samples.Length / 2; i < samples.Length; i++) power += samples[i] * samples[i];
            return (float)Math.Sqrt(power / frames);
        }

        [Test]
        public void SingleSampleFadesBeforeItsNaturalEnd()
        {
            using var engine = Start();
            var data = Tone(engine, false);
            data.Nodes[0].FadeOut = .4f;
            Assert.That(engine.Play(new KlangPlayRequest(data.Id)).IsOk, Is.True);
            float steady = Render(engine, 24000);
            Render(engine, 19200);
            float tail = Render(engine, 4200);
            Assert.That(steady, Is.GreaterThan(.001f));
            Assert.That(tail, Is.LessThan(steady * .35f));
        }

        [Test]
        public void DefaultStopHonoursLongestEnvelopeButExplicitStopWins()
        {
            using var engine = Start();
            var data = Tone(engine, true);
            data.Modulators = new[] {
                new KlangCompiledModulator { Kind = KlangModulatorSO.Kind.Envelope, ReleaseMs = 600f },
                new KlangCompiledModulator { Kind = KlangModulatorSO.Kind.Envelope, ReleaseMs = 100f }
            };
            IKlangEngine player = engine;
            var first = player.Play(new KlangPlayRequest(data.Id)).Value;
            float steady = Render(engine, 4800);
            Assert.That(player.Stop(first).IsOk, Is.True);
            float middle = Render(engine, 12000);
            Assert.That(middle, Is.GreaterThan(steady * .25f));
            Assert.That(Render(engine, 48000), Is.LessThan(.0001f));
            var second = player.Play(new KlangPlayRequest(data.Id)).Value;
            Render(engine, 4800);
            Assert.That(player.Stop(second, .005f).IsOk, Is.True);
            Assert.That(Render(engine, 4800), Is.LessThan(.0001f));
        }

        private static readonly KlangId Low = KlangId.From("Settings/Low"), High = KlangId.From("Settings/High");

        private static KlangCompiledBank TwoSnapshots()
        {
            var bank = KlangBankCompiler.Procedural();
            bank._snapshots = new[] {
                new KlangCompiledSnapshot { Id = Low, Priority = 10, FadeInSeconds = .12f, FadeOutSeconds = .76f, Overrides = new KlangSlice(0,1) },
                new KlangCompiledSnapshot { Id = High, Priority = 90, FadeInSeconds = .15f, FadeOutSeconds = .25f, Overrides = new KlangSlice(1,1) }
            };
            bank._overrides = new[] {
                new KlangCompiledBusOverride { Bus = 1, GainDb = -20, ReverbSendDb = -80, LowPassHz = 22000 },
                new KlangCompiledBusOverride { Bus = 1, GainDb = 0, ReverbSendDb = -80, LowPassHz = 22000 }
            };
            return bank;
        }

        [Test]
        public void SnapshotUsesEachAuthoredEdgeAndExplicitOverrides()
        {
            using var engine = Start(TwoSnapshots());
            IKlangMixer mixer = engine;
            var rows = Field<KlangMixerData>(engine, "_mixer").Snapshots;
            mixer.SetSnapshot(Low, 1);
            Assert.That(rows[0].FadeMs, Is.EqualTo(120).Within(.001));
            mixer.SetSnapshot(Low, .2f);
            Assert.That(rows[0].FadeMs, Is.EqualTo(760).Within(.001));
            mixer.SetSnapshot(Low, 1, .031f);
            Assert.That(rows[0].FadeMs, Is.EqualTo(31).Within(.001));
            mixer.SetSnapshot(High, 1);
            Assert.That(rows[0].Applied, Is.Zero);
            Assert.That(rows[1].Applied, Is.EqualTo(1));
            mixer.SetSnapshot(High, .25f);
            Assert.That(rows[0].Applied, Is.EqualTo(.75f));
        }

        [Test]
        public void MusicAtZeroSurvivesSnapshotAndMuteRoundTrip()
        {
            using var engine = Start(TwoSnapshots());
            var data = Tone(engine, true);
            Assert.That(engine.Play(new KlangPlayRequest(data.Id)).IsOk, Is.True);
            Assert.That(Render(engine, 4800), Is.GreaterThan(.001f));
            engine.SetBusGain(KlangBusKind.Music, -80, 0);
            engine.SetSnapshot(High, 1, 0);
            engine.SetBusMute(KlangBusKind.Music, true);
            engine.SetBusMute(KlangBusKind.Music, false);
            Assert.That(Render(engine, 14400), Is.LessThan(.000001f));
            engine.SetBusGain(KlangBusKind.Music, 0, 0);
            Assert.That(Render(engine, 14400), Is.GreaterThan(.001f));
        }

        [Test]
        public void StationarySourceMayTurnAway()
        {
            using var engine = Start();
            var data = Tone(engine, true);
            data.Spatial = KlangSpatialMode.StereoPan;
            NativeSpatialParams spatial;
            engine.Api.SpatialDefault(&spatial);
            spatial.mode = (uint)data.Spatial;
            spatial.cone_inner_deg = 45;
            spatial.cone_outer_deg = 90;
            spatial.cone_outer_gain = .01f;
            data.SpatialTemplate = spatial;
            var facing = typeof(KlangPlayRequest).GetMethod("Facing");
            Assert.That(facing, Is.Not.Null);
            Vector3 p = Vector3.forward * 2;
            var request = (KlangPlayRequest)facing!.Invoke(new KlangPlayRequest(data.Id).At(p), new object[]{ Vector3.back });
            var handle = engine.Play(request).Value;
            float before = Render(engine, 12000);
            var turn = typeof(KlangEngine).GetMethod("SetMotion", new[] { typeof(KlangHandle),typeof(Vector3),typeof(Vector3),typeof(Vector3) });
            Assert.That(turn, Is.Not.Null);
            turn!.Invoke(engine, new object[]{handle,p,Vector3.zero,Vector3.forward});
            float after = Render(engine, 12000);
            Assert.That(before, Is.GreaterThan(.001f));
            Assert.That(after, Is.LessThan(before * .2f));
        }

        [Test]
        public void MusicKeepsItsHandleAndTempoAcrossOutputRateChanges()
        {
            using var engine = Start();
            Tone(engine, true);
            var clips = Field<KlangClipStore>(engine, "_clips");
            var desc = new NativeMusicTrackDesc {
                struct_size = (uint)sizeof(NativeMusicTrackDesc), bus = 1, bpm = 120,
                beats_per_bar = 2, beat_unit = 4, subdivisions = 1, stem_count = 1, loop_end_frame = 48000
            };
            desc.stems[0] = clips.Entries[0].Id;
            desc.stem_gain[0] = 1f;
            Assert.That(engine.Api.TrackCreate(engine.NativeHandle, &desc, null, out ulong track), Is.Zero);
            var id = KlangId.From("Settings/Clock");
            var bank = KlangBankCompiler.Procedural();
            bank._tracks = new[] { new KlangCompiledTrack { Id = id, Bpm = 120f, BeatUnit = 4,
                BeatsPerBar = 2, Segments = new KlangSlice(0, 1), Stems = new KlangSlice(0, 1) } };
            bank._segments = new[] { new KlangCompiledSegment { Id = id, Loop = 1, Bars = 1 } };
            bank._stems = new[] { new KlangCompiledStem { Id = id, Gain = 1 } };
            var music = new KlangMusicData(bank, 0, clips, Field<KlangParameterTable>(engine, "_parameters"));
            music.Segments[0].Track = track;
            music.Segments[0].NativeStems[0] = 0;
            Field<Dictionary<ulong, KlangMusicData>>(engine, "_tracks").Add(id.Value, music);
            var handle = engine.PlayTrack(id).Value;
            Assert.That(Render(engine, 9600), Is.GreaterThan(.005f));
            var change = typeof(KlangEngine).GetMethod("RebindDevice", Private);
            Assert.That(change, Is.Not.Null);
            ulong start = engine.Clock;
            foreach (int rate in new[] {44100, 96000, 48000})
            {
                change!.Invoke(engine, new object[] {rate});
                Assert.That(Render(engine, rate / 2), Is.GreaterThan(.005f));
                Assert.That(engine.IsPlaying(handle), Is.True);
                Assert.That(engine.TryReadPosition(out var position), Is.True);
                Assert.That(position.Bpm, Is.EqualTo(120f));
                start += 24000;
                Assert.That((long)engine.Clock - (long)start, Is.InRange(-64L, 64L));
            }
        }

        private delegate int Draw(ref KlangInstance instance, KlangEventData data, in KlangNodeData node);

        [Test]
        public void WeightedRandomHonoursZerosAndRepeatHistory()
        {
            var choose = (Draw)typeof(KlangEngine).GetMethod("PickRandom", BindingFlags.NonPublic | BindingFlags.Static)!.CreateDelegate(typeof(Draw));
            var instance = new KlangInstance { Rng = 1979 };
            var data = new KlangEventData {
                Children = new[] { new KlangChildData { Weight=3 }, new KlangChildData { Weight=1 }, new KlangChildData { Weight=0 } },
                History = new[] { -1,-1 }
            };
            var node = new KlangNodeData { ChildCount=3 };
            int strong = 0, repeats = 0, last = -1;
            for (int i=0; i<20000; i++)
            {
                int picked = choose(ref instance,data,node);
                if (picked==0) strong++;
                if (picked==last) repeats++;
                last = picked;
            }
            Assert.That(strong, Is.InRange(14600,15400));
            Assert.That(repeats, Is.GreaterThan(1000));
            node.AvoidRepeats = 2;
            last = -1;
            for (int i=0; i<30; i++)
            {
                int picked = choose(ref instance,data,node);
                Assert.That(picked, Is.LessThan(2), "A zero-weight child is never a candidate");
                Assert.That(picked, Is.Not.EqualTo(last));
                last = picked;
            }
        }
    }
}
