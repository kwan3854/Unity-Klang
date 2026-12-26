#nullable enable
using System;
using Klang.Acoustics;
using Klang.Authoring;
using Klang.Components;
using NUnit.Framework;
using UnityEngine;
using Object = UnityEngine.Object;
using Stopwatch = System.Diagnostics.Stopwatch;

namespace Klang.Tests
{
    /// <summary>U10. Step the same component methods as LateUpdate, with an offline clock.</summary>
    public sealed class KlangV02PortalPlayTests
    {
        private GameObject _root = null!;
        private KlangStageBank _bank = null!;
        private KlangEngine _engine = null!;
        private readonly float[] _block = new float[512];

        [SetUp] public void SetUp()
        {
            KlangPlayMode.RequireLibrary();
            _root = new GameObject("U10");
            _bank = new KlangStageBank();
            var config = KlangStage.Quiet(KlangOutputMode.Offline);
            config.sampleRate = 48000;
            config.masterGainDb = 0;
            _engine = KlangEngine.Create(config, _bank.Bank).Value;
        }

        [TearDown] public void TearDown()
        {
            if (_root) Object.DestroyImmediate(_root);
            _engine?.Dispose();
            _bank?.Destroy();
        }

        private GameObject Child(string name, float x, float z)
        {
            var go = new GameObject(name);
            go.transform.SetParent(_root.transform);
            go.transform.position = new Vector3(x, 0, z);
            return go;
        }

        private KlangRoomZone Zone(int i)
        {
            var go = Child("Zone", 0, i * 4);
            var box = go.AddComponent<BoxCollider>();
            box.size = new Vector3(6, 4, 4);
            return go.AddComponent<KlangRoomZone>();
        }

        private KlangPortal Door(KlangRoomZone a, KlangRoomZone b, float x, float z)
        {
            var p = Child("Door", x, z).AddComponent<KlangPortal>();
            p.Construct(_engine);
            p.roomA = a;
            p.roomB = b;
            Assert.That(p.Sync().IsOk);
            return p;
        }

        [Test] public void U10_AnimatedDoorsAndMovingEmitters()
        {
            var zones = new KlangRoomZone[5];
            for (int i = 0; i < zones.Length; i++) zones[i] = Zone(i);
            var doors = new KlangPortal[6];
            for (int i = 0; i < doors.Length; i++)
            {
                int room = i % 4;
                doors[i] = Door(zones[room], zones[room + 1], i < 4 ? -.6f : .9f, room * 4 + 2);
            }
            var listener = Child("Listener", 0, 8).AddComponent<KlangListener>();
            listener.Construct(_engine);
            listener.Sync(.016f);
            var sources = new KlangEmitter[64];
            for (int i = 0; i < sources.Length; i++)
            {
                var src = Child("Source", 0, i % 5 * 4).AddComponent<KlangEmitter>();
                src.Construct(_engine);
                src.sound = _bank.Loops[i % 4];
                Assert.That(src.Play().IsOk);
                sources[i] = src;
            }
            var micros = new float[1000];
            var sync = new float[micros.Length];
            var update = new float[micros.Length];
            long bytes = 0;
            for (int frame = -120; frame < micros.Length; frame++)
            {
                for (int i = 0; i < 32; i++) sources[i].transform.position =
                    new Vector3(1.5f * Mathf.Sin(frame * .02f + i), 0, i % 5 * 4);
                for (int i = 0; i < doors.Length; i++) doors[i].openness = .5f + .5f * Mathf.Cos(frame * .04f + i);
                long startBytes = GC.GetAllocatedBytesForCurrentThread();
                long start = Stopwatch.GetTimestamp();
                listener.Sync(.016f);
                foreach (var door in doors) door.Sync();
                KlangSpatialSource.SyncAll(.016f);
                long synced = Stopwatch.GetTimestamp();
                _engine.Update();
                long ticks = Stopwatch.GetTimestamp() - start;
                if (frame >= 0)
                {
                    bytes += GC.GetAllocatedBytesForCurrentThread() - startBytes;
                    micros[frame] = ticks * (1000000f / Stopwatch.Frequency);
                    sync[frame] = (synced - start) * (1000000f / Stopwatch.Frequency);
                    update[frame] = micros[frame] - sync[frame];
                }
                _engine.RenderOffline(_block, 2);
            }
            Debug.Log($"Klang U10 5 rooms, 6 doors, 64 voices, 32 moving: {KlangPlayMode.Percentiles(micros)} allocated={bytes} B/1000 updates");
            Debug.Log($"Klang U10 sync {KlangPlayMode.Percentiles(sync)}, engine {KlangPlayMode.Percentiles(update)}");
            Assert.That(_engine.ActiveInstances, Is.EqualTo(64));
            Assert.That(bytes, Is.Zero);
            Array.Sort(micros);
            Assert.That(micros[950], Is.LessThan(100f));

            // A jump by an unscheduled source must not wait for the next round.
            var far = sources[63];
            far.transform.position = Vector3.zero;
            KlangSpatialSource.SyncAll(.016f);
            _engine.Update();
            var path = new Vector3[6];
            Assert.That(_engine.CopyPath(far.Handle, 0, path), Is.EqualTo(4));
            far.room = zones[2];
            for (int i = 0; i < 4; i++) KlangSpatialSource.SyncAll(.016f);
            _engine.Update();
            Assert.That(_engine.CopyPath(far.Handle, 0, path), Is.EqualTo(2));
        }

