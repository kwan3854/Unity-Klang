#nullable enable
using System.Diagnostics;
using Debug = UnityEngine.Debug;

namespace Klang
{
    /// <summary>
    /// Failures are results, not exceptions, so an ignored one would go unnoticed. The Editor and development builds log
    /// each error code at most once per second. Release builds contain none of these calls.
    /// </summary>
    internal static class KlangLog
    {
#if UNITY_6000_7_OR_NEWER
        private const string Development = "UNITY_ENABLE_CHECKS"; // Unity 7 has no DEVELOPMENT_BUILD any more
#else
        private const string Development = "DEVELOPMENT_BUILD";
#endif
        private static readonly long[] LastLogged = new long[128];

        [Conditional("UNITY_EDITOR"), Conditional(Development)]
        internal static void Failure(KlangError error, string call)
        {
            // Everyday outcomes of a busy scene.
            if (error == KlangError.CooldownActive || error == KlangError.Culled || error == KlangError.PolyphonyLimitReached || error == KlangError.StaleHandle) return;
            int slot = (int)error < LastLogged.Length ? (int)error : 0;
            long now = Stopwatch.GetTimestamp();
            if (LastLogged[slot] != 0 && now - LastLogged[slot] < Stopwatch.Frequency) return;
            LastLogged[slot] = now;
            Debug.LogWarning("Klang: " + call + " returned " + error + ".");
        }

        [Conditional("UNITY_EDITOR"), Conditional(Development)]
        internal static void Content(string message, UnityEngine.Object? context = null) => Debug.LogWarning("Klang: " + message, context);
    }
}
