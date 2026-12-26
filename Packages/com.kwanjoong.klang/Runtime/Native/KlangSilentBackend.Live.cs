#nullable enable
using static Klang.Native.KlangAbi;

namespace Klang.Native
{
    internal sealed unsafe partial class KlangSilentBackend
    {
        /// <summary>The bits of <see cref="NativeEngineInfo.capabilities"/> that this file makes good on.</summary>
        private const uint LiveCapabilities = 0;

        internal override int SetLiveTelemetry(ulong engine, uint flags) => Missing(engine);

        internal override int Stats(ulong engine, NativeEngineStats* stats)
        {
            *stats = default;
            return Missing(engine);
        }

        internal override int ReadVoices(ulong engine, NativeVoiceRecord* records, uint capacity, out uint count)
        {
            count = 0;
            return Missing(engine);
        }
    }
}
