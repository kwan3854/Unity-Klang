#nullable enable
using System;
using System.Collections;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Threading;
using Klang.LiveLink;
using Klang.Native;
using NUnit.Framework;
using Unity.Profiling;
using UnityEngine;
using UnityEngine.TestTools;
using Object = UnityEngine.Object;

namespace Klang.Tests
{
    /// <summary>Gate U11.5 in Play Mode: the busy scene of gate U1 with a connected Klang Studio makes no garbage on any thread.</summary>
    public sealed class KlangV02LivePlayModeTests
    {
        private const int Warmup = 120, Frames = 600, FrameRate = 120;
        private KlangStageBank? _content;
        private KlangEngine? _engine;
        private KlangLiveLinkHost? _host;
        private Watcher? _watcher;

        [SetUp]
        public void SetUp()
        {
            KlangPlayMode.RequireLibrary();
            _content = new KlangStageBank();
        }

        [TearDown]
        public void TearDown()
        {
            _watcher?.Dispose();
            if (_host != null) Object.DestroyImmediate(_host.gameObject);
            KlangStage.DestroyAll();
            _engine?.Dispose();
            _engine = null;
            _content?.Destroy();
        }

        /// <summary>Klang Studio on a thread of its own, so what it does itself is not on the main thread of the game.</summary>
        private sealed class Watcher : IDisposable
        {
            private readonly Thread _thread;
            private readonly int _port;
            private volatile bool _stop;
            internal readonly int[] Messages = new int[256];
            internal volatile bool Connected, Moves;
            internal volatile string Problem = "";
            internal volatile int Refused, Allocate;
            internal object? Leak;

            internal Watcher(int port)
            {
                _port = port;
                _thread = new Thread(Run) { IsBackground = true, Name = "Klang Watcher" };
                _thread.Start();
            }

            private void Run()
            {
                using var client = new KlangLinkClient("127.0.0.1", _port, "");
                client.Received += OnFrame;
                bool asked = false;
                for (int i = 0; !_stop && client.Current != KlangLinkClient.State.Closed; i++)
                {
                    client.Pump();
                    if (client.IsConnected && !asked)
                    {
                        asked = Connected = true;
                        KlangLinkSubscribe wanted = KlangLinkSubscribe.Default; // everything there is, twice as often as Studio asks for it
                        wanted.Rate = wanted.PathRate = 60;
                        client.Send(KlangLinkMessage.Subscribe, wanted);
                    }

                    if (Moves && i % 20 == 0) client.Set(KlangAbi.Param(KlangAbi.KLANG_TARGET_BUS, (uint)KlangBusKind.Sfx, 0, KlangAbi.KLANG_BUS_P_GAIN), 0.5f + 0.4f * (i / 20 % 2));
                    if (Allocate > 0) { Allocate--; Leak = new byte[4000]; }
                    Thread.Sleep(2);
                }

                Problem = client.Problem;
            }

            private void OnFrame(in KlangLinkHeader header, ReadOnlySpan<byte> payload)
            {
                Messages[(int)header.Type]++;
                if (header.Type == KlangLinkMessage.Result && System.Runtime.InteropServices.MemoryMarshal.Read<KlangLinkResult>(payload).Status != KlangAbi.KLANG_STATUS_OK) Refused++;
            }

            internal int Count(KlangLinkMessage type) => Messages[(int)type];
            public void Dispose() { _stop = true; _thread.Join(2000); }
        }

        private static int FreePort()
        {
            var probe = new TcpListener(IPAddress.Loopback, 0);
            probe.Start();
            int port = ((IPEndPoint)probe.LocalEndpoint).Port;
            probe.Stop();
            return port;
        }

        private IEnumerator Connect()
        {
            int port = FreePort();
            _host = KlangLiveLinkHost.StartWith(new KlangLinkOptions { Port = port, Announce = false }, _content!.Bank);
            Assert.That(_host, Is.Not.Null);
            _watcher = new Watcher(port);
            float end = Time.realtimeSinceStartup + 5f;
            while (_watcher.Count(KlangLinkMessage.Voices) == 0)
            {
                Assert.That(Time.realtimeSinceStartup, Is.LessThan(end), "no telemetry: " + _watcher.Problem);
                yield return null;
            }
        }