        [Test] public void U10_ClosedDoorLossAtOneKilohertz()
        {
            var a = Zone(0);
            var b = Zone(1);
            var door = Door(a, b, 0, 2);
            Assert.That(_engine.SetListenerRoom(a.RoomId).IsOk);
            var clip = AudioClip.Create("1 kHz", 4800, 1, 48000, false);
            try
            {
                var samples = new float[4800];
                for (int i = 0; i < samples.Length; i++) samples[i] = .25f * Mathf.Sin(2 * Mathf.PI * (i % 48) / 48);
                clip.SetData(samples, 0);
                var tone = _bank.Loops[0];
                ((KlangSampleNode)tone.nodes[0]).clip = clip;
                tone.spatial = KlangSpatialMode.StereoPan;
                tone.pitchSemitones = new KlangRange(0, 0);
                tone.reverbSendDb = -80;
                tone.parameters.Clear();
                _engine.Dispose();
                var config = KlangStage.Quiet(KlangOutputMode.Offline);
                config.sampleRate = 48000;
                config.masterGainDb = 0;
                _engine = KlangEngine.Create(config, _bank.Bank).Value;
                door.Construct(_engine);
                Assert.That(_engine.SetListenerRoom(a.RoomId).IsOk);
                var src = Child("Tone", 0, 4).AddComponent<KlangEmitter>();
                src.Construct(_engine);
                src.sound = tone;
                Assert.That(src.Play().IsOk);
                foreach (var preset in new[] { KlangPortal.Loss.Wood, KlangPortal.Loss.Steel, KlangPortal.Loss.Glass, KlangPortal.Loss.Curtain })
                {
                    door.preset = preset;
                    double level = Measure(door, 1f) - Measure(door, 0f);
                    Debug.Log($"Klang U10 {preset}: measured {level:F2} dB target {door.LossDb.y} dB");
                    Assert.That(level, Is.EqualTo((double)door.LossDb.y).Within(3.0));
                }
            }
            finally { Object.DestroyImmediate(clip); }
        }

        private double Measure(KlangPortal door, float openness)
        {
            door.openness = openness;
            Assert.That(door.Sync().IsOk);
            double sum = 0;
            for (int i = 0; i < 150; i++)
            {
                _engine.Update();
                _engine.RenderOffline(_block, 2);
                if (i >= 120) foreach (float x in _block) sum += x * x;
            }
            Assert.That(sum, Is.GreaterThan(0));
            return 10.0 * Math.Log10(sum);
        }
    }
}
