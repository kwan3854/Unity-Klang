#nullable enable
using System;
using System.Reflection;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// How Klang Studio finds an engine. In Play Mode it looks at <c>KlangRuntimeHost</c> by itself; projects that build
    /// their engine with a DI container attach it here. Nothing else has to be registered.
    /// </summary>
    public static class KlangStudioBridge
    {
        private static IKlangEngine? s_attached;
        private static PropertyInfo? s_host;
        private static bool s_searched;

        /// <summary>Raised when an engine is attached or detached.</summary>
        public static event Action? Changed;

        /// <summary>
        /// Makes an engine available for auditions in Edit Mode; the package sets it to its native engine. Return null when it
        /// cannot start; Studio then uses its built-in preview. Studio disposes the engine if it is <see cref="IDisposable"/>.
        /// </summary>
        public static Func<IKlangEngine?>? CreatePreviewEngine { get; set; }

        /// <summary>
        /// Loads an asset as it is now, unsaved edits included, into the engine Studio plays through. Studio calls it before
        /// an audition, once per change of the asset, with events, matrices, snapshots and music tracks, and while the open
        /// mixer changes. The engine interfaces have no call for this; without it, a native engine plays what its bank contains.
        /// The engine of this package is connected already.
        /// </summary>
        public static Func<IKlangEngine, ScriptableObject, KlangResult>? LoadAsset { get; set; }

        /// <summary>A finished room scan for the Scene view overlay. Without it the overlay casts its own six rays.</summary>
        public static Func<KlangAcousticProbeSnapshot>? ReadRoom { get; set; }

        /// <summary>Studio plays, mixes and profiles through this engine until it is detached.</summary>
        public static void Attach(IKlangEngine engine) { s_attached = engine; Changed?.Invoke(); }

        public static void Detach(IKlangEngine engine)
        {
            if (!ReferenceEquals(s_attached, engine)) return;
            s_attached = null;
            Changed?.Invoke();
        }

        internal static IKlangEngine? FindRunning()
        {
            if (s_attached != null && s_attached.State != KlangEngineState.Stopped) return s_attached;
            if (!s_searched)
            {
                s_searched = true;
                foreach (Type type in typeof(IKlangEngine).Assembly.GetTypes())
                    if (type.Name == "KlangRuntimeHost") s_host = HostProperty(type);
            }
            // The host may return a null object that is Stopped while no engine runs.
            return s_host?.GetValue(null) is IKlangEngine engine && engine.State != KlangEngineState.Stopped ? engine : null;
        }

        /// <summary>
        /// Reading <c>Engine</c> may start an engine, and a window that only looks must never do that to a game. So
        /// <c>Running</c>, which only reports, comes first.
        /// </summary>
        internal static PropertyInfo? HostProperty(Type host)
        {
            const BindingFlags anyStatic = BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic;
            return host.GetProperty("Running", anyStatic) ?? host.GetProperty("Engine", anyStatic);
        }
    }
}
