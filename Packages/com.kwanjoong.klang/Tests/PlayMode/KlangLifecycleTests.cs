#nullable enable
using System;
using System.Collections;
using System.Collections.Generic;
using Klang.Components;
using Klang.Output;
using NUnit.Framework;
using UnityEngine;
using UnityEngine.SceneManagement;
using UnityEngine.TestTools;

namespace Klang.Tests
{
    /// <summary>
    /// Gate U5 with the real mixer thread: scenes and audio devices come and go while Klang plays. The library has eight
    /// engine slots, so a single leak per cycle would stop these tests within the first nine.
    /// </summary>
    [PrebuildSetup(typeof(KlangHostContent)), PostBuildCleanup(typeof(KlangHostContent))]
    public sealed class KlangLifecycleTests
    {
        private const int Cycles = 50;
        private static readonly KlangId Loop = KlangId.From(KlangHostContent.LoopKey), Synth = KlangId.From(KlangHostContent.SynthKey);

        [SetUp]
        public void SetUp()
        {
            KlangPlayMode.RequireLibrary();
            KlangEngineRegistry.Realtime?.Dispose();
        }

        [TearDown]
        public void TearDown() => KlangEngineRegistry.Realtime?.Dispose();

        private static IEnumerator Until(Func<bool> done, string what)
        {
            for (float end = Time.realtimeSinceStartup + 5f; !done() && Time.realtimeSinceStartup < end;) yield return null;
            Assert.That(done(), what);
        }

        [UnityTest]
        public IEnumerator TheRuntimeHostPlaysTheBankOfTheProjectSettings()
        {
            Assert.That(KlangRuntimeHost.Running, Is.Null);
            IKlangEngine engine = KlangRuntimeHost.Engine; // the first use starts it
            KlangEngine running = KlangRuntimeHost.Running!;
            Assert.That(engine, Is.SameAs(running));
            Assert.That(running.IsNative);
            Assert.That(running.BankId, Is.EqualTo(KlangId.From(KlangHostContent.BankKey)));
            // The Editor compiles the assets, so edits are heard. A player reads the file that the build baked.
            if (Application.isEditor) Assert.That(running.Bank, Is.Not.Null);
            else Assert.That(running.Bank, Is.Null, "the player compiled the assets instead of reading its baked bank");

            KlangResult<KlangHandle> loop = engine.Play(new KlangPlayRequest(Loop).At(Vector3.forward));
            Assert.That(loop.Error, Is.EqualTo(KlangError.None));
            yield return Until(() => Peak(running, KlangBusKind.Sfx) > 0.01f, "the clip is not heard");
            engine.Stop(loop.Value);
            yield return Until(() => !engine.IsPlaying(loop.Value) && Peak(running, KlangBusKind.Sfx) < 0.001f, "the clip does not stop");
            KlangHandle ring = engine.Play(new KlangPlayRequest(Synth).At(Vector3.forward)).Value;
            yield return Until(() => Peak(running, KlangBusKind.Sfx) > 0.01f, "the modal synth is not heard");
            engine.Stop(ring);
            Assert.That(((IKlangFoley)engine).Strike(new KlangImpact(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot, Vector3.forward, 4f, 0.5f)).Error, Is.EqualTo(KlangError.None));
            yield return Until(() => Peak(running, KlangBusKind.Foley) > 0.01f, "the contact is not heard");
            running.TryReadStats(out KlangEngineStats stats);
            Assert.That(stats.Output, Is.EqualTo(KlangOutputKind.NativeMixerEffect));
            Assert.That(stats.SanitizedSamples, Is.Zero);
        }

        private static float Peak(KlangEngine engine, KlangBusKind bus) => engine.TryReadMeter(bus, out KlangBusMeter meter) ? Mathf.Max(meter.PeakL, meter.PeakR) : 0f;

