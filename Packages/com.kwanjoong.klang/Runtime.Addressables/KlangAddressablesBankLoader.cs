#nullable enable
namespace Klang
{
    /// <summary>
    /// Loads banks through Addressables. This assembly only exists in projects with com.unity.addressables 2.0 or newer.
    /// </summary>
    public sealed class KlangAddressablesBankLoader : IKlangBankLoader
    {
        public KlangResult<KlangBankTicket> Begin(KlangId bank) => KlangError.NotImplemented;

        public KlangLoadState Poll(KlangBankTicket ticket, out float progress, out KlangError error)
        {
            progress = 0f;
            error = KlangError.NotImplemented;
            return KlangLoadState.None;
        }

        public KlangResult Release(KlangBankTicket ticket) => KlangError.NotImplemented;
    }
}
