#nullable enable
using System;
using UnityEngine;

namespace Klang.Acoustics
{
    [RequireComponent(typeof(BoxCollider)), DisallowMultipleComponent]
    public sealed class KlangRoomZone : MonoBehaviour
    {
        public enum Preset { OutdoorYard, TimberLivingRoom, TiledBathroom, ConcreteGarage, AtticWood, Hallway }
        public Preset room = Preset.TimberLivingRoom;
        [Min(.01f)] public float blendMetres = 1f;
        public int priority;
        private BoxCollider _box = null!;
        private static readonly KlangRoomZone?[] Zones = new KlangRoomZone[127];
        /// <summary>Stable for the duration of registration. Zero is outdoors or unregistered.</summary>
        public int RoomId { get; private set; }

        [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.SubsystemRegistration)]
        private static void ResetZones() => Array.Clear(Zones, 0, Zones.Length);

        private void Reset() => GetComponent<BoxCollider>().isTrigger = true;

        private void OnEnable() => Register();
        private void OnDisable() => Unregister();

        /// <summary>Register explicitly when previewing a zone outside Play Mode.</summary>
        public KlangResult Register()
        {
            _box = GetComponent<BoxCollider>();
            _box.isTrigger = true;
            int empty = -1;
            for (int i = 0; i < Zones.Length; i++)
            {
                if (ReferenceEquals(Zones[i], this)) return KlangResult.Ok;
                if (empty < 0 && !Zones[i]) empty = i;
            }
            if (empty < 0) return KlangError.CapacityExceeded;
            Zones[empty] = this;
            RoomId = empty + 1;
            KlangRoomTracker.Add(this);
            return KlangResult.Ok;
        }

        public void Unregister()
        {
            if (RoomId == 0) return;
            if (ReferenceEquals(Zones[RoomId - 1], this)) Zones[RoomId - 1] = null;
            RoomId = 0;
            KlangRoomTracker.Remove(this);
        }

        private int _sample;
        private bool _enabled;
        private Matrix4x4 _toLocal;
        private Vector3 _center, _half;

        // A motion batch tests up to sixteen points against this same box.
        // Sample the Unity objects once. Direct queries always use live data.
        internal bool Contains(Vector3 position, int sample)
        {
            if (sample == 0 || sample != _sample)
            {
                _sample = sample;
                _enabled = _box.enabled;
                _toLocal = transform.worldToLocalMatrix;
                _center = _box.center;
                _half = _box.size * .5f;
            }
            if (!_enabled) return false;
            Vector3 d = _toLocal.MultiplyPoint3x4(position) - _center;
            return Mathf.Abs(d.x) <= _half.x && Mathf.Abs(d.y) <= _half.y && Mathf.Abs(d.z) <= _half.z;
        }

        public float Weight(Vector3 worldPosition)
        {
            var box = _box ? _box : GetComponent<BoxCollider>();
            if (!box.enabled) return 0f;
            var offset = transform.InverseTransformPoint(worldPosition) - box.center;
            var extent = box.size * .5f;
            var scale = transform.lossyScale;
            float x = (extent.x - Mathf.Abs(offset.x)) * Mathf.Abs(scale.x);
            float y = (extent.y - Mathf.Abs(offset.y)) * Mathf.Abs(scale.y);
            float z = (extent.z - Mathf.Abs(offset.z)) * Mathf.Abs(scale.z);
            float signed = Mathf.Min(x, Mathf.Min(y, z));
            float t = Mathf.Clamp01(.5f + .5f * signed / Mathf.Max(.01f, blendMetres));
            return t * t * (3f - 2f * t);
        }

        internal struct Settings
        {
            public float Low, Mid, High, PreDelay, DampingHz, Late, Early;
            private Settings(float time, float delay, float damping, float late, float early)
            {
                Low = Mid = High = time;
                PreDelay = delay;
                DampingHz = damping;
                Late = late;
                Early = early;
            }

            private static Settings For(Preset preset) => preset switch
            {
                Preset.TimberLivingRoom => new(.52f, .012f, 4600, .18f, .45f),
                Preset.TiledBathroom => new(1.38f, .005f, 9200, .34f, .68f),
                Preset.ConcreteGarage => new(2.15f, .021f, 6600, .31f, .62f),
                Preset.AtticWood => new(.37f, .008f, 3500, .13f, .38f),
                Preset.Hallway => new(1.05f, .016f, 5800, .24f, .56f),
                _ => new(.2f, .032f, 9000, .025f, .18f)
            };

            private static float LogBlend(float a, float b, float t) => a * Mathf.Pow(b / a, t);

            public void Blend(in Settings other, float weight)
            {
                Low = LogBlend(Low, other.Low, weight);
                Mid = LogBlend(Mid, other.Mid, weight);
                High = LogBlend(High, other.High, weight);
                DampingHz = LogBlend(DampingHz, other.DampingHz, weight);
                PreDelay = Mathf.Lerp(PreDelay, other.PreDelay, weight);
                Late = Mathf.Lerp(Late, other.Late, weight);
                Early = Mathf.Lerp(Early, other.Early, weight);
            }

            public static Settings Evaluate(in KlangAcousticProbeSnapshot measured)
            {
                var result = new Settings(measured.Rt60Mid, measured.PreDelay,
                    measured.Openness > 0f ? 9000f : 10000f * Mathf.Clamp(measured.Rt60High / measured.Rt60Mid, .1f, 1f),
                    measured.LateGain, measured.EarlyGain) { Low = measured.Rt60Low, High = measured.Rt60High };
                var position = new Vector3(measured.ListenerX, measured.ListenerY, measured.ListenerZ);
                int highest = int.MinValue;
                float total = 0f;
                Settings target = default;
                for (int i = 0; i < Zones.Length; i++)
                {
                    var zone = Zones[i];
                    if (ReferenceEquals(zone, null) || zone.priority < highest) continue;
                    float w = zone.Weight(position);
                    if (w <= 0f) continue;
                    if (zone.priority > highest) total = 0f;
                    highest = zone.priority;
                    if (total == 0f) target = For(zone.room);
                    else target.Blend(For(zone.room), w / (total + w));
                    total += w;
                }
                if (total > 0f) result.Blend(target, Mathf.Min(1f, total));
                return result;
            }

            public void Apply(ref KlangAcousticProbeSnapshot room)
            {
                room.Rt60Low = Low;
                room.Rt60Mid = Mid;
                room.Rt60High = High;
                room.PreDelay = PreDelay;
                room.EarlyGain = Early;
                room.LateGain = Late;
            }
        }
    }
}
