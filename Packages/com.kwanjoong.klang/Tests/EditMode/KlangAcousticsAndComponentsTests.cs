#nullable enable
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using Klang.Acoustics;
using Klang.Authoring;
using Klang.Components;
using NUnit.Framework;
using Unity.Burst;
using Unity.Collections;
using Unity.Mathematics;
using Unity.Profiling;
using UnityEditor.PackageManager;
using UnityEngine;
using UnityEngine.TestTools.Constraints;
using Is = UnityEngine.TestTools.Constraints.Is;
using Object = UnityEngine.Object;

namespace Klang.Tests
{
    public sealed class KlangAcousticsAndComponentsTests
    {
        private const int Layer = 28;
        private const int Mask = 1 << Layer;
        private static readonly Vector3 Origin = new(812f, 451f, -625f);
        private readonly List<Object> _created = new();
        private Engine _engine = null!;
        private KlangAcousticScanner? _scanner;

        private sealed class Engine : IKlangEngine, IKlangFoley, IKlangVoiceChat, IKlangAcousticPaths
        {
            private int _next;
            private KlangHandle NewHandle() => KlangHandle.Create(++_next, _next, 42);
            public int Stops, Plays, Hits, Scrapes, Slides, Motion, Closed, Updates, Reflections, Rooms;
            public KlangImpact Last, LastStrike; // of any contact, and of an impact
            public KlangPlayRequest Request;
            public KlangListenerPose Pose;
            public KlangObstruction Path;
            public float Pitch, Thud, Speed, Force;
            public bool HasLevel = false;
            public int Capacity = 480;
            public KlangEngineState State => KlangEngineState.Running;
            public KlangResult<KlangHandle> Play(in KlangPlayRequest request)
            { Plays++; Request = request; return NewHandle(); }
            public KlangResult Stop(KlangHandle h, float fadeSeconds = .02f) { Stops++; return KlangResult.Ok; }
            public KlangResult SetPaused(KlangHandle h, bool paused) => KlangResult.Ok;
            public KlangResult SetMotion(KlangHandle h, Vector3 position, Vector3 velocity)
            { Motion++; return KlangResult.Ok; }
            public KlangResult SetObstruction(KlangHandle h, in KlangObstruction value)
            { Updates++; Path = value; return KlangResult.Ok; }
            public KlangResult SetRtpc(KlangHandle h, KlangRtpcId id, float value)
            {
                if (id == KlangFootstepDriver.ShoePitch) Pitch = value;
                if (id == KlangFootstepDriver.ThudGain) Thud = value;
                return KlangResult.Ok;
            }
            public KlangResult SetGlobalRtpc(KlangRtpcId id, float value) => KlangResult.Ok;
            public KlangResult SetSwitch(KlangHandle h, KlangId group, KlangId value) => KlangResult.Ok;
            public KlangResult SetListener(in KlangListenerPose pose) { Pose = pose; return KlangResult.Ok; }
            public KlangResult SetRoom(in KlangAcousticProbeSnapshot room) { Rooms++; return KlangResult.Ok; }
            public bool IsPlaying(KlangHandle h) => h.IsAssigned;
            public KlangResult<KlangHandle> Strike(in KlangImpact impact)
            { Hits++; Last = LastStrike = impact; return NewHandle(); }
            public KlangResult<KlangHandle> BeginScrape(in KlangImpact impact)
            { Scrapes++; Last = impact; return NewHandle(); }
            public KlangResult UpdateScrape(KlangHandle h, Vector3 position, float speed, float force)
            { Slides++; Speed = speed; Force = force; return KlangResult.Ok; }
            public KlangResult<KlangHandle> OpenStream(int sampleRate, KlangSpatialMode mode, KlangVoiceFx fx)
                => NewHandle();
            public KlangResult<int> Write(KlangHandle h, ReadOnlySpan<float> mono) => Math.Min(Capacity, mono.Length);
            public bool TryReadLevel(KlangHandle h, out KlangVoiceLevel level)
            { level = new KlangVoiceLevel { Rms = .1f, Peak = .75f, IsSpeaking = 1 }; return HasLevel; }
            public KlangResult CloseStream(KlangHandle h) { Closed++; return KlangResult.Ok; }
            public KlangResult SetReflections(KlangHandle handle, uint sequence, ReadOnlySpan<KlangScanRay> walls,
                ReadOnlySpan<KlangReflectionTap> taps, float dampingHz)
            { Reflections++; return KlangResult.Ok; }
        }

        [SetUp]
        public void SetUp() => _engine = new Engine();

        [TearDown]
        public void TearDown()
        {
            _scanner?.Shutdown();
            _scanner = null;
            for (int i = _created.Count - 1; i >= 0; i--)
            {
                if (_created[i] is GameObject go)
                {
                    if (go.TryGetComponent(out KlangEmitter emitter)) emitter.Stop();
                    if (go.TryGetComponent(out KlangVoiceEmitter chat)) chat.Close();
                    if (go.TryGetComponent(out KlangFootstepDriver foot)) foot.ResetFeet();
                }
                Object.DestroyImmediate(_created[i]);
            }
            _created.Clear();
        }

