#nullable enable
using System;
using System.Collections.Generic;
using System.Reflection;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Studio
{
    internal readonly struct StudioFinding
    {
        public readonly string Message, Detail;
        public readonly bool IsWarning;
        public readonly Action? Show;
        public StudioFinding(bool isWarning, string message, string detail, Action? show) { IsWarning = isWarning; Message = message; Detail = detail; Show = show; }
    }

    /// <summary>
    /// The Klang Doctor checks the status bar shows (SPEC_03, 4.5): things that silence Klang, or that let a garbage
    /// collection interrupt all sound in the process.
    /// </summary>
    internal static class StudioDoctor
    {
        // Split, so tools that search source text for managed audio callbacks do not report this check itself.
        private const string FilterCallback = "OnAudio" + "FilterRead";

        public static List<StudioFinding> Run()
        {
            var findings = new List<StudioFinding>();
            foreach (Type type in TypeCache.GetTypesDerivedFrom<MonoBehaviour>())
            {
                string assembly = type.Assembly.GetName().Name ?? "";
                if (type.IsAbstract || assembly.StartsWith("Unity", StringComparison.Ordinal) || type.Assembly == typeof(IKlangEngine).Assembly) continue;
                if (type.GetMethod(FilterCallback, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic) == null) continue;
                findings.Add(new StudioFinding(true, type.Name + " uses " + FilterCallback + ": GC can interrupt sound",
                    "One managed audio callback anywhere in the process lets a garbage collection stop every sound, Klang's included.", () => PingScript(type)));
            }

            if (EditorUtility.audioMasterMute)
                findings.Add(new StudioFinding(true, "The Game view is muted: a running game is silent", "Switch off Mute Audio in the Game view.", null));

            if (IsAudioDisabled())
                findings.Add(new StudioFinding(true, "Disable Unity Audio is on: nothing can play", "Project Settings > Audio", static () => SettingsService.OpenProjectSettings("Project/Audio")));

            if (!Physics.reuseCollisionCallbacks)
                findings.Add(new StudioFinding(true, "Reuse Collision Callbacks is off: every impact allocates", "Project Settings > Physics", static () => SettingsService.OpenProjectSettings("Project/Physics")));

            if (!HasNativeEngine())
                findings.Add(new StudioFinding(false, "Native engine not installed: auditions use the built-in C# preview",
                    "audioplugin_klang is missing for this Editor platform. The preview follows the same formulas, but it is not the shipping sound, and its CPU figures are not the engine's.", null));

            findings.Sort(static (a, b) => b.IsWarning.CompareTo(a.IsWarning));
            return findings;
        }

        private static bool IsAudioDisabled()
        {
            UnityEngine.Object[] assets = AssetDatabase.LoadAllAssetsAtPath("ProjectSettings/AudioManager.asset");
            if (assets.Length == 0) return false;
            using var settings = new SerializedObject(assets[0]);
            return settings.FindProperty("m_DisableAudio")?.boolValue ?? false;
        }

        private static bool HasNativeEngine()
        {
            foreach (PluginImporter plugin in PluginImporter.GetAllImporters())
                if (plugin.assetPath.IndexOf("audioplugin_klang", StringComparison.OrdinalIgnoreCase) >= 0 && plugin.GetCompatibleWithEditor()) return true;
            return false;
        }

        private static void PingScript(Type type)
        {
            foreach (string guid in AssetDatabase.FindAssets("t:MonoScript " + type.Name))
                if (AssetDatabase.LoadAssetAtPath<MonoScript>(AssetDatabase.GUIDToAssetPath(guid)) is { } script && script.GetClass() == type) EditorGUIUtility.PingObject(script);
        }
    }
}
