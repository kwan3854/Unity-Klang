#nullable enable
using System;
using System.Collections;
using System.Collections.Generic;
using System.Linq;
using Klang.Acoustics;
using Klang.Authoring;
using Klang.Components;
using NUnit.Framework;
using UnityEngine;
using UnityEngine.TestTools;
using Object = UnityEngine.Object;

namespace Klang.Tests
{
    /// <summary>Gate U8, parts 3 and 4: limits under real collisions, and modulated events in the busy scene of gate U1.</summary>
    public sealed class KlangV02EventsPlayTests
    {
        private const int Rate = 48000, FrameRate = 60;
        private readonly List<Object> _owned = new List<Object>();
        private KlangStageBank? _content;
        private KlangEngine? _engine;

        [SetUp]
        public void SetUp()
        {
            KlangPlayMode.RequireLibrary();
            _content = new KlangStageBank();
        }

        [TearDown]
        public void TearDown()
        {
            Time.captureDeltaTime = 0f;
            KlangStage.DestroyAll();
            foreach (Object item in _owned) if (item != null) Object.DestroyImmediate(item);
            _owned.Clear();
            _engine?.Dispose();
            _engine = null;
            _content?.Destroy();
        }

        private T Own<T>(T item) where T : Object { _owned.Add(item); return item; }

        // ---- 50 bricks --------------------------------------------------------------------------------------------

        /// <summary>Stands between the component, which keeps its results to itself, and the engine.</summary>
        private sealed class Witness : IKlangFoley
        {
            private readonly KlangEngine _engine;
            internal readonly Dictionary<KlangError, int> Results = new Dictionary<KlangError, int>();
            internal readonly List<KlangHandle> Started = new List<KlangHandle>();
            internal Witness(KlangEngine engine) => _engine = engine;

            public KlangResult<KlangHandle> Strike(in KlangImpact impact)
            {
                KlangResult<KlangHandle> result = _engine.Strike(impact);
                Results[result.Error] = Count(result.Error) + 1;
                if (result.IsOk && result.Value.IsAssigned) Started.Add(result.Value);
                return result;
            }

            internal int Count(KlangError error) => Results.TryGetValue(error, out int count) ? count : 0;
            public KlangResult<KlangHandle> BeginScrape(in KlangImpact contact) => _engine.BeginScrape(contact);
            public KlangResult UpdateScrape(KlangHandle scrape, Vector3 position, float tangentialSpeed, float normalForce) => _engine.UpdateScrape(scrape, position, tangentialSpeed, normalForce);
        }

        /// <summary>50 bricks, 3 to 40 m away, that land on a steel floor between 0.3 and 0.9 s from now.</summary>
        private void Drop(KlangEngine engine, IKlangFoley foley)
        {
            const int bricks = 50;
            var steel = Own(KlangAssetFactory.AcousticMaterial(KlangMaterialKind.HeavySteel, "Bricks"));
            GameObject floor = Own(new GameObject("Floor"));
            floor.transform.position = new Vector3(0f, -0.5f, 0f);
            floor.AddComponent<BoxCollider>().size = new Vector3(100f, 1f, 100f);
            floor.AddComponent<KlangSurface>().material = steel;
            for (int i = 0; i < bricks; i++)
            {
                GameObject brick = Own(new GameObject("Brick " + i));
                brick.SetActive(false);
                // 21 and 50 have no common factor, so near and far bricks land in turn.
                float distance = 3f + 37f * i / (bricks - 1), angle = i * 2.399f, seconds = 0.3f + 0.6f * (i * 21 % bricks) / (bricks - 1);
                float height = 0.5f * -Physics.gravity.y * seconds * seconds;
                brick.transform.position = new Vector3(distance * Mathf.Cos(angle), 0.1f + height, distance * Mathf.Sin(angle));
                brick.AddComponent<BoxCollider>().size = Vector3.one * 0.2f;
                var body = brick.AddComponent<Rigidbody>();
                body.mass = 2f;
                body.linearDamping = 0f;
                body.constraints = RigidbodyConstraints.FreezeRotation | RigidbodyConstraints.FreezePositionX | RigidbodyConstraints.FreezePositionZ;
                var impact = brick.AddComponent<KlangPhysicsImpact>();
                impact.Construct(engine, foley);
                impact.material = _content!.Stone;
                brick.SetActive(true);
            }
        }

