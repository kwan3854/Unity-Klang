#nullable enable
using System;
using System.Collections;
using System.Linq;
using NUnit.Framework;
using UnityEngine;
using UnityEngine.TestTools;
using Object = UnityEngine.Object;

namespace Klang.Tests
{
    /// <summary>Gate U1: a busy scene with real audio on the native mixer thread makes no garbage.</summary>
    public sealed class KlangGarbageTests
    {
        private const int Warmup = 120, Frames = 1000, FrameRate = 120;
        private KlangStageBank? _content;
        private KlangEngine? _engine;

        [SetUp]
        public void SetUp()
        {
            KlangPlayMode.RequireLibrary();
            _content = new KlangStageBank();
        }

        [TearDown]
        public void TearDown()
        {
            foreach (KlangStage stage in Object.FindObjectsByType<KlangStage>(FindObjectsInactive.Include, FindObjectsSortMode.None)) Object.DestroyImmediate(stage.gameObject);
            _engine?.Dispose();
            _engine = null;
            _content?.Destroy();
        }

        [UnityTest, Timeout(120000)]
        public IEnumerator U1_AThousandFramesOfTheBusySceneAllocateNothing()
        {
            // The same scene without Klang shows what Unity and the test runner allocate.
            KlangStage control = KlangStage.Build(null, _content!);
            int[] unity;
            using (var meter = new KlangFrameMeter(Warmup, Frames, FrameRate))
            {
                Assert.That(meter.IsValid, "GC.Alloc cannot be recorded here: use the Editor or a development build");
                while (!meter.Done) yield return null;
                unity = meter.Allocations;
            }

            Object.DestroyImmediate(control.gameObject);
            yield return null;

            _engine = KlangPlayMode.Start(KlangOutputMode.NativeMixerEffect, _content!);
            KlangStage stage = KlangStage.Build(_engine, _content!);
            KlangEngineStats least = default, stats;
            least.RealVoices = int.MaxValue;
            float loudest = 0f;
            int[] klang;
            float[][] micros;
            ulong clock = 0UL;
            float time = 0f;
            using (var meter = new KlangFrameMeter(Warmup, Frames, FrameRate))
            {
                while (!meter.Done)
                {
                    yield return null;
                    if (meter.Frames == 0) { clock = _engine.Clock; time = Time.realtimeSinceStartup; continue; }
                    if (_engine.TryReadStats(out stats)) least.RealVoices = Math.Min(least.RealVoices, stats.RealVoices);
                    if (_engine.TryReadMeter(KlangBusKind.Sfx, out KlangBusMeter level)) loudest = Math.Max(loudest, Math.Max(level.PeakL, level.PeakR));
                }

                klang = meter.Allocations;
                micros = meter.Micros;
            }

            // The run counts only if everything really happened, and was rendered by the mixer thread.
            float audio = (_engine.Clock - clock) / (float)_engine.SampleRate, wall = Time.realtimeSinceStartup - time;
            _engine.TryReadStats(out stats);
            Assert.That(stats.Output, Is.EqualTo(KlangOutputKind.NativeMixerEffect));
            Assert.That(least.RealVoices, Is.GreaterThanOrEqualTo(32), "real voices");
            Assert.That(loudest, Is.GreaterThan(0.01f), "peak of the SFX bus");
            Assert.That(audio, Is.EqualTo(wall).Within(0.1f), "seconds of audio");
            Assert.That(stage.Steps, Is.GreaterThan(40), "footsteps");
            Assert.That(stage.Packets, Is.GreaterThan(400), "voice packets");
            Assert.That(stage.Transitions, Is.GreaterThan(2), "music transitions");
            Assert.That(micros[Array.IndexOf(KlangFrameMeter.Markers, "Klang.Contact")].Count(t => t > 0f), Is.GreaterThan(100), "frames with contacts");
            Assert.That(stats.SanitizedSamples, Is.Zero, "NaN or infinite samples");

            float[] scanner = micros[Array.IndexOf(KlangFrameMeter.Markers, "Klang.Scanner")];
            var main = new float[Frames];
            for (int i = 0; i < Frames; i++) main[i] = micros.Sum(marker => marker[i]) - scanner[i];
            Debug.Log($"Klang U1 frames={Frames} warmup={Warmup} allocations: without Klang {unity.Sum()} (worst frame {unity.Max()}), with Klang {klang.Sum()} (worst frame {klang.Max()}); "
                + $"real voices {least.RealVoices} to {stats.RealVoices} + {stats.VirtualVoices} virtual, steps {stage.Steps}, voice packets {stage.Packets}, transitions {stage.Transitions}, "
                + $"SFX peak {20f * Mathf.Log10(loudest):F1} dBFS, audio {audio:F2} s in {wall:F2} s, rejected {stats.CommandsRejected}, native {stats.NativeBytes / 1048576f:F2} MiB");
            Debug.Log("Klang U2 live scene, main thread without the scanner: " + KlangPlayMode.Percentiles(main) + "; scanner: " + KlangPlayMode.Percentiles(scanner));
            for (int i = 0; i < micros.Length; i++) Debug.Log("Klang U2 " + KlangFrameMeter.Markers[i] + ": " + KlangPlayMode.Percentiles(micros[i]));
            if (_engine.TryReadCpu(out KlangCpuStats cpu)) Debug.Log($"Klang mixer thread, one block of {stats.BlockFrames} frames: p50={cpu.P50:F1}us p95={cpu.P95:F1}us p99={cpu.P99:F1}us max={cpu.Peak:F1}us");

            Assert.That(klang.Sum(), Is.LessThanOrEqualTo(unity.Sum()), "allocations that Klang adds in 1,000 frames");
            Assert.That(klang.Max(), Is.LessThanOrEqualTo(unity.Max()), "allocations in the worst frame");

            // And the meter must be able to fail: one object in one of 60 frames.
            stage.LeakAt = stage.Frame + 40;
            using (var meter = new KlangFrameMeter(0, 60, FrameRate))
            {
                while (!meter.Done) yield return null;
                Assert.That(stage.Leak, Is.Not.Null);
                Assert.That(meter.Allocations.Sum(), Is.GreaterThan(unity.Max() == 0 ? 0 : unity.Take(60).Sum()), "the meter missed an allocation");
            }
        }
    }
}
