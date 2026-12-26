#nullable enable
using UnityEngine;

namespace Klang.Components
{
    /// <summary>
    /// The identity of a Unity object as a number that Burst jobs can compare; 0 is no object. Unity 6000.3 replaced the
    /// 32-bit instance id by EntityId, which has 64 bits in Unity 7 and no longer converts to an int there.
    /// </summary>
    internal static unsafe class KlangObjectId
    {
#if UNITY_6000_3_OR_NEWER
        internal static ulong Of(Object value) => Of(value.GetEntityId());
        internal static ulong Of(in RaycastHit hit) => Of(hit.colliderEntityId);
        private static ulong Of(EntityId id) => sizeof(EntityId) == sizeof(ulong) ? *(ulong*)&id : *(uint*)&id;
#else
        internal static ulong Of(Object value) => (uint)value.GetInstanceID();
        internal static ulong Of(in RaycastHit hit) => (uint)hit.colliderInstanceID;
#endif
    }
}
