#nullable enable
#pragma warning disable UAC0009 // Unity 7 has no DEVELOPMENT_BUILD: there UNITY_ENABLE_CHECKS decides
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;

namespace Klang.LiveLink
{
    /// <summary>CRC-32 as in zip files (ISO-HDLC): "123456789" gives 0xCBF43926.</summary>
    internal static class KlangLinkCrc
    {
        private static readonly uint[] Table = Build();

        private static uint[] Build()
        {
            var table = new uint[256];
            for (uint i = 0; i < 256; i++)
            {
                uint value = i;
                for (int bit = 0; bit < 8; bit++) value = (value & 1) != 0 ? value >> 1 ^ 0xEDB88320u : value >> 1;
                table[i] = value;
            }

            return table;
        }

        internal static uint Of(ReadOnlySpan<byte> bytes)
        {
            uint[] table = Table;
            uint value = 0xFFFFFFFFu;
            for (int i = 0; i < bytes.Length; i++) value = value >> 8 ^ table[(byte)(value ^ bytes[i])];
            return ~value;
        }
    }

    /// <summary>Milliseconds since this process first asked.</summary>
    internal static class KlangLinkClock
    {
        private static readonly long Started = Stopwatch.GetTimestamp();
        internal static double Seconds => (Stopwatch.GetTimestamp() - Started) / (double)Stopwatch.Frequency;
        internal static uint Milliseconds => (uint)(long)(Seconds * 1000.0);
    }

    /// <summary>Puts frames one after another into a fixed buffer. One that does not fit leaves no trace.</summary>
    internal sealed class KlangLinkWriter
    {
        internal readonly byte[] Buffer;
        private int _frame = -1; // where the open one starts
        private bool _overflow;

        internal KlangLinkWriter(int capacity) => Buffer = new byte[capacity];

        internal int Length { get; private set; }
        internal bool IsEmpty => Length == 0;
        /// <summary>Room for the payload of the open frame.</summary>
        internal Span<byte> Free => Buffer.AsSpan(Length);

        internal void Clear() { Length = 0; _frame = -1; _overflow = false; }

        internal void Begin(KlangLinkMessage type, int flags = 0)
        {
            _frame = Length;
            _overflow = Length + KlangLinkHeader.Size > Buffer.Length;
            if (_overflow) return;
            var header = new KlangLinkHeader { Magic = KlangLinkHeader.MagicValue, Version = KlangLinkHeader.ProtocolVersion, Type = type, Flags = (ushort)Math.Min(flags, ushort.MaxValue) };
            MemoryMarshal.Write(Free, ref header);
            Length += KlangLinkHeader.Size;
        }

        internal unsafe void Write<T>(in T value) where T : unmanaged
        {
            int size = sizeof(T);
            if (_overflow || size > Buffer.Length - Length) { _overflow = true; return; }
            T copy = value;
            MemoryMarshal.Write(Free, ref copy);
            Length += size;
        }

        internal void Write(ReadOnlySpan<byte> bytes)
        {
            if (_overflow || bytes.Length > Buffer.Length - Length) { _overflow = true; return; }
            bytes.CopyTo(Free);
            Length += bytes.Length;
        }

        private ref KlangLinkHeader HeaderAt(int at) => ref MemoryMarshal.Cast<byte, KlangLinkHeader>(Buffer.AsSpan(at, KlangLinkHeader.Size))[0];

        /// <summary>Counts bytes that the caller has put into <see cref="Free"/>.</summary>
        internal void Advance(int bytes) => Length += Math.Max(0, Math.Min(bytes, Buffer.Length - Length));

        /// <summary>Closes the frame: length, checksum, time. False if it did not fit; it is gone then.</summary>
        internal bool End()
        {
            int start = _frame;
            _frame = -1;
            if (start < 0) return false;
            if (_overflow) { Length = start; _overflow = false; return false; }
            ref KlangLinkHeader header = ref HeaderAt(start);
            header.Length = (uint)(Length - start - KlangLinkHeader.Size);
            header.Crc32 = KlangLinkCrc.Of(Buffer.AsSpan(start + KlangLinkHeader.Size, (int)header.Length));
            header.TimeMs = KlangLinkClock.Milliseconds;
            return true;
        }

        internal bool Add<T>(KlangLinkMessage type, in T payload) where T : unmanaged { Begin(type); Write(payload); return End(); }
        internal bool Add(KlangLinkMessage type, ReadOnlySpan<byte> payload) { Begin(type); Write(payload); return End(); }

