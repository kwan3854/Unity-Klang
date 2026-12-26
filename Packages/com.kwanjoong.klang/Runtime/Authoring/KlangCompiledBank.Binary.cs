#nullable enable
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>
    /// The baked file: a 32-byte header, one 16-byte entry per table, then the raw rows, little-endian and 8-byte aligned.
    /// It holds no times, paths or machine names. Clips stay Unity assets; the file refers to them by row.
    /// </summary>
    public sealed partial class KlangCompiledBank
    {
        /// <summary>Raise it with every change to a row struct or to the list in <see cref="Visit{T}"/>.</summary>
        public const int FormatVersion = 2;
        private const uint Magic = 0x4B424C4Bu; // "KLBK"
        private const int HeaderBytes = 32, EntryBytes = 16;

        private interface IVisitor { void Table<T>(ref T[] rows) where T : unmanaged; }

        /// <summary>The one list of tables, used for writing and for reading.</summary>
        private void Visit<TVisitor>(ref TVisitor visitor) where TVisitor : struct, IVisitor
        {
            visitor.Table(ref _info);
            visitor.Table(ref _events);
            visitor.Table(ref _nodes);
            visitor.Table(ref _samples);
            visitor.Table(ref _randoms);
            visitor.Table(ref _sequences);
            visitor.Table(ref _switches);
            visitor.Table(ref _blends);
            visitor.Table(ref _timelines);
            visitor.Table(ref _timelineClips);
            visitor.Table(ref _modals);
            visitor.Table(ref _continuous);
            visitor.Table(ref _rtpcs);
            visitor.Table(ref _attenuations);
            visitor.Table(ref _matrix);
            visitor.Table(ref _buses);
            visitor.Table(ref _rack);
            visitor.Table(ref _snapshots);
            visitor.Table(ref _overrides);
            visitor.Table(ref _tracks);
            visitor.Table(ref _stems);
            visitor.Table(ref _segments);
            visitor.Table(ref _transitions);
            visitor.Table(ref _stingers);
            visitor.Table(ref _surfaces);
            visitor.Table(ref _shuffles);
            visitor.Table(ref _routes);
            visitor.Table(ref _modulators);
            visitor.Table(ref _parameters);
            visitor.Table(ref _hdr);
            visitor.Table(ref _polyphonyGroups);
            visitor.Table(ref _media);
            visitor.Table(ref _links);
            visitor.Table(ref _ints);
            visitor.Table(ref _values);
            visitor.Table(ref _ids);
            visitor.Table(ref _modes);
            visitor.Table(ref _curvePoints);
            visitor.Table(ref _rolloffPoints);
        }

        /// <summary>The same bank always gives the same bytes.</summary>
        public byte[] ToBytes()
        {
            var writer = new Writer { Entries = new List<uint>(), Data = new List<byte>() };
            Visit(ref writer);
            int tables = writer.Entries.Count / 3, dataStart = Align(HeaderBytes + tables * EntryBytes);
            var bytes = new byte[dataStart + writer.Data.Count];
            Span<uint> head = MemoryMarshal.Cast<byte, uint>(new Span<byte>(bytes, 0, HeaderBytes + tables * EntryBytes));
            for (int i = 0; i < tables; i++)
            {
                int entry = (HeaderBytes + i * EntryBytes) / 4;
                head[entry] = (uint)i;
                head[entry + 1] = writer.Entries[i * 3];
                head[entry + 2] = writer.Entries[i * 3 + 1];
                head[entry + 3] = writer.Entries[i * 3 + 2] + (uint)dataStart;
            }

            writer.Data.CopyTo(bytes, dataStart);
            head[0] = Magic; head[1] = FormatVersion; head[2] = (uint)tables; head[3] = (uint)bytes.Length;
            head[4] = (uint)_clips.Length;
            ulong hash = Checksum(bytes);
            head[6] = (uint)hash; head[7] = (uint)(hash >> 32);
            return bytes;
        }

        /// <summary>
        /// Reads a baked file. <paramref name="clips"/> comes from <see cref="KlangBankCompiler.CollectClips"/> for the same bank and
        /// may be null when only the numbers matter. Refuses another format, a damaged file and a clip list of another length.
        /// </summary>
        public static KlangResult<KlangCompiledBank> FromBytes(ReadOnlySpan<byte> bytes, AudioClip?[]? clips)
        {
            if (!BitConverter.IsLittleEndian) return KlangError.PlatformNotSupported;
            if (bytes.Length < HeaderBytes) return KlangError.CorruptAsset;
            // Copying makes the reads aligned wherever the caller got the bytes from.
            byte[] copy = bytes.ToArray();
            ReadOnlySpan<uint> head = MemoryMarshal.Cast<byte, uint>(new ReadOnlySpan<byte>(copy, 0, HeaderBytes));
            if (head[0] != Magic) return KlangError.CorruptAsset;
            if (head[1] != FormatVersion) return KlangError.UnsupportedFormat;
            if (head[3] != (uint)copy.Length || head[2] > 256u || HeaderBytes + head[2] * EntryBytes > (uint)copy.Length) return KlangError.CorruptAsset;
            if ((head[6] | ((ulong)head[7] << 32)) != Checksum(copy)) return KlangError.CorruptAsset;
            if (clips != null && (uint)clips.Length != head[4]) return KlangError.CorruptAsset;

            var bank = new KlangCompiledBank { _clips = clips ?? new AudioClip?[head[4]] };
            var reader = new Reader { Bytes = copy, Tables = (int)head[2], Error = KlangError.None };
            bank.Visit(ref reader);
            if (reader.Error == KlangError.None && (reader.Next != reader.Tables || bank._info.Length != 1 || bank._matrix.Length != KlangMatrixTable.Length)) reader.Error = KlangError.UnsupportedFormat;
            return reader.Error == KlangError.None ? KlangResult<KlangCompiledBank>.Ok(bank.Seal()) : reader.Error;
        }

        private static int Align(int offset) => (offset + 7) & ~7;

        /// <summary>FNV-1a over everything but the checksum itself.</summary>
        private static ulong Checksum(byte[] bytes)
        {
            ulong hash = KlangId.FnvOffsetBasis;
            for (int i = 0; i < bytes.Length; i++)
                if (i < 24 || i >= HeaderBytes) hash = unchecked((hash ^ bytes[i]) * KlangId.FnvPrime);
            return hash;
        }

        private struct Writer : IVisitor
        {
            internal List<uint> Entries;
            internal List<byte> Data;

            public unsafe void Table<T>(ref T[] rows) where T : unmanaged
            {
                ReadOnlySpan<byte> raw = MemoryMarshal.AsBytes(new ReadOnlySpan<T>(rows));
                Entries.Add((uint)sizeof(T));
                Entries.Add((uint)rows.Length);
                Entries.Add((uint)Data.Count);
                foreach (byte value in raw) Data.Add(value);
                while ((Data.Count & 7) != 0) Data.Add(0);
            }
        }

        private struct Reader : IVisitor
        {
            internal byte[] Bytes;
            internal int Tables, Next;
            internal KlangError Error;

            public unsafe void Table<T>(ref T[] rows) where T : unmanaged
            {
                if (Error != KlangError.None) return;
                if (Next >= Tables) { Error = KlangError.UnsupportedFormat; return; }
                ReadOnlySpan<uint> entry = MemoryMarshal.Cast<byte, uint>(new ReadOnlySpan<byte>(Bytes, HeaderBytes + Next * EntryBytes, EntryBytes));
                ulong size = entry[1], end = entry[3] + size * entry[2];
                if (entry[0] != (uint)Next++) { Error = KlangError.CorruptAsset; return; }
                if (size != (ulong)sizeof(T)) { Error = KlangError.UnsupportedFormat; return; }
                if (end > (ulong)Bytes.Length) { Error = KlangError.CorruptAsset; return; }
                rows = MemoryMarshal.Cast<byte, T>(new ReadOnlySpan<byte>(Bytes, (int)entry[3], (int)(size * entry[2]))).ToArray();
            }
        }
    }
}
