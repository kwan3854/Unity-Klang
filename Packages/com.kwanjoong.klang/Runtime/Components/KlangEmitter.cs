#nullable enable
using System;
using Klang.Authoring;
using UnityEngine;

namespace Klang.Components
{
    [DisallowMultipleComponent, DefaultExecutionOrder(150)]
    public sealed class KlangEmitter : KlangSpatialSource
    {
        [Serializable]
        public struct Parameter { public string name; public float value; }

        public KlangEventSO? sound;
        public bool playOnEnable = true;
        [Min(-1f), Tooltip("-1 uses the event's release. Zero requests an immediate stop.")]
        public float stopFade = -1f;
        [Range(-80f, 12f)] public float gainDb;
        public Parameter[] defaults = Array.Empty<Parameter>();
        private float _gain;
        private bool _spatial;
        internal override bool IsSpatial => _spatial;
        internal override float Gain => _gain;

        private void OnEnable()
        {
            if (playOnEnable && sound) Play();
        }

        public KlangResult<KlangHandle> Play() => sound ? Play(sound!.Id) : KlangError.UnknownEvent;

        public KlangResult<KlangHandle> Play(KlangId id)
        {
            var engine = Engine;
            if (engine == null) return KlangError.EngineNotRunning;
            if (!id.IsValid) return KlangError.InvalidId;
            if (!float.IsFinite(gainDb) || !KlangComponentServices.Finite(transform.position)) return KlangError.NotFinite;
            if (Handle.IsAssigned)
            {
                var stopped = Stop();
                if (stopped.IsError && stopped.Error != KlangError.StaleHandle) return stopped.Error;
            }
            var request = new KlangPlayRequest(id).At(transform.position).Facing(transform.forward).WithGain(gainDb).From(KlangObjectId.Of(this));
            var result = engine is KlangEngine concrete && Klang.Acoustics.KlangRoomTracker.Active
                ? concrete.PlayInRoom(request, RoomAt(transform.position)) : engine.Play(request);
            if (!result.TryGetValue(out var handle)) return result;
            var tracking = Track(engine, handle);
            if (tracking.IsError)
            {
                engine.Stop(handle);
                return tracking.Error;
            }
            _gain = Mathf.Pow(10f, gainDb / 20f);
            _spatial = !sound || sound!.Id != id || sound.spatial != KlangSpatialMode.Flat2D;
            for (int i = 0; i < defaults.Length; i++)
                SetRtpc(KlangRtpcId.From(defaults[i].name), defaults[i].value);
            return result;
        }

        public KlangResult SetRtpc(KlangRtpcId parameter, float value)
        {
            if (!float.IsFinite(value)) return KlangError.NotFinite;
            if (!parameter.IsValid) return KlangError.InvalidId;
            return Owner?.SetRtpc(Handle, parameter, value) ?? KlangError.StaleHandle;
        }

        public KlangResult Stop()
        {
            if (Owner == null) return KlangError.StaleHandle;
            var result = Owner.Stop(Handle, stopFade);
            if (result.Error != KlangError.CommandQueueFull) Untrack();
            return result;
        }

        protected override void Release()
        {
            if (Handle.IsAssigned) Stop();
            Untrack();
        }
    }
}