        private GameObject Place(Vector3 offset = default)
        {
            var go = new GameObject("Klang test") { layer = Layer };
            go.transform.position = Origin + offset;
            _created.Add(go);
            return go;
        }

        private T Asset<T>() where T : ScriptableObject
        {
            var asset = ScriptableObject.CreateInstance<T>();
            _created.Add(asset);
            return asset;
        }

        private KlangAcousticMaterialSO Material(KlangMaterialKind kind)
        {
            var asset = Asset<KlangAcousticMaterialSO>();
            asset.material = kind;
            return asset;
        }

        private KlangAcousticScanner Scanner()
        {
            _scanner = Place().AddComponent<KlangAcousticScanner>();
            _scanner.layers = Mask;
            _scanner.Construct(_engine);
            _scanner.Initialize();
            return _scanner;
        }

        private KlangEmitter Emitter(Vector3 offset)
        {
            var emitter = Place(offset).AddComponent<KlangEmitter>();
            emitter.Construct(_engine);
            Assert.IsTrue(emitter.Play(new KlangId(100)).IsOk);
            return emitter;
        }

        private BoxCollider Floor()
        {
            var ground = Place(Vector3.down * .5f).AddComponent<BoxCollider>();
            ground.size = new Vector3(20, 1, 20);
            Physics.SyncTransforms();
            return ground;
        }

        private static void Parity(float actual, float expected) =>
            Assert.That(actual, Is.EqualTo(expected).Within(Math.Max(1e-7f, math.abs(expected) * 1e-4f)));

        [TestCase(.1f, 1.0733333f, .12727922f)]
        [TestCase(.3f, .3009276f, .112249725f)]
        public void RustProbeReference(float alpha, float decay, float gain)
        {
            // rustc klang-spatial ProbeInput::estimate: cube(2 m), source=(1,0,0), scatter=0.2.
            using var storage = new NativeArray<KlangScanRay>(11, Allocator.Temp);
            var rays = storage;
            for (int i = 0; i < 6; i++)
                rays[i] = new KlangScanRay { Distance = 2, Absorption1k = alpha, Absorption4k = .4f, Scattering = .2f };
            var room = KlangProbeMath.Estimate(rays, default, 123);
            Assert.AreEqual(128, room.StructSize);
            Assert.AreEqual(123u, room.Sequence);
            Parity(room.VolumeCubicMetres, 64);
            Parity(room.SurfaceSquareMetres, 96);
            Parity(room.Rt60Mid, decay);
            var tap = KlangProbeMath.Mirror(0, rays[0], new float3(1, 0, 0), new float3(1, 0, 0));
            Parity(tap.Gain, gain);
            Parity(tap.DelaySeconds, .005830904f);
            Parity(tap.Pan, 1f);
            Parity(tap.Distance, 3f);
            rays[2] = default;
            room = KlangProbeMath.Estimate(rays, default, 124);
            Parity(room.VolumeCubicMetres, 0);
            Parity(room.Rt60Mid, .2f);
            Assert.Greater(room.ReflectPosX, 0);
        }

        [Test]
        public void RustOcclusionReferenceAndClosingOpeningTimes()
        {
            using var storage = new NativeArray<KlangScanRay>(5, Allocator.Temp);
            var rays = storage;
            var clear = KlangProbeMath.FromRays(rays, 0);
            rays[0] = new KlangScanRay { Loss1k = 20f, Loss4k = 40f };
            var edge = KlangProbeMath.FromRays(rays, 0);
            for (int i = 1; i < 5; i++) rays[i] = rays[0];
            var wall = KlangProbeMath.FromRays(rays, 0);
            Parity(clear.Occlusion, 0);
            Parity(clear.TransmissionLowPassHz, 20000);
            Parity(edge.Occlusion, .28936648f);
            Parity(edge.TransmissionLowPassHz, 20000);
            Parity(wall.Occlusion, .9f);
            Parity(wall.TransmissionLowPassHz, 402.01514f);
            var closing = KlangProbeMath.Smooth(clear, wall, .02f);
            var opening = KlangProbeMath.Smooth(wall, clear, .08f);
            Parity(closing.Occlusion, .9f * (1f - Mathf.Exp(-1f)));
            Parity(opening.Occlusion, .9f * Mathf.Exp(-1f));
            Parity(closing.TransmissionLowPassHz * opening.TransmissionLowPassHz, 20000f * 402.01514f);
        }

        [Test]
        public void SurfaceResolutionPrefersColliderThenPhysicsThenLayerThenConcrete()
        {
            var bank = Asset<KlangBankSO>();
            var floor = Floor();
            var wood = Material(KlangMaterialKind.WoodSoft);
            var gravel = Material(KlangMaterialKind.GravelDirt);
            var physical = new PhysicsMaterial("Klang gravel");
            _created.Add(physical);
            gravel.physicsMaterials.Add(physical);
            wood.layers = Mask;
            Assert.AreEqual(KlangMaterialKind.StoneConcrete, KlangSurface.Resolve(floor, bank).Material);
            bank.acousticMaterials.Add(wood);
            bank.acousticMaterials.Add(gravel);
            Assert.AreEqual(wood.material, KlangSurface.Resolve(floor, bank).Material);
            floor.sharedMaterial = physical;
            Assert.AreEqual(gravel.material, KlangSurface.Resolve(floor, bank).Material);
            var custom = floor.gameObject.AddComponent<KlangSurface>();
            custom.material = Material(KlangMaterialKind.WaterSurface);
            var data = KlangSurface.Resolve(floor, bank);
            Assert.AreEqual(KlangMaterialKind.WaterSurface, data.Material);
            Assert.AreEqual(KlangSurfaceModifier.Wet, data.Modifier);
            Assert.AreEqual(1f, data.Wetness);
        }

