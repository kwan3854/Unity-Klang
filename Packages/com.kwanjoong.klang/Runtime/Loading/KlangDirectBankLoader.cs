#nullable enable
using Klang.Authoring;
using UnityEngine;

namespace Klang
{
    /// <summary>One direct bank. Use one loader per independently releasable bank.
    /// Engine.Update services all loaders under the same frame budget.</summary>
    public sealed class KlangDirectBankLoader : IKlangBankLoader
    {
        private readonly KlangEngine _engine;
        private readonly KlangBankSO? _asset;
        private readonly KlangCompiledBank? _baked;
        private KlangBankTicket _ticket;
        private KlangMediaUpload? _upload;
#if UNITY_ANDROID && !UNITY_EDITOR
        private KlangAndroidBank? _android;
        private KlangError _failure = KlangError.None;
#endif

        /// <summary>Read the player files by id without loading the source AudioClips.</summary>
        public KlangDirectBankLoader(KlangEngine engine) { _engine = engine; }

        public KlangDirectBankLoader(KlangEngine engine, KlangBankSO bank) { _engine = engine; _asset = bank; }
        public KlangDirectBankLoader(KlangEngine engine, KlangCompiledBank bank) { _engine = engine; _baked = bank; }

        public KlangResult<KlangBankTicket> Begin(KlangId bank)
        {
            if (_upload != null && _upload.State != KlangLoadState.Released) return KlangError.InvalidState;
            if (!bank.IsValid || _engine == null) return KlangError.InvalidArgument;
            KlangCompiledBank? data = _baked;
            if (data == null && _asset == null)
            {
#if UNITY_ANDROID && !UNITY_EDITOR
                if (_android != null) return KlangError.InvalidState;
                _upload = null;
                _failure = KlangError.None;
                _android = new KlangAndroidBank(bank);
                return NextTicket();
#else
                var read = KlangBankFiles.Load(bank);
                if (read.IsError) return read.Error;
                data = read.Value;
#endif
            }
            if (data == null)
            {
                if (_asset == null || _asset.Id != bank) return KlangError.BankNotLoaded;
                var read = KlangBankFiles.Load(_asset);
                if (read.Error == KlangError.AssetNotBaked) read = KlangBankCompiler.Compile(_asset);
                if (read.IsError) return read.Error;
                data = read.Value;
            }
            if (data.Id != bank) return KlangError.BankNotLoaded;
            var started = _engine.BeginMedia(data);
            if (started.IsError) return started.Error;
            _upload = started.Value;
            return NextTicket();
        }

        private KlangBankTicket NextTicket()
        {
            return _ticket = _engine.NextBankTicket();
        }

        public KlangLoadState Poll(KlangBankTicket ticket, out float progress, out KlangError error)
        {
            progress = 0f;
            if (!ticket.IsValid || !ticket.Equals(_ticket)) { error = KlangError.StaleHandle; return KlangLoadState.None; }
#if UNITY_ANDROID && !UNITY_EDITOR
            if (_android != null)
            {
                error = _android.Poll(out var data);
                if (error == KlangError.None && data == null) return KlangLoadState.Loading;
                _android.Dispose();
                _android = null;
                _failure = error;
                if (data != null)
                {
                    var started = _engine.BeginMedia(data);
                    if (started.IsError) _failure = started.Error;
                    else _upload = started.Value;
                }
            }
            if (_upload == null) { error = _failure; return error == KlangError.None ? KlangLoadState.Released : KlangLoadState.Failed; }
#else
            if (_upload == null) { error = KlangError.StaleHandle; return KlangLoadState.None; }
#endif
            progress = _upload.Progress;
            error = _upload.Error;
            return _upload.State;
        }

        public KlangResult Release(KlangBankTicket ticket)
        {
            if (!ticket.IsValid || !ticket.Equals(_ticket)) return KlangError.StaleHandle;
#if UNITY_ANDROID && !UNITY_EDITOR
            if (_upload == null)
            {
                _android?.Dispose();
                _android = null;
                _failure = KlangError.None;
                return KlangResult.Ok;
            }
#else
            if (_upload == null) return KlangError.StaleHandle;
#endif
            _engine.ReleaseMedia(_upload);
            return KlangResult.Ok;
        }
    }
}
