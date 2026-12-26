#nullable enable
using System;
using System.IO;
using Klang.Authoring;
using UnityEngine;
using Unity.Collections;

namespace Klang
{
    /// <summary>
    /// The baked banks of a player. The build writes each bank of the project to <c>StreamingAssets/Klang/&lt;id&gt;.klangbank</c>;
    /// a companion .klangmedia holds the audio. Loading by id needs no source AudioClips.
    /// </summary>
    public static class KlangBankFiles
    {
        /// <summary>The folder below StreamingAssets.</summary>
        public const string Folder = "Klang";
        public const string Extension = ".klangbank";
        public const string MediaExtension = ".klangmedia";

        /// <summary>Load a baked pair from an AssetBundle. Keep both TextAssets loaded until release.</summary>
        public static KlangResult<KlangCompiledBank> Read(TextAsset binary, TextAsset media)
        {
            if (binary == null || media == null) return KlangError.AssetNotBaked;
            var read = KlangCompiledBank.FromBytes(binary.GetData<byte>().AsReadOnlySpan(), null);
            if (read.IsError) return read.Error;
            KlangError result = KlangMediaSource.Attach(read.Value, null, media);
            return result == KlangError.None ? read : result;
        }

        /// <summary>The id of the bank, so any key is safe on any file system.</summary>
        public static string FileName(KlangId bank) => bank.Value.ToString("x16") + Extension;

        public static string PlayerPath(KlangId bank) => Application.streamingAssetsPath + "/" + Folder + "/" + FileName(bank);

        /// <summary>
        /// The file that belongs to this bank in the player. Where StreamingAssets are not files, on Android and the web, the
        /// answer is <see cref="KlangError.AssetNotBaked"/>; then give the bank itself to the engine, which plays the same.
        /// </summary>
        public static KlangResult<KlangCompiledBank> Load(KlangBankSO bank) => bank != null ? Read(PlayerPath(bank.Id), bank) : KlangError.BankNotLoaded;

        public static KlangResult<KlangCompiledBank> Load(KlangId bank)
        {
            if (!bank.IsValid) return KlangError.InvalidId;
            string path = PlayerPath(bank);
            try
            {
                if (!File.Exists(path)) return KlangError.AssetNotBaked;
                var read = KlangCompiledBank.FromBytes(File.ReadAllBytes(path), null);
                if (read.IsError) return read;
                if (read.Value.Id != bank) return KlangError.CorruptAsset;
                var error = KlangMediaSource.Attach(read.Value, Path.ChangeExtension(path, MediaExtension), null);
                return error == KlangError.None ? read : error;
            }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException) { return KlangError.AssetNotBaked; }
        }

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
            if (read.IsError) return read;
            if (read.Value.Id != bank.Id) return KlangError.CorruptAsset;
            KlangError result = KlangMediaSource.Attach(read.Value, Path.ChangeExtension(path, MediaExtension), null);
            return result == KlangError.None ? read : result;
        }
    }
}
