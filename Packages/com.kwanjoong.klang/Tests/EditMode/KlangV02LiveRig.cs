#nullable enable
using System;
using System.Collections.Generic;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Threading;
using Klang.Authoring;
using Klang.LiveLink;
using Klang.Native;
using NUnit.Framework;
using UnityEngine;
using Object = UnityEngine.Object;

namespace Klang.Tests
{
    /// <summary>
    /// A game and Klang Studio in one process: an offline engine with the player's end on a loopback port, and a client.
    /// <see cref="Frame"/> is a frame of the game and an update of the Editor.
    /// </summary>
    internal sealed class KlangV02LiveRig : IDisposable
    {
        internal const int Rate = 48000, Block = Rate / 60;
        internal const string Secret = "a secret of 24 letters..";
        private readonly List<Object> _assets = new List<Object>();
        private readonly float[] _block = new float[Block * 2];

        internal readonly KlangBankSO Bank;
        internal readonly KlangMixerSO Mixer;
        internal readonly KlangEngine Engine;
        internal readonly KlangLinkOptions Options;
        internal readonly KlangLinkServer Server;
        internal readonly KlangLinkSession Session;
        internal readonly Dictionary<KlangLinkMessage, int> Frames = new Dictionary<KlangLinkMessage, int>();
        internal readonly Dictionary<KlangLinkMessage, byte[]> Last = new Dictionary<KlangLinkMessage, byte[]>();
        internal readonly Dictionary<uint, int> Results = new Dictionary<uint, int>();
        internal readonly List<NativeEvent> Events = new List<NativeEvent>();
        internal KlangLinkClient? Client;
        internal float Rms;

        internal KlangV02LiveRig(KlangBackendMode backend, Action<KlangLinkOptions>? change = null)
        {
            if (backend == KlangBackendMode.Native && KlangNativeBackend.Instance.Probe() == KlangError.NativeLibraryMissing) Assert.Ignore("audioplugin_klang is missing: run scripts/build-native.sh");
            Mixer = New<KlangMixerSO>("Live/Mixer");
            foreach (KlangBusKind id in new[] { KlangBusKind.Master, KlangBusKind.Music, KlangBusKind.Sfx, KlangBusKind.Foley, KlangBusKind.ReverbSend }) Mixer.buses.Add(new KlangMixerSO.Bus { name = id.ToString(), id = id });
            Mixer.buses[2].rack.Add(new KlangEqDsp { bands = { new KlangEqDsp.Band { shape = KlangEqDsp.Shape.Peak, frequencyHz = 1000f, gainDb = 0f, q = 1f } } });
            var quiet = New<KlangSnapshotSO>("Live/Quiet");
            quiet.overrides.Add(new KlangSnapshotSO.BusOverride { bus = KlangBusKind.Sfx, gainDb = -40f, reverbSendDb = -80f });
            var tone = New<KlangEventSO>("Live/Tone");
            tone.nodes.Add(new KlangSampleNode { id = 1, clip = Tone(), loop = true });
            tone.rootId = 1;
            tone.bus = KlangBusKind.Sfx;
            tone.spatial = KlangSpatialMode.Flat2D;
            tone.maxInstances = 64;
            tone.reverbSendDb = -80f; // measure the SFX chain without the independent reverb return
            tone.gainDb = tone.pitchSemitones = new KlangRange(0f, 0f); // no variation: the tests compare levels
            tone.parameters.Add(new KlangRtpcCurve { parameter = "Level", target = KlangRtpcCurve.Target.GainDb, curve = AnimationCurve.Linear(0f, 0f, 1f, -40f), smoothingSeconds = 0f });
            Bank = New<KlangBankSO>("Live/Bank");
            Bank.mixer = Mixer;
            Bank.events.Add(tone);
            Bank.snapshots.Add(quiet);

            KlangEngineConfig config = KlangEngineConfig.Default;
            config.output = KlangOutputMode.Offline;
            config.backend = backend;
            config.sampleRate = Rate;
            KlangResult<KlangEngine> created = KlangEngine.Create(config, Bank);
            Assert.That(created.Error, Is.EqualTo(KlangError.None));
            Engine = created.Value!;

            Options = new KlangLinkOptions { Port = 0, Project = "Loopback", Device = "This machine", Platform = "Test", BuildId = 42, KeepSeconds = 0.3, LockSeconds = 0.4 };
            change?.Invoke(Options);
            KlangLinkServer? server = KlangLinkServer.Start(Options, out string problem);
            Assert.That(server, Is.Not.Null, problem);
            Server = server!;
            Session = new KlangLinkSession(Server, Options.KeepSeconds);
        }

