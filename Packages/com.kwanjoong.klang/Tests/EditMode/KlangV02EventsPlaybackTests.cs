#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using Klang.Components;
using Klang.Native;
using NUnit.Framework;
using UnityEngine;
using UnityEngine.TestTools;
using UnityEngine.TestTools.Constraints;
using Is = UnityEngine.TestTools.Constraints.Is;
using Object = UnityEngine.Object;

namespace Klang.Tests
{
    /// <summary>
    /// Limits, shuffles, game parameters, modulators and HDR as a game uses them: through the engine and into the samples.
    /// What a library without native instances has to do as well runs on the silent backend too.
    /// </summary>
    public sealed unsafe class KlangV02EventsPlaybackTests
    {
        private const int Rate = 48000, Block = Rate / 100;
        private readonly List<Object> _owned = new List<Object>();
        private readonly List<KlangEngine> _engines = new List<KlangEngine>();
        private readonly float[] _block = new float[Block * 2];
        private readonly List<float> _heard = new List<float>(); // the left channel since Listen

        [TearDown]
        public void TearDown()
        {
            foreach (KlangEngine engine in _engines) engine.Dispose();
            _engines.Clear();
            foreach (Object item in _owned) if (item != null) Object.DestroyImmediate(item);
            _owned.Clear();
        }

        // ---- fixtures ---------------------------------------------------------------------------------------------

        private T New<T>(string key) where T : KlangAssetSO
        {
            T asset = KlangAssetFactory.Create<T>(key);
            _owned.Add(asset);
            return asset;
        }

        /// <summary>A sine whose loop has no seam: the length is a whole number of periods.</summary>
        private AudioClip Tone(float hertz, float peak = 0.1f, float seconds = 0.5f)
        {
            var samples = new float[Mathf.RoundToInt(seconds * Rate)];
            for (int i = 0; i < samples.Length; i++) samples[i] = peak * Mathf.Sin(2f * Mathf.PI * hertz * i / Rate);
            AudioClip clip = AudioClip.Create("tone " + hertz, samples.Length, 1, Rate, false);
            clip.SetData(samples, 0);
            _owned.Add(clip);
            return clip;
        }

        private KlangSampleNode Loop(int id, float hertz, float peak = 0.1f) => new KlangSampleNode { id = id, clip = Tone(hertz, peak), loop = true };
        private KlangSampleNode Shot(int id, float hertz, float peak = 0.1f, float seconds = 0.5f) => new KlangSampleNode { id = id, clip = Tone(hertz, peak, seconds) };

        /// <summary>Without variance and in 2D, so that a level is a level.</summary>
        private KlangEventSO Event(string key, params KlangNode[] nodes)
        {
            KlangEventSO asset = New<KlangEventSO>(key);
            asset.nodes.AddRange(nodes);
            asset.rootId = nodes[0].id;
            asset.gainDb = asset.pitchSemitones = default;
            asset.spatial = KlangSpatialMode.Flat2D;
            asset.reverbSendDb = -80f;
            return asset;
        }

        private static KlangRtpcCurve Curve(string parameter, KlangRtpcCurve.Target target, float from, float to)
            => new KlangRtpcCurve { parameter = parameter, target = target, curve = AnimationCurve.Linear(0f, from, 1f, to) };

        private KlangModulatorSO Modulator(string key, KlangModulatorSO.Kind kind, float rate = 1f, KlangModulatorSO.Wave wave = KlangModulatorSO.Wave.Sine)
        {
            KlangModulatorSO asset = New<KlangModulatorSO>(key);
            (asset.kind, asset.rateHz, asset.wave) = (kind, rate, wave);
            return asset;
        }

        private static void Route(KlangEventSO asset, KlangModulatorSO modulator, KlangRtpcCurve.Target target, float amount, int node = 0)
            => asset.modulators.Add(new KlangModulatorRoute { modulator = modulator, target = target, amount = amount, nodeId = node });

        private KlangBankSO Bank(params KlangEventSO[] events)
        {
            KlangBankSO bank = New<KlangBankSO>("Bank");
            bank.events.AddRange(events);
            return bank;
        }

        private KlangEngine Create(KlangBankSO bank, KlangBackendMode backend = KlangBackendMode.Native, uint seed = 7)
        {
            if (backend == KlangBackendMode.Native && KlangNativeBackend.Instance.Probe() == KlangError.NativeLibraryMissing)
                Assert.Ignore("audioplugin_klang is not built with klang-ffi for this Editor: run scripts/build-native.sh, then restart the Editor.");
            KlangEngineConfig config = KlangEngineConfig.Default;
            (config.output, config.backend, config.sampleRate, config.randomSeed) = (KlangOutputMode.Offline, backend, Rate, seed);
            KlangResult<KlangEngine> created = KlangEngine.Create(config, bank);
            Assert.That(created.Error, Is.EqualTo(KlangError.None));
            Assert.That(created.Value.IsNative, Is.EqualTo(backend == KlangBackendMode.Native));
            _engines.Add(created.Value);
            return created.Value;
        }

        private void Run(KlangEngine engine, float seconds)
        {
            int blocks = Mathf.Max(1, Mathf.RoundToInt(seconds * Rate / Block));
            for (int i = 0; i < blocks; i++)
            {
                engine.RenderOffline(_block, 2);
                for (int s = 0; s < _block.Length; s += 2) _heard.Add(_block[s]);
                engine.Update();
            }
        }

        /// <summary>The stretch that is rendered now.</summary>
        private List<float> Listen(KlangEngine engine, float seconds)
        {
            _heard.Clear();
            Run(engine, seconds);
            return _heard;
        }

        /// <summary>RMS in dBFS of 10 ms blocks.</summary>
        private float[] Levels(KlangEngine engine, float seconds)
        {
            List<float> heard = Listen(engine, seconds);
            var levels = new float[heard.Count / Block];
            for (int b = 0; b < levels.Length; b++)
            {
                double sum = 0.0;
                for (int i = 0; i < Block; i++) sum += heard[b * Block + i] * (double)heard[b * Block + i];
                levels[b] = Decibels(Math.Sqrt(sum / Block));
            }

            return levels;
        }

        private float Level(KlangEngine engine, float seconds)
        {
            double sum = 0.0;
            List<float> heard = Listen(engine, seconds);
            foreach (float sample in heard) sum += sample * (double)sample;
            return Decibels(Math.Sqrt(sum / heard.Count));
        }