        /// <summary>The first, second and last row of the table in SPEC_04 section 3.3.</summary>
        public enum Limits { None, Polyphony, All }

        [UnityTest, Timeout(60000)]
        public IEnumerator U8_FiftyBricksKeepTheLimitsOfTheMatrix([Values] Limits limits)
        {
            KlangMaterialMatrixSO matrix = _content!.Bank.materials!;
            matrix.maxInstances = 64;
            if (limits != Limits.None) (matrix.maxInstances, matrix.steal) = (8, KlangEventSO.Steal.Quietest);
            if (limits == Limits.All) (matrix.cooldownSeconds, matrix.audibilityCullDb) = (0.02f, -45f);
            // Rendered in step with the physics, at full level and without a loudspeaker.
            KlangEngineConfig config = KlangStage.Quiet(KlangOutputMode.Offline);
            (config.masterGainDb, config.sampleRate) = (0f, Rate);
            _engine = KlangEngine.Create(config, _content.Bank).Value;
            _engine.SetListener(new KlangListenerPose { Position = Vector3.up, Forward = Vector3.forward, Up = Vector3.up });
            var witness = new Witness(_engine);
            Drop(_engine, witness);
            Time.captureDeltaTime = 1f / FrameRate;
            var block = new float[Rate / FrameRate * 2];
            int most = 0, voices = 0;
            float peak = 0f;
            for (int frame = 0; frame < 2 * FrameRate; frame++)
            {
                yield return null;
                Assert.That(_engine.RenderOffline(block, 2).IsOk);
                _engine.Update();
                foreach (float sample in block) peak = Math.Max(peak, Math.Abs(sample));
                most = Math.Max(most, witness.Started.Count(_engine.IsPlaying));
                if (_engine.TryReadStats(out KlangEngineStats stats)) voices = Math.Max(voices, stats.RealVoices);
            }

            int impacts = witness.Results.Values.Sum();
            Debug.Log($"Klang U8 bricks, limits {limits}: {impacts} impacts, {witness.Started.Count} started, at most {most} at once and {voices} real voices; "
                + $"culled {witness.Count(KlangError.Culled)}, cooldown {witness.Count(KlangError.CooldownActive)}, polyphony {witness.Count(KlangError.PolyphonyLimitReached)}, peak {20f * Mathf.Log10(peak):F1} dBFS");
            Assert.That(impacts, Is.InRange(50, 70), "every brick lands");
            Assert.That(witness.Results.Keys, Is.SubsetOf(new[] { KlangError.None, KlangError.Culled, KlangError.CooldownActive, KlangError.PolyphonyLimitReached }));
            Assert.That(peak, Is.InRange(0.01f, 0.97f));
            if (limits == Limits.None)
            {
                Assert.That(witness.Started.Count, Is.EqualTo(impacts));
                Assert.That(most, Is.GreaterThan(16), "without limits they pile up, or this test proves nothing");
                yield break;
            }

            Assert.That(most, Is.InRange(1, 8));
            Assert.That(voices, Is.InRange(1, 8));
            if (limits == Limits.Polyphony)
            {
                Assert.That(most, Is.EqualTo(8));
                Assert.That(witness.Count(KlangError.PolyphonyLimitReached), Is.GreaterThan(0));
                yield break;
            }

            Assert.That(witness.Count(KlangError.Culled), Is.GreaterThan(0));
            Assert.That(witness.Count(KlangError.CooldownActive), Is.GreaterThan(0));
        }

        // ---- Modulated events in the scene of gate U1 ------------------------------------------------------------

        private KlangModulatorSO Modulator(string key, KlangModulatorSO.Kind kind, float rate, KlangModulatorSO.Wave wave = KlangModulatorSO.Wave.Sine)
        {
            KlangModulatorSO asset = Own(KlangAssetFactory.Create<KlangModulatorSO>(key));
            (asset.kind, asset.rateHz, asset.wave, asset.attackMs) = (kind, rate, wave, 200f);
            return asset;
        }