        /// <summary>
        /// Numbers all frames right before they leave. Ticks are filled by one thread and answers by another, and only the one
        /// that sends knows the order.
        /// </summary>
        /// <param name="from">Where the first frame without a number starts.</param>
        internal void Number(ref uint sequence, int from = 0)
        {
            for (int at = from; at + KlangLinkHeader.Size <= Length;)
            {
                ref KlangLinkHeader header = ref HeaderAt(at);
                header.Sequence = ++sequence;
                at += KlangLinkHeader.Size + (int)header.Length;
            }
        }
    }

    internal enum KlangLinkRead { Nothing, Frame, Damaged, Broken }

    /// <summary>
    /// Takes a stream of bytes apart into frames. It trusts nothing: a header is checked before its payload counts, a
    /// payload that is too long for its type is never stored, and what follows a wrong header is never looked at.
    /// </summary>
    internal sealed class KlangLinkReader
    {
        private readonly byte[] _buffer;
        private readonly bool _numbered;
        private int _start, _end;
        private uint _skip, _sequence;

        /// <param name="capacity">Bytes of the longest frame this side has a use for.</param>
        /// <param name="numbered">Whether a gap in the sequence is an error.</param>
        internal KlangLinkReader(int capacity, bool numbered = true) { _buffer = new byte[capacity]; _numbered = numbered; }

        /// <summary>Why the stream is <see cref="KlangLinkRead.Broken"/> or the last frame <see cref="KlangLinkRead.Damaged"/>.</summary>
        internal string Problem { get; private set; } = "";
        internal byte[] Buffer => _buffer;
        internal int FreeStart => _end;
        internal int FreeLength => _buffer.Length - _end;

        internal void Reset() { _start = _end = 0; _skip = _sequence = 0; Problem = ""; }
        /// <summary>Counts bytes that were received into <see cref="Buffer"/>.</summary>
        internal void Received(int bytes) => _end += bytes;

        /// <summary>
        /// The next whole frame. <paramref name="payload"/> is good until the next call. After
        /// <see cref="KlangLinkRead.Damaged"/> the stream goes on; after <see cref="KlangLinkRead.Broken"/> it does not.
        /// </summary>
        internal KlangLinkRead Next(out KlangLinkHeader header, out ReadOnlySpan<byte> payload)
        {
            header = default;
            payload = default;
            while (true)
            {
                if (_skip > 0)
                {
                    int step = (int)Math.Min(_skip, (uint)(_end - _start));
                    _start += step;
                    _skip -= (uint)step;
                    if (_skip > 0) { Compact(); return KlangLinkRead.Nothing; }
                }

                if (_end - _start < KlangLinkHeader.Size) { Compact(); return KlangLinkRead.Nothing; }
                header = MemoryMarshal.Read<KlangLinkHeader>(_buffer.AsSpan(_start));
                if (header.Magic != KlangLinkHeader.MagicValue) return Break("this is not a Klang link");
                if (header.Version != KlangLinkHeader.ProtocolVersion) return Break("the other side speaks another version of the protocol");
                if (header.Length > KlangLinkHeader.MaxPayload) return Break("a frame is longer than allowed");
                if (_numbered && header.Sequence != _sequence + 1) return Break("a frame is missing");
                bool fits = KlangLinkRules.Accepts(header.Type, header.Length, out bool known);
                if (known && fits && header.Length + KlangLinkHeader.Size > _buffer.Length) fits = false; // nothing for this side
                if (!known || !fits)
                {
                    _sequence = header.Sequence;
                    _start += KlangLinkHeader.Size;
                    _skip = header.Length;
                    if (!known) continue;
                    Problem = "the length does not fit the type";
                    return KlangLinkRead.Damaged;
                }

                if (_end - _start < KlangLinkHeader.Size + (int)header.Length) { Compact(); return KlangLinkRead.Nothing; }
                _sequence = header.Sequence;
                payload = _buffer.AsSpan(_start + KlangLinkHeader.Size, (int)header.Length);
                _start += KlangLinkHeader.Size + (int)header.Length;
                if (KlangLinkCrc.Of(payload) == header.Crc32) return KlangLinkRead.Frame;
                payload = default;
                Problem = "the checksum is wrong";
                return KlangLinkRead.Damaged;
            }
        }

        private KlangLinkRead Break(string problem) { Problem = problem; return KlangLinkRead.Broken; }

        /// <summary>Moves the rest to the front, so that the next frame always finds room.</summary>
        private void Compact()
        {
            if (_start == 0) return;
            System.Buffer.BlockCopy(_buffer, _start, _buffer, 0, _end - _start);
            _end -= _start;
            _start = 0;
        }
    }
}
#endif
