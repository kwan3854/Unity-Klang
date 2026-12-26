#nullable enable
using System;
using Klang.Components;
using UnityEngine;

namespace Klang.Acoustics
{
    /// <summary>The aperture lies in local XY, centred on this transform. A missing zone is outdoors.</summary>
    [DisallowMultipleComponent, DefaultExecutionOrder(125)]
    public sealed class KlangPortal : MonoBehaviour
    {
        public enum Loss { Wood, Steel, Glass, Curtain, Custom }
        public KlangRoomZone? roomA, roomB;
        public Vector2 size = new(1f, 2f);
        [Range(0f, 1f)] public float openness = 1f;
        public Loss preset;
        public Vector3 customLossDb = new(15f, 24f, 33f);
        [Tooltip("Optional door leaf. Local Y rotation relative to closedAngle sets openness.")]
        public Transform? hinge;
        public float closedAngle;
        [Range(1f, 180f)] public float openAngle = 90f;
        public int PortalId { get; private set; }
        public float Openness => hinge
            ? Mathf.Clamp01(Mathf.Abs(Mathf.DeltaAngle(closedAngle, hinge!.localEulerAngles.y)) / Mathf.Max(1f, openAngle))
            : Mathf.Clamp01(openness);
        public Vector3 LossDb => preset switch
        {
            Loss.Wood => new Vector3(15, 24, 33),
            Loss.Steel => new Vector3(25, 38, 45),
            Loss.Glass => new Vector3(18, 30, 36),
            Loss.Curtain => new Vector3(1, 4, 10),
            _ => customLossDb
        };

        private static readonly KlangPortal?[] Registered = new KlangPortal[256];
        private IKlangPortals? _engine, _sentTo;
        private ulong _native;
        private KlangPortalState _sent;

        [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.SubsystemRegistration)]
        private static void ResetRegistry() => Array.Clear(Registered, 0, Registered.Length);

        public void Construct(IKlangPortals engine) => _engine = engine;
        private void OnEnable() => Sync();
        private void LateUpdate() => Sync();
        private void OnDisable() => Unregister();
        private void OnDestroy() => Unregister();

        private void Unregister()
        {
            Forget();
            if (PortalId > 0 && ReferenceEquals(Registered[PortalId - 1], this)) Registered[PortalId - 1] = null;
            PortalId = 0;
        }

        private void Forget()
        {
            if (_sentTo != null && (_sentTo is not KlangEngine e || _native == e.NativeHandle)) _sentTo.RemovePortal(PortalId);
            _sentTo = null;
            _native = 0;
        }

        /// <summary>Also usable by offline hosts that drive motion explicitly.</summary>
        public KlangResult Sync()
        {
            IKlangPortals? engine = _engine ?? KlangComponentServices.Current as IKlangPortals;
            ulong native = engine is KlangEngine concrete ? concrete.NativeHandle : 0;
            if (!ReferenceEquals(_sentTo, engine) || _native != native) Forget();
            if (engine == null) return KlangError.EngineNotRunning;
            if (PortalId == 0)
            {
                for (int i = 0; i < Registered.Length; i++)
                {
                    if (Registered[i]) continue;
                    Registered[i] = this;
                    PortalId = i + 1;
                    break;
                }
                if (PortalId == 0) return KlangError.CapacityExceeded;
            }

            int a = roomA ? roomA!.RoomId : 0, b = roomB ? roomB!.RoomId : 0;
            if (a == b || a == 0 && roomA || b == 0 && roomB || size.x <= 0f || size.y <= 0f)
            {
                Forget();
                return KlangError.InvalidArgument;
            }
            Transform tr = transform;
            Vector3 scale = tr.lossyScale;
            tr.GetPositionAndRotation(out Vector3 center, out Quaternion rotation);
            var state = new KlangPortalState
            {
                Id = PortalId, RoomA = a, RoomB = b, Center = center, Right = rotation * Vector3.right, Up = rotation * Vector3.up,
                HalfWidth = size.x * .5f * Mathf.Abs(scale.x), HalfHeight = size.y * .5f * Mathf.Abs(scale.y),
                Openness = Openness, LossDb = LossDb
            };
            if (state.HalfWidth == 0f || state.HalfHeight == 0f)
            {
                Forget();
                return KlangError.InvalidArgument;
            }
            bool moved = _sentTo == null || a != _sent.RoomA || b != _sent.RoomB || state.LossDb != _sent.LossDb
                || (state.Center - _sent.Center).sqrMagnitude >= 1e-6f
                || (state.Right * state.HalfWidth - _sent.Right * _sent.HalfWidth).sqrMagnitude >= 1e-6f
                || (state.Up * state.HalfHeight - _sent.Up * _sent.HalfHeight).sqrMagnitude >= 1e-6f;
            if (!moved)
            {
                if (Mathf.Abs(state.Openness - _sent.Openness) < .005f
                    && (state.Openness == _sent.Openness || state.Openness > 0f && state.Openness < 1f)) return KlangResult.Ok;
                var changed = engine.SetPortalOpenness(PortalId, state.Openness);
                if (changed.IsOk) _sent.Openness = state.Openness;
                return changed;
            }
            var result = engine.SetPortal(state);
            if (result.IsOk)
            {
                _sent = state;
                _sentTo = engine;
                _native = native;
            }
            return result;
        }
    }
}