        [UnityTest, Timeout(120000)]
        public IEnumerator U5_FiftyScenesWithAHostLeaveNothingBehind()
        {
            var old = new List<KlangHandle>();
            Scene home = SceneManager.GetActiveScene();
            for (int cycle = 0; cycle < Cycles; cycle++)
            {
                Scene scene = SceneManager.CreateScene("Klang cycle " + cycle);
                SceneManager.SetActiveScene(scene);
                new GameObject("Host").AddComponent<KlangRuntimeHost>();
                new GameObject("Listener", typeof(AudioListener)).AddComponent<KlangListener>();
                KlangEngine engine = KlangRuntimeHost.Running!;
                Assert.That(engine, Is.Not.Null, "no engine in cycle " + cycle);
                foreach (KlangHandle handle in old) Assert.That(engine.Stop(handle).Error, Is.EqualTo(KlangError.ForeignHandle));
                var emitter = new GameObject("Emitter").AddComponent<KlangEmitter>();
                KlangHandle playing = emitter.Play(Loop).Value;
                Assert.That(playing.IsAssigned);
                KlangHandle brief = engine.Play(new KlangPlayRequest(Synth)).Value;
                // Stopped while the mixer thread renders it; the handle dies with the sound, and its slot is used again.
                yield return Until(() => engine.Clock > 2048UL, "the mixer never asked for sound in cycle " + cycle);
                engine.Stop(brief, 0f);
                Assert.That(engine.IsPlaying(brief), Is.False);
                yield return Until(() => engine.SetPaused(brief, true).Error == KlangError.StaleHandle, "a stuck voice in cycle " + cycle);
                Assert.That(engine.IsPlaying(playing));
                old.Add(playing);

                SceneManager.SetActiveScene(home);
                yield return SceneManager.UnloadSceneAsync(scene);
                Assert.That(KlangEngineRegistry.Count, Is.Zero, "a leaked engine in cycle " + cycle);
                Assert.That(engine.State, Is.EqualTo(KlangEngineState.Stopped));
                Assert.That(engine.Stop(playing).Error, Is.EqualTo(KlangError.EngineNotRunning));
                Assert.That(KlangSpatialSource.Count, Is.Zero, "an emitter outlived its scene");
                Assert.That(Resources.FindObjectsOfTypeAll<KlangOutputDriver>(), Is.Empty, "a hidden output object is left");
            }
        }

        [UnityTest, Timeout(120000)]
        public IEnumerator U5_FiftyDeviceChangesKeepTheSoundRunning()
        {
            KlangEngine engine = (KlangEngine)KlangRuntimeHost.Engine;
            AudioConfiguration device = AudioSettings.GetConfiguration();
            int restarts = 0;
            KlangHandle playing = default;
            engine.Restarted += () => { restarts++; playing = engine.Play(new KlangPlayRequest(Loop).At(Vector3.forward)).Value; };
            playing = engine.Play(new KlangPlayRequest(Loop).At(Vector3.forward)).Value;
            yield return Until(() => engine.Clock > 2048UL, "this machine has no running audio device");
            try
            {
                for (int cycle = 0; cycle < Cycles; cycle++)
                {
                    // In turn another buffer size, which the engine survives, and another rate, which needs a new one.
                    KlangHandle before = playing;
                    int wanted = restarts + cycle % 2;
                    AudioConfiguration changed = AudioSettings.GetConfiguration();
                    if (cycle % 2 == 0) changed.dspBufferSize = changed.dspBufferSize == 256 ? 512 : 256;
                    else changed.sampleRate = changed.sampleRate == 48000 ? 44100 : 48000;
                    Assert.That(AudioSettings.Reset(changed), "device " + cycle);
                    yield return Until(() => restarts == wanted, "restarts in cycle " + cycle);
                    ulong clock = engine.Clock;
                    yield return Until(() => engine.Clock > clock + 2048UL || (engine.Clock < clock && engine.Clock > 2048UL), "silent after device change " + cycle);
                    Assert.That(engine.State, Is.EqualTo(KlangEngineState.Running));
                    Assert.That(engine.SampleRate, Is.EqualTo(AudioSettings.outputSampleRate));
                    Assert.That(engine.IsPlaying(playing), "the loop is gone after device change " + cycle);
                    if (cycle % 2 == 1) Assert.That(engine.Stop(before).Error, Is.EqualTo(KlangError.ForeignHandle));
                    Assert.That(KlangEngineRegistry.Count, Is.EqualTo(1));
                }
            }
            finally { AudioSettings.Reset(device); }

            engine.Dispose();
            Assert.That(KlangEngineRegistry.Count, Is.Zero);
        }
    }
}
