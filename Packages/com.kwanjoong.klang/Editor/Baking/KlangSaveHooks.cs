#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Baking
{
    /// <summary>Sorts lists without a meaningful order on every save, so that two people who make the same change write the same file.</summary>
    internal sealed class KlangSaveHook : AssetModificationProcessor
    {
        private static string[] OnWillSaveAssets(string[] paths)
        {
            foreach (string path in paths)
            {
                if (!IsKlang(path)) continue;
                var asset = AssetDatabase.LoadAssetAtPath<KlangAssetSO>(path);
                // Moving nodes while one of them has a missing type would make Unity forget that node.
                if (asset != null && !SerializationUtility.HasManagedReferencesWithMissingTypes(asset)) asset.Canonicalize();
            }

            return paths;
        }

        internal static bool IsKlang(string path)
            => path.EndsWith(".asset", StringComparison.OrdinalIgnoreCase) && typeof(KlangAssetSO).IsAssignableFrom(AssetDatabase.GetMainAssetTypeAtPath(path));
    }

    /// <summary>Unity cannot refuse a native asset, so a key that is used twice is logged as an error at once, and stops every bake and build.</summary>
    internal sealed class KlangKeyImportCheck : AssetPostprocessor
    {
        private static void OnPostprocessAllAssets(string[] imported, string[] deleted, string[] moved, string[] movedFrom)
        {
            var changed = new HashSet<KlangAssetSO>();
            foreach (string path in imported)
                if (KlangSaveHook.IsKlang(path) && AssetDatabase.LoadAssetAtPath<KlangAssetSO>(path) is { } asset) changed.Add(asset);
            if (changed.Count == 0) return;

            KlangAssetIndex index = KlangAssetIndex.Build();
            var keys = new HashSet<ulong>();
            foreach (KlangAssetSO asset in changed) if (asset.Id.IsValid) keys.Add(asset.Id.Value);
            var report = new KlangReport();
            index.CheckKeys(report);
            foreach (KlangIssue issue in report.Issues)
                if (issue.Severity == KlangSeverity.Error && issue.Context is KlangAssetSO asset && keys.Contains(asset.Id.Value)) Debug.LogError("[Klang] " + issue, asset);
        }
    }
}
