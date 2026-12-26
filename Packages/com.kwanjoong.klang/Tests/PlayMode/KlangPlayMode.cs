#nullable enable
using System;
using Klang.Native;
using NUnit.Framework;

namespace Klang.Tests
{
    /// <summary>What the Play Mode gates share.</summary>
    internal static class KlangPlayMode
    {
        internal static void RequireLibrary()
        {
            KlangError probe = KlangNativeBackend.Instance.Probe();
            if (probe == KlangError.NativeLibraryMissing) Assert.Ignore("audioplugin_klang is not built with klang-ffi for this platform: run scripts/build-native.sh, then restart the Editor.");
            Assert.That(probe, Is.EqualTo(KlangError.None));
        }

        internal static KlangEngine Start(KlangOutputMode output, KlangStageBank content)
        {
            KlangEngineRegistry.Realtime?.Dispose();
            KlangResult<KlangEngine> created = KlangEngine.Create(KlangStage.Quiet(output), content.Bank);
            Assert.That(created.Error, Is.EqualTo(KlangError.None));
            Assert.That(created.Value.IsNative);
            return created.Value;
        }

        /// <summary>Frames that the mixer thread has rendered up to this moment, not up to the last frame.</summary>
        internal static ulong LiveClock(KlangEngine engine)
        {
            Assert.That(KlangNative.klang_engine_get_sample_clock(engine.NativeHandle, out ulong clock), Is.EqualTo(KlangAbi.KLANG_STATUS_OK));
            return clock;
        }

        internal static string Percentiles(float[] micros)
        {
            var sorted = (float[])micros.Clone();
            Array.Sort(sorted);
            float At(float share) => sorted[Math.Min(sorted.Length - 1, (int)(share * sorted.Length))];
            return $"p50={At(0.5f):F1}us p95={At(0.95f):F1}us p99={At(0.99f):F1}us max={sorted[sorted.Length - 1]:F1}us";
        }
    }
}
