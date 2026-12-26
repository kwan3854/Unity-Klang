#nullable enable
using System;
using UnityEngine;

namespace Klang
{
    /// <summary>A rectangular opening between two rooms. Rooms are 1 to 127; 0 is outdoors.</summary>
    [Serializable]
    public struct KlangPortalState
    {
        public int Id, RoomA, RoomB;
        public Vector3 Center, Right, Up;
        public float HalfWidth, HalfHeight;
        /// <summary>0 = closed, 1 = open.</summary>
        public float Openness;
        /// <summary>Transmission loss of the closed door in dB at 125 Hz, 1 kHz and 8 kHz.</summary>
        public Vector3 LossDb;
    }

    public interface IKlangPortals
    {
        KlangResult SetPortal(in KlangPortalState portal);
        KlangResult SetPortalOpenness(int portal, float openness);
        KlangResult RemovePortal(int portal);
        KlangResult SetRoom(KlangHandle handle, int room);
        KlangResult SetListenerRoom(int room);
        /// <summary>Points from the listener to the source, for overlays. Returns how many it wrote, at most 6.</summary>
        int CopyPath(KlangHandle handle, int path, Span<Vector3> points);
    }
}
