#nullable enable
using Klang.Authoring;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// Connects Klang Studio to the engine of this package, so an audition in Edit Mode is what the game will play. A project
    /// that sets the hooks of <see cref="KlangStudioBridge"/> itself keeps its own.
    /// </summary>
    internal static class StudioEngineConnector
    {
        [InitializeOnLoadMethod]
        private static void Connect()
        {
            // Nobody listens to a batch run, and its tests must not take the audio device.
            KlangStudioBridge.CreatePreviewEngine ??= static () => Application.isBatchMode ? null : CreatePreview();
            KlangStudioBridge.LoadAsset ??= Load;
        }

        /// <summary>The preview engine that all Editor tools share, or null without the native library.</summary>
        internal static IKlangEngine? CreatePreview()
        {
            if (!KlangEditorAuditionBridge.GetOrCreate().TryGetValue(out KlangEngine engine)) return null;
            if (engine.IsNative) return engine;
            // The stand-in for a missing library is silent. The preview that is built into Studio can be heard.
            KlangEditorAuditionBridge.Shutdown();
            return null;
        }

        /// <summary>Another implementation of the interface plays what its bank contains.</summary>
        internal static KlangResult Load(IKlangEngine engine, ScriptableObject asset)
            => engine is KlangEngine live && asset is KlangAssetSO item ? live.LoadAsset(item) : KlangResult.Ok;
    }
}
