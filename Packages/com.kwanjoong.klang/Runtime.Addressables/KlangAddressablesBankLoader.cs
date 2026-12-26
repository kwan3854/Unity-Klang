#nullable enable
using System;
using UnityEngine;
using UnityEngine.AddressableAssets;
using UnityEngine.ResourceManagement.AsyncOperations;

namespace Klang
{
    /// <summary>Loads two TextAssets, addressed by bank hex id plus .klangbank and .klangmedia.
    /// Optional explicit keys allow arbitrary Addressables layouts.</summary>
    public sealed class KlangAddressablesBankLoader : IKlangBankLoader
    {
        private readonly KlangEngine _engine;
        private readonly object? _bankKey, _mediaKey;
        private AsyncOperationHandle<TextAsset> _binary, _media;
        private KlangBankTicket _ticket;
        private KlangId _bank;
        private KlangLoadState _state;
        private KlangError _error;
        private KlangMediaUpload? _upload;

        public KlangAddressablesBankLoader(KlangEngine engine, object? bankKey = null, object? mediaKey = null)
        {
            _engine = engine;
            _bankKey = bankKey;
            _mediaKey = mediaKey;
        }

        public KlangResult<KlangBankTicket> Begin(KlangId bank)
        {
            if (!bank.IsValid || _engine == null) return KlangError.InvalidArgument;
            if (_state != KlangLoadState.None && _state != KlangLoadState.Released) return KlangError.InvalidState;
            _ticket = _engine.NextBankTicket();
            _bank = bank;
            _error = KlangError.None;
            _state = KlangLoadState.Loading;
            _binary = Addressables.LoadAssetAsync<TextAsset>(_bankKey ?? KlangBankFiles.FileName(bank));
            _media = Addressables.LoadAssetAsync<TextAsset>(_mediaKey ?? bank.Value.ToString("x16") + KlangBankFiles.MediaExtension);
            _binary.Completed += Finished;
            _media.Completed += Finished;
            return _ticket;
        }

        private void Finished(AsyncOperationHandle<TextAsset> handle)
        {
            if (_state != KlangLoadState.Loading || _upload != null || !_binary.IsDone || !_media.IsDone) return;
            if (_binary.Status != AsyncOperationStatus.Succeeded || _media.Status != AsyncOperationStatus.Succeeded)
            { Fail(KlangError.AssetNotBaked); return; }
            var read = KlangBankFiles.Read(_binary.Result, _media.Result);
            if (read.IsError || read.Value.Id != _bank) { Fail(read.IsError ? read.Error : KlangError.CorruptAsset); return; }
            var result = _engine.BeginMedia(read.Value);
            if (result.IsError) { Fail(result.Error); return; }
            _upload = result.Value;
            _upload.Released = Complete;
        }

        private void Fail(KlangError error)
        {
            _error = error;
            _state = KlangLoadState.Failed;
            DropHandles();
        }

        private void DropHandles()
        {
            if (_binary.IsValid()) { _binary.Completed -= Finished; Addressables.Release(_binary); }
            if (_media.IsValid()) { _media.Completed -= Finished; Addressables.Release(_media); }
            _binary = _media = default;
        }

        private void Complete()
        {
            _upload = null;
            _state = KlangLoadState.Released;
            DropHandles();
        }

        public KlangLoadState Poll(KlangBankTicket ticket, out float progress, out KlangError error)
        {
            progress = 0f;
            if (!ticket.IsValid || !ticket.Equals(_ticket)) { error = KlangError.StaleHandle; return KlangLoadState.None; }
            error = _upload?.Error ?? _error;
            if (_upload != null) progress = 0.5f + 0.5f * _upload.Progress;
            else if (_state == KlangLoadState.Loading) progress = 0.25f * (_binary.PercentComplete + _media.PercentComplete);
            return _upload?.State ?? _state;
        }

        public KlangResult Release(KlangBankTicket ticket)
        {
            if (!ticket.IsValid || !ticket.Equals(_ticket)) return KlangError.StaleHandle;
            if (_upload == null) Complete();
            else _engine.ReleaseMedia(_upload);
            return KlangResult.Ok;
        }
    }
}