        private static float Decibels(double gain) => (float)(20.0 * Math.Log10(Math.Max(gain, 1e-9)));

        /// <summary>RMS in dBFS of one frequency in what was heard.</summary>
        private float LevelOf(float hertz)
        {
            double re = 0.0, im = 0.0, window = 0.0;
            for (int i = 0; i < _heard.Count; i++)
            {
                double w = 0.5 - 0.5 * Math.Cos(2.0 * Math.PI * i / _heard.Count), phase = 2.0 * Math.PI * hertz * i / Rate;
                re += w * _heard[i] * Math.Cos(phase);
                im += w * _heard[i] * Math.Sin(phase);
                window += w;
            }

            return Decibels(Math.Sqrt(2.0) * Math.Sqrt(re * re + im * im) / window);
        }

        private int Playing(KlangEngine engine, IEnumerable<KlangHandle> handles)
        {
            int playing = 0;
            foreach (KlangHandle handle in handles) if (engine.IsPlaying(handle)) playing++;
            return playing;
        }

        private static KlangPlayRequest Ask(KlangEventSO sound) => new KlangPlayRequest(sound.Id);
        private static readonly KlangRtpcId Load = KlangRtpcId.From("Load");

        // ---- shuffle ----------------------------------------------------------------------------------------------

        [Test]
        public void AShuffleGivesTheSameSequenceAsTheReferenceOfTheNativeGate()
        {
            // Gate N11 proves the rule over a million draws in Rust and prints these.
            KlangShuffleBag bag = default;
            var picks = new int[20];
            for (int i = 0; i < picks.Length; i++) picks[i] = KlangShuffle.Next(ref bag, 5, 2, 1234UL);
            Assert.That(picks, Is.EqualTo(new[] { 3, 4, 2, 1, 0, 3, 2, 4, 0, 1, 4, 0, 1, 2, 3, 4, 1, 3, 2, 0 }));
            bag = default;
            ulong sum = 0UL;
            for (int i = 0; i < 10000; i++) sum = unchecked(sum * 31UL + (ulong)KlangShuffle.Next(ref bag, 64, 8, 0xDEADBEEF00000001UL));
            Assert.That(sum, Is.EqualTo(0xC12A8C4700AAD19CUL));
        }

        [Test]
        public void AShuffleKeepsItsRuleForEveryCountAndDistance()
        {
            for (int count = 2; count <= 64; count += count < 10 ? 1 : 9)
            for (int noRepeat = 0; noRepeat <= 8; noRepeat++)
            {
                KlangShuffleBag bag = default;
                var picks = new List<int>();
                for (int round = 0; round < 40; round++)
                {
                    ulong seen = 0UL;
                    for (int i = 0; i < count; i++)
                    {
                        int pick = KlangShuffle.Next(ref bag, count, noRepeat, 99UL);
                        Assert.That(seen & (1UL << pick), Is.Zero, "twice in one round");
                        seen |= 1UL << pick;
                        for (int back = 1; back <= Math.Min(noRepeat, count - 1) && back <= picks.Count; back++)
                            if (picks[picks.Count - back] == pick) Assert.Fail(count + " children, no repeat " + noRepeat + ": " + pick + " again after " + back);
                        picks.Add(pick);
                    }
                }
            }
        }

        private KlangEventSO Shuffled(bool shared, int count = 5)
        {
            var root = new KlangShuffleNode { id = 1, noRepeat = 2, sharedByAllEmitters = shared };
            var nodes = new List<KlangNode> { root };
            for (int i = 0; i < count; i++)
            {
                root.children.Add(i + 2);
                nodes.Add(Shot(i + 2, 200f + 100f * i, 0.1f, 0.05f));
            }

            return Event("Shuffled" + shared, nodes.ToArray());
        }

        private static ulong Started(KlangEngine engine, in KlangPlayRequest request)
        {
            Assert.That(engine.Play(request).Error, Is.EqualTo(KlangError.None));
            return KlangSilentBackend.Instance.LastClip.source;
        }

        [Test]
        public void EveryEmitterHasItsOwnBagWhenItIsNotShared()
        {
            KlangEventSO shared = Shuffled(true), own = Shuffled(false);
            KlangEngine engine = Create(Bank(shared, own), KlangBackendMode.Silent);
            var round = new HashSet<ulong>();
            for (int i = 0; i < 5; i++) round.Add(Started(engine, Ask(shared).From((ulong)(i % 2 + 1))));
            Assert.That(round.Count, Is.EqualTo(5), "one bag for both emitters");

            var first = new List<ulong>();
            var second = new List<ulong>();
            for (int i = 0; i < 10; i++)
            {
                first.Add(Started(engine, Ask(own).From(1UL)));
                second.Add(Started(engine, Ask(own).From(2UL)));
                Run(engine, 0.1f);
            }

            foreach (List<ulong> picks in new[] { first, second })
                for (int start = 0; start < 10; start += 5) Assert.That(new HashSet<ulong>(picks.GetRange(start, 5)).Count, Is.EqualTo(5), "each emitter gets every sound once per round");
            Assert.That(first, Is.Not.EqualTo(second), "and in an order of its own");
        }

        [Test]
        public void AFixedSeedPicksTheSameWhateverWasPlayedBefore()
        {
            KlangEventSO sound = Shuffled(true);
            KlangEngine engine = Create(Bank(sound), KlangBackendMode.Silent);
            ulong expected = Started(engine, Ask(sound).WithSeed(42));
            for (int i = 0; i < 7; i++)
            {
                Started(engine, Ask(sound));
                Run(engine, 0.1f);
                Assert.That(Started(engine, Ask(sound).WithSeed(42)), Is.EqualTo(expected));
            }
        }

        [Test]
        public void AnEditedEventGoesOnWithItsRound()
        {
            KlangEventSO sound = Shuffled(true);
            KlangEngine engine = Create(Bank(sound), KlangBackendMode.Silent);
            var round = new HashSet<ulong>();
            for (int i = 0; i < 5; i++)
            {
                round.Add(Started(engine, Ask(sound)));
                sound.nodes[1].gainDb = -i;
                Assert.That(engine.LoadEvent(sound).IsOk);
            }

            Assert.That(round.Count, Is.EqualTo(5));
        }

        // ---- limits -----------------------------------------------------------------------------------------------

