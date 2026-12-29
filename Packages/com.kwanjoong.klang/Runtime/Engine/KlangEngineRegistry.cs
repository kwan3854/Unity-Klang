#nullable enable
using System.Collections.Generic;
using Klang.Native;
using UnityEngine;
#if UNITY_EDITOR
using UnityEditor;
using Klang.Output;
#endif

namespace Klang
{
    /// <summary>
    /// Every engine of this domain. Its job is that none is left behind: not by Play Mode without a domain reload, not by
    /// a recompile, not by quitting.
    /// </summary>
    internal static class KlangEngineRegistry
    {
        private static readonly List<KlangEngine> Engines = new List<KlangEngine>((int)KlangAbi.KLANG_MAX_ENGINES);
        private static bool _warned;

        /// <summary>The one engine on the audio device.</summary>
        internal static KlangEngine? Realtime
        {
            get
            {
                for (int i = 0; i < Engines.Count; i++) if (Engines[i].IsRealtime) return Engines[i];
                return null;
            }
        }

        internal static int Count => Engines.Count;
        internal static void Add(KlangEngine engine) { if (!Engines.Contains(engine)) Engines.Add(engine); }
        internal static void Remove(KlangEngine engine) => Engines.Remove(engine);

        /// <summary>A token that no running engine uses. 0 is not one, so an empty handle never fits.</summary>
        internal static ushort NextToken(ushort wanted)
        {
            for (int i = 0; i < Engines.Count + 2; i++, wanted++)
            {
                bool taken = wanted == 0;
                for (int j = 0; j < Engines.Count; j++) taken |= Engines[j].Token == wanted;
                if (!taken) return wanted;
            }

            return wanted;
        }

        internal static void DisposeAll()
        {
            for (int i = Engines.Count - 1; i >= 0; i--) Engines[i].Dispose();
        }

        internal static void WarnMissingLibrary()
        {
            if (_warned) return;
            _warned = true;
            Debug.LogWarning("Klang: the native library is missing or incomplete, so everything runs but nothing is audible. Build it with scripts/build-native.sh.");
        }

        [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.SubsystemRegistration)]
        private static void OnPlayModeStarts()
        {
            DisposeAll();
            Application.quitting -= DisposeAll;
            Application.quitting += DisposeAll;
        }

#if UNITY_EDITOR
        [InitializeOnLoadMethod]
        private static void HookEditor()
        {
            AssemblyReloadEvents.beforeAssemblyReload += () =>
            {
                DisposeAll();
                KlangNativeBackend.Instance.Shutdown();
            };
            EditorApplication.quitting += DisposeAll;
            EditorApplication.playModeStateChanged += change =>
            {
                // Preview engines end before Play Mode; game engines that nobody disposed end after it.
                if (change == PlayModeStateChange.ExitingEditMode || change == PlayModeStateChange.EnteredEditMode) DisposeAll();
            };
            EditorApplication.update += TickInEditMode;
            // Hidden objects survive a domain reload; their engines do not.
            foreach (KlangOutputDriver orphan in Resources.FindObjectsOfTypeAll<KlangOutputDriver>())
            {
                if (orphan.gameObject.name == KlangOutputDriver.ObjectName) Object.DestroyImmediate(orphan.gameObject);
            }
        }

        private static void TickInEditMode()
        {
            if (!EditorApplication.isPlaying && Realtime is { } engine && engine.Output != null) engine.Output.Tick();
        }
#endif
    }
}