        [Test]
        public void OrderedPairWearableWetnessAndImpactBudget()
        {
            var source = Place().AddComponent<KlangPhysicsImpact>();
            source.Construct(_engine);
            source.material = Material(KlangMaterialKind.WoodHard);
            source.maxImpactsPerFrame = 2;
            var head = Place(Vector3.up).AddComponent<SphereCollider>();
            var target = head.gameObject.AddComponent<KlangPhysicsImpact>();
            target.material = Material(KlangMaterialKind.ClaySkinSlap);
            Assert.IsTrue(source.Strike(head, Origin, 1.25f, .5f).IsOk);
            Assert.AreEqual(KlangMaterialKind.WoodHard, _engine.Last.Striker);
            Assert.AreEqual(KlangMaterialKind.ClaySkinSlap, _engine.Last.Target);
            Assert.AreEqual(.5f, _engine.Last.EffectiveMass);
            Assert.AreEqual(1.25f, _engine.Last.NormalSpeed);
            target.wearableOverride = Material(KlangMaterialKind.EnamelPot);
            target.wetness = .25f;
            Assert.IsTrue(source.Strike(head, Origin, 5f, .7f).IsOk);
            Assert.AreEqual(KlangMaterialKind.EnamelPot, _engine.Last.Target);
            Assert.AreEqual(KlangSurfaceModifier.Wet, _engine.Last.Modifier);
            Assert.AreEqual(.25f, _engine.Last.Wetness);
            Assert.AreEqual(KlangError.CooldownActive, source.Strike(head, Origin, 5f, .7f).Error);
            Assert.AreEqual(KlangError.NotFinite, source.Strike(head, Origin, float.NaN, .7f).Error);
            Assert.AreEqual(2, _engine.Hits);
            Assert.AreEqual(0, _engine.Plays);
        }

        [Test]
        public void ScrapesArePerPairWithHysteresisAndImmediateExit()
        {
            var impact = Place().AddComponent<KlangPhysicsImpact>();
            impact.Construct(_engine);
            var own = impact.gameObject.AddComponent<SphereCollider>();
            var a = Floor();
            var b = Place(Vector3.up).AddComponent<BoxCollider>();
            impact.Slide(own, a, Origin, .04f, 20f, .02f);
            Assert.AreEqual(0, _engine.Scrapes);
            impact.Slide(own, a, Origin, 1f, 20f, .02f);
            Assert.That(_engine.Speed, Is.InRange(.85f, .87f));
            Assert.That(_engine.Force, Is.InRange(17f, 18f));
            impact.Slide(own, b, Origin, .06f, 10f, .02f);
            Assert.AreEqual(2, _engine.Scrapes);
            for (int i = 0; i < 3; i++) impact.Slide(own, a, Origin, .01f, 1f, .02f);
            Assert.AreEqual(0, _engine.Stops);
            impact.Slide(own, a, Origin, .01f, 1f, .02f);
            Assert.AreEqual(1, _engine.Stops);
            impact.Separate(own, b);
            impact.Separate(own, b);
            Assert.AreEqual(2, _engine.Stops);
        }

        [TestCase(KlangMaterialKind.WoodSoft, KlangSurfaceModifier.Dry)]
        [TestCase(KlangMaterialKind.HollowPlank, KlangSurfaceModifier.Dry)]
        [TestCase(KlangMaterialKind.GrassFoliage, KlangSurfaceModifier.Grass)]
        [TestCase(KlangMaterialKind.GravelDirt, KlangSurfaceModifier.Gravel)]
        [TestCase(KlangMaterialKind.StoneConcrete, KlangSurfaceModifier.Dry)]
        [TestCase(KlangMaterialKind.WaterSurface, KlangSurfaceModifier.Wet)]
        public void FootfallsRouteOneLayeredHitAndPitchOnlyTheShoe(KlangMaterialKind kind, KlangSurfaceModifier modifier)
        {
            var tag = Floor().gameObject.AddComponent<KlangSurface>();
            tag.material = Material(kind);
            var driver = Place().AddComponent<KlangFootstepDriver>();
            driver.Construct(_engine);
            driver.groundMask = Mask;
            driver.shoe = KlangShoe.LeatherBoot;
            Assert.IsTrue(driver.TriggerFootfall(true, Origin, 1f / 3f, 0f).IsOk);
            Assert.AreEqual(kind, _engine.Last.Target);
            Assert.AreEqual(modifier, _engine.Last.Modifier);
            Assert.AreEqual(KlangMaterialKind.WoodSoft, _engine.Last.Striker);
            Parity(_engine.Last.NormalSpeed, 1.5f);
            Parity(_engine.Pitch, 1f);
            float mass = _engine.Last.EffectiveMass;
            tag.wetness = .2f;
            driver.squat = 1f;
            Assert.IsTrue(driver.TriggerFootfall(false, Origin, 1f, 70f).IsOk);
            Assert.AreEqual(KlangSurfaceModifier.Wet, _engine.Last.Modifier);
            Parity(_engine.Last.NormalSpeed, 5.625f);
            Parity(_engine.Last.EffectiveMass, mass);
            Parity(_engine.Pitch, .9f * Mathf.Pow(2, -1f / 6f));
            Parity(_engine.Thud, Mathf.Sqrt(2f) * 1.4f);
            Assert.IsFalse(driver.LastFootfall.IsLeft);
            Assert.AreEqual(2, _engine.Hits);
        }

