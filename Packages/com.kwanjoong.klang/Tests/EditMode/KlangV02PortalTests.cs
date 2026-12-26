#nullable enable
using System;
using Klang.Acoustics;
using Klang.Components;
using Klang.Native;
using NUnit.Framework;
using UnityEngine;
using Object = UnityEngine.Object;

namespace Klang.Tests
{
    public sealed class KlangV02PortalTests
    {
        private GameObject _root = null!;
        [SetUp] public void SetUp() => _root = new GameObject("Portal test");
        [TearDown] public void TearDown() => Object.DestroyImmediate(_root);

        private KlangRoomZone Zone(int priority)
        {
            var go = new GameObject("Zone");
            go.transform.SetParent(_root.transform);
            var zone = go.AddComponent<KlangRoomZone>();
            zone.priority = priority;
            Assert.That(zone.Register().IsOk);
            return zone;
        }

        [Test] public void StableRoomIdsPriorityAndRotation()
        {
            var a = Zone(5);
            var b = Zone(10);
            int id = b.RoomId;
            Assert.That(id, Is.InRange(1, 127));
            Assert.That(id, Is.Not.EqualTo(a.RoomId));
            b.Register();
            Assert.That(b.RoomId, Is.EqualTo(id));
            b.transform.localScale = new Vector3(4f, 1f, 1f);
            b.transform.localRotation = Quaternion.Euler(0, 90, 0);
            Assert.That(KlangRoomTracker.At(_root, Vector3.forward), Is.EqualTo(id));
            Assert.That(KlangRoomTracker.At(_root, Vector3.right), Is.Zero);
            Assert.That(KlangRoomTracker.At(_root, Vector3.zero), Is.EqualTo(id));
            b.Unregister();
            Assert.That(b.RoomId, Is.Zero);
            Assert.That(KlangRoomTracker.At(_root, Vector3.zero), Is.EqualTo(a.RoomId));
            a.Unregister();
        }

        private sealed class Sink : IKlangPortals
        {
            internal int Edits, Angles, Removes;
            internal KlangPortalState Last;
            public KlangResult SetPortal(in KlangPortalState p) { Last = p; Edits++; return KlangResult.Ok; }
            public KlangResult SetPortalOpenness(int portal, float openness) { Angles++; return KlangResult.Ok; }
            public KlangResult RemovePortal(int portal) { Removes++; return KlangResult.Ok; }
            public KlangResult SetRoom(KlangHandle handle, int room) => KlangResult.Ok;
            public KlangResult SetListenerRoom(int room) => KlangResult.Ok;
            public int CopyPath(KlangHandle handle, int path, Span<Vector3> points) => 0;
        }

        [Test] public void HingeAndMillimetreThresholds()
        {
            var sink = new Sink();
            var p = _root.AddComponent<KlangPortal>();
            p.roomA = Zone(0);
            p.roomB = Zone(1);
            p.preset = KlangPortal.Loss.Steel;
            p.hinge = p.roomB.transform;
            p.Construct(sink);
            Assert.That(p.Sync().IsOk);
            Assert.That(sink.Last.LossDb, Is.EqualTo(new Vector3(25, 38, 45)));
            Assert.That(sink.Last.Openness, Is.Zero);
            p.hinge.localEulerAngles = new Vector3(0, .2f, 0);
            p.transform.position = Vector3.right * .0009f;
            p.Sync();
            Assert.That(sink.Angles, Is.Zero);
            Assert.That(sink.Edits, Is.EqualTo(1));
            p.hinge.localEulerAngles = new Vector3(0, -45f, 0);
            p.Sync();
            Assert.That(p.Openness, Is.EqualTo(.5f).Within(.00001f));
            Assert.That(sink.Angles, Is.EqualTo(1));
            p.transform.position = Vector3.right * .0011f;
            p.Sync();
            Assert.That(sink.Edits, Is.EqualTo(2));
            p.roomA.Unregister();
            p.Sync();
            Assert.That(sink.Removes, Is.EqualTo(1));
            p.roomB.Unregister();
        }

        [Test] public void ApiReturnsLastCrossingAndRejectsBadValues()
        {
            if (KlangNativeBackend.Instance.Probe() == KlangError.NativeLibraryMissing) Assert.Ignore("audioplugin_klang missing");
            var config = KlangEngineConfig.Default;
            config.backend = KlangBackendMode.Native;
            config.output = KlangOutputMode.Offline;
            using var e = KlangEngine.Create(config).Value;
            Assert.That(e.Has(KlangAbi.KLANG_CAP_PORTALS));
            var p = new KlangPortalState { RoomA = 1, RoomB = 2, Id = 1, Right = Vector3.right, Up = Vector3.up,
                Openness = 1, HalfWidth = 1, HalfHeight = 1, LossDb = new Vector3(15, 24, 33) };
            Assert.That(e.SetPortal(p).IsOk);
            Assert.That(e.SetPortalOpenness(1, float.NaN).Error, Is.EqualTo(KlangError.NotFinite));
            Assert.That(e.SetListenerRoom(128).Error, Is.EqualTo(KlangError.InvalidArgument));
            Assert.That(e.SetRoom(default, 1).Error, Is.EqualTo(KlangError.StaleHandle));
            Assert.That(e.SetListenerRoom(1).IsOk);
            Assert.That(e.SetListener(new KlangListenerPose { Position = Vector3.back, Forward = Vector3.forward, Up = Vector3.up }).IsOk);
            var handle = e.OpenStream(48000, KlangSpatialMode.StereoPan).Value;
            Assert.That(e.SetRoom(handle, 2).IsOk);
            Assert.That(e.SetMotion(handle, Vector3.forward, Vector3.zero).IsOk);
            e.Update();
            Span<Vector3> points = stackalloc Vector3[6];
            Assert.That(e.CopyPath(handle, 0, points), Is.EqualTo(3));
            Assert.That(points[0], Is.EqualTo(Vector3.back));
            Assert.That(points[1], Is.EqualTo(Vector3.zero));
            Assert.That(points[2], Is.EqualTo(Vector3.forward));
            Assert.That(e.CopyPath(handle, 0, points.Slice(0, 2)), Is.EqualTo(2));
            Assert.That(e.RemovePortal(1).IsOk);
            e.Update();
            Assert.That(e.CopyPath(handle, 0, points), Is.EqualTo(2));
        }
    }
}
