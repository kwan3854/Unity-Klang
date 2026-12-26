#nullable enable
#if UNITY_ANDROID && !UNITY_EDITOR
using System;
using System.IO;
using Klang.Authoring;
using UnityEngine;
using UnityEngine.Networking;

namespace Klang
{
    /// <summary>StreamingAssets in an APK have no file path. DownloadHandlerFile
    /// copies the media without a managed byte array. A partial file is never published.</summary>
    internal sealed class KlangAndroidBank : IDisposable
    {
        private readonly KlangId _id;
        private readonly string _url;
        private UnityWebRequest? _request;
        private KlangCompiledBank? _bank;
        private string? _path, _partial;

        internal KlangAndroidBank(KlangId id)
        {
            _id = id;
            _url = Application.streamingAssetsPath + "/" + KlangBankFiles.Folder + "/" + id.Value.ToString("x16") + KlangBankFiles.MediaExtension;
            _request = UnityWebRequest.Get(KlangBankFiles.PlayerPath(id));
            _request.SendWebRequest();
        }

        internal KlangError Poll(out KlangCompiledBank? bank)
        {
            bank = null;
            if (_request == null) return KlangError.InvalidState;
            if (!_request.isDone) return KlangError.None;
            if (_request.result != UnityWebRequest.Result.Success) return KlangError.AssetNotBaked;
            try
            {
                if (_bank == null)
                {
                    var read = KlangCompiledBank.FromBytes(_request.downloadHandler.data, null);
                    if (read.IsError) return read.Error;
                    if (read.Value.Id != _id) return KlangError.CorruptAsset;
                    _bank = read.Value;
                    if (_bank.Media.Length == 0) { bank = _bank; return KlangError.None; }
                    _request.Dispose();
                    _request = UnityWebRequest.Get(_url + ".sha256");
                    _request.SendWebRequest();
                    return KlangError.None;
                }
                if (_path == null)
                {
                    string hash = _request.downloadHandler.text.Trim();
                    if (hash.Length != 64) return KlangError.CorruptAsset;
                    foreach (char c in hash) if (!Uri.IsHexDigit(c)) return KlangError.CorruptAsset;
                    string folder = Path.Combine(Application.persistentDataPath, KlangBankFiles.Folder);
                    Directory.CreateDirectory(folder);
                    _path = Path.Combine(folder, hash + KlangBankFiles.MediaExtension);
                    if (!File.Exists(_path))
                    {
                        _partial = _path + "." + Guid.NewGuid().ToString("N");
                        _request.Dispose();
                        _request = new UnityWebRequest(_url, "GET") { downloadHandler = new DownloadHandlerFile(_partial) { removeFileOnAbort = true } };
                        _request.SendWebRequest();
                        return KlangError.None;
                    }
                }
                if (_partial != null)
                {
                    _request.Dispose();
                    _request = null;
                    if (!File.Exists(_path)) File.Move(_partial, _path);
                }
                var error = KlangMediaSource.Attach(_bank, _path, null);
                if (error == KlangError.None) bank = _bank;
                return error;
            }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException) { return KlangError.AssetNotBaked; }
        }

        public void Dispose()
        {
            _request?.Dispose();
            _request = null;
            if (_partial != null && File.Exists(_partial)) File.Delete(_partial);
        }
    }
}
#endif