        [Test]
        public void PostIkCrossingLatchesSupportRejectsDuplicateAndReleasesSkid()
        {
            var surface = Floor().gameObject.AddComponent<KlangSurface>();
            surface.material = Material(KlangMaterialKind.HollowPlank);
            var driver = Place().AddComponent<KlangFootstepDriver>();
            driver.groundMask = Mask;
            driver.Construct(_engine);
            var heel = driver.leftHeel = Place(Vector3.up * .05f).transform;
            var toe = driver.leftToe = Place(Vector3.up * .05f).transform;
            driver.SampleAfterIK(.02f);
            driver.transform.position += Vector3.forward * .04f;
            heel.position = toe.position = Origin;
            driver.SampleAfterIK(.02f);
            Assert.AreEqual(1, _engine.Hits);
            Assert.IsFalse(driver.LastFootfall.ToeOff);
            Assert.That(driver.LastFootfall.CrossingFraction, Is.EqualTo(.7f).Within(.002f));
            uint id = driver.LastFootfall.ContactId;
            Assert.AreEqual(KlangError.CooldownActive, driver.TriggerFootfall(true, Origin, 1, 0).Error);
            surface.material = Material(KlangMaterialKind.WaterSurface);
            toe.position += Vector3.right * .03f;
            driver.SampleAfterIK(.02f);
            Assert.AreEqual(1, _engine.Scrapes);
            toe.position = Origin + Vector3.up * .15f;
            driver.SampleAfterIK(.02f);
            driver.SampleAfterIK(.02f);
            Assert.AreEqual(1, _engine.Stops);
            Assert.IsTrue(driver.LastFootfall.ToeOff);
            Assert.AreEqual(KlangMaterialKind.HollowPlank, _engine.Last.Target);
            Assert.AreEqual(id, driver.LastFootfall.ContactId);
            Assert.AreEqual(2, _engine.Hits);
        }

        [Test]
        public void StrideFallbackAlternatesAndCancelsOnTeleport()
        {
            Floor();
            var driver = Place().AddComponent<KlangFootstepDriver>();
            driver.Construct(_engine);
            driver.automaticStride = true;
            driver.strideLength = 1f;
            driver.groundMask = Mask;
            driver.SampleAfterIK(.2f);
            driver.transform.position += Vector3.forward * .5f;
            driver.SampleAfterIK(.2f);
            Assert.IsTrue(driver.LastFootfall.IsLeft);
            driver.transform.position += Vector3.forward * .5f;
            driver.SampleAfterIK(.2f);
            Assert.IsFalse(driver.LastFootfall.IsLeft);
            driver.transform.position += Vector3.right * 6f;
            driver.SampleAfterIK(.2f);
            Assert.AreEqual(2, _engine.Hits);
        }

        [Test]
        public void VoiceUsesSingleProducerCountsTailAndDecaysStaleMeter()
        {
            var voice = Place().AddComponent<KlangVoiceEmitter>();
            voice.Construct(_engine);
            voice.sampleRate = 44100;
            Assert.AreEqual(KlangError.UnsupportedFormat, voice.Open().Error);
            voice.sampleRate = 24000;
            Assert.IsTrue(voice.Open().IsOk);
            _engine.Capacity = 200;
            Assert.AreEqual(200, voice.Write(new float[240]).Value);
            Assert.AreEqual(40, voice.DroppedFrames);
            _engine.HasLevel = true;
            voice.Poll(.025f);
            Parity(voice.VoiceRms01, .1f);
            Parity(voice.VoicePeak01, .75f);
            Parity(voice.Mouth01, .6f * (1f - Mathf.Exp(-1f)));
            Assert.Greater(voice.HeadScale, 1f);
            _engine.HasLevel = false;
            voice.Poll(.11f);
            Assert.AreEqual(0f, voice.VoicePeak01);
            Assert.IsTrue(voice.Close().IsOk);
            Assert.AreEqual(KlangError.InvalidState, voice.Write(default).Error);
            Assert.AreEqual(1, _engine.Closed);
        }