        private T New<T>(string key) where T : KlangAssetSO
        {
            T asset = ScriptableObject.CreateInstance<T>();
            asset.name = key;
            asset.SetKey(key);
            _assets.Add(asset);
            return asset;
        }

        private AudioClip Tone()
        {
            var samples = new float[Rate];
            for (int i = 0; i < samples.Length; i++) samples[i] = 0.25f * Mathf.Sin(2f * Mathf.PI * 1000f * i / Rate);
            AudioClip clip = AudioClip.Create("Tone", samples.Length, 1, Rate, false);
            clip.SetData(samples, 0);
            _assets.Add(clip);
            return clip;
        }

        internal KlangHandle Play()
        {
            KlangResult<KlangHandle> played = Engine.Play(new KlangPlayRequest(Bank.events[0].Id));
            Assert.That(played.IsOk, played.Error.ToString());
            return played.Value;
        }

        // ---- The two sides ----

        /// <summary>One frame of the game: 1/60 s of sound. <see cref="Rms"/> is its level.</summary>
        internal void GameFrame()
        {
            Session.Attach(Engine, Bank);
            Engine.Update();
            Assert.That(Engine.RenderOffline(_block, 2).IsOk);
            Session.EndFrame();
            double sum = 0.0;
            foreach (float sample in _block) sum += sample * sample;
            Rms = (float)Math.Sqrt(sum / _block.Length);
        }

        internal void Frame()
        {
            GameFrame();
            Client?.Pump();
            Thread.Sleep(2);
        }

        internal KlangLinkClient Open(string secret = "")
        {
            Client?.Dispose();
            Client = new KlangLinkClient("127.0.0.1", Server.Port, secret);
            Client.Received += OnFrame;
            return Client;
        }

        internal KlangLinkClient Connect(string secret = "")
        {
            KlangLinkClient client = Open(secret);
            Until(() => client.Current != KlangLinkClient.State.Connecting && client.Current != KlangLinkClient.State.Greeting, "the handshake");
            Assert.That(client.IsConnected, client.Problem);
            return client;
        }

        internal void Subscribe(KlangLinkTopics topics = KlangLinkTopics.All)
        {
            KlangLinkSubscribe wanted = KlangLinkSubscribe.Default;
            wanted.Topics = topics;
            wanted.Rate = 60;
            Assert.That(Ask(Client!.Send(KlangLinkMessage.Subscribe, wanted)), Is.EqualTo(KlangAbi.KLANG_STATUS_OK));
        }

        private void OnFrame(in KlangLinkHeader header, ReadOnlySpan<byte> payload)
        {
            Frames.TryGetValue(header.Type, out int count);
            Frames[header.Type] = count + 1;
            Last[header.Type] = payload.ToArray();
            if (header.Type == KlangLinkMessage.Result)
            {
                var result = MemoryMarshal.Read<KlangLinkResult>(payload);
                Results[result.Sequence] = result.Status;
            }
            else if (header.Type == KlangLinkMessage.Events) Events.AddRange(MemoryMarshal.Cast<byte, NativeEvent>(payload).ToArray());
        }

        /// <summary>Waits for the answer to a message.</summary>
        internal int Ask(uint sequence)
        {
            Assert.That(sequence, Is.Not.Zero, "the client did not send it");
            Until(() => Results.ContainsKey(sequence), "the result of message " + sequence);
            return Results[sequence];
        }

        internal void Until(Func<bool> done, string what, double seconds = 5.0)
        {
            double end = KlangLinkClock.Seconds + seconds;
            while (!done())
            {
                Assert.That(KlangLinkClock.Seconds, Is.LessThan(end), "waited " + seconds + " s for " + what + (Client != null ? "; client: " + Client.Current + " " + Client.Problem : ""));
                Frame();
            }
        }

        internal void Run(double seconds)
        {
            double end = KlangLinkClock.Seconds + seconds;
            while (KlangLinkClock.Seconds < end) Frame();
        }

        /// <summary>A socket without any manners.</summary>
        internal Socket Raw()
        {
            var socket = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp) { NoDelay = true, ReceiveTimeout = 2000, SendTimeout = 2000 };
            socket.Connect(System.Net.IPAddress.Loopback, Server.Port);
            return socket;
        }

        public void Dispose()
        {
            Client?.Dispose();
            Session.Dispose();
            Engine.Dispose();
            foreach (Object asset in _assets) if (asset != null) Object.DestroyImmediate(asset);
        }
    }
}