        [Test]
        public void ARefusalLeavesNoTrace([Values(KlangBackendMode.Native, KlangBackendMode.Silent)] KlangBackendMode backend)
        {
            KlangEventSO sound = Shuffled(true);
            sound.nodes.Add(new KlangRandomNode { id = 20, avoidRepeats = 1, children = { 2, 3, 4 }, weights = { 1f, 1f, 1f } });
            sound.nodes.Add(new KlangBlendNode { id = 21, parameter = "Mix", children = { 1, 20 }, positions = { 0f, 1f } });
            sound.rootId = 21;
            sound.gainDb = new KlangRange(-12f, 0f);
            sound.pitchSemitones = new KlangRange(-3f, 3f);
            sound.cooldownSeconds = 0.1f;
            KlangEngine calm = Create(Bank(sound), backend), pushed = Create(Bank(sound), backend);
            foreach (KlangEngine engine in new[] { calm, pushed }) engine.SetGlobalRtpc(KlangRtpcId.From("Mix"), 0.5f);
            var starts = new List<(ulong, float, float)>[2];
            var samples = new List<float>[2];
            for (int e = 0; e < 2; e++)
            {
                KlangEngine engine = e == 0 ? calm : pushed;
                starts[e] = new List<(ulong, float, float)>();
                _heard.Clear();
                for (int i = 0; i < 12; i++)
                {
                    Assert.That(engine.Play(Ask(sound)).Error, Is.EqualTo(KlangError.None), "start " + i + ": a refused play must not start the cooldown again");
                    NativeVoiceCommand last = KlangSilentBackend.Instance.LastClip;
                    starts[e].Add((last.source, last.gain, last.pitch));
                    for (int tenth = 0; tenth < 11; tenth++)
                    {
                        if (e == 1 && tenth < 10) Assert.That(engine.Play(Ask(sound)).Error, Is.EqualTo(KlangError.CooldownActive), tenth + "0 ms after start " + i);
                        Run(engine, 0.01f);
                    }
                }

                samples[e] = new List<float>(_heard);
            }

            if (backend == KlangBackendMode.Silent) Assert.That(starts[1].ConvertAll(static s => (s.Item2, s.Item3)), Is.EqualTo(starts[0].ConvertAll(static s => (s.Item2, s.Item3))));
            else Assert.That(Level(calm, 0.01f), Is.Not.NaN);
            for (int i = 0; i < samples[0].Count; i++) if (samples[0][i] != samples[1][i]) Assert.Fail("sample " + i + " differs");
            LogAssert.NoUnexpectedReceived();
        }

        [Test]
        public void ACooldownCountsPerEmitterWhenTheEventSaysSo([Values(KlangBackendMode.Native, KlangBackendMode.Silent)] KlangBackendMode backend, [Values] bool perEmitter)
        {
            KlangEventSO sound = Event("Steps", Shot(1, 440f));
            (sound.cooldownSeconds, sound.limitPerEmitter, sound.maxInstances) = (0.1f, perEmitter, 64);
            KlangEngine engine = Create(Bank(sound), backend);
            Assert.That(engine.Play(Ask(sound).From(1UL)).Error, Is.EqualTo(KlangError.None));
            Assert.That(engine.Play(Ask(sound).From(1UL)).Error, Is.EqualTo(KlangError.CooldownActive));
            Assert.That(engine.Play(Ask(sound).From(2UL)).Error, Is.EqualTo(perEmitter ? KlangError.None : KlangError.CooldownActive));
            Assert.That(engine.Play(Ask(sound).From(1UL).With(KlangPlayFlags.IgnoreCooldown)).IsOk);
            Assert.That(engine.Play(Ask(sound).From(1UL).With(KlangPlayFlags.Preview)).IsOk);
            Assert.That(engine.Play(Ask(sound).From(1UL)).Error, Is.EqualTo(KlangError.CooldownActive), "an exception is not a new rule");
            Run(engine, 0.11f);
            Assert.That(engine.Play(Ask(sound).From(1UL)).IsOk);

            // An edit is no way around it.
            sound.priority = 90;
            Assert.That(engine.LoadEvent(sound).IsOk);
            Assert.That(engine.Play(Ask(sound).From(1UL)).Error, Is.EqualTo(KlangError.CooldownActive));
            LogAssert.NoUnexpectedReceived();
        }

        [Test]
        public void ACooldownMayBeLongerThanTheNativeEngineCounts([Values(KlangBackendMode.Native, KlangBackendMode.Silent)] KlangBackendMode backend)
        {
            KlangEventSO sound = Event("Bark", Shot(1, 440f));
            sound.cooldownSeconds = 90f;
            KlangEngine engine = Create(Bank(sound), backend);
            Assert.That(engine.Play(Ask(sound)).IsOk);
            Run(engine, 70f);
            Assert.That(engine.Play(Ask(sound)).Error, Is.EqualTo(KlangError.CooldownActive));
            Run(engine, 21f);
            Assert.That(engine.Play(Ask(sound)).IsOk);
        }

        [Test]
        public void AFullEventStealsAsItsPolicySays([Values(KlangBackendMode.Native, KlangBackendMode.Silent)] KlangBackendMode backend, [Values] KlangEventSO.Steal policy)
        {
            KlangEventSO sound = Event("Voices", Loop(1, 440f));
            (sound.maxInstances, sound.steal, sound.spatial) = (3, policy, KlangSpatialMode.StereoPan);
            KlangEngine engine = Create(Bank(sound), backend);
            // The oldest is the first, the quietest the second and the farthest the third.
            var handles = new List<KlangHandle>
            {
                engine.Play(Ask(sound).At(new Vector3(0f, 0f, 2f))).Value,
                engine.Play(Ask(sound).At(new Vector3(0f, 0f, 2f)).WithGain(-30f)).Value,
                engine.Play(Ask(sound).At(new Vector3(0f, 0f, 9f))).Value,
            };
            Run(engine, 0.1f);
            KlangResult<KlangHandle> next = engine.Play(Ask(sound).At(new Vector3(0f, 0f, 4f)));
            if (policy == KlangEventSO.Steal.RejectNew)
            {
                Assert.That(next.Error, Is.EqualTo(KlangError.PolyphonyLimitReached));
                Assert.That(Playing(engine, handles), Is.EqualTo(3));
                return;
            }

            Assert.That(next.Error, Is.EqualTo(KlangError.None));
            int victim = policy == KlangEventSO.Steal.Oldest ? 0 : policy == KlangEventSO.Steal.Quietest ? 1 : 2;
            for (int i = 0; i < 3; i++) Assert.That(engine.IsPlaying(handles[i]), Is.EqualTo(i != victim), "sound " + i);
            Assert.That(engine.IsPlaying(next.Value));
            Run(engine, 0.1f);
            Assert.That(engine.ActiveInstances, Is.EqualTo(3), "the victim is gone after its fade");
            Assert.That(engine.Stop(handles[victim]).Error, Is.EqualTo(KlangError.StaleHandle));
        }

