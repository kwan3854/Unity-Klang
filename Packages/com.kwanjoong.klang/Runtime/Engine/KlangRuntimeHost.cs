#nullable enable
using UnityEngine;

namespace Klang
{
    /// <summary>
    /// Klang without setup: the first use of <see cref="Engine"/> in Play Mode starts an engine with the project's
    /// <see cref="KlangSettings"/>. Projects with their own composition root create a <see cref="KlangEngine"/> and never
    /// need this class. Put the component into a scene only to choose other settings.
    /// </summary>
    [AddComponentMenu("Klang/Klang Runtime Host"), DisallowMultipleComponent, DefaultExecutionOrder(-32000)]
    public sealed class KlangRuntimeHost : MonoBehaviour
    {
        [SerializeField, Tooltip("Empty: the KlangSettings asset in Resources, or the defaults")] private KlangSettings? _settings;

        private static KlangEngine? _owned;
        private static bool _refused, _quitting; // do not try again in this Play Mode

        /// <summary>
        /// The running engine, whoever created it. Never null: without one, every call returns EngineNotRunning. It also
        /// implements the other Klang interfaces, such as <see cref="IKlangFoley"/> and <see cref="IKlangMusic"/>.
        /// </summary>
        public static IKlangEngine Engine
        {
            get
            {
                KlangEngine? running = KlangEngineRegistry.Realtime;
                // A preview engine is the right one in Edit Mode, but not for the game.
                if (running != null && !(running.IsPreview && Application.isPlaying)) return running;
                if (_refused || _quitting || !Application.isPlaying) return KlangNullEngine.Instance;
                return (IKlangEngine?)StartEngine(KlangSettings.Load()) ?? KlangNullEngine.Instance;
            }
        }

        /// <summary>The same engine with its whole API, or null when none runs. Starts nothing.</summary>
        public static KlangEngine? Running => KlangEngineRegistry.Realtime;

        private static KlangEngine? StartEngine(KlangSettings? settings)
        {
            KlangResult<KlangEngine> created = Create(settings);
            _owned = created.Value;
            _refused = created.IsError;
            return created.IsOk ? created.Value : null;
        }

        private static KlangResult<KlangEngine> Create(KlangSettings? settings)
        {
            if (settings == null) return KlangEngine.Create(KlangEngineConfig.Default);
#if !UNITY_EDITOR
            // The build baked the bank. Where its file cannot be read, the engine compiles the assets, as in the Editor.
            if (settings.bank != null && KlangBankFiles.Load(settings.bank).TryGetValue(out Klang.Authoring.KlangCompiledBank baked)) return KlangEngine.Create(settings.engine, baked);
#endif
            return KlangEngine.Create(settings.engine, settings.bank);
        }

        [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.SubsystemRegistration)]
        private static void ResetStatics()
        {
            _owned = null;
            _refused = _quitting = false;
            Application.quitting -= OnQuitting;
            Application.quitting += OnQuitting;
        }

        private static void OnQuitting() => _quitting = true;

        private void Awake()
        {
            KlangEngine? running = KlangEngineRegistry.Realtime;
            if (running == null || running.IsPreview) StartEngine(_settings != null ? _settings : KlangSettings.Load());
        }

        /// <summary>Ends only an engine that was started here, never one that belongs to a DI container.</summary>
        private void OnDestroy()
        {
            _owned?.Dispose();
            _owned = null;
        }
    }
}