        [Test]
        public void ListenerEmitterMotionRtpcAndCleanStop()
        {
            var listener = Place().AddComponent<KlangListener>();
            listener.Construct(_engine);
            listener.head = Place(Vector3.up).transform;
            var emitter = Emitter(Vector3.right);
            Assert.AreEqual(Origin + Vector3.right, _engine.Request.Position);
            Assert.IsTrue(listener.Sync(.02f).IsOk);
            listener.head.position += .1f * Vector3.right;
            emitter.transform.position += .1f * Vector3.up;
            listener.Sync(.02f);
            KlangSpatialSource.SyncAll(.02f);
            Assert.That(emitter.Velocity.y, Is.InRange(2f, 3f));
            Assert.That(_engine.Pose.Velocity.x, Is.InRange(2f, 3f));
            Assert.AreEqual(KlangError.NotFinite, emitter.SetRtpc(KlangRtpcId.Velocity, float.NaN).Error);
            Assert.IsTrue(emitter.SetRtpc(KlangRtpcId.Velocity, 2f).IsOk);
            Assert.IsTrue(emitter.Stop().IsOk);
            Assert.IsFalse(emitter.Handle.IsAssigned);
            Assert.AreEqual(1, _engine.Stops);
        }

        [Test]
        public void RuntimeDoesNotRegisterManagedRenderCallbacksOrUseLinq()
        {
            string runtime = Path.Combine(PackageInfo.FindForAssembly(typeof(KlangEmitter).Assembly).resolvedPath, "Runtime");
            foreach (var folder in new[] { "Components", "Acoustics" })
            {
                string[] files = Directory.GetFiles(Path.Combine(runtime, folder), "*.cs", SearchOption.AllDirectories);
                Assert.IsNotEmpty(files);
                foreach (string file in files)
                {
                    string code = File.ReadAllText(file);
                    foreach (string token in new[] { "System.Linq", "OnAudioFilterRead", "PCMReaderCallback",
                                 "PCMSetPositionCallback", "IAudioGenerator", "AudioClip.Create(", "UnityEvent" })
                        StringAssert.DoesNotContain(token, code, file);
                }
            }
            string voice = File.ReadAllText(Path.Combine(runtime, "Components", "KlangVoiceEmitter.cs"));
            StringAssert.Contains("Microphone.GetPosition(", voice);
            StringAssert.Contains("clip.GetData(buffer", voice);
        }

        [Test]
        public void ScannerWarmsColliderCacheIgnoresTriggerAndDiscardsStaleGenerations()
        {
            var scanner = Scanner();
            var emitter = Emitter(Vector3.forward * 4f);
            var wall = Place(Vector3.forward * 2f).AddComponent<BoxCollider>();
            wall.size = new Vector3(.04f, .04f, .05f);
            var asset = Material(KlangMaterialKind.WoodSoft);
            asset.overrideAcoustics = true;
            asset.transmissionLoss1k = 20;
            asset.transmissionLoss4k = 40;
            asset.absorption1k = .3f;
            var physical = new PhysicsMaterial("Klang wood");
            _created.Add(physical);
            asset.physicsMaterials.Add(physical);
            wall.sharedMaterial = physical;
            scanner.bank = Asset<KlangBankSO>();
            scanner.bank.acousticMaterials.Add(asset);
            Place(Vector3.forward).AddComponent<BoxCollider>().isTrigger = true;
            Physics.SyncTransforms();
            for (int i = 0; i < 4; i++)
            {
                scanner.Tick(Origin, Vector3.right, i);
                scanner.CompleteOffline(i);
            }
            Assert.AreEqual(11, scanner.RayCount);
            Parity(scanner.Rays[4].Absorption1k, .3f);
            Parity(scanner.Rays[6].Loss1k, 20);
            Parity(scanner.Obstructions[0].Occlusion, .28936648f);
            Assert.IsFalse(scanner.Rays[7].Blocked);
            Assert.AreEqual(KlangObjectId.Of(wall), scanner.Rays[6].ColliderId);
            Assert.AreEqual(6, scanner.EmitterTaps(0).Length);
            scanner.Tick(Origin, Vector3.right, 5);
            emitter.Stop();
            emitter.Play(new KlangId(2));
            scanner.CompleteOffline(5);
            Assert.AreEqual(4, _engine.Updates);
            Assert.AreEqual(5, _engine.Rooms);
        }

        [Test]
        public void ScannerPrioritizesVoiceAndHandlesVerticalAndCoincidentPaths()
        {
            var scanner = Scanner();
            scanner.raysPerFrame = 11;
            Emitter(Vector3.right * 2f);
            var voice = Place(Vector3.up * 3f).AddComponent<KlangVoiceEmitter>();
            voice.Construct(_engine);
            var handle = voice.Open().Value;
            scanner.Tick(Origin, Vector3.right, 10);
            scanner.CompleteOffline(10);
            Assert.AreEqual(handle, scanner.Handles[0]);
            Parity((scanner.Rays[7].End - scanner.Rays[6].End).magnitude, .12f);
            voice.transform.position = Origin;
            KlangSpatialSource.SyncAll(.016f);
            scanner.Tick(Origin, Vector3.right, 11);
            scanner.CompleteOffline(11);
            Assert.AreEqual(Origin, scanner.Rays[6].End);
            Parity(scanner.Obstructions[0].Occlusion, 0);
        }