        [Test]
        public void ANewcomerThatWouldBeTheQuietestDoesNotStart()
        {
            KlangEventSO sound = Event("Voices", Loop(1, 440f));
            (sound.maxInstances, sound.steal) = (2, KlangEventSO.Steal.Quietest);
            KlangEngine engine = Create(Bank(sound));
            for (int i = 0; i < 2; i++) Assert.That(engine.Play(Ask(sound)).IsOk);
            Assert.That(engine.Play(Ask(sound).WithGain(-12f)).Error, Is.EqualTo(KlangError.PolyphonyLimitReached));
            Assert.That(engine.Play(Ask(sound).WithGain(3f)).IsOk);
            Assert.That(engine.ActiveInstances, Is.InRange(2, 3), "one may still fade");
        }

        [Test]
        public void PolyphonyCountsPerEmitterWhenTheEventSaysSo([Values(KlangBackendMode.Native, KlangBackendMode.Silent)] KlangBackendMode backend)
        {
            KlangEventSO sound = Event("Engine", Loop(1, 440f));
            (sound.maxInstances, sound.steal, sound.limitPerEmitter) = (1, KlangEventSO.Steal.Oldest, true);
            KlangEngine engine = Create(Bank(sound), backend);
            var handles = new List<KlangHandle>();
            for (ulong emitter = 1; emitter <= 4; emitter++) handles.Add(engine.Play(Ask(sound).From(emitter)).Value);
            Assert.That(Playing(engine, handles), Is.EqualTo(4));
            KlangHandle again = engine.Play(Ask(sound).From(3UL)).Value;
            Assert.That((engine.IsPlaying(handles[2]), engine.IsPlaying(again), Playing(engine, handles)), Is.EqualTo((false, true, 3)));
        }

        [Test]
        public void EventsShareTheLimitOfTheirGroup()
        {
            KlangEventSO shots = Event("Shots", Loop(1, 440f)), shells = Event("Shells", Loop(1, 660f));
            shots.polyphonyGroup = shells.polyphonyGroup = 3;
            KlangBankSO bank = Bank(shots, shells);
            bank.mixer = New<KlangMixerSO>("Mixer");
            bank.mixer.polyphonyGroups.Add(new KlangMixerSO.PolyphonyGroup { id = 3, maxInstances = 2, steal = KlangEventSO.Steal.Oldest });
            KlangEngine engine = Create(bank);
            KlangHandle first = engine.Play(Ask(shots)).Value, second = engine.Play(Ask(shells)).Value, third = engine.Play(Ask(shells)).Value;
            Assert.That((engine.IsPlaying(first), engine.IsPlaying(second), engine.IsPlaying(third)), Is.EqualTo((false, true, true)));

            bank.mixer.polyphonyGroups[0].steal = KlangEventSO.Steal.RejectNew;
            Assert.That(engine.LoadAsset(bank.mixer).IsOk);
            Assert.That(engine.Play(Ask(shots)).Error, Is.EqualTo(KlangError.PolyphonyLimitReached));
            bank.mixer.polyphonyGroups.Clear();
            Assert.That(engine.LoadAsset(bank.mixer).IsOk);
            for (int i = 0; i < 5; i++) Assert.That(engine.Play(Ask(shots)).IsOk, "the group has no limit any more");
        }

        [Test]
        public void OneShotsThatNobodyWouldHearAreCulledAndLoopsNever([Values(KlangBackendMode.Native, KlangBackendMode.Silent)] KlangBackendMode backend)
        {
            KlangEventSO shot = Event("Shot", Shot(1, 440f)), loop = Event("Loop", Loop(1, 440f)), wind = Event("Wind", new KlangContinuousSynthNode { id = 1, model = KlangContinuousSynthNode.Model.Wind });
            foreach (KlangEventSO sound in new[] { shot, loop, wind }) (sound.spatial, sound.maxDistance, sound.cooldownSeconds) = (KlangSpatialMode.StereoPan, 20f, 0.1f);
            KlangEngine engine = Create(Bank(shot, loop, wind), backend);
            Vector3 near = new Vector3(0f, 0f, 19f), far = new Vector3(0f, 0f, 21f);
            Assert.That(engine.Play(Ask(shot).At(far)).Error, Is.EqualTo(KlangError.Culled));
            Assert.That(engine.Play(Ask(shot).At(far).With(KlangPlayFlags.Preview)).IsOk, "a preview is always heard");
            Run(engine, 0.11f);
            Assert.That(engine.Play(Ask(shot).At(near)).IsOk);
            Assert.That(engine.Play(Ask(shot).At(far)).Error, Is.EqualTo(KlangError.Culled), "distance comes before the cooldown");
            Assert.That(engine.Play(Ask(loop).At(far)).IsOk);
            Assert.That(engine.Play(Ask(wind).At(far)).IsOk);
            LogAssert.NoUnexpectedReceived();
        }

        [Test]
        public void HowLoudAOneShotWouldArriveDecidesWhetherItStarts()
        {
            KlangEventSO shot = Event("Shot", Shot(1, 440f, 0.1f)), loop = Event("Loop", Loop(1, 440f, 0.1f));
            shot.audibilityCullDb = loop.audibilityCullDb = -45f;
            KlangEngine engine = Create(Bank(shot, loop));
            // A sine of 0.1 has -23 dBFS RMS, so 22 dB are left.
            Assert.That(engine.Play(Ask(shot).WithGain(-21.5f)).IsOk);
            Assert.That(engine.Play(Ask(shot).WithGain(-22.5f)).Error, Is.EqualTo(KlangError.Culled));
            Assert.That(engine.Play(Ask(shot).WithGain(-60f).With(KlangPlayFlags.Preview)).IsOk);
            Assert.That(engine.Play(Ask(loop).WithGain(-60f)).IsOk);
            Assert.That(engine.SetBusGain(KlangBusKind.Sfx, -10f, 0f).IsOk);
            Run(engine, 0.1f);
            Assert.That(engine.Play(Ask(shot).WithGain(-15f)).Error, Is.EqualTo(KlangError.Culled), "the mixer counts");
        }

