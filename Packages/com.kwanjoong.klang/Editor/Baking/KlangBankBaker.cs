#nullable enable
using System;
using System.Collections.Generic;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Baking
{
    /// <summary>What a bake wrote.</summary>
    public readonly struct KlangBakeResult
    {
        public readonly string BankKey, BinaryPath, ManifestPath;
        /// <summary>SHA-256 of the sources as JSON, and of the baked file.</summary>
        public readonly string SourceHash, BinaryHash;
        public readonly int Bytes;
        /// <summary>False when both files already had this content; they were then not written.</summary>
        public readonly bool Changed;

        internal KlangBakeResult(string bankKey, string binaryPath, string manifestPath, string sourceHash, string binaryHash, int bytes, bool changed)
        {
            BankKey = bankKey; BinaryPath = binaryPath; ManifestPath = manifestPath; SourceHash = sourceHash; BinaryHash = binaryHash; Bytes = bytes; Changed = changed;
        }
    }

    /// <summary>
    /// Writes a bank as one binary file plus a readable manifest. The same content gives the same bytes, whatever the order of
    /// the lists and however often it runs, and a second bake writes nothing. The files belong in <c>Library/</c> and in the
    /// player, never in the repository.
    /// </summary>
    public static class KlangBankBaker
    {
        public const string DefaultFolder = "Library/Klang/Banks";
        public const string BinaryExtension = ".klangbank", ManifestExtension = ".manifest.json";
        public const int ManifestVersion = 1;

        /// <summary>The file name of a bank: its id, so any key is safe on any file system and the runtime can compute it.</summary>
        public static string FileName(KlangId bank) => bank.Value.ToString("x16");

        /// <summary>Refuses a bank with any error in it or in what it refers to. Nothing is written then.</summary>
        public static KlangResult<KlangBakeResult> Bake(KlangBankSO bank, string? folder = null, KlangReport? report = null)
        {
            if (bank == null) return KlangError.BankNotLoaded;
            report ??= new KlangReport();
            var sources = new List<(KlangAssetSO Asset, string Json)>();
            if (!KlangProjectValidator.ValidateBank(bank, report, sources)) return KlangError.AssetNotBaked;

            KlangResult<KlangCompiledBank> compiled = KlangBankCompiler.Compile(bank);
            if (compiled.IsError) return compiled.Error;
            byte[] binary = compiled.Value.ToBytes();
            string binaryHash = Hash(binary), sourceHash = SourceHash(sources);
            string manifest = Manifest(bank, sources, compiled.Value, binary.Length, binaryHash, sourceHash);

            folder = string.IsNullOrEmpty(folder) ? DefaultFolder : folder!;
            string name = Path.Combine(folder, FileName(bank.Id));
            try
            {
                Directory.CreateDirectory(folder);
                bool changed = WriteIfDifferent(name + BinaryExtension, binary);
                changed |= WriteIfDifferent(name + ManifestExtension, Encoding.UTF8.GetBytes(manifest));
                return new KlangBakeResult(bank.Key, name + BinaryExtension, name + ManifestExtension, sourceHash, binaryHash, binary.Length, changed);
            }
            catch (Exception error) when (error is IOException || error is UnauthorizedAccessException)
            {
                report.Add(new KlangIssue(KlangSeverity.Error, KlangIssueCode.FileAccess, bank.Key, "", error.Message, bank));
                return KlangError.InvalidState;
            }
        }

        /// <summary>Bakes every bank of the project. Keeps going after a broken bank, so one run reports all problems.</summary>
        public static KlangResult BakeAll(List<KlangBakeResult> results, string? folder = null, KlangReport? report = null)
        {
            report ??= new KlangReport();
            KlangAssetIndex index = KlangAssetIndex.Build();
            index.CheckKeys(report);
            foreach (KlangAssetSO asset in index.Assets)
                if (asset is KlangBankSO bank && Bake(bank, folder, report).TryGetValue(out KlangBakeResult result)) results.Add(result);
            return report.HasErrors ? KlangResult.Fail(KlangError.AssetNotBaked) : KlangResult.Ok;
        }

        /// <summary>Reads a baked file back as the runtime does, with the clips of its bank.</summary>
        public static KlangResult<KlangCompiledBank> Load(string binaryPath, KlangBankSO bank)
        {
            if (bank == null || !File.Exists(binaryPath)) return KlangError.AssetNotBaked;
            return KlangCompiledBank.FromBytes(File.ReadAllBytes(binaryPath), KlangBankCompiler.CollectClips(bank));
        }

        private static bool WriteIfDifferent(string path, byte[] content)
        {
            if (File.Exists(path) && ((ReadOnlySpan<byte>)File.ReadAllBytes(path)).SequenceEqual(content)) return false;
            File.WriteAllBytes(path, content);
            return true;
        }

        private static string Manifest(KlangBankSO bank, List<(KlangAssetSO Asset, string Json)> sources, KlangCompiledBank compiled, int bytes, string binaryHash, string sourceHash)
        {
            KlangJson assets = KlangJson.Array(), clips = KlangJson.Array();
            foreach ((KlangAssetSO asset, string json) in sources)
            {
                assets.Items.Add(KlangJson.Object().Add("type", KlangJsonTypes.ShortName(asset.GetType())).Add("key", asset.Key).Add("id", FileName(asset.Id))
                    .Add("guid", Guid(asset)).Add("sha256", Hash(Encoding.UTF8.GetBytes(json))));
            }

            // A row number is all that the baked file says about a clip.
            foreach (AudioClip? clip in compiled.Clips)
                clips.Items.Add(KlangJson.Object().Add("guid", clip == null ? "" : Guid(clip)).Add("path", clip == null ? "" : KlangAssetPath.Of(clip) ?? ""));

            return KlangJson.Object().Add("manifest", ManifestVersion).Add("format", KlangCompiledBank.FormatVersion).Add("bank", bank.Key).Add("id", FileName(bank.Id))
                .Add("bytes", bytes).Add("binarySha256", binaryHash).Add("sourceSha256", sourceHash).Add("assets", assets).Add("clips", clips).Write();
        }

        private static string Guid(UnityEngine.Object asset) => AssetDatabase.AssetPathToGUID(AssetDatabase.GetAssetPath(asset));

        private static string SourceHash(List<(KlangAssetSO Asset, string Json)> sources)
        {
            var all = new StringBuilder();
            foreach ((KlangAssetSO _, string json) in sources) all.Append(json);
            return Hash(Encoding.UTF8.GetBytes(all.ToString()));
        }

        private static string Hash(byte[] bytes)
        {
            using SHA256 sha = SHA256.Create();
            var text = new StringBuilder(64);
            foreach (byte value in sha.ComputeHash(bytes)) text.Append(value.ToString("x2"));
            return text.ToString();
        }
    }
}