        /// <summary>Two of the four loops of the stage, 16 emitters each, get four routes. All follow a defined parameter.</summary>
        private void Modulate(KlangStageBank content)
        {
            KlangModulatorSO sway = Modulator("Sway", KlangModulatorSO.Kind.Lfo, 3f), drift = Modulator("Drift", KlangModulatorSO.Kind.Lfo, 0.7f, KlangModulatorSO.Wave.SmoothRandom);
            KlangModulatorSO detune = Modulator("Detune", KlangModulatorSO.Kind.Random, 1f), swell = Modulator("Swell", KlangModulatorSO.Kind.Envelope, 1f);
            for (int i = 0; i < 2; i++)
            {
                List<KlangModulatorRoute> routes = content.Loops[i].modulators;
                routes.Add(new KlangModulatorRoute { modulator = sway, target = KlangRtpcCurve.Target.GainDb, amount = 3f });
                routes.Add(new KlangModulatorRoute { modulator = drift, target = KlangRtpcCurve.Target.LowPassHz, amount = 1f });
                routes.Add(new KlangModulatorRoute { modulator = detune, target = KlangRtpcCurve.Target.PitchSemitones, amount = 0.3f });
                routes.Add(new KlangModulatorRoute { modulator = swell, target = KlangRtpcCurve.Target.NodeWeight, amount = 1f, nodeId = 1 });
            }

            KlangParametersSO parameters = Own(KlangAssetFactory.Create<KlangParametersSO>("Stage/Parameters"));
            parameters.parameters.Add(new KlangParameterDef { name = "Rpm", seekUpPerSecond = 2f, seekDownPerSecond = 1f });
            content.Bank.parameters = parameters;
            content.Bank.mixer!.hdr = KlangHdrSettings.Default;
            content.Bank.mixer.hdr.Enabled = true;
        }

        [UnityTest, Timeout(120000)]
        public IEnumerator U8_ThirtyTwoModulatedEventsInTheBusySceneAllocateNothing()
        {
            const int warmup = 120, frames = 1000, pace = 120;
            KlangStage control = KlangStage.Build(null, _content!);
            int[] unity;
            using (var meter = new KlangFrameMeter(warmup, frames, pace))
            {
                Assert.That(meter.IsValid, "GC.Alloc cannot be recorded here: use the Editor or a development build");
                while (!meter.Done) yield return null;
                unity = meter.Allocations;
            }

            Object.DestroyImmediate(control.gameObject);
            yield return null;

            Modulate(_content!);
            _engine = KlangPlayMode.Start(KlangOutputMode.NativeMixerEffect, _content!);
            KlangStage stage = KlangStage.Build(_engine, _content!);
            KlangEmitter[] modulated = stage.GetComponentsInChildren<KlangEmitter>().Where(emitter => emitter.sound == _content!.Loops[0] || emitter.sound == _content!.Loops[1]).ToArray();
            Assert.That(modulated.Length, Is.EqualTo(32));
            int[] klang;
            using (var meter = new KlangFrameMeter(warmup, frames, pace))
            {
                while (!meter.Done) yield return null;
                klang = meter.Allocations;
            }

            Assert.That(modulated.Count(emitter => _engine.IsPlaying(emitter.Handle)), Is.EqualTo(32), "modulated sounds at the end");
            _engine.TryReadStats(out KlangEngineStats stats);
            Debug.Log($"Klang U8 modulated scene, {frames} frames: allocations without Klang {unity.Sum()} (worst frame {unity.Max()}), with 32 modulated events {klang.Sum()} (worst frame {klang.Max()}); "
                + $"real voices {stats.RealVoices} + {stats.VirtualVoices} virtual, rejected {stats.CommandsRejected}, native {stats.NativeBytes / 1048576f:F2} MiB");
            Assert.That(stats.Output, Is.EqualTo(KlangOutputKind.NativeMixerEffect));
            Assert.That(stats.RealVoices, Is.GreaterThanOrEqualTo(32));
            Assert.That(stats.SanitizedSamples, Is.Zero);
            Assert.That(klang.Sum(), Is.LessThanOrEqualTo(unity.Sum()), "allocations that Klang adds in " + frames + " frames");
            Assert.That(klang.Max(), Is.LessThanOrEqualTo(unity.Max()), "allocations in the worst frame");
        }
    }
}
