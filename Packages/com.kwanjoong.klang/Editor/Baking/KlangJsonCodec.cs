#nullable enable
using System;
using System.IO;
using System.Text;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Baking
{
    /// <summary>
    /// One asset as readable JSON and back, for people, scripts and AI agents that should not have to know Unity YAML. Klang
    /// assets refer to each other by key and to clips by path. Export then import gives the same asset, and importing what an
    /// asset already contains does not touch its file.
    /// </summary>
    public static class KlangJsonCodec
    {
        /// <summary>Raise it when old files can no longer be read.</summary>
        public const int FormatVersion = 1;
        public const string DefaultFolder = "Assets/Klang";
        private static readonly string[] Header = { "klang", "type", "key" };

        /// <summary>The asset as JSON, in canonical list order. The asset itself is not changed.</summary>
        public static KlangResult<string> Export(KlangAssetSO asset, KlangReport? report = null)
        {
            if (asset == null) return KlangError.InvalidArgument;
            report ??= new KlangReport();
            int before = report.ErrorCount;
            report.Begin(asset);
            KlangAssetSO sorted = UnityEngine.Object.Instantiate(asset);
            string text;
            try
            {
                if (SerializationUtility.HasManagedReferencesWithMissingTypes(asset))
                    report.Error(KlangIssueCode.MissingNode, "", "contains a node or an effect whose type no longer exists; the export would lose it");
                sorted.Canonicalize();
                KlangJson json = KlangJson.Object().Add("klang", FormatVersion).Add("type", KlangJsonTypes.ShortName(asset.GetType()));
                new KlangJsonWriter(report).Fields(json, sorted, "");
                text = json.Write();
            }
            finally
            {
                UnityEngine.Object.DestroyImmediate(sorted);
                report.Begin(null);
            }

            return report.ErrorCount == before ? KlangResult<string>.Ok(text) : KlangError.CorruptAsset;
        }

        /// <summary>
        /// Updates the asset that has the key in the JSON, or creates <c>folder/key.asset</c>. All or nothing: any error leaves
        /// the project as it was.
        /// </summary>
        public static KlangResult<KlangAssetSO> Import(string json, string folder = DefaultFolder, KlangReport? report = null, KlangAssetIndex? index = null)
        {
            report ??= new KlangReport();
            index ??= KlangAssetIndex.Build();
            KlangAssetSO? decoded = Decode(json, report, index, null);
            if (decoded == null) return KlangError.CorruptAsset;

            KlangAssetSO? existing = index.Find(decoded.Key);
            if (existing != null) return Overwrite(existing, decoded, report);

            string path = folder.TrimEnd('/') + "/" + SafePath(decoded.Key) + ".asset";
            if (AssetDatabase.LoadMainAssetAtPath(path) != null || File.Exists(path))
            {
                report.Add(new KlangIssue(KlangSeverity.Error, KlangIssueCode.FileAccess, decoded.Key, "", path + " already exists and belongs to another asset"));
                UnityEngine.Object.DestroyImmediate(decoded);
                return KlangError.InvalidArgument;
            }

            CreateAsset(decoded, path);
            index.Add(decoded);
            return decoded;
        }

        /// <summary>Replaces the content of one asset, its key included. The file, its GUID and references to it stay.</summary>
        public static KlangResult ImportInto(KlangAssetSO target, string json, KlangReport? report = null, KlangAssetIndex? index = null)
        {
            if (target == null) return KlangError.InvalidArgument;
            report ??= new KlangReport();
            KlangAssetSO? decoded = Decode(json, report, index ?? KlangAssetIndex.Build(), target.GetType());
            return decoded == null ? KlangResult.Fail(KlangError.CorruptAsset) : Overwrite(target, decoded, report).ToResult();
        }

        /// <summary>Saves an asset that lives in memory. Its first file is already canonical, with predictable reference ids.</summary>
        internal static void CreateAsset(KlangAssetSO asset, string path)
        {
            CreateFolder(Path.GetDirectoryName(path)!);
            asset.name = Path.GetFileNameWithoutExtension(path);
            asset.Canonicalize();
            KlangReferenceIds.Assign(asset, null);
            AssetDatabase.CreateAsset(asset, path);
        }

        /// <summary>Creates a folder with all its parents and makes Unity know it.</summary>
        internal static void CreateFolder(string folder)
        {
            if (Directory.Exists(folder)) return;
            Directory.CreateDirectory(folder);
            AssetDatabase.ImportAsset(folder.Replace('\\', '/'));
        }

        private static KlangAssetSO? Decode(string text, KlangReport report, KlangAssetIndex index, Type? expected)
        {
            int before = report.ErrorCount;
            KlangAssetSO? asset = null;
            try
            {
                KlangJson json = KlangJson.Parse(text);
                Type? type = json.Find("type") is { Type: KlangJson.Kind.String } name ? KlangJsonTypes.Resolve(typeof(KlangAssetSO), name.Text) : null;
                if (json.Type != KlangJson.Kind.Object || type == null) { Schema(report, "type", "expected one of " + KlangJsonTypes.Known(typeof(KlangAssetSO))); return null; }
                if (json.Find("klang") is not { } version || !version.TryInteger(out long number) || number != FormatVersion) { Schema(report, "klang", "expected the format version " + FormatVersion); return null; }
                if (expected != null && type != expected) { Schema(report, "type", "expected " + KlangJsonTypes.ShortName(expected)); return null; }

                asset = (KlangAssetSO)ScriptableObject.CreateInstance(type);
                asset.hideFlags = HideFlags.None;
                if (json.Find("key") is { Type: KlangJson.Kind.String } key) asset.SetKey(key.Text);
                report.Begin(asset);
                string? problem = KlangKey.Problem(asset.Key);
                if (problem != null) report.Error(KlangIssueCode.InvalidKey, "key", problem);
                new KlangJsonReader(report, index).Fields(json, asset, "", Header);
                asset.Canonicalize();
            }
            catch (KlangJsonException error)
            {
                report.Add(new KlangIssue(KlangSeverity.Error, KlangIssueCode.JsonSyntax, "", "", error.Message));
            }

            report.Begin(null);
            if (report.ErrorCount == before) return asset;
            if (asset != null) UnityEngine.Object.DestroyImmediate(asset);
            return null;
        }

        private static void Schema(KlangReport report, string field, string message)
            => report.Add(new KlangIssue(KlangSeverity.Error, KlangIssueCode.JsonSchema, "", field, message));

        private static KlangResult<KlangAssetSO> Overwrite(KlangAssetSO target, KlangAssetSO decoded, KlangReport report)
        {
            try
            {
                if (target.GetType() != decoded.GetType())
                {
                    report.Add(new KlangIssue(KlangSeverity.Error, KlangIssueCode.DuplicateKey, decoded.Key, "key",
                        "already belongs to a " + KlangJsonTypes.ShortName(target.GetType()) + " at " + AssetDatabase.GetAssetPath(target), target));
                    return KlangError.InvalidArgument;
                }

                // Before the first export, which already gives every node an id for good.
                KlangReferenceIds.Assign(decoded, target);
                // The target may be broken, which is a reason to replace it: its own export errors do not matter here.
                KlangResult<string> now = Export(target), then = Export(decoded, report);
                if (then.IsError) return then.Error;
                if (now.IsOk && now.Value == then.Value) return target;

                string name = target.name;
                Undo.RegisterCompleteObjectUndo(target, "Import Klang JSON");
                EditorUtility.CopySerialized(decoded, target);
                target.name = name;
                target.Invalidate();
                EditorUtility.SetDirty(target);
                AssetDatabase.SaveAssetIfDirty(target);
                return target;
            }
            finally { UnityEngine.Object.DestroyImmediate(decoded); }
        }

        /// <summary>Where a JSON file belongs in a batch, see <see cref="KlangAssetIndex.Rank"/>. A broken file goes first.</summary>
        internal static int Rank(string text)
        {
            try
            {
                KlangJson? type = KlangJson.Parse(text).Find("type");
                return type is { Type: KlangJson.Kind.String } && KlangJsonTypes.Resolve(typeof(KlangAssetSO), type.Text) is { } known ? KlangAssetIndex.Rank(known) : 0;
            }
            catch (KlangJsonException) { return 0; }
        }

        /// <summary>A key as a file path: the same folders, and an underscore for what Windows does not allow in names.</summary>
        internal static string SafePath(string key)
        {
            var path = new StringBuilder(key.Length);
            foreach (char c in key) path.Append(c < ' ' || "<>:\"|?*\\#".IndexOf(c) >= 0 ? '_' : c);
            // Unity ignores names that start with a dot or end with ~.
            string[] parts = path.ToString().Split('/');
            for (int i = 0; i < parts.Length; i++) parts[i] = parts[i].TrimEnd('.', ' ', '~') is { Length: > 0 } part ? (part[0] == '.' ? "_" + part.Substring(1) : part) : "_";
            return string.Join("/", parts);
        }
    }
}