        [Test]
        public void ZoneTransitionsRetainGeometryAndFollowOneHundredMillisecondTarget()
        {
            var zone = Place().AddComponent<KlangRoomZone>();
            zone.room = KlangRoomZone.Preset.ConcreteGarage;
            zone.GetComponent<BoxCollider>().size = new Vector3(6, 6, 6);
            Assert.IsTrue(zone.Register().IsOk);
            try
            {
                Parity(zone.Weight(Origin + Vector3.right * 3), .5f);
                var scanner = Scanner();
                scanner.Tick(Origin, Vector3.right, 20);
                scanner.CompleteOffline(20);
                Parity(scanner.Snapshot.Rt60Mid, 2.15f);
                Parity(scanner.DampingHz, 6600f);
                Parity(scanner.Snapshot.VolumeCubicMetres, 0f);
                scanner.Tick(Origin + Vector3.right * 5, Vector3.right, 20.1);
                scanner.CompleteOffline(20.1);
                Parity(scanner.Snapshot.Rt60Mid, 2.15f * Mathf.Pow(.2f / 2.15f, 1f - Mathf.Exp(-1f)));
            }
            finally { zone.Unregister(); }
        }

        [Test]
        public void U2_MotionParametersContactsFootstepsAndVoice()
        {
            var emitters = new KlangEmitter[64];
            for (int i = 0; i < emitters.Length; i++) emitters[i] = Emitter(Vector3.forward * i);
            var listener = Place().AddComponent<KlangListener>();
            listener.Construct(_engine);
            var floor = Floor();
            floor.gameObject.AddComponent<KlangSurface>().material = Material(KlangMaterialKind.HollowPlank);
            var driver = Place().AddComponent<KlangFootstepDriver>();
            driver.groundMask = Mask;
            driver.Construct(_engine);
            var impact = Place(Vector3.up).AddComponent<KlangPhysicsImpact>();
            impact.material = Material(KlangMaterialKind.WoodHard);
            impact.maxImpactsPerFrame = Frames + Warmup;
            impact.Construct(_engine);
            var striker = impact.gameObject.AddComponent<BoxCollider>();
            var voice = Place().AddComponent<KlangVoiceEmitter>();
            voice.Construct(_engine);
            Assert.IsTrue(voice.Open().IsOk);
            var mono = new float[480];
            var marker = new ProfilerMarker("Klang.U2.Components");
            var ticks = new long[Frames];
            Run(-Warmup, 0);
            Assert.That(() => Run(0, Frames), Is.Not.AllocatingGCMemory());
            impact.Separate(striker, floor);
            Assert.AreEqual((Frames + Warmup) * 2, _engine.Hits);
            Assert.AreEqual(Frames + Warmup, _engine.Slides);
            Assert.AreEqual((Frames + Warmup) * 65 + 1, _engine.Motion);
            Performance("U2 components", ticks, 500);

            void Run(int first, int end)
            {
                for (int i = first; i < end; i++)
                {
                    long start = Stopwatch.GetTimestamp();
                    using (marker.Auto())
                    {
                        for (int e = 0; e < 64; e++)
                            emitters[e].transform.position = Origin + new Vector3(i * .001f, 0, e);
                        listener.Sync(1f / 60);
                        KlangSpatialSource.SyncAll(1f / 60);
                        for (int e = 0; e < 8; e++) emitters[e].SetRtpc(KlangRtpcId.Velocity, i * .001f);
                        impact.Strike(floor, Origin, 2f, .5f);
                        impact.Slide(striker, floor, Origin, .5f, 10f, .02f);
                        driver.TriggerFootfall((i & 1) == 0, Origin, .7f, 20f);
                        voice.Write(mono);
                        voice.Poll(1f / 60);
                    }
                    if (i >= 0) ticks[i] = Stopwatch.GetTimestamp() - start;
                }
            }
        }

        /// <summary>
        /// The gates above are worth nothing if they cannot fail: GC.GetAllocatedBytesForCurrentThread(), which they once used,
        /// always returns 0 in the Mono of Unity.
        /// </summary>
        [Test]
        public void TheAllocationGateCatchesOneSmallObjectInAThousandFrames()
        {
            var emitters = new KlangEmitter[8];
            for (int i = 0; i < emitters.Length; i++) emitters[i] = Emitter(Vector3.forward * i);
            object? leak = null;
            int leakAt = -1;
            Run();
            Assert.That(Run, Is.Not.AllocatingGCMemory());
            leakAt = 500;
            Assert.That(Run, Is.AllocatingGCMemory(), "one object in frame 500 must be noticed");
            Assert.IsNotNull(leak);

            void Run()
            {
                for (int i = 0; i < Frames; i++)
                {
                    foreach (KlangEmitter emitter in emitters) emitter.transform.position += Vector3.right * .001f;
                    KlangSpatialSource.SyncAll(1f / 60);
                    if (i == leakAt) leak = new object();
                }
            }
        }

        [Test]
        public void MicrophonePacketDownmixWrapsWithoutAllocating()
        {
            var clip = AudioClip.Create("Klang test ring", 960, 2, 48000, false);
            _created.Add(clip);
            var stereo = new float[1920];
            stereo[1918] = .25f;
            stereo[1919] = .75f;
            stereo[0] = -.2f;
            stereo[1] = -.4f;
            Assert.IsTrue(clip.SetData(stereo, 0));
            var packet = new float[960];
            Assert.IsTrue(KlangVoiceEmitter.ReadMonoPacket(clip, 959, packet));
            Parity(packet[0], .5f);
            Parity(packet[1], -.3f);
            bool read = true;
            Assert.That(() =>
            {
                for (int i = 0; i < Frames; i++) read &= KlangVoiceEmitter.ReadMonoPacket(clip, i % 960, packet);
            }, Is.Not.AllocatingGCMemory());
            Assert.IsTrue(read);
        }