        [Test]
        public void StrikesKeepTheLimitsOfTheMatrix([Values(KlangBackendMode.Native, KlangBackendMode.Silent)] KlangBackendMode backend)
        {
            KlangMaterialMatrixSO matrix = New<KlangMaterialMatrixSO>("Matrix");
            (matrix.maxInstances, matrix.steal, matrix.cooldownSeconds, matrix.maxDistance) = (2, KlangEventSO.Steal.RejectNew, 0.02f, 30f);
            KlangBankSO bank = Bank();
            bank.materials = matrix;
            KlangEngine engine = Create(bank, backend);
            KlangImpact Hit(float metres) => new KlangImpact(KlangMaterialKind.WoodHard, KlangMaterialKind.HeavySteel, new Vector3(0f, 0f, metres), 4f, 1f);
            Assert.That(engine.Strike(Hit(31f)).Error, Is.EqualTo(KlangError.Culled));
            Assert.That(engine.Strike(Hit(2f)).Error, Is.EqualTo(KlangError.None));
            Assert.That(engine.Strike(Hit(2f)).Error, Is.EqualTo(KlangError.CooldownActive));
            Run(engine, 0.03f);
            Assert.That(engine.Strike(Hit(2f)).Error, Is.EqualTo(KlangError.None));
            Run(engine, 0.03f);
            Assert.That(engine.Strike(Hit(2f)).Error, Is.EqualTo(KlangError.PolyphonyLimitReached));

            // An edited matrix counts at once.
            matrix.steal = KlangEventSO.Steal.Oldest;
            Assert.That(engine.LoadAsset(matrix).IsOk);
            Assert.That(engine.Strike(Hit(2f)).Error, Is.EqualTo(KlangError.None));
            if (backend == KlangBackendMode.Silent) return;
            matrix.audibilityCullDb = -30f;
            matrix.cooldownSeconds = 0f;
            Assert.That(engine.LoadAsset(matrix).IsOk);
            Assert.That(engine.Strike(Hit(29f)).Error, Is.EqualTo(KlangError.Culled), "too quiet at that distance");
        }

        [Test]
        public void SoundsThatPauseBetweenTheirStepsKeepTheirPlaceAndGiveItBack([Values(KlangBackendMode.Native, KlangBackendMode.Silent)] KlangBackendMode backend)
        {
            var timeline = new KlangTimelineNode { id = 1, children = { 2 } };
            timeline.clips.Add(new KlangTimelineNode.Clip { nodeId = 2, startSeconds = 0f, durationSeconds = 0.05f });
            timeline.clips.Add(new KlangTimelineNode.Clip { nodeId = 2, startSeconds = 0.5f, durationSeconds = 0.05f });
            KlangEventSO phrase = Event("Phrase", timeline, Shot(2, 440f, 0.1f, 0.1f)), shot = Event("Shot", Shot(1, 440f, 0.1f, 0.02f));
            (phrase.maxInstances, phrase.steal) = (1, KlangEventSO.Steal.RejectNew);
            KlangEngine engine = Create(Bank(phrase, shot), backend);
            for (int round = 0; round < 3; round++)
            {
                KlangHandle handle = engine.Play(Ask(phrase)).Value;
                Assert.That(handle.IsAssigned, "round " + round);
                Run(engine, 0.3f);
                Assert.That(engine.IsPlaying(handle), "in the pause");
                Assert.That(engine.Play(Ask(phrase)).Error, Is.EqualTo(KlangError.PolyphonyLimitReached), "the pause counts");
                Run(engine, 0.4f);
                Assert.That(engine.IsPlaying(handle), Is.False);
                Assert.That(engine.ActiveInstances, Is.Zero);
            }

            // More than the 1,024 instances of the native engine, one after the other.
            for (int i = 0; i < 1500; i++)
            {
                Assert.That(engine.Play(Ask(i % 3 == 0 ? phrase : shot)).Error, Is.EqualTo(KlangError.None), "start " + i);
                if (i % 3 == 0) engine.StopAll(0f);
                Run(engine, 0.03f);
            }

            Run(engine, 0.1f);
            Assert.That(engine.ActiveInstances, Is.Zero);
            LogAssert.NoUnexpectedReceived();
        }

        [Test]
        public void AnEmitterNamesItself()
        {
            KlangEventSO sound = Event("Horn", Loop(1, 440f));
            (sound.cooldownSeconds, sound.limitPerEmitter) = (1f, true);
            KlangEngine engine = Create(Bank(sound), KlangBackendMode.Silent);
            for (int i = 0; i < 2; i++)
            {
                var actor = new GameObject("Horn " + i);
                _owned.Add(actor);
                actor.SetActive(false);
                KlangEmitter emitter = actor.AddComponent<KlangEmitter>();
                emitter.Construct(engine);
                (emitter.sound, emitter.playOnEnable) = (sound, false);
                actor.SetActive(true);
                Assert.That(emitter.Play().Error, Is.EqualTo(KlangError.None), "emitter " + i);
                Assert.That(emitter.Play().Error, Is.EqualTo(KlangError.CooldownActive), "emitter " + i + " again");
            }
        }

        // ---- game parameters --------------------------------------------------------------------------------------

        private KlangParametersSO Parameters(params KlangParameterDef[] definitions)
        {
            KlangParametersSO asset = New<KlangParametersSO>("Parameters");
            asset.parameters.AddRange(definitions);
            return asset;
        }

