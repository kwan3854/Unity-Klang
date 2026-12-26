#nullable enable
using System;
using System.IO;
using Klang.Authoring;
using UnityEngine;

namespace Klang
{
    /// <summary>
    /// The baked banks of a player. The build writes each bank of the project to <c>StreamingAssets/Klang/&lt;id&gt;.klangbank</c>;
    /// reading one skips every curve, graph and matrix that was already worked out. Clips stay Unity assets, so the bank
    /// asset is needed as well.
    /// </summary>
    public static class KlangBankFiles
    {
        /// <summary>The folder below StreamingAssets.</summary>
        public const string Folder = "Klang";
        public const string Extension = ".klangbank";

        /// <summary>The id of the bank, so any key is safe on any file system.</summary>
        public static string FileName(KlangId bank) => bank.Value.ToString("x16") + Extension;

        public static string PlayerPath(KlangId bank) => Application.streamingAssetsPath + "/" + Folder + "/" + FileName(bank);

        /// <summary>
        /// The file that belongs to this bank in the player. Where StreamingAssets are not files, on Android and the web, the
        /// answer is <see cref="KlangError.AssetNotBaked"/>; then give the bank itself to the engine, which plays the same.
        /// </summary>
        public static KlangResult<KlangCompiledBank> Load(KlangBankSO bank) => bank != null ? Read(PlayerPath(bank.Id), bank) : KlangError.BankNotLoaded;

        /// <summary>Reads a baked file from anywhere, for example from <c>Library/Klang/Banks</c> in a test on a build machine.</summary>
        public static KlangResult<KlangCompiledBank> Read(string path, KlangBankSO bank)
        {
            if (bank == null) return KlangError.BankNotLoaded;
            byte[] bytes;
            try
            {
                if (!File.Exists(path)) return KlangError.AssetNotBaked;
                bytes = File.ReadAllBytes(path);
            }
            catch (Exception error) when (error is IOException || error is UnauthorizedAccessException) { return KlangError.AssetNotBaked; }

            KlangResult<KlangCompiledBank> read = KlangCompiledBank.FromBytes(bytes, KlangBankCompiler.CollectClips(bank));
            return read.IsOk && read.Value.Id != bank.Id ? KlangError.CorruptAsset : read;
        }
    }
}
