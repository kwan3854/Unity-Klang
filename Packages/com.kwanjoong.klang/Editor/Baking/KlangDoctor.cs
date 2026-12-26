#nullable enable
using System.Collections.Generic;
using System.IO;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Baking
{
    /// <summary>
    /// Finds project settings and code that make Klang silent, late or wasteful. Everything is a warning: a project may have
    /// its reasons, and Klang never changes a setting on its own.
    /// </summary>
    public static class KlangDoctor
    {
        /// <summary>The file name that Unity must find for a native audio effect.</summary>
        internal const string Plugin = "audioplugin_klang";

        public static void Check(KlangReport report, BuildTarget? target = null)
        {
            foreach (KlangAudioCallback found in KlangAudioThreadGuard.ScanProject()) report.Add(found.ToIssue());
            CheckSettings(report, target ?? EditorUserBuildSettings.activeBuildTarget);
        }

        internal static void CheckSettings(KlangReport report, BuildTarget target)
        {
            if (AudioDisabled()) Warn(report, "Project Settings > Audio", "Disable Unity Audio is on, so no sound can play at all.");
            // A setting of this one Editor window. It says nothing about the project, so a build server does not report it.
            if (!Application.isBatchMode && EditorUtility.audioMasterMute) Warn(report, "Game view", "Mute Audio is on in this Editor.");
            if (!HasPlugin(target)) Warn(report, "Build target " + target, "the native library " + Plugin + " is missing, so Klang falls back to OnAudioFilterRead or stays silent there.");
            if (!Physics.reuseCollisionCallbacks) Warn(report, "Project Settings > Physics", "Reuse Collision Callbacks is off, so every collision allocates memory.");
        }

        private static void Warn(KlangReport report, string source, string message)
            => report.Add(new KlangIssue(KlangSeverity.Warning, KlangIssueCode.ProjectSetting, source, "", message));

        private static bool AudioDisabled()
        {
            Object[] settings = AssetDatabase.LoadAllAssetsAtPath("ProjectSettings/AudioManager.asset");
            if (settings.Length == 0 || settings[0] == null) return false;
            using var data = new SerializedObject(settings[0]);
            return data.FindProperty("m_DisableAudio") is { boolValue: true };
        }

        private static bool HasPlugin(BuildTarget target)
        {
            foreach (PluginImporter importer in PluginImporter.GetImporters(target))
                if (Path.GetFileName(importer.assetPath).Contains(Plugin)) return true;
            return false;
        }
    }
}
