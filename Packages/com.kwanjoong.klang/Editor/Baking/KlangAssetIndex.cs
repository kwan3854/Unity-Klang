#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEditor;

namespace Klang.Editor.Baking
{
    /// <summary>All Klang assets of the project by key. Building it reads the project once; keep it for a batch of work.</summary>
    public sealed class KlangAssetIndex
    {
        private readonly Dictionary<string, KlangAssetSO> _byKey = new Dictionary<string, KlangAssetSO>(StringComparer.Ordinal);
        private readonly List<KlangAssetSO> _assets = new List<KlangAssetSO>();

        /// <summary>Sorted by type, then key.</summary>
        public IReadOnlyList<KlangAssetSO> Assets => _assets;

        public static KlangAssetIndex Build()
        {
            var index = new KlangAssetIndex();
            var paths = new HashSet<string>();
            foreach (string guid in AssetDatabase.FindAssets("t:" + nameof(KlangAssetSO)))
            {
                string path = AssetDatabase.GUIDToAssetPath(guid);
                if (!paths.Add(path)) continue;
                foreach (UnityEngine.Object item in AssetDatabase.LoadAllAssetsAtPath(path))
                    if (item is KlangAssetSO asset) index.Add(asset);
            }

            index._assets.Sort(Compare);
            return index;
        }

        /// <summary>Makes a new asset known. Of two assets with one key the first stays.</summary>
        public void Add(KlangAssetSO asset)
        {
            _assets.Add(asset);
            if (asset.Key.Length > 0 && !_byKey.ContainsKey(asset.Key)) _byKey.Add(asset.Key, asset);
        }

        public KlangAssetSO? Find(string key) => _byKey.TryGetValue(key, out KlangAssetSO? asset) && asset != null ? asset : null;

        /// <summary>By key, or by path when nothing has that key.</summary>
        public KlangAssetSO? FindKeyOrPath(string text) => Find(KlangKey.Normalize(text)) ?? AssetDatabase.LoadAssetAtPath<KlangAssetSO>(text);

        /// <summary>
        /// Reports keys and ids that are used twice, with the paths of both assets. Keys are unique across all types, because
        /// references in JSON and calls in code name nothing else.
        /// </summary>
        public void CheckKeys(KlangReport report)
        {
            var owners = new Dictionary<KlangId, KlangAssetSO>();
            var folded = new Dictionary<string, KlangAssetSO>(StringComparer.OrdinalIgnoreCase);
            foreach (KlangAssetSO asset in _assets)
            {
                if (asset.Key.Length == 0) continue;
                string path = AssetDatabase.GetAssetPath(asset);
                if (!owners.TryGetValue(asset.Id, out KlangAssetSO? other)) owners.Add(asset.Id, asset);
                else
                {
                    bool same = asset.Key == other.Key;
                    report.Add(new KlangIssue(KlangSeverity.Error, same ? KlangIssueCode.DuplicateKey : KlangIssueCode.HashCollision, asset.Key, "key",
                        same ? "used by both " + AssetDatabase.GetAssetPath(other) + " and " + path
                            : "has the same id as '" + other.Key + "'; rename one of " + AssetDatabase.GetAssetPath(other) + " and " + path, asset));
                    continue;
                }

                if (!folded.TryGetValue(asset.Key, out other)) folded.Add(asset.Key, asset);
                else report.Add(new KlangIssue(KlangSeverity.Warning, KlangIssueCode.InvalidKey, asset.Key, "key",
                    "differs only in upper and lower case from '" + other.Key + "' (" + AssetDatabase.GetAssetPath(other) + "); they are two different ids", asset));
            }
        }

        /// <summary>Types in the order in which an import can resolve references: a bank last, an event after attenuations.</summary>
        internal static int Rank(Type type)
        {
            if (type == typeof(KlangBankSO)) return 2;
            return type == typeof(KlangEventSO) ? 1 : 0;
        }

        private static int Compare(KlangAssetSO a, KlangAssetSO b)
        {
            int order = Rank(a.GetType()).CompareTo(Rank(b.GetType()));
            if (order == 0) order = string.CompareOrdinal(a.GetType().Name, b.GetType().Name);
            if (order == 0) order = string.CompareOrdinal(a.Key, b.Key);
            return order != 0 ? order : string.CompareOrdinal(AssetDatabase.GetAssetPath(a), AssetDatabase.GetAssetPath(b));
        }
    }
}
