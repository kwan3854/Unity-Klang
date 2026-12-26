#nullable enable
using static Klang.Native.KlangAbi;

namespace Klang.Native
{
    internal sealed unsafe partial class KlangSilentBackend
    {
        /// <summary>The bits of <see cref="NativeEngineInfo.capabilities"/> that this file makes good on.</summary>
        private const uint PortalsCapabilities = 0;

        internal override int PortalUpdate(ulong engine, NativePortalDesc* portals, uint count) => Missing(engine);
        internal override int PortalOpenness(ulong engine, uint* portals, float* openness, uint count) => Missing(engine);
        internal override int VoiceRooms(ulong engine, ulong* voices, uint* rooms, uint count) => Missing(engine);
        internal override int ListenerRoom(ulong engine, uint room) => Missing(engine);

        internal override int VoicePaths(ulong engine, ulong voice, NativePathInfo* paths, uint capacity, out uint count)
        {
            count = 0;
            return Missing(engine);
        }
    }
}
