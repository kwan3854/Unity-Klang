#nullable enable
using static Klang.Native.KlangAbi;

namespace Klang.Native
{
    internal sealed unsafe partial class KlangSilentBackend
    {
        /// <summary>The bits of <see cref="NativeEngineInfo.capabilities"/> that this file makes good on.</summary>
        private const uint SoundfieldCapabilities = 0;

        internal override int SoundfieldDefault(NativeSoundfieldConfig* config)
        {
            *config = default;
            return KLANG_STATUS_NOT_IMPLEMENTED;
        }

        internal override int SetSoundfield(ulong engine, NativeSoundfieldConfig* config) => Missing(engine);
        internal override int SetHrtfTable(ulong engine, NativeHrtfTableDesc* desc, float* coefficients, uint count) => Missing(engine);
    }
}
