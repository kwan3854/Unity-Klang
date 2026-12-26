#nullable enable
using System;
using System.Collections;
using System.Diagnostics;
using Klang.Native;
using NUnit.Framework;
using UnityEngine;
using UnityEngine.TestTools;
using Debug = UnityEngine.Debug;
using Object = UnityEngine.Object;

namespace Klang.Tests
{
    /// <summary>
    /// Gate U4: forced garbage collections while the busy scene plays. Two measurements that a collection cannot stop: the
    /// mixer thread times its own callbacks, and the sample clock shows how much audio time was lost against the wall clock.
    /// </summary>
    public sealed class KlangCollectionTests
    {
        private const int Rounds = 10, SpinMs = 80, CollectionMs = 80;

        private enum Stimulus { Idle, Spin, Collect }

        private sealed class Node { internal Node? Next; internal long Payload; }

        private struct Series
        {
            internal float LongestStimulusMs, ShortestStimulusMs, LongestGapMs, LongestLossMs;
            /// <summary>Rounds with a callback gap, or a loss of audio time, above two buffer periods.</summary>
            internal int Gaps, Losses;
        }

        private KlangStageBank? _content;
        private KlangEngine? _engine;
        private Node? _ballast;
        private float _period;
        private Series _series;

        [SetUp]
        public void SetUp()
        {
            KlangPlayMode.RequireLibrary();
            _content = new KlangStageBank();
        }

        [TearDown]
        public void TearDown()
        {
            _ballast = null;
            foreach (KlangStage stage in Object.FindObjectsByType<KlangStage>(FindObjectsInactive.Include, FindObjectsSortMode.None)) Object.DestroyImmediate(stage.gameObject);
            _engine?.Dispose();
            _engine = null;
            _content?.Destroy();
            GC.Collect();
        }

        [UnityTest, Timeout(120000)]
        public IEnumerator U4_TheNativeOutputPlaysThroughTenForcedCollections()
        {
            yield return Begin(KlangOutputMode.NativeMixerEffect);
            yield return Measure(Stimulus.Idle);
            Series idle = _series;
            yield return Measure(Stimulus.Spin);
            Series spin = _series;
            yield return Measure(Stimulus.Collect);
            Series collect = _series;
            Report("native mixer effect", idle, spin, collect, true);
            Assert.That(collect.ShortestStimulusMs, Is.GreaterThan(4f * _period), "a collection this short proves nothing");
            Assert.That(collect.Gaps, Is.Zero, "collections with a callback gap above two buffer periods");
            Assert.That(collect.Losses, Is.Zero, "collections that lost audio time");
            Assert.That(spin.Gaps + spin.Losses, Is.Zero, "gaps while the main thread was busy");
            Assert.That(_engine!.TryReadStats(out KlangEngineStats stats) && stats.SanitizedSamples == 0 && stats.RealVoices >= 32, "the scene still plays");
        }

        /// <summary>
        /// The managed filter is measured and reported, without a threshold. It also shows that the method finds a dropout.
        /// </summary>
        [UnityTest, Timeout(120000)]
        public IEnumerator U4_TheManagedFilterIsMeasuredForComparison()
        {
            yield return Begin(KlangOutputMode.ManagedFilter);
            yield return Measure(Stimulus.Idle);
            Series idle = _series;
            yield return Measure(Stimulus.Spin);
            Series spin = _series;
            yield return Measure(Stimulus.Collect);
            Report("managed filter", idle, spin, _series, false);
            _engine!.Dispose();
            // The mixer thread stays attached to the scripting runtime until the device restarts.
            Assert.That(AudioSettings.Reset(AudioSettings.GetConfiguration()));
            yield return null;
        }

