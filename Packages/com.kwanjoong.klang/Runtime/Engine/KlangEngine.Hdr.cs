#nullable enable

namespace Klang
{
    // The HDR window of the mixer. The hooks are in KlangEngine.Features.cs.
    public sealed unsafe partial class KlangEngine
    {
        public KlangResult SetHdr(in KlangHdrSettings settings) => Missing;

        public bool TryReadHdr(out float windowTopDb, out float windowBottomDb)
        {
            windowTopDb = windowBottomDb = 0f;
            return false;
        }
    }
}