        [Test]
        public void ReplayRecyclesRegistrySlotsAndDoesNotAllocate()
        {
            var emitter = Emitter(Vector3.up);
            var id = new KlangId(123);
            emitter.Stop();
            emitter.Play(id);
            int played = 0;
            Assert.That(() =>
            {
                for (int i = 0; i < Frames; i++)
                {
                    emitter.Stop();
                    if (emitter.Play(id).IsOk) played++;
                }
            }, Is.Not.AllocatingGCMemory());
            Assert.AreEqual(Frames, played);
        }

        [Test]
        public void DirectBundlesRotateStaleEmittersAndExcludeEmitterItself()
        {
            var scanner = Scanner();
            scanner.raysPerFrame = 11;
            var go = Place(Vector3.forward * 3f);
            go.AddComponent<BoxCollider>();
            var first = go.AddComponent<KlangEmitter>();
            first.Construct(_engine);
            first.Play(new KlangId(30));
            var second = Emitter(Vector3.right * 4f);
            Physics.SyncTransforms();
            bool seenFirst = false, seenSecond = false;
            for (int i = 0; i < 8; i++)
            {
                scanner.Tick(Origin, Vector3.right, i + 10);
                scanner.CompleteOffline(i + 10);
                Assert.AreEqual(1, scanner.EmitterCount);
                seenFirst |= scanner.Handles[0] == first.Handle;
                seenSecond |= scanner.Handles[0] == second.Handle;
                Parity(scanner.Obstructions[0].Occlusion, 0);
            }
            Assert.IsTrue(seenFirst && seenSecond);
        }

        [UnityEngine.TestTools.UnityTest]
        public System.Collections.IEnumerator LiveCollisionAndDisableLifecycle()
        {
            yield return new UnityEngine.TestTools.EnterPlayMode();
            // The domain has reloaded. Use a fresh engine and a real falling rigidbody.
            var engine = new Engine();
            var listenerObject = new GameObject("Klang listener");
            listenerObject.SetActive(false);
            var listener = listenerObject.AddComponent<KlangListener>();
            listener.Construct(engine);
            listenerObject.transform.position = Origin;
            listenerObject.SetActive(true);
            var actor = new GameObject("Klang actor");
            actor.SetActive(false);
            actor.transform.position = Origin + Vector3.up;
            var body = actor.AddComponent<Rigidbody>();
            actor.AddComponent<BoxCollider>();
            var impact = actor.AddComponent<KlangPhysicsImpact>();
            impact.Construct(engine);
            var wood = ScriptableObject.CreateInstance<KlangAcousticMaterialSO>();
            wood.material = KlangMaterialKind.WoodHard;
            impact.material = wood;
            var emitter = actor.AddComponent<KlangEmitter>();
            emitter.Construct(engine);
            var chat = actor.AddComponent<KlangVoiceEmitter>();
            chat.Construct(engine);
            var floor = new GameObject("Klang support");
            floor.transform.position = Origin + Vector3.down * .5f;
            floor.AddComponent<BoxCollider>().size = new Vector3(8, 1, 8);
            var surface = floor.AddComponent<KlangSurface>();
            floor.AddComponent<KlangPhysicsImpact>().Construct(engine);
            var pot = ScriptableObject.CreateInstance<KlangAcousticMaterialSO>();
            pot.material = KlangMaterialKind.EnamelPot;
            surface.wearableOverride = pot;
            actor.SetActive(true);
            Assert.IsTrue(emitter.Play(new KlangId(1)).IsOk);
            Assert.IsTrue(chat.Handle.IsAssigned);
            Assert.AreSame(listener, KlangListener.Active);
            body.linearVelocity = new Vector3(0f, -2f, 0f);
            // The test steps the physics itself: how many steps fit into a frame depends on the load of the machine.
            SimulationMode mode = Physics.simulationMode;
            Physics.simulationMode = SimulationMode.Script;
            const float step = .02f;
            for (int i = 0; i < 100 && engine.Hits == 0; i++) Physics.Simulate(step);
            for (int i = 0; i < 10; i++) Physics.Simulate(step); // resting on the floor is not another impact
            Physics.simulationMode = mode;
            for (int i = 0; i < 60 && engine.Motion < 3; i++)
            {
                actor.transform.position += Vector3.right * .01f;
                yield return null;
            }
            Assert.AreEqual(1, engine.Hits);
            Assert.AreEqual(KlangMaterialKind.WoodHard, engine.LastStrike.Striker);
            Assert.AreEqual(KlangMaterialKind.EnamelPot, engine.LastStrike.Target);
            Assert.AreEqual(body.mass, engine.LastStrike.EffectiveMass);
            // Half a metre down from 2 m/s: sqrt(2^2 + 2 * 9.81 * 0.5) = 3.72 m/s, within one step of gravity.
            Assert.That(engine.LastStrike.NormalSpeed, Is.EqualTo(3.72f).Within(9.81f * step + .01f));
            Assert.GreaterOrEqual(engine.Motion, 3);
            actor.SetActive(false);
            listenerObject.SetActive(false);
            Assert.IsFalse(emitter.Handle.IsAssigned);
            Assert.IsFalse(chat.Handle.IsAssigned);
            Assert.IsNull(KlangListener.Active);
            Assert.AreEqual(1, engine.Closed);
            Assert.GreaterOrEqual(engine.Stops, 1);
            Object.Destroy(pot);
            Object.Destroy(wood);
            Object.Destroy(floor);
            Object.Destroy(actor);
            Object.Destroy(listenerObject);
            yield return new UnityEngine.TestTools.ExitPlayMode();
        }

