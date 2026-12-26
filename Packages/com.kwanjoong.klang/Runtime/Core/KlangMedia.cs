#nullable enable
using System;

namespace Klang
{
    /// <summary>How a clip is stored in a build. Auto: up to 0.5 s PCM, up to 10 s ADPCM, longer Vorbis.</summary>
    public enum KlangClipStorage : byte { Auto = 0, PcmInRam = 1, AdpcmInRam = 2, VorbisStream = 3, OpusStream = 4 }

    public enum KlangLoadState : byte { None = 0, Loading = 1, Ready = 2, Failed = 3, Released = 4 }

    /// <summary>One load request. Stale tickets are refused, never dereferenced.</summary>
    public readonly struct KlangBankTicket : IEquatable<KlangBankTicket>
    {
        public readonly int Slot, Generation;
        public KlangBankTicket(int slot, int generation) { Slot = slot; Generation = generation; }
        public bool IsValid => Generation != 0;
        public bool Equals(KlangBankTicket other) => Slot == other.Slot && Generation == other.Generation;
        public override bool Equals(object? obj) => obj is KlangBankTicket other && Equals(other);
        public override int GetHashCode() => (Slot * 397) ^ Generation;
    }

    /// <summary>
    /// Asynchronous bank loading. Main thread only, polled once per frame, no allocation after <see cref="Begin"/>.
    /// The runtime ships a direct-reference loader; the Addressables loader lives in its own assembly.
    /// </summary>
    public interface IKlangBankLoader
    {
        KlangResult<KlangBankTicket> Begin(KlangId bank);
        KlangLoadState Poll(KlangBankTicket ticket, out float progress, out KlangError error);
        /// <summary>Stops its voices with a 20 ms fade, then frees the media once the audio thread has let go of it.</summary>
        KlangResult Release(KlangBankTicket ticket);
    }
}