        private IEnumerator Begin(KlangOutputMode output)
        {
            _engine = KlangPlayMode.Start(output, _content!);
            KlangStage.Build(_engine, _content!);
            AudioSettings.GetDSPBufferSize(out int frames, out _);
            _period = 1000f * frames / AudioSettings.outputSampleRate;
            Fill();
            for (float end = Time.realtimeSinceStartup + 5f; _engine.Clock < (ulong)_engine.SampleRate && Time.realtimeSinceStartup < end;) yield return null;
            Assert.That(_engine.Clock, Is.GreaterThanOrEqualTo((ulong)_engine.SampleRate), "this machine has no running audio device");
            Assert.That(_engine.TryReadStats(out KlangEngineStats stats) && stats.RealVoices >= 32, "real voices");
            Assert.That(stats.Output, Is.EqualTo(output == KlangOutputMode.ManagedFilter ? KlangOutputKind.ManagedFilter : KlangOutputKind.NativeMixerEffect));
            Assert.That(_engine.TryReadMeter(KlangBusKind.Sfx, out KlangBusMeter level) && level.PeakL > 0.01f, "the scene is silent");
        }

        /// <summary>Enough live objects that a full collection takes about as long as in a large game.</summary>
        private void Fill()
        {
            const int batch = 500_000, most = 16_000_000;
            for (int count = 0; count < most; count += batch)
            {
                for (int i = 0; i < batch; i++) _ballast = new Node { Next = _ballast, Payload = i };
                if (Collect() >= CollectionMs) return;
            }
        }

        private static float Collect()
        {
            long start = Stopwatch.GetTimestamp();
            GC.Collect();
            return Milliseconds(start);
        }

        private static float Milliseconds(long since) => (Stopwatch.GetTimestamp() - since) * 1000f / Stopwatch.Frequency;

        private IEnumerator Measure(Stimulus stimulus)
        {
            _series = new Series { ShortestStimulusMs = float.MaxValue };
            for (int round = 0; round < Rounds; round++)
            {
                for (long settle = Stopwatch.GetTimestamp(); Milliseconds(settle) < 100f;) yield return null;
                KlangNative.klang_unity_plugin_take_longest_gap_us();
                ulong clock = KlangPlayMode.LiveClock(_engine!);
                long start = Stopwatch.GetTimestamp();
                switch (stimulus)
                {
                    case Stimulus.Collect: GC.Collect(); break;
                    case Stimulus.Spin: while (Milliseconds(start) < SpinMs) { } break;
                }

                float took = Milliseconds(start);
                // The callback after the stimulus ends the gap, so give it time to arrive.
                do yield return null; while (Milliseconds(start) < took + 60f);
                float gap = KlangNative.klang_unity_plugin_take_longest_gap_us() * 0.001f;
                float wall = Milliseconds(start), audio = (KlangPlayMode.LiveClock(_engine!) - clock) * 1000f / _engine!.SampleRate;
                _series.LongestStimulusMs = Math.Max(_series.LongestStimulusMs, took);
                _series.ShortestStimulusMs = Math.Min(_series.ShortestStimulusMs, took);
                _series.LongestGapMs = Math.Max(_series.LongestGapMs, gap);
                _series.LongestLossMs = Math.Max(_series.LongestLossMs, wall - audio);
                if (gap > 2f * _period) _series.Gaps++;
                if (wall - audio > 2f * _period) _series.Losses++;
            }
        }

        private void Report(string output, in Series idle, in Series spin, in Series collect, bool timed)
        {
            string Line(string label, in Series s) => $"\n  {label}: {(timed ? $"{s.Gaps} of {Rounds} gaps, longest {s.LongestGapMs:F2} ms; " : "")}audio lost in {s.Losses} of {Rounds}, at most {s.LongestLossMs:F1} ms; took {s.ShortestStimulusMs:F0} to {s.LongestStimulusMs:F0} ms";
            Debug.Log($"Klang U4 {output}, buffer period {_period:F2} ms, limit {2f * _period:F2} ms, {(Application.isEditor ? "Editor" : "player")}" + Line("idle", idle) + Line("80 ms spin", spin) + Line("GC.Collect", collect));
        }
    }
}