        /// <summary>What one stretch of the game allocates: objects on the main thread, and bytes on all threads.</summary>
        private sealed class Garbage
        {
            internal readonly long[] Bytes = new long[Frames];
            internal int[] Objects = Array.Empty<int>();
            internal int Ticks;
        }

        private IEnumerator Measure(Garbage into, ProfilerRecorder heap)
        {
            using var meter = new KlangFrameMeter(Warmup, Frames, FrameRate);
            Assert.That(meter.IsValid && heap.Valid, "allocations cannot be recorded here: use the Editor or a development build");
            int first = 0;
            while (!meter.Done)
            {
                yield return null;
                if (meter.Frames == 0) first = _watcher != null ? _watcher.Count(KlangLinkMessage.Stats) : 0;
                else into.Bytes[meter.Frames - 1] = heap.LastValue;
            }

            into.Objects = meter.Allocations;
            into.Ticks = _watcher != null ? _watcher.Count(KlangLinkMessage.Stats) - first : 0;
        }

        [UnityTest, Timeout(120000)]
        public IEnumerator U11_AConnectedStudioCostsTheGameNoGarbage()
        {
            _engine = KlangPlayMode.Start(KlangOutputMode.NativeMixerEffect, _content!);
            KlangStage.Build(_engine, _content!);
            using ProfilerRecorder heap = ProfilerRecorder.StartNew(ProfilerCategory.Memory, "GC Allocated In Frame", 1);
            Garbage alone = new Garbage(), watched = new Garbage(), changed = new Garbage();
            yield return Measure(alone, heap);
            yield return Connect();
            yield return Measure(watched, heap);
            _watcher!.Moves = true; // from here on the watcher allocates on its own thread, so only the main thread counts
            yield return Measure(changed, heap);
            _watcher.Moves = false;
            yield return null;
            _watcher.Allocate = 1;
            long leak = 0L;
            for (int i = 0; i < 60; i++) { yield return null; leak = Math.Max(leak, heap.LastValue); }

            long usual = Median(alone.Bytes), with = Median(watched.Bytes);
            Debug.Log($"Klang U11 garbage, {Frames} frames each. Objects on the main thread: alone {alone.Objects.Sum()} (worst {alone.Objects.Max()}), watched {watched.Objects.Sum()} (worst {watched.Objects.Max()}), "
                + $"changed {changed.Objects.Sum()} (worst {changed.Objects.Max()}). Bytes on all threads: alone median {usual}, sum {alone.Bytes.Sum()}; watched median {with}, sum {watched.Bytes.Sum()}. "
                + $"{watched.Ticks} and {changed.Ticks} ticks, {_watcher.Count(KlangLinkMessage.Voices)} voice lists, {_watcher.Count(KlangLinkMessage.Events)} event lists, {_watcher.Count(KlangLinkMessage.Result)} answers. "
                + $"One array of 4000 B on another thread: worst frame {leak} B");
            Assert.That(leak, Is.GreaterThanOrEqualTo(usual + 4000), "the counter sees other threads");
            Assert.That(Math.Min(watched.Ticks, changed.Ticks), Is.GreaterThan(Frames / 4), "ticks that arrived while it was measured");
            Assert.That(_watcher.Count(KlangLinkMessage.Result), Is.GreaterThan(20), "changes that the game answered");
            Assert.That(_watcher.Refused, Is.Zero, "changes that the game refused");
            foreach (Garbage linked in new[] { watched, changed })
            {
                Assert.That(linked.Objects.Sum(), Is.LessThanOrEqualTo(alone.Objects.Sum()), "objects that the link adds");
                Assert.That(linked.Objects.Max(), Is.LessThanOrEqualTo(alone.Objects.Max()), "objects in the worst frame");
            }

            Assert.That(with, Is.LessThanOrEqualTo(usual), "bytes in a usual frame");
            Assert.That(watched.Bytes.Count(v => v > usual), Is.LessThanOrEqualTo(alone.Bytes.Count(v => v > usual) + 3), "frames with more than that");
        }

        private static long Median(long[] values)
        {
            var sorted = (long[])values.Clone();
            Array.Sort(sorted);
            return sorted[sorted.Length / 2];
        }
    }
}