        [Test]
        public void AParameterStartsAtItsDefaultStaysInItsRangeAndTakesItsTime()
        {
            KlangEventSO motor = Event("Motor", Loop(1, 440f));
            motor.parameters.Add(Curve("Load", KlangRtpcCurve.Target.GainDb, -40f, 0f));
            KlangBankSO bank = Bank(motor);
            bank.parameters = Parameters(new KlangParameterDef { name = "Load", min = 0.25f, max = 1f, defaultValue = 1f, seekUpPerSecond = 1f });
            KlangEngine engine = Create(bank);
            KlangHandle handle = engine.Play(Ask(motor)).Value;
            Run(engine, 0.1f);
            float full = Level(engine, 0.1f);
            Assert.That(full, Is.GreaterThan(-30f), "the default is 1");
            Assert.That(engine.SetRtpc(handle, Load, -3f).IsOk);
            Run(engine, 0.1f);
            Assert.That(Level(engine, 0.1f) - full, Is.EqualTo(-30f).Within(0.5f), "0.25 is the least, and there is no speed for the way down");
            Assert.That(engine.SetRtpc(handle, Load, 7f).IsOk);
            Run(engine, 0.45f);
            Assert.That(Level(engine, 0.1f) - full, Is.EqualTo(-10f).Within(1f), "half a second later 0.5 more");
            Run(engine, 0.5f);
            Assert.That(Level(engine, 0.1f) - full, Is.EqualTo(0f).Within(0.1f), "and never above 1");

            bank.parameters.parameters[0].max = 0.5f;
            bank.parameters.parameters[0].defaultValue = 0.5f;
            Assert.That(engine.LoadAsset(bank.parameters).IsOk);
            Run(engine, 0.1f);
            Assert.That(engine.IsPlaying(handle));
            Assert.That(Level(engine, 0.1f) - full, Is.EqualTo(-20f).Within(0.5f), "a new range counts for what plays");
            LogAssert.NoUnexpectedReceived();
        }

        [Test]
        public void AParameterThatIsNotPerInstanceIsTheSameForAll()
        {
            KlangEventSO low = Event("Low", Loop(1, 440f)), high = Event("High", Loop(1, 1200f));
            foreach (KlangEventSO sound in new[] { low, high }) sound.parameters.Add(Curve("Load", KlangRtpcCurve.Target.GainDb, -30f, 0f));
            KlangBankSO bank = Bank(low, high);
            bank.parameters = Parameters(new KlangParameterDef { name = "Load", defaultValue = 1f, perInstance = false });
            KlangEngine engine = Create(bank);
            KlangHandle handle = engine.Play(Ask(low)).Value;
            Assert.That(engine.Play(Ask(high)).IsOk);
            Run(engine, 0.1f);
            Listen(engine, 0.2f);
            float lowBefore = LevelOf(440f), highBefore = LevelOf(1200f);
            Assert.That(engine.SetRtpc(handle, Load, 0f).IsOk);
            Run(engine, 0.1f);
            Listen(engine, 0.2f);
            Assert.That(LevelOf(440f) - lowBefore, Is.EqualTo(-30f).Within(0.5f));
            Assert.That(LevelOf(1200f) - highBefore, Is.EqualTo(-30f).Within(0.5f), "the other sound follows");
            Assert.That(engine.SetGlobalRtpc(Load, 1f).IsOk);
            Run(engine, 0.1f);
            Listen(engine, 0.2f);
            Assert.That(LevelOf(440f), Is.EqualTo(lowBefore).Within(0.1f));
        }

        [Test]
        public void EventsThatAreGoneLeaveTheirCurvesToOthers()
        {
            KlangBankSO bank = Bank();
            bank.parameters = Parameters(new KlangParameterDef { name = "Load", defaultValue = 1f });
            KlangEngine engine = Create(bank);
            // What the release of an additive bank does. That belongs to another part of the engine.
            var events = (System.Collections.IDictionary)typeof(KlangEngine).GetField("_events", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic)!.GetValue(engine);
            KlangEventSO sound = Event("Sound 0", Loop(1, 440f));
            sound.parameters.Add(Curve("Load", KlangRtpcCurve.Target.GainDb, -40f, 0f));
            for (int i = 0; i < 3 * 200; i++) // the engine has room for 256 curves
            {
                if (i % 200 == 0) events.Clear();
                sound.SetKey("Sound " + i);
                sound.parameters[0].curve = AnimationCurve.Linear(0f, -20f - i * 0.05f, 1f, 0f);
                Assert.That(engine.LoadEvent(sound).IsOk);
            }

            KlangHandle handle = engine.Play(Ask(sound)).Value;
            Run(engine, 0.1f);
            float full = Level(engine, 0.1f);
            Assert.That(engine.SetRtpc(handle, Load, 0f).IsOk);
            Run(engine, 0.1f);
            Assert.That(Level(engine, 0.1f) - full, Is.EqualTo(-20f - 599 * 0.05f).Within(0.5f), "the last one has a curve of its own");
            LogAssert.NoUnexpectedReceived(); // an event without room says so
        }

        [Test]
        public void ALinearBlendOfOneRecordingKeepsItsLevel([Values] bool linear)
        {
            KlangSampleNode slow = Loop(2, 440f), fast = Loop(3, 440f);
            KlangEventSO motor = Event("Motor", new KlangBlendNode { id = 1, parameter = "Load", linear = linear, children = { 2, 3 }, positions = { 0f, 1f } }, slow, fast);
            KlangEngine engine = Create(Bank(motor));
            KlangHandle handle = engine.Play(Ask(motor)).Value;
            Run(engine, 0.1f);
            float end = Level(engine, 0.1f);
            foreach (float x in new[] { 0.25f, 0.5f, 0.75f, 1f })
            {
                engine.SetRtpc(handle, Load, x);
                Run(engine, 0.1f);
                // Two equal signals add up in amplitude: cos + sin at equal power, exactly 1 in a straight line.
                float expected = linear ? 0f : Decibels(Math.Cos(x * Math.PI / 2.0) + Math.Sin(x * Math.PI / 2.0));
                Assert.That(Level(engine, 0.1f) - end, Is.EqualTo(expected).Within(0.05f), "at " + x);
            }
        }

        // ---- modulators -------------------------------------------------------------------------------------------

        private static (float Low, float High) Range(float[] levels)
        {
            Array.Sort(levels);
            return (levels[levels.Length / 10], levels[levels.Length * 9 / 10]);
        }

