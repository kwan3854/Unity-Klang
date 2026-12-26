#nullable enable
using static Klang.Native.KlangAbi;

namespace Klang.Native
{
    internal sealed unsafe partial class KlangSilentBackend
    {
        /// <summary>The bits of <see cref="NativeEngineInfo.capabilities"/> that this file makes good on.</summary>
        private const uint SoundfieldCapabilities = KLANG_CAP_SOUNDFIELD | KLANG_CAP_HRTF_TABLE;

        /// <summary>The order that an engine was given. The next engine in the slot has another handle and starts without.</summary>
        private struct Field { public ulong Engine; public uint Order; }

        private readonly Field[] _fields = new Field[KLANG_MAX_ENGINES];

        internal override int SoundfieldDefault(NativeSoundfieldConfig* config)
        {
            *config = new NativeSoundfieldConfig
            {
                struct_size = (uint)sizeof(NativeSoundfieldConfig), order = 2, decode_mode = KLANG_DECODE_MAGLS, taps = 128, direct_voices = 8,
                reflection_order = 1, reflection_voices = 64,
            };
            return KLANG_STATUS_OK;
        }

        internal override int SetSoundfield(ulong engine, NativeSoundfieldConfig* config)
        {
            if (Find(engine) == null) return KLANG_STATUS_INVALID_ENGINE;
            if (config->struct_size != sizeof(NativeSoundfieldConfig)) return KLANG_STATUS_ABI_MISMATCH;
            if (config->order > KLANG_MAX_SOUNDFIELD_ORDER || config->decode_mode > KLANG_DECODE_DUAL_BAND || (config->taps != 64 && config->taps != 128 && config->taps != 256)
                || config->direct_voices > 32 || config->reflection_order > 1 || config->reflection_voices > 256 || config->reserved != 0) return KLANG_STATUS_INVALID_ARGUMENT;
            _fields[(uint)engine - SlotBase] = new Field { Engine = engine, Order = config->order };
            return KLANG_STATUS_OK;
        }

        internal override int SetHrtfTable(ulong engine, NativeHrtfTableDesc* desc, float* coefficients, uint count)
        {
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            if (desc == null) return KLANG_STATUS_OK;
            if (coefficients == null) return KLANG_STATUS_NULL_POINTER;
            if (desc->struct_size != sizeof(NativeHrtfTableDesc)) return KLANG_STATUS_ABI_MISMATCH;
            if (!KlangHeadFile.IsValid(*desc) || count != KlangHeadFile.Coefficients(*desc)) return KLANG_STATUS_INVALID_ARGUMENT;
            for (uint i = 0; i < count; i++) if (!float.IsFinite(coefficients[i])) return KLANG_STATUS_INVALID_ARGUMENT;
            Field field = _fields[(uint)engine - SlotBase];
            if (field.Engine != engine || field.Order == 0 || field.Order != desc->order) return KLANG_STATUS_INVALID_STATE;
            return desc->sample_rate == e.Config.sample_rate ? KLANG_STATUS_OK : KLANG_STATUS_UNSUPPORTED_FORMAT;
        }
    }
}
