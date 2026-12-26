#nullable enable
using System.Collections;
using Klang.Native;
using NUnit.Framework;
using UnityEditor;
using UnityEngine;
using UnityEngine.TestTools;

namespace Klang.Tests
{
    /// <summary>
    /// Gate U5, the part only the Editor can do: Play Mode starts and ends 50 times, with and without a domain reload, while
    /// Klang plays on the real mixer thread. The library outlives every domain and has eight engine slots, so a leak in any
    /// cycle ends the test. The state between the cycles lives in SessionState, because a domain reload empties the iterator.
    /// </summary>
    public sealed class KlangPlayModeCycleTests
    {
        private const int Cycles = 50;
        private const string Prefix = "Klang.U5.", Cycle = Prefix + "Cycle", Enabled = Prefix + "Enabled", Options = Prefix + "Options", Token = Prefix + "Token";

        [UnityTearDown]
        public IEnumerator TearDown()
        {
            if (EditorApplication.isPlaying) yield return new ExitPlayMode();
            if (SessionState.GetInt(Options, -1) < 0) yield break;
            EditorSettings.enterPlayModeOptions = (EnterPlayModeOptions)SessionState.GetInt(Options, 0);
            EditorSettings.enterPlayModeOptionsEnabled = SessionState.GetBool(Enabled, false);
            foreach (string key in new[] { Cycle, Options, Token }) SessionState.EraseInt(key);
            SessionState.EraseBool(Enabled);
        }

        private static void Prepare(bool reload)
        {
            if (KlangNativeBackend.Instance.Probe() == KlangError.NativeLibraryMissing) Assert.Ignore("audioplugin_klang is not built with klang-ffi for this Editor: run scripts/build-native.sh, then restart the Editor.");
            SessionState.SetInt(Options, (int)EditorSettings.enterPlayModeOptions);
            SessionState.SetBool(Enabled, EditorSettings.enterPlayModeOptionsEnabled);
            EditorSettings.enterPlayModeOptionsEnabled = !reload;
            EditorSettings.enterPlayModeOptions = reload ? EnterPlayModeOptions.None : EnterPlayModeOptions.DisableDomainReload;
            SessionState.SetInt(Cycle, 0);
        }

        private static KlangEngine StartInPlayMode()
        {
            int cycle = SessionState.GetInt(Cycle, 0);
            Assert.That(EditorApplication.isPlaying);
            Assert.That(KlangEngineRegistry.Count, Is.Zero, "an engine survived into cycle " + cycle);
            KlangEngineConfig config = KlangEngineConfig.Default;
            config.backend = KlangBackendMode.Native;
            config.output = KlangOutputMode.NativeMixerEffect;
            config.testTone = true;
            config.masterGainDb = -80f;
            KlangResult<KlangEngine> created = KlangEngine.Create(config);
            Assert.That(created.Error, Is.EqualTo(KlangError.None), "cycle " + cycle);
            int before = SessionState.GetInt(Token, 0);
            Assert.That(created.Value.Token, Is.Not.EqualTo(before), "handles of the last cycle would still be valid");
            if (before != 0) Assert.That(created.Value.Stop(KlangHandle.Create(0, 1, (ushort)before)).Error, Is.EqualTo(KlangError.ForeignHandle));
            SessionState.SetInt(Token, created.Value.Token);
            return created.Value;
        }

        private static bool Rendering => KlangEngineRegistry.Realtime is { } engine && engine.Clock > 2048UL;

        /// <summary>Play Mode ended while the engine was running: nobody disposed it by hand.</summary>
        private static void CheckTheEnd()
        {
            Assert.That(EditorApplication.isPlaying, Is.False);
            Assert.That(KlangEngineRegistry.Count, Is.Zero, "an engine outlived Play Mode in cycle " + SessionState.GetInt(Cycle, 0));
            SessionState.SetInt(Cycle, SessionState.GetInt(Cycle, 0) + 1);
        }

        [UnityTest, Timeout(600000)]
        public IEnumerator U5_FiftyPlayModeCyclesWithoutADomainReload()
        {
            Prepare(false);
            while (SessionState.GetInt(Cycle, 0) < Cycles)
            {
                yield return new EnterPlayMode(false);
                StartInPlayMode();
                for (int i = 0; i < 100000 && !Rendering; i++) yield return null;
                Assert.That(Rendering, "the mixer never asked for sound");
                yield return new ExitPlayMode();
                CheckTheEnd();
            }
        }

        [UnityTest, Timeout(600000)]
        public IEnumerator U5_FiftyPlayModeCyclesWithADomainReload()
        {
            Prepare(true);
            while (SessionState.GetInt(Cycle, 0) < Cycles)
            {
                yield return new EnterPlayMode(true);
                StartInPlayMode();
                for (int i = 0; i < 100000 && !Rendering; i++) yield return null;
                Assert.That(Rendering, "the mixer never asked for sound");
                yield return new ExitPlayMode();
                CheckTheEnd();
            }
        }
    }
}