        [Test]
        public void AModulatorMovesTheGainAndFollowsItsEdits()
        {
            KlangModulatorSO pulse = Modulator("Pulse", KlangModulatorSO.Kind.Lfo, 2f, KlangModulatorSO.Wave.Square);
            KlangEventSO lamp = Event("Lamp", Loop(1, 400f));
            Route(lamp, pulse, KlangRtpcCurve.Target.GainDb, 6f);
            KlangEngine engine = Create(Bank(lamp));
            KlangHandle handle = engine.Play(Ask(lamp)).Value;
            (float low, float high) = Range(Levels(engine, 1f));
            Assert.That(high - low, Is.EqualTo(12f).Within(0.2f), "6 dB up and 6 dB down");
            float middle = (low + high) * 0.5f;

            pulse.depth = 0f;
            Assert.That(engine.LoadAsset(pulse).IsOk);
            Run(engine, 0.1f);
            (low, high) = Range(Levels(engine, 1f));
            Assert.That(low, Is.EqualTo(middle).Within(0.2f), "still at depth 0");
            Assert.That(high, Is.EqualTo(middle).Within(0.2f), "still at depth 0");

            pulse.depth = 1f;
            lamp.modulators[0].amount = 10f;
            Assert.That(engine.LoadAsset(pulse).IsOk);
            Assert.That(engine.LoadEvent(lamp).IsOk);
            Run(engine, 0.1f);
            (low, high) = Range(Levels(engine, 1f));
            Assert.That(high - low, Is.EqualTo(20f).Within(0.2f), "the new amount");
            Assert.That(engine.IsPlaying(handle), "the same sound all along");

            Route(lamp, pulse, KlangRtpcCurve.Target.PitchSemitones, 1f);
            Assert.That(engine.LoadEvent(lamp).IsOk);
            Assert.That(engine.IsPlaying(handle), Is.False, "other routes are another graph");
            Assert.That(engine.Play(Ask(lamp)).IsOk);
            LogAssert.NoUnexpectedReceived();
        }

        private static int Crossings(List<float> heard, float from, float to)
        {
            int count = 0;
            for (int i = (int)(from * Rate) + 1; i < (int)(to * Rate); i++) if (heard[i - 1] < 0f != heard[i] < 0f) count++;
            return count;
        }

        [Test]
        public void AModulatorBendsThePitch()
        {
            KlangEventSO siren = Event("Siren", Loop(1, 440f));
            Route(siren, Modulator("Two", KlangModulatorSO.Kind.Lfo, 1f, KlangModulatorSO.Wave.Square), KlangRtpcCurve.Target.PitchSemitones, 12f);
            KlangEngine engine = Create(Bank(siren));
            Assert.That(engine.Play(Ask(siren)).IsOk);
            List<float> heard = Listen(engine, 1f);
            // 0.3 s at 880 Hz and at 220 Hz, two crossings per period.
            Assert.That(Crossings(heard, 0.1f, 0.4f), Is.EqualTo(528).Within(3), "an octave up");
            Assert.That(Crossings(heard, 0.6f, 0.9f), Is.EqualTo(132).Within(3), "an octave down");
        }

        [Test]
        public void AnEnvelopeOpensOneBranchAndClosesAFilter()
        {
            KlangModulatorSO swell = Modulator("Swell", KlangModulatorSO.Kind.Envelope), now = Modulator("Now", KlangModulatorSO.Kind.Envelope);
            swell.attackMs = 500f;
            KlangEventSO pad = Event("Pad", new KlangBlendNode { id = 1, parameter = "Load", children = { 2, 3 }, positions = { 0f, 0f } }, Loop(2, 300f), Loop(3, 4000f));
            pad.nodes[0] = new KlangTimelineNode { id = 1, children = { 2, 3 }, clips = { new KlangTimelineNode.Clip { nodeId = 2, durationSeconds = 9f }, new KlangTimelineNode.Clip { nodeId = 3, durationSeconds = 9f } } };
            Route(pad, swell, KlangRtpcCurve.Target.NodeWeight, 1f, 2);
            KlangEventSO dull = Event("Dull", Loop(1, 4000f));
            Route(dull, now, KlangRtpcCurve.Target.LowPassHz, -5f);
            KlangEngine engine = Create(Bank(pad, dull));
            KlangHandle handle = engine.Play(Ask(pad)).Value;
            Run(engine, 0.05f);
            Listen(engine, 0.1f);
            float early = LevelOf(300f), other = LevelOf(4000f);
            Run(engine, 0.6f);
            Listen(engine, 0.1f);
            Assert.That(LevelOf(300f) - early, Is.GreaterThan(10f), "from a tenth of the way to the end of the attack");
            Assert.That(LevelOf(4000f), Is.EqualTo(other).Within(0.2f), "the other branch does not move");
            engine.Stop(handle, 0f);
            Run(engine, 0.1f);

            Assert.That(engine.Play(Ask(dull)).IsOk);
            Run(engine, 0.3f);
            Listen(engine, 0.1f);
            // Five octaves below 22 kHz are 690 Hz: 4 kHz loses 30 dB in a filter of second order.
            Assert.That(LevelOf(4000f), Is.LessThan(other - 24f));
        }

        // ---- HDR --------------------------------------------------------------------------------------------------

        private static KlangHdrSettings Window()
        {
            KlangHdrSettings hdr = KlangHdrSettings.Default;
            hdr.Enabled = true;
            return hdr;
        }

        /// <summary>Level of the ambience before, during and long after a blast.</summary>
        private (float Before, float During, float After) Blast(KlangEngine engine, KlangEventSO ambience, KlangEventSO blast)
        {
            engine.StopAll(0f);
            Run(engine, 0.2f);
            Assert.That(engine.Play(Ask(ambience)).IsOk);
            Run(engine, 0.2f);
            Listen(engine, 0.2f);
            float before = LevelOf(300f);
            Assert.That(engine.Play(Ask(blast)).IsOk);
            Run(engine, 0.2f);
            Listen(engine, 0.2f);
            float during = LevelOf(300f);
            Run(engine, 2.5f);
            Listen(engine, 0.2f);
            return (before, during, LevelOf(300f));
        }

