#nullable enable
using System;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        private byte[] _portalRooms = Array.Empty<byte>();
        private byte _startingRoom;

        partial void StartPortals()
        {
            if (!Has(KlangAbi.KLANG_CAP_PORTALS)) return;
            if (_portalRooms.Length != _instances.Length) _portalRooms = new byte[_instances.Length];
            else Array.Clear(_portalRooms, 0, _portalRooms.Length);
        }

        private bool SupportsPortals => _engine != 0 && Has(KlangAbi.KLANG_CAP_PORTALS);

        public KlangResult SetPortal(in KlangPortalState portal)
        {
            if (!SupportsPortals) return Missing;
            if (portal.Id < 1 || portal.Id > KlangAbi.KLANG_MAX_PORTALS) return KlangError.InvalidId;
            if (portal.HalfWidth == 0f) return RemovePortal(portal.Id);
            if (!KlangMath.IsFinite(portal.Center) || !KlangMath.IsFinite(portal.Right) || !KlangMath.IsFinite(portal.Up)
                || !KlangMath.IsFinite(portal.LossDb) || !float.IsFinite(portal.HalfWidth)
                || !float.IsFinite(portal.HalfHeight) || !float.IsFinite(portal.Openness)) return KlangError.NotFinite;
            var value = new NativePortalDesc
            {
                id = (uint)portal.Id, room_a = (uint)portal.RoomA, room_b = (uint)portal.RoomB,
                half_width_m = portal.HalfWidth, half_height_m = portal.HalfHeight, openness = portal.Openness
            };
            Set(value.center, portal.Center);
            Set(value.right, portal.Right);
            Set(value.up, portal.Up);
            Set(value.loss_db, portal.LossDb);
            return KlangResult.FromNative(_api.PortalUpdate(_engine, &value, 1));
        }

        public KlangResult SetPortalOpenness(int portal, float openness)
        {
            if (!SupportsPortals) return Missing;
            if (portal < 1 || portal > KlangAbi.KLANG_MAX_PORTALS) return KlangError.InvalidId;
            if (!float.IsFinite(openness)) return KlangError.NotFinite;
            uint id = (uint)portal;
            return KlangResult.FromNative(_api.PortalOpenness(_engine, &id, &openness, 1));
        }

        public KlangResult RemovePortal(int portal)
        {
            if (!SupportsPortals) return Missing;
            if (portal < 1 || portal > KlangAbi.KLANG_MAX_PORTALS) return KlangError.InvalidId;
            var value = new NativePortalDesc { id = (uint)portal };
            return KlangResult.FromNative(_api.PortalUpdate(_engine, &value, 1));
        }

        public KlangResult SetListenerRoom(int room)
        {
            if (!SupportsPortals) return Missing;
            if ((uint)room >= KlangAbi.KLANG_MAX_ROOMS) return KlangError.InvalidArgument;
            return KlangResult.FromNative(_api.ListenerRoom(_engine, (uint)room));
        }

        public KlangResult SetRoom(KlangHandle handle, int room)
        {
            if (!SupportsPortals) return Missing;
            if ((uint)room >= KlangAbi.KLANG_MAX_ROOMS) return KlangError.InvalidArgument;
            KlangError error = Resolve(handle, out int index);
            if (error != KlangError.None) return error;
            if (_portalRooms[index] == room) return KlangResult.Ok;
            ulong* ids = stackalloc ulong[32];
            uint* rooms = stackalloc uint[32];
            uint count = 0;
            for (int slot = _instances[index].FirstVoice; slot >= 0; slot = _voices[slot].Next)
            {
                ids[count] = _voices[slot].Id;
                rooms[count++] = (uint)room;
                if (count < 32 && _voices[slot].Next >= 0) continue;
                int status = _api.VoiceRooms(_engine, ids, rooms, count);
                if (status != 0) return KlangResult.FromNative(status);
                count = 0;
            }
            _portalRooms[index] = (byte)room;
            return KlangResult.Ok;
        }

        public int CopyPath(KlangHandle handle, int path, Span<Vector3> points)
        {
            if (!SupportsPortals || (uint)path >= 2 || points.IsEmpty || Resolve(handle, out int index) != KlangError.None) return 0;
            NativePathInfo* paths = stackalloc NativePathInfo[2];
            ref KlangInstance instance = ref _instances[index];
            for (int slot = instance.FirstVoice; slot >= 0; slot = _voices[slot].Next)
            {
                int status = _api.VoicePaths(_engine, _voices[slot].Id, paths, 2, out uint count);
                if (status != 0 || path >= count) continue;
                points[0] = _listener.Position;
                int written = 1;
                for (int i = 0; i < paths[path].portal_count && i < 4 && written < points.Length; i++)
                {
                    float* p = paths[path].points + 3 * i;
                    points[written++] = new Vector3(p[0], p[1], p[2]);
                }
                if (written < points.Length) points[written++] = instance.Position;
                return written;
            }
            return 0;
        }

        // Make the room available to admission before the first native voice exists.
        internal KlangResult<KlangHandle> PlayInRoom(in KlangPlayRequest request, int room)
        {
            _startingRoom = (byte)room;
            var result = Play(request);
            _startingRoom = 0;
            return result;
        }

        partial void OnInstanceAllocated(int index)
        {
            if (_portalRooms.Length != 0) _portalRooms[index] = _startingRoom;
        }

        partial void OnVoiceStarted(int slot)
        {
            uint room = RoomOf(_voices[slot].Instance);
            if (room == 0 || !SupportsPortals) return;
            ulong id = _voices[slot].Id;
            if (_api.VoiceRooms(_engine, &id, &room, 1) != 0)
                _portalRooms[_voices[slot].Instance] = 0; // retry when the component next syncs
        }

        private uint RoomOf(int index) => (uint)index < (uint)_portalRooms.Length ? _portalRooms[index] : 0u;
    }
}
