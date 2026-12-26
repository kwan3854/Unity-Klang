#nullable enable
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Threading;
using Klang.Authoring;
using Klang.Editor.Studio;
using Klang.LiveLink;
using NUnit.Framework;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;
using Is = NUnit.Framework.Is;

namespace Klang.Tests
{
    /// <summary>
    /// Pictures of what version 0.2 adds, for a visual review. The connected ones show a real game: the native engine plays
    /// the sample project at the speed of the clock, and everything in the picture came through the socket.
    /// </summary>
    public sealed class KlangV02StudioCaptureTests
    {
        private const int Rate = 48000, Block = Rate / 60;

        private static string Folder => Environment.GetEnvironmentVariable("KLANG_STUDIO_CAPTURE_DIR") ?? "Logs/Klang/StudioCapture";

        [SetUp] public void SetUp() { Directory.CreateDirectory(Folder); StudioStateStore.Persist = false; }
        [TearDown] public void TearDown() => StudioStateStore.Persist = true;

        private static void Save(StudioHost host, string name, bool dark)
        {
            string path = Folder + "/" + name + (dark ? "_dark" : "_light") + ".png";
            host.Camera.Save(path);
            Assert.That(new FileInfo(path).Length, Is.GreaterThan(10000));
        }

        [Test, Explicit("Writes pictures for a visual review")]
        public void CaptureEditors([Values] bool dark)
        {
            using var sample = new StudioSample();
            var tremolo = Asset<KlangModulatorSO>("Modulators/Slow Sway", m => { m.rateHz = 0.8f; m.wave = KlangModulatorSO.Wave.SmoothRandom; });
            var swell = Asset<KlangModulatorSO>("Modulators/Swell", m => { m.kind = KlangModulatorSO.Kind.Envelope; m.attackMs = 120f; m.decayMs = 350f; m.sustain = 0.4f; m.releaseMs = 600f; });
            using (var host = new StudioHost(1, sample: sample, dark: dark, height: 1780, scale: 1.25f))
            {
                var tab = host.Tab<EventsTab>();
                KlangEventSO e = tab.Asset!;
                var hard = (KlangRandomNode)EventGraph.Find(e, 3)!;
                tab.AddLayer(1, typeof(KlangShuffleNode));
                var shuffle = (KlangShuffleNode)e.nodes[e.nodes.Count - 1];
                tab.DropClips(shuffle.id, new List<AudioClip> { sample.Clips[4], sample.Clips[5], sample.Clips[2], sample.Clips[3], sample.Clips[0] });
                shuffle.label = "Debris"; shuffle.noRepeat = 2;
                hard.label = "Hard hits";
                e.modulators.Add(new KlangModulatorRoute { modulator = tremolo, target = KlangRtpcCurve.Target.GainDb, amount = 4f });
                e.modulators.Add(new KlangModulatorRoute { modulator = swell, target = KlangRtpcCurve.Target.LowPassHz, amount = -2.5f });
                e.hdrLevelDb = 12f; e.audibilityCullDb = -55f; e.maxDistance = 60f;
                host.State.mixer!.hdr.Enabled = true;
                host.Root.RefreshAll();
                tab.Select(shuffle.children[1]);
                host.Step(20);
                Save(host, "editors_events", dark);
            }

            using (var host = new StudioHost(3, sample: sample, dark: dark, height: 1500, scale: 1.25f))
            {
                KlangMixerSO mixer = host.State.mixer!;
                mixer.hdr.Enabled = true; mixer.hdr.MaxTopDb = 30f;
                mixer.polyphonyGroups.Add(new KlangMixerSO.PolyphonyGroup { id = 1, name = "Debris", maxInstances = 24 });
                mixer.polyphonyGroups.Add(new KlangMixerSO.PolyphonyGroup { id = 2, name = "Voices of the crowd", maxInstances = 6 });
                host.Root.RefreshAll();
                host.Step(12);
                Save(host, "editors_mixer", dark);
            }

            static T Asset<T>(string key, Action<T> setup) where T : KlangAssetSO
            {
                T asset = ScriptableObject.CreateInstance<T>();
                asset.SetKey(key);
                setup(asset);
                AssetDatabase.CreateAsset(asset, StudioSample.Folder + "/" + key.Replace('/', ' ') + ".asset");
                return asset;
            }
        }