        [Test]
        public void ALoudEventPushesTheOthersDownAndTheyComeBack()
        {
            // Soft enough for the master limiter to stay out of it, also when the window gives way by half only.
            KlangEventSO ambience = Event("Ambience", Loop(1, 300f, 0.01f)), blast = Event("Blast", Shot(1, 1500f, 0.05f, 0.5f));
            blast.hdrLevelDb = 12f;
            KlangHdrSettings window = Window();
            window.WindowTopDb = -40f;
            KlangBankSO bank = Bank(ambience, blast);
            KlangEngine engine = Create(bank);
            (float before, float during, float after) = Blast(engine, ambience, blast);
            Assert.That(during - before, Is.EqualTo(0f).Within(0.1f), "nothing happens without a window");
            Assert.That(after - before, Is.EqualTo(0f).Within(0.1f));

            Assert.That(engine.SetHdr(window).IsOk);
            (before, during, after) = Blast(engine, ambience, blast);
            // The blast arrives at -29 dBFS + 12 = -17 dB, 23 dB above the window at rest.
            Assert.That(during - before, Is.EqualTo(-23f).Within(1f));
            Assert.That(after - before, Is.EqualTo(0f).Within(0.1f));
            // Known only once the library reports its extended statistics.
            if (engine.TryReadHdr(out float top, out float bottom))
            {
                Assert.That(top, Is.EqualTo(-40f).Within(0.01f), "at rest");
                Assert.That(bottom, Is.EqualTo(-80f).Within(0.01f));
            }

            Assert.That(engine.SetHdr(default).IsOk);
            (before, during, _) = Blast(engine, ambience, blast);
            Assert.That(during - before, Is.EqualTo(0f).Within(0.1f), "switched off");
            Assert.That(engine.TryReadHdr(out _, out _), Is.False);

            // The same from the mixer asset, and an edit of it.
            bank.mixer = New<KlangMixerSO>("Mixer");
            bank.mixer.hdr = window;
            engine = Create(bank);
            (before, during, _) = Blast(engine, ambience, blast);
            Assert.That(during - before, Is.EqualTo(-23f).Within(1f), "from the mixer");
            bank.mixer.hdr.Strength = 0.5f;
            Assert.That(engine.LoadAsset(bank.mixer).IsOk);
            (before, during, _) = Blast(engine, ambience, blast);
            Assert.That(during - before, Is.EqualTo(-11.5f).Within(1f), "half as strong");
            LogAssert.NoUnexpectedReceived();
        }

        [Test]
        public void AnHdrWindowThatMakesNoSenseIsRefused()
        {
            KlangEngine engine = Create(Bank()), silent = Create(Bank(), KlangBackendMode.Silent);
            KlangHdrSettings hdr = Window();
            hdr.WindowTopDb = float.NaN;
            Assert.That(engine.SetHdr(hdr).Error, Is.EqualTo(KlangError.NotFinite));
            hdr = Window();
            hdr.WindowSizeDb = -1f;
            Assert.That(engine.SetHdr(hdr).Error, Is.EqualTo(KlangError.InvalidArgument));
            Assert.That(engine.TryReadHdr(out _, out _), Is.False);
            Assert.That(silent.SetHdr(Window()).Error, Is.EqualTo(KlangError.NotImplemented));
            Assert.That(silent.TryReadHdr(out _, out _), Is.False);
        }

        // ---- both sides -------------------------------------------------------------------------------------------

        /// <summary>Everything at once, as a bank.</summary>
        private KlangBankSO Everything(out KlangEventSO[] events)
        {
            KlangModulatorSO sway = Modulator("Sway", KlangModulatorSO.Kind.Lfo, 3f), swell = Modulator("Swell", KlangModulatorSO.Kind.Envelope), wander = Modulator("Wander", KlangModulatorSO.Kind.Random);
            (swell.attackMs, swell.releaseMs) = (50f, 100f);
            KlangEventSO motor = Event("Motor", new KlangBlendNode { id = 1, parameter = "Load", linear = true, children = { 2, 3 }, positions = { 0f, 1f } }, Loop(2, 200f), Loop(3, 400f));
            motor.parameters.Add(Curve("Load", KlangRtpcCurve.Target.PitchSemitones, -5f, 7f));
            motor.parameters.Add(Curve("Load", KlangRtpcCurve.Target.LowPassHz, 900f, 12000f));
            Route(motor, sway, KlangRtpcCurve.Target.GainDb, 3f);
            Route(motor, wander, KlangRtpcCurve.Target.PitchSemitones, 0.5f, 2);
            Route(motor, swell, KlangRtpcCurve.Target.NodeWeight, 1f, 3);
            KlangEventSO steps = Shuffled(false);
            (steps.cooldownSeconds, steps.limitPerEmitter, steps.audibilityCullDb, steps.maxDistance, steps.hdrLevelDb) = (0.05f, true, -50f, 40f, 12f);
            steps.spatial = motor.spatial = KlangSpatialMode.Hrtf;
            motor.maxInstances = 32;
            events = new[] { motor, steps };
            KlangBankSO bank = Bank(events);
            bank.parameters = Parameters(new KlangParameterDef { name = "Load", seekUpPerSecond = 4f, seekDownPerSecond = 2f });
            bank.mixer = New<KlangMixerSO>("Mixer");
            bank.mixer.hdr = Window();
            bank.mixer.polyphonyGroups.Add(new KlangMixerSO.PolyphonyGroup { id = 2, maxInstances = 24 });
            steps.polyphonyGroup = 2;
            return bank;
        }

        [Test]
        public void AFrameWithModulatedSoundsAndRefusalsMakesNoGarbage([Values(KlangBackendMode.Native, KlangBackendMode.Silent)] KlangBackendMode backend)
        {
            KlangEngine engine = Create(Everything(out KlangEventSO[] events), backend);
            var motors = new KlangHandle[32];
            for (int i = 0; i < motors.Length; i++) motors[i] = engine.Play(Ask(events[0]).At(new Vector3(i % 8 - 4f, 0f, 2f + i / 8f)).From((ulong)i + 1UL)).Value;
            KlangId steps = events[1].Id;
            int frame = 0, started = 0, refused = 0;
            TestDelegate frames = () =>
            {
                for (int i = 0; i < 100; i++, frame++)
                {
                    for (int m = 0; m < 8; m++) engine.SetRtpc(motors[(frame + m) % motors.Length], Load, 0.5f + 0.5f * Mathf.Sin(frame * 0.1f + m));
                    if (engine.Play(new KlangPlayRequest(steps).At(new Vector3(0f, 0f, 1f + frame % 60)).From((ulong)(frame % 5))).IsOk) started++;
                    else refused++;
                    engine.Strike(new KlangImpact(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot, Vector3.zero, 3f, 0.4f));
                    engine.TryReadHdr(out _, out _);
                    engine.RenderOffline(_block, 2);
                    engine.Update();
                }
            };
            frames(); // the first calls fill pools and compile generic code
            for (int hundred = 0; hundred < 5; hundred++) Assert.That(frames, Is.Not.AllocatingGCMemory(), "frame " + frame);
            Assert.That(started, Is.GreaterThan(100));
            Assert.That(refused, Is.GreaterThan(100));
            Assert.That(Playing(engine, motors), Is.EqualTo(32));
            LogAssert.NoUnexpectedReceived();
        }
    }
}