        private const int Frames = 1000, Warmup = 120;

        private static void Performance(string label, long[] ticks, double budgetUs)
        {
            Array.Sort(ticks);
            double micros = 1e6 / Stopwatch.Frequency;
            UnityEngine.Debug.Log($"Klang {label} frames={Frames} warmup={Warmup} GC=0 allocations " +
                $"p50={ticks[499] * micros:F3}us p95={ticks[949] * micros:F3}us " +
                $"p99={ticks[989] * micros:F3}us max={ticks[999] * micros:F3}us");
            Assert.Less(ticks[949] * micros, budgetUs);
        }

        private void BuildBenchmarkScene()
        {
            var cube = GameObject.CreatePrimitive(PrimitiveType.Cube);
            var mesh = cube.GetComponent<MeshFilter>().sharedMesh;
            Object.DestroyImmediate(cube);
            for (int i = 0; i < 250; i++)
            {
                int axis = i % 6;
                Vector3 direction = default;
                direction[axis / 2] = axis % 2 == 0 ? 1f : -1f;
                Vector3 size = Vector3.one * 10f;
                size[axis / 2] = .08f;
                var go = Place(i < 24 ? direction * (2.04f + .3f * (i / 6))
                    : new Vector3(i % 15 - 7, (i / 15) % 8 - 4, 8 + 2 * (i / 120)));
                if (i < 24) go.transform.localScale = size;
                if (i < 6 || i >= 206) go.AddComponent<MeshCollider>().sharedMesh = mesh;
                else go.AddComponent<BoxCollider>();
            }
            for (int i = 0; i < 11; i++)
                Emitter(new Vector3(Mathf.Cos(i * .57f) * 7, i % 3 - 1, Mathf.Sin(i * .57f) * 7));
            Physics.SyncTransforms();
        }

        [Test]
        public void U3_Burst61RaysFourHits200Boxes50Meshes()
        {
            Assert.IsTrue(BurstCompiler.IsEnabled);
            BuildBenchmarkScene();
            var scanner = Scanner();
            var ticks = new long[Frames];
            var latency = new long[Frames];
            int submitted = 0, completed = 0;
            // Prime the one-frame pipeline. Each timed Tick consumes one result AND submits the next.
            Assert.IsTrue(scanner.Tick(Origin, Vector3.right, 90));
            Assert.IsTrue(System.Threading.SpinWait.SpinUntil(() => scanner.HasCompletedScan, 10000));
            Run(-Warmup, 0);
            Assert.That(() => Run(0, Frames), Is.Not.AllocatingGCMemory());
            Assert.AreEqual(Frames + Warmup, submitted);
            Assert.AreEqual(submitted, completed);
            Assert.AreEqual(61, scanner.Rays.Length);
            Assert.AreEqual(11, scanner.Handles.Length);
            Assert.AreEqual(completed * 11, _engine.Updates);
            Assert.AreEqual(completed * 11, _engine.Reflections);
            for (int i = 0; i < scanner.RayCount; i++)
                Assert.AreEqual(4, scanner.GetRay(i).HitCount, $"Ray {i}");
            Parity(scanner.Snapshot.VolumeCubicMetres, 64);
            Parity(scanner.Rays[6].Loss1k, 80);
            Assert.Greater(scanner.ListenerTaps[0].Gain, 0);
            Array.Sort(latency);
            UnityEngine.Debug.Log($"Klang U3 wall including worker wait p95={latency[949] * 1e6 / Stopwatch.Frequency:F3}us");
            Performance("U3 main", ticks, 150);

            void Run(int first, int end)
            {
                for (int i = first; i < end; i++)
                {
                    double time = 100 + i / 60.0;
                    long start = Stopwatch.GetTimestamp();
                    if (scanner.Tick(Origin, Vector3.right, time)) submitted++;
                    if (i >= 0) ticks[i] = Stopwatch.GetTimestamp() - start;
                    if (scanner.Snapshot.Sequence == submitted) completed++;
                    // Replace the gap between LateUpdates with a bounded fence poll. Include this wait
                    // only in the separate wall-clock latency distribution, never in gameplay cost.
                    while (!scanner.HasCompletedScan)
                    {
                        if (Stopwatch.GetTimestamp() - start > Stopwatch.Frequency * 5) Assert.Fail("Stalled scan");
                        System.Threading.Thread.SpinWait(16);
                    }
                    if (i >= 0) latency[i] = Stopwatch.GetTimestamp() - start;
                }
            }
        }
    }
}
