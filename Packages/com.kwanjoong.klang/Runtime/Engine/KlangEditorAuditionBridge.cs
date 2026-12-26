#nullable enable
#if UNITY_EDITOR
using Klang.Authoring;
using UnityEditor;

namespace Klang
{
    /// <summary>
    /// Lets Editor tools play events in Edit Mode, through the same native output as the game. It starts a preview engine
    /// when it is first needed and hands over to the game's engine in Play Mode. The Editor updates it on every tick.
    /// </summary>
    public static class KlangEditorAuditionBridge
    {
        /// <summary>The engine auditions go to right now, or null when none runs. Starts nothing.</summary>
        public static KlangEngine? Engine => KlangEngineRegistry.Realtime;

        /// <summary>None while nothing runs, and also when the library is missing and auditions are silent.</summary>
        public static KlangOutputKind Output => Engine != null && Engine.TryReadStats(out KlangEngineStats stats) ? stats.Output : KlangOutputKind.None;

        /// <summary>
        /// The running engine, or a new preview engine. In Play Mode it is the game's engine, which is not started from here.
        /// </summary>
        public static KlangResult<KlangEngine> GetOrCreate(KlangBankSO? bank = null)
        {
            if (Engine is { } running) return running;
            if (EditorApplication.isPlayingOrWillChangePlaymode) return KlangError.EngineNotRunning;
            KlangSettings? settings = KlangSettings.Load();
            KlangEngineConfig config = settings != null ? settings.engine : KlangEngineConfig.Default;
            config.preview = true;
            if (config.output == KlangOutputMode.Offline) config.output = KlangOutputMode.Auto;
            return KlangEngine.Create(config, bank != null || settings == null ? bank : settings.bank);
        }

        /// <summary>Loads the bank into the preview engine, with its mixer, materials and music.</summary>
        public static KlangResult Load(KlangBankSO bank)
        {
            KlangResult<KlangEngine> engine = GetOrCreate(bank);
            if (engine.IsError) return engine.Error;
            return engine.Value.Bank == bank ? KlangResult.Ok : engine.Value.LoadBank(bank);
        }

        /// <summary>Plays the asset as it is now, unsaved changes included. Ignores the cooldown.</summary>
        public static KlangResult<KlangHandle> Play(KlangEventSO asset, uint seed = 0)
        {
            KlangResult<KlangEngine> engine = GetOrCreate();
            if (engine.IsError) return engine.Error;
            KlangResult loaded = engine.Value.LoadEvent(asset);
            return loaded.IsOk ? engine.Value.Play(new KlangPlayRequest(asset.Id).WithSeed(seed).With(KlangPlayFlags.Preview)) : loaded.Error;
        }

        /// <summary>Plays with position, gain or grid. The event must be loaded.</summary>
        public static KlangResult<KlangHandle> Play(in KlangPlayRequest request)
        {
            KlangResult<KlangEngine> engine = GetOrCreate();
            return engine.IsOk ? engine.Value.Play(request.With(KlangPlayFlags.Preview)) : engine.Error;
        }

        /// <summary>One cell of the material matrix, at the listener unless the impact says otherwise.</summary>
        public static KlangResult<KlangHandle> Strike(in KlangImpact impact)
        {
            KlangResult<KlangEngine> engine = GetOrCreate();
            return engine.IsOk ? engine.Value.Strike(impact) : engine.Error;
        }

        /// <summary>Applies an edited event to what is playing, without starting it.</summary>
        public static KlangResult Refresh(KlangEventSO asset) => Engine != null ? Engine.LoadEvent(asset) : KlangError.EngineNotRunning;

        public static KlangResult Stop(KlangHandle handle, float fadeSeconds = 0.05f) => Engine != null ? Engine.Stop(handle, fadeSeconds) : KlangError.EngineNotRunning;
        public static KlangResult StopAll(float fadeSeconds = 0.05f) => Engine != null ? Engine.StopAll(fadeSeconds) : KlangError.EngineNotRunning;
        public static KlangResult SetRtpc(KlangHandle handle, KlangRtpcId parameter, float value) => Engine != null ? Engine.SetRtpc(handle, parameter, value) : KlangError.EngineNotRunning;
        public static KlangResult SetGlobalRtpc(KlangRtpcId parameter, float value) => Engine != null ? Engine.SetGlobalRtpc(parameter, value) : KlangError.EngineNotRunning;

        /// <summary>Ends the preview engine and frees the device. Leaves a game's engine alone.</summary>
        public static void Shutdown()
        {
            if (Engine is { IsPreview: true } preview) preview.Dispose();
        }
    }
}
#endif
