#nullable enable
using System;
using System.Runtime.InteropServices;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    /// <summary>How the sound field becomes two ears.</summary>
    public enum KlangSoundfieldDecoder : byte
    {
        /// <summary>Exact timing below 2 kHz and exact loudness above. The default.</summary>
        MagnitudeLeastSquares = 0,
        /// <summary>Virtual loudspeakers, for comparison.</summary>
        DualBand = 1,
    }

    /// <summary>
    /// One sound field for all 3D sounds on headphones. It costs nearly the same for 10 sounds as for 100; the loudest ones
    /// keep a filter of their own, which places them more exactly. Speakers and 2D sounds do not notice.
    /// </summary>
    [Serializable]
    public struct KlangSoundfieldSettings
    {
        [Range(0, 2), Tooltip("0 filters every 3D sound on its own. 2 places sounds better than 1 and costs a little more")] public int Order;
        public KlangSoundfieldDecoder Decoder;
        [Tooltip("Length of the filters at 48 kHz: 64, 128 or 256")] public int FilterTaps;
        [Range(0, 32), Tooltip("The loudest sounds that keep a filter of their own")] public int DirectVoices;
        [Range(0, 256), Tooltip("The loudest sounds with early reflections")] public int ReflectionVoices;
        [Tooltip("Reflections come from where the walls are, instead of from left and right")] public bool DirectionalReflections;

        public static KlangSoundfieldSettings Default => new KlangSoundfieldSettings
        {
            Order = 2, Decoder = KlangSoundfieldDecoder.MagnitudeLeastSquares, FilterTaps = 128, DirectVoices = 8, ReflectionVoices = 64, DirectionalReflections = true,
        };
    }

    // Binaural soundfield and measured heads. The hooks are in KlangEngine.Features.cs.
    public sealed unsafe partial class KlangEngine
    {
        private KlangSoundfieldSettings _soundfield;
        private bool _soundfieldChosen;
        private byte[]? _head; // survives a restart of the engine, like bus gains do
        private bool _headWaits; // the command queue was full

        /// <summary>What is in effect. At the start that is the default with <see cref="KlangEngineConfig.soundfieldOrder"/>.</summary>
        public KlangSoundfieldSettings Soundfield => _soundfield;

        /// <summary>
        /// Switches the sound field on, off or over, without a gap in sounds that play. Takes memory on first use. Fails with
        /// <see cref="KlangError.NotImplemented"/> if the native library is too old; everything then sounds as before.
        /// <see cref="KlangError.CommandQueueFull"/> says that the memory of earlier changes is still in use; the same call works
        /// a few audio blocks later.
        /// </summary>
        public KlangResult SetSoundfield(in KlangSoundfieldSettings settings)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            KlangResult done = SendSoundfield(settings);
            if (done.IsError) return done;
            bool resend = _headWaits || settings.Order != _soundfield.Order;
            (_soundfield, _soundfieldChosen) = (settings, true);
            // Another order needs another table of the same head.
            if (resend && settings.Order > 0 && _head != null) done = SendHead(_head);
            _headWaits = done.Error == KlangError.CommandQueueFull;
            CountNativeBytes();
            return done;
        }

        /// <summary>
        /// Listens through a measured head: an imported .sofa or .klhr file. Null goes back to the built-in head. Works with the
        /// sound field only, and waits while that is off. Fails with <see cref="KlangError.UnsupportedFormat"/> if the file
        /// has no table for the sample rate and the order in use, which leaves the head as it was.
        /// </summary>
        public KlangResult SetHead(TextAsset? head) => head != null ? SetHead(head.GetData<byte>().AsReadOnlySpan()) : SetHead(default(ReadOnlySpan<byte>));

        /// <summary>As above, with the bytes of one or more .klhr files after each other. They are copied.</summary>
        public KlangResult SetHead(ReadOnlySpan<byte> tables)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (!Has(KlangAbi.KLANG_CAP_HRTF_TABLE)) return KlangError.NotImplemented;
            byte[]? copy = tables.IsEmpty ? null : tables.ToArray();
            KlangResult done = SendHead(copy);
            if (done.IsError) return done;
            (_head, _headWaits) = (copy, false);
            CountNativeBytes();
            return done;
        }

        partial void StartSoundfield()
        {
            if (!_soundfieldChosen)
            {
                _soundfield = KlangSoundfieldSettings.Default;
                _soundfield.Order = _config.soundfieldOrder;
            }

            if (_soundfield.Order == 0) return;
            KlangResult done = SendSoundfield(_soundfield);
            if (done.IsOk && _head != null) done = SendHead(_head); // the device may have another sample rate now
            if (done.IsError) KlangLog.Failure(done.Error, "The sound field");
            CountNativeBytes();
        }

        private KlangResult SendSoundfield(in KlangSoundfieldSettings settings)
        {
            if (settings.Order < 0 || settings.DirectVoices < 0 || settings.ReflectionVoices < 0 || settings.FilterTaps < 0) return KlangError.InvalidArgument;
            if (!Has(KlangAbi.KLANG_CAP_SOUNDFIELD)) return settings.Order == 0 ? KlangResult.Ok : KlangError.NotImplemented;
            NativeSoundfieldConfig native;
            _api.SoundfieldDefault(&native);
            native.order = (uint)settings.Order;
            native.decode_mode = (uint)settings.Decoder;
            native.taps = (uint)settings.FilterTaps;
            native.direct_voices = (uint)settings.DirectVoices;
            native.reflection_order = settings.DirectionalReflections ? 1u : 0u;
            native.reflection_voices = (uint)settings.ReflectionVoices;
            return KlangResult.FromNative(_api.SetSoundfield(_engine, &native));
        }

        /// <summary>Sends the table that fits, or none for the built-in head.</summary>
        private KlangResult SendHead(ReadOnlySpan<byte> tables)
        {
            if (tables.IsEmpty) return KlangResult.FromNative(_api.SetHrtfTable(_engine, null, null, 0));
            KlangError error = KlangHeadFile.Find(tables, (uint)_sampleRate, (uint)_soundfield.Order, out KlangHeadTable table);
            if (error != KlangError.None || _soundfield.Order == 0) return error == KlangError.None ? KlangResult.Ok : error;
            fixed (byte* bytes = tables) return KlangResult.FromNative(_api.SetHrtfTable(_engine, &table.Desc, (float*)(bytes + table.Offset), table.Count));
        }

        private void CountNativeBytes()
        {
            NativeEngineInfo info;
            if (_api.Info(_engine, &info) == KlangAbi.KLANG_STATUS_OK) _nativeBytes = (long)info.memory_bytes;
        }
    }

    /// <summary>One table inside a .klhr file.</summary>
    internal struct KlangHeadTable
    {
        public NativeHrtfTableDesc Desc;
        /// <summary>First byte of the coefficients, and how many floats there are.</summary>
        public int Offset;
        public uint Count;
    }

    /// <summary>
    /// Reads what <c>klang-bake hrtf</c> writes (SPEC_04 section 2.7): 64 bytes of header, then the coefficients. An imported
    /// asset holds several of them after each other, one for each sample rate and order.
    /// </summary>
    internal static class KlangHeadFile
    {
        internal const int HeaderBytes = 64;
        private const uint Magic = 0x52484C4B, Format = 1; // "KLHR"

        /// <summary>Reads the table that starts at <paramref name="at"/> and moves on to the next one.</summary>
        internal static unsafe bool Read(ReadOnlySpan<byte> file, ref int at, out KlangHeadTable table)
        {
            table = default;
            if (at < 0 || file.Length - at < HeaderBytes) return false;
            ReadOnlySpan<uint> head = MemoryMarshal.Cast<byte, uint>(file.Slice(at, 32));
            if (head[0] != Magic || head[1] != Format) return false;
            ref NativeHrtfTableDesc desc = ref table.Desc;
            desc.struct_size = (uint)sizeof(NativeHrtfTableDesc);
            (desc.sample_rate, desc.order, desc.taps, desc.flags) = (head[2], head[3], head[4], head[5]);
            (desc.latency_frames, desc.head_radius_m) = (BitConverter.Int32BitsToSingle((int)head[6]), BitConverter.Int32BitsToSingle((int)head[7]));
            if (!IsValid(desc)) return false;
            table.Count = Coefficients(desc);
            table.Offset = at + HeaderBytes;
            if (table.Count > (uint)(file.Length - table.Offset) / sizeof(float)) return false;
            at = table.Offset + (int)table.Count * sizeof(float);
            return true;
        }

        /// <summary>The table for a sample rate and an order. Any order will do for 0. All of the file has to make sense.</summary>
        internal static KlangError Find(ReadOnlySpan<byte> file, uint sampleRate, uint order, out KlangHeadTable found)
        {
            found = default;
            KlangError error = KlangError.UnsupportedFormat;
            for (int at = 0; at < file.Length;)
            {
                if (!Read(file, ref at, out KlangHeadTable table)) return KlangError.InvalidArgument;
                if (error == KlangError.None || table.Desc.sample_rate != sampleRate || (order != 0 && table.Desc.order != order)) continue;
                (found, error) = (table, KlangError.None);
            }

            return error;
        }

        /// <summary>The rules of the native library, except for the coefficients.</summary>
        internal static bool IsValid(in NativeHrtfTableDesc desc)
            => desc.order >= 1 && desc.order <= KlangAbi.KLANG_MAX_SOUNDFIELD_ORDER && desc.taps >= 16 && desc.taps <= KlangAbi.KLANG_MAX_HRTF_TAPS && desc.taps % 16 == 0
               && (desc.flags & ~KlangAbi.KLANG_HRTF_FLAG_SYMMETRIC) == 0 && desc.latency_frames >= 0f && desc.latency_frames <= desc.taps
               && desc.head_radius_m >= 0.01f && desc.head_radius_m <= 1f && desc.reserved == 0;

        /// <summary>Ears, channels and taps. A symmetric head stores one ear.</summary>
        internal static uint Coefficients(in NativeHrtfTableDesc desc)
            => ((desc.flags & KlangAbi.KLANG_HRTF_FLAG_SYMMETRIC) != 0 ? 1u : 2u) * (desc.order + 1) * (desc.order + 1) * desc.taps;
    }
}
