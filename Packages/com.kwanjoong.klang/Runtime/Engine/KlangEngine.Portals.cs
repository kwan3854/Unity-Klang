#nullable enable
using System;
using UnityEngine;

namespace Klang
{
    // Rooms, doors and the ways sound takes through them. The hooks are in KlangEngine.Features.cs.
    public sealed unsafe partial class KlangEngine
    {
        public KlangResult SetPortal(in KlangPortalState portal) => Missing;
        public KlangResult SetPortalOpenness(int portal, float openness) => Missing;
        public KlangResult RemovePortal(int portal) => Missing;
        public KlangResult SetRoom(KlangHandle handle, int room) => Missing;
        public KlangResult SetListenerRoom(int room) => Missing;
        public int CopyPath(KlangHandle handle, int path, Span<Vector3> points) => 0;

        /// <summary>The room of an instance, for <c>NativeInstanceDesc.room</c>. 0 is outdoors or unknown.</summary>
        private uint RoomOf(int index) => 0u;
    }
}
