#nullable enable
using System;
using UnityEngine;
using UnityEngine.SceneManagement;

namespace Klang.Acoustics
{
    /// <summary>Room tests are local to a scene. Ids are global so doors can join additive scenes.</summary>
    internal sealed class KlangRoomTracker
    {
        private static readonly KlangRoomTracker?[] Scenes = new KlangRoomTracker[127];
        private static int _count;
        private static int _cursor, _first, _budget, _sample;
        private readonly Scene _scene;
        private readonly KlangRoomZone?[] _zones = new KlangRoomZone[127];
        private int _used;

        private KlangRoomTracker(Scene scene) => _scene = scene;

        [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.SubsystemRegistration)]
        private static void Reset()
        {
            Array.Clear(Scenes, 0, Scenes.Length);
            _count = _cursor = _first = _budget = 0;
        }

        internal static void Add(KlangRoomZone zone)
        {
            Scene scene = zone.gameObject.scene;
            var tracker = Find(scene);
            if (tracker == null) Scenes[_count++] = tracker = new KlangRoomTracker(scene);
            tracker._zones[tracker._used++] = zone;
        }

        internal static void Remove(KlangRoomZone zone)
        {
            for (int i = 0; i < _count; i++)
            {
                var tracker = Scenes[i]!;
                for (int j = 0; j < tracker._used; j++)
                {
                    if (!ReferenceEquals(tracker._zones[j], zone)) continue;
                    tracker._zones[j] = tracker._zones[--tracker._used];
                    tracker._zones[tracker._used] = null;
                    if (tracker._used == 0)
                    {
                        Scenes[i] = Scenes[--_count];
                        Scenes[_count] = null;
                    }
                    return;
                }
            }
        }

        private static KlangRoomTracker? Find(Scene scene)
        {
            for (int i = 0; i < _count; i++) if (Scenes[i]!._scene == scene) return Scenes[i];
            return null;
        }

        internal static bool Active => _count != 0;
        internal static int At(GameObject owner, Vector3 p, bool inBatch = false)
        {
            if (_count == 0) return 0;
            var tracker = Find(owner.scene);
            if (tracker == null) return 0;
            int result = 0, priority = int.MinValue;
            for (int i = 0; i < tracker._used; i++)
            {
                var zone = tracker._zones[i]!;
                if (zone.priority < priority || zone.priority == priority && result != 0 && result < zone.RoomId) continue;
                if (!zone.Contains(p, inBatch ? _sample : 0)) continue;
                priority = zone.priority;
                result = zone.RoomId;
            }
            return result;
        }

        internal static void BeginFrame(int count)
        {
            _sample = _sample == int.MaxValue ? 1 : _sample + 1;
            _first = _cursor < count ? _cursor : 0;
            _budget = Math.Min(16, count);
            _cursor = _first + _budget;
            if (_cursor >= count) _cursor -= count;
        }

        internal static bool Due(int slot, int count)
        {
            int offset = slot - _first;
            if (offset < 0) offset += count;
            return offset < _budget;
        }
    }
}