        [Test, Explicit("Writes pictures for a visual review")]
        public void CaptureConnected([Values] bool dark)
        {
            using var sample = new StudioSample();
            using var room = new SampleRoom();
            foreach (KlangEventSO e in StudioAssets.FindAll<KlangEventSO>())
                e.bus = e.Key.StartsWith("Ambience") ? KlangBusKind.Ambience : e.Key.StartsWith("Voice") ? KlangBusKind.Voice : KlangBusKind.Foley;
            var bank = ScriptableObject.CreateInstance<KlangBankSO>();
            bank.SetKey("Forest");
            bank.mixer = sample.Mixer;
            bank.events.AddRange(StudioAssets.FindAll<KlangEventSO>());
            bank.snapshots.AddRange(StudioAssets.FindAll<KlangSnapshotSO>());
            KlangEngineConfig config = KlangEngineConfig.Default;
            config.output = KlangOutputMode.Offline;
            config.backend = KlangBackendMode.Native;
            config.sampleRate = Rate;
            KlangResult<KlangEngine> created = KlangEngine.Create(config, bank);
            Assert.That(created.Error, Is.EqualTo(KlangError.None));
            KlangEngine engine = created.Value!;
            KlangLinkServer? server = KlangLinkServer.Start(new KlangLinkOptions { Port = 0, Project = "Forest", Device = "Mac mini", Platform = "OSXPlayer", BuildId = 1, Announce = false }, out string problem);
            Assert.That(server, Is.Not.Null, problem);
            var session = new KlangLinkSession(server!, 5.0);
            var output = new float[Block * 2];
            var random = new System.Random(3);
            var clock = Stopwatch.StartNew();
            int frame = 0;
            engine.SetListener(new KlangListenerPose { Position = room.Listener.transform.position, Forward = Vector3.forward, Up = Vector3.up });
            foreach ((string key, Vector3 at) in new[] { ("Ambience/Wind", room.Hidden.transform.position), ("Foley/Rope/Creak", room.Free.transform.position), ("Voice/Gibberish", new Vector3(2f, 1.5f, -1.5f)) })
                engine.Play(new KlangPlayRequest(KlangId.From(key)).At(at));

            using var host = new StudioHost(5, sample: sample, dark: dark, scale: 1.25f);
            try
            {
                host.Session.Link.Connect("127.0.0.1", server!.Port);
                Run(0.5);
                Assert.That(host.Session.IsRemote, Is.True, host.Session.Link.Problem);
                host.Root.SetFindings(StudioDoctor.Run());
                Run(20.0);
                VoiceTable table = host.Tab<ProfilerTab>().Table;
                table.SetSelection(0);
                Run(0.4);
                Save(host, "live_profiler", dark);

                host.Root.SelectTab(2);
                MixerTab mixer = host.Tab<MixerTab>();
                foreach (MixerStrip strip in mixer.Strips) if (strip.Id == KlangBusKind.Foley) strip.Fader.Db = -9f; else if (strip.Id == KlangBusKind.Ambience) strip.Fader.Db = 3f;
                mixer.Select(KlangBusKind.Foley);
                KlangMixerSO edited = host.Session.MixerAsset!;
                int foley = edited.buses.FindIndex(b => b.id == KlangBusKind.Foley);
                StudioAssets.Set(edited, "buses.Array.data[" + foley + "].rack.Array.data[0].bands.Array.data[2].gainDb", 7.5f);
                StudioAssets.Set(edited, "ducking.Array.data[0].depthDb", -14f);
                host.Root.RefreshAll();
                host.Root.Current.Q<ValueBar>("weight").Value = 0.6f;
                host.Press("live-changes");
                Run(1.0);
                Save(host, "live_mixer", dark);

                host.Root.SelectTab(0);
                host.Press("live-changes");
                host.Tab<EventsTab>().Parameters.Bar("Velocity")!.Value = 0.85f;
                host.Press("device");
                Run(0.6);
                Save(host, "live_events", dark);
            }
            finally
            {
                session.Dispose();
                engine.Dispose();
                UnityEngine.Object.DestroyImmediate(bank);
            }

            void Run(double seconds)
            {
                for (int i = 0, count = (int)(seconds * 60.0); i < count; i++)
                {
                    frame++;
                    if (frame % 17 == 0) engine.Play(new KlangPlayRequest(KlangId.From(random.Next(3) == 0 ? "Foley/Footstep/Wood" : "Foley/Pot/Hit")).At(new Vector3((float)random.NextDouble() * 6f - 3f, 1f, (float)random.NextDouble() * 4f - 2f)).WithGain(-(float)random.NextDouble() * 18f));
                    session.Attach(engine, bank);
                    engine.Update();
                    engine.RenderOffline(output, 2);
                    session.EndFrame();
                    host.Step();
                    double ahead = frame / 60.0 - clock.Elapsed.TotalSeconds;
                    if (ahead > 0.0) Thread.Sleep((int)(ahead * 1000.0));
                }
            }
        }
    }
}
