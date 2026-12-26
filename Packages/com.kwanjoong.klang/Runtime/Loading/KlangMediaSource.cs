#nullable enable
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using Klang.Authoring;
using Unity.Collections.LowLevel.Unsafe;
using UnityEngine;

namespace Klang.Authoring
{
    public sealed partial class KlangCompiledBank
    {
        // Runtime location only. It never enters the bank checksum or a player manifest.
        internal KlangMediaSource? MediaSource;
    }
}

namespace Klang
{
    /// <summary>Little-endian, 64 bytes. All offsets are relative to the start of the blob.</summary>
    [StructLayout(LayoutKind.Sequential, Pack = 4)]
    internal struct KlangMediaRow
    {
        internal int Clip, Storage, Channels, Rate;
        internal ulong Offset, Bytes, Frames, LoopStart, LoopEnd;
        internal float RmsDb;
        internal uint Flags;
    }

    internal sealed unsafe class KlangMediaSource
    {
        internal const uint Magic = 0x444D4C4B; // KLMD
        internal const int Header = 32, Stride = 64;
        internal readonly KlangMediaRow[] Rows;
        internal readonly byte[]? PathUtf8;
        internal readonly string? FilePath;
        private readonly TextAsset? _asset;

        private KlangMediaSource(KlangMediaRow[] rows, string? file, TextAsset? asset)
        {
            Rows = rows;
            FilePath = file;
            PathUtf8 = file == null ? null : Encoding.UTF8.GetBytes(file + "\0");
            _asset = asset;
        }

        internal bool Borrowed => _asset != null;
        internal byte* Pointer
        {
            get
            {
                if (_asset == null) return null;
                return (byte*)_asset.GetData<byte>().GetUnsafeReadOnlyPtr();
            }
        }

        internal static KlangError Attach(KlangCompiledBank bank, string? file, TextAsset? asset)
        {
            int count = bank.Media.Length;
            if (count == 0) return KlangError.None;
            if (count != bank.Clips.Length || count > 65536 || !BitConverter.IsLittleEndian) return KlangError.CorruptAsset;
            int needed = Header + Stride * count;
            if (asset != null)
            {
                var data = asset.GetData<byte>();
                return Read(bank, new ReadOnlySpan<byte>(data.GetUnsafeReadOnlyPtr(), data.Length), (ulong)data.Length, null, asset);
            }
            if (file == null || !File.Exists(file)) return KlangError.AssetNotBaked;
            try
            {
                using var stream = File.OpenRead(file);
                var table = new byte[needed];
                if (!ReadAll(stream, table, needed)) return KlangError.CorruptAsset;
                return Read(bank, table, (ulong)stream.Length, file, null);
            }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException) { return KlangError.AssetNotBaked; }
        }

        internal static bool ReadAll(Stream stream, byte[] buffer, int count)
        {
            int offset = 0;
            while (offset < count)
            {
                int n = stream.Read(buffer, offset, count - offset);
                if (n <= 0) return false;
                offset += n;
            }
            return true;
        }

        private static KlangError Read(KlangCompiledBank bank, ReadOnlySpan<byte> data, ulong length, string? file, TextAsset? asset)
        {
            int count = bank.Media.Length, needed = Header + Stride * count;
            if (data.Length < needed) return KlangError.CorruptAsset;
            var head = MemoryMarshal.Cast<byte, uint>(data.Slice(0, Header));
            if (head[0] != Magic || head[1] != 1 || head[2] != count || head[3] != Stride ||
                (head[4] | (ulong)head[5] << 32) != bank.Id.Value || (head[6] | (ulong)head[7] << 32) != length) return KlangError.CorruptAsset;
            var rows = MemoryMarshal.Cast<byte, KlangMediaRow>(data.Slice(Header, count * Stride)).ToArray();
            ulong end = (ulong)needed;
            for (int i = 0; i < rows.Length; i++)
            {
                ref readonly var r = ref rows[i];
                if (r.Clip != i || bank.Media[i].Clip != i || r.Storage != (int)bank.Media[i].Storage ||
                    r.Storage < 1 || r.Storage > 4 || r.Channels < 1 || r.Channels > 2 || r.Rate < 8000 || r.Rate > 192000 ||
                    (r.Storage == 4 && r.Rate != 48000) || !float.IsFinite(r.RmsDb) || r.RmsDb > 24f ||
                    (r.Flags != 0 && (r.Storage != 1 || r.Flags != Native.KlangAbi.KLANG_CLIP_FLAG_PITCH_MIPS)) ||
                    r.Frames == 0 || r.Frames > int.MaxValue || r.LoopStart >= r.LoopEnd || r.LoopEnd > r.Frames ||
                    r.Offset < end || (r.Offset & 15) != 0 || r.Offset > length || r.Bytes == 0 || r.Bytes > length - r.Offset ||
                    (r.Storage <= 2 && r.Bytes > int.MaxValue) ||
                    (r.Storage == 1 && r.Bytes != 4 * r.Frames * (uint)r.Channels) ||
                    (r.Storage == 2 && r.Bytes != (r.Frames + 504) / 505 * 256 * (uint)r.Channels)) return KlangError.CorruptAsset;
                end = r.Offset + r.Bytes;
            }
            bank.MediaSource = new KlangMediaSource(rows, file, asset);
            return KlangError.None;
        }
    }
}
