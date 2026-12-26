#nullable enable
using System;
using System.Threading;
using Cysharp.Threading.Tasks;

namespace Klang
{
    /// <summary>
    /// <c>await</c> for bank loading. This assembly only exists in projects with the package com.cysharp.unitask 2.5 or newer,
    /// or with the symbol KLANG_UNITASK when UniTask is there as source files.
    /// </summary>
    public static class KlangBankLoaderExtensions
    {
        /// <summary>Finishes when the bank is ready or has failed. Cancelling releases the ticket.</summary>
        public static UniTask<KlangResult<KlangBankTicket>> LoadAsync(this IKlangBankLoader loader, KlangId bank, IProgress<float>? progress = null, CancellationToken cancellation = default)
            => UniTask.FromResult<KlangResult<KlangBankTicket>>(KlangError.NotImplemented);
    }
}
