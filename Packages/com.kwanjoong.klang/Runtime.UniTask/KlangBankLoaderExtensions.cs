#nullable enable
using System;
using System.Threading;
using Cysharp.Threading.Tasks;

namespace Klang
{
    public static class KlangBankLoaderExtensions
    {
        /// <summary>Wait for a ticket on the main thread. Cancellation and failures give the ticket back.</summary>
        public static async UniTask<KlangResult<KlangBankTicket>> LoadAsync(this IKlangBankLoader loader, KlangId bank,
            IProgress<float>? progress = null, CancellationToken cancellation = default)
        {
            cancellation.ThrowIfCancellationRequested();
            var start = loader.Begin(bank);
            if (start.IsError) return start;
            bool keep = false;
            try
            {
                while (true)
                {
                    cancellation.ThrowIfCancellationRequested();
                    var state = loader.Poll(start.Value, out float fraction, out KlangError error);
                    progress?.Report(fraction);
                    if (state == KlangLoadState.Ready) { keep = true; return start; }
                    if (state != KlangLoadState.Loading) return error == KlangError.None ? KlangError.BankNotLoaded : error;
                    await UniTask.Yield(PlayerLoopTiming.Update, cancellation);
                }
            }
            finally { if (!keep) loader.Release(start.Value); }
        }
    }
}
