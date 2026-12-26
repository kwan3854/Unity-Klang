#nullable enable
using System.Collections.Generic;
using Klang.Acoustics;
using Klang.Authoring;
using Klang.Components;
using UnityEngine;

namespace Klang.Tests
{
    /// <summary>
    /// The scene of gates U1 and U4: a room with 64 moving emitters, falling and sliding bodies, footsteps, the scanner, a
    /// voice stream and music. Without an engine the same objects move and collide, so what Klang costs is the difference.
    /// Plays at -80 dB on the device: the mixer thread does all of its work, but nobody has to listen to a test.
    /// </summary>
    internal sealed class KlangStage : MonoBehaviour
    {
        internal const int Emitters = 64, Bodies = 8, Parameters = 8;
        private const int Rate = 48000, Packet = Rate / 100;
        private static readonly KlangRtpcId Rpm = KlangRtpcId.From("Rpm");
        private static readonly KlangId Calm = KlangId.From("Calm"), Fight = KlangId.From("Fight"), Hit = KlangId.From("Hit");

        private readonly List<Object> _owned = new List<Object>();
        private readonly Transform[] _movers = new Transform[Emitters];
        private readonly KlangEmitter?[] _emitters = new KlangEmitter?[Emitters];
        private readonly Rigidbody[] _bodies = new Rigidbody[Bodies];
        private readonly float[] _packet = new float[Packet];
        private Rigidbody? _slider;
        private KlangEngine? _engine;
        private KlangFootstepDriver? _feet;
        private KlangVoiceEmitter? _voice;
        private double _voiceDue;
        private int _frame;

        internal int Steps { get; private set; }
        internal int Packets { get; private set; }
        internal int Transitions { get; private set; }
        /// <summary>Allocates one object in this frame, to prove that the measurement notices.</summary>
        internal int LeakAt { get; set; } = -1;
        internal object? Leak { get; private set; }
        internal int Frame => _frame;

        internal static KlangEngineConfig Quiet(KlangOutputMode output)
        {
            KlangEngineConfig config = KlangEngineConfig.Default;
            config.backend = KlangBackendMode.Native;
            config.output = output;
            config.randomSeed = 7;
            config.masterGainDb = -80f;
            return config;
        }

        /// <summary>Null as engine builds the control scene.</summary>
        internal static KlangStage Build(KlangEngine? engine, KlangStageBank content)
        {
            var root = new GameObject("Klang Stage");
            root.SetActive(false); // components wake up once everything is wired
            var stage = root.AddComponent<KlangStage>();
            stage._engine = engine;
            stage.BuildRoom(content);
            stage.BuildEmitters(content);
            stage.BuildBodies(content);
            stage.BuildHead();
            for (int i = 0; i < stage._packet.Length; i++) stage._packet[i] = 0.2f * Mathf.Sin(2f * Mathf.PI * 200f * i / Rate);
            root.SetActive(true);
            if (engine != null) engine.PlayTrack(content.Theme.Id);
            return stage;
        }

        internal static void DestroyAll()
        {
            foreach (KlangStage stage in Resources.FindObjectsOfTypeAll<KlangStage>()) DestroyImmediate(stage.gameObject);
        }

        private GameObject Child(string label, Vector3 position)
        {
            var child = new GameObject(label);
            child.transform.SetParent(transform, false);
            child.transform.position = position;
            return child;
        }

        /// <summary>12 x 12 x 4 m with a floor of planks and walls of stone.</summary>
        private void BuildRoom(KlangStageBank content)
        {
            for (int side = 0; side < 6; side++)
            {
                int axis = side / 2;
                float sign = side % 2 == 0 ? 1f : -1f;
                Vector3 position = new Vector3(0f, 2f, 0f), size = new Vector3(13f, 5f, 13f);
                position[axis] += sign * (axis == 1 ? 2.25f : 6.25f);
                size[axis] = 0.5f;
                GameObject wall = Child("Wall " + side, position);
                wall.AddComponent<BoxCollider>().size = size;
                if (_engine != null) wall.AddComponent<KlangSurface>().material = side == 3 ? content.Planks : content.Stone;
            }
        }

        private void BuildEmitters(KlangStageBank content)
        {
            for (int i = 0; i < Emitters; i++)
            {
                GameObject mover = Child("Emitter " + i, Orbit(i, 0f));
                _movers[i] = mover.transform;
                if (_engine == null) continue;
                KlangEmitter emitter = mover.AddComponent<KlangEmitter>();
                emitter.Construct(_engine);
                emitter.sound = content.Loops[i % content.Loops.Length];
                _emitters[i] = emitter;
            }
        }

        private void BuildBodies(KlangStageBank content)
        {
            var bouncy = new PhysicsMaterial("Klang Bouncy") { bounciness = 1f, bounceCombine = PhysicsMaterialCombine.Maximum, dynamicFriction = 0f, staticFriction = 0f };
            var slick = new PhysicsMaterial("Klang Slick") { bounciness = 0f, dynamicFriction = 0.3f, staticFriction = 0.3f };
            _owned.Add(bouncy);
            _owned.Add(slick);
            for (int i = 0; i < Bodies; i++) _bodies[i] = Body("Ball " + i, new Vector3(i - 3.5f, 1.2f + 0.15f * i, 3f), bouncy, content, true);
            _slider = Body("Slider", new Vector3(0f, 0.2f, -3f), slick, content, false);
        }

        private Rigidbody Body(string label, Vector3 position, PhysicsMaterial physics, KlangStageBank content, bool ball)
        {
            GameObject actor = Child(label, position);
            var body = actor.AddComponent<Rigidbody>();
            body.linearDamping = body.angularDamping = 0f;
            body.sleepThreshold = 0f;
            if (ball) actor.AddComponent<SphereCollider>().radius = 0.15f;
            else actor.AddComponent<BoxCollider>().size = Vector3.one * 0.4f;
            actor.GetComponent<Collider>().sharedMaterial = physics;
            if (_engine == null) return body;
            KlangPhysicsImpact impact = actor.AddComponent<KlangPhysicsImpact>();
            impact.Construct(_engine);
            impact.material = content.Pot;
            return body;
        }

        private void BuildHead()
        {
            GameObject head = Child("Head", new Vector3(0f, 1.7f, 0f));
            head.AddComponent<AudioListener>();
            GameObject feet = Child("Feet", Vector3.zero);
            GameObject mouth = Child("Mouth", new Vector3(1.5f, 1.6f, 1.5f));
            if (_engine == null) return;
            head.AddComponent<KlangListener>().Construct(_engine);
            head.AddComponent<KlangAcousticScanner>().Construct(_engine);
            _feet = feet.AddComponent<KlangFootstepDriver>();
            _feet.Construct(_engine);
            _voice = mouth.AddComponent<KlangVoiceEmitter>();
            _voice.Construct(_engine);
        }

        private static Vector3 Orbit(int index, float time)
        {
            float angle = index * 2.399f + time * (0.4f + 0.01f * index), radius = 1f + 4f * (index % 8) / 7f;
            return new Vector3(radius * Mathf.Cos(angle), 0.5f + 0.35f * (index % 8), radius * Mathf.Sin(angle));
        }

        private void Update()
        {
            float time = Time.time;
            for (int i = 0; i < _movers.Length; i++) _movers[i].position = Orbit(i, time);
            if (_frame == LeakAt) Leak = new object();
            if (_engine != null) Play(_engine, time);
            _frame++;
        }

        private void Play(KlangEngine engine, float time)
        {
            for (int i = 0; i < Parameters; i++) _emitters[(_frame + i) % Emitters]!.SetRtpc(Rpm, Mathf.PingPong(time + 0.1f * i, 1f));
            if (_frame % 20 == 0 && _feet!.TriggerFootfall(_frame % 40 == 0, new Vector3(0.1f, 0.01f, 0f), 0.4f, _frame % 80 == 0 ? 25f : 0f).IsOk) Steps++;
            Speak();
            if (_frame % 240 == 120 && engine.TransitionTo(_frame % 480 == 120 ? Fight : Calm, KlangQuantize.NextBeat).IsOk) Transitions++;
            if (_frame % 240 == 60) engine.PlayStinger(Hit);
            if (_frame % 120 == 30) engine.SetBusGain(KlangBusKind.Sfx, _frame % 240 == 30 ? -3f : 0f, 0.2f);
            engine.TryReadMeter(KlangBusKind.Sfx, out _);
            engine.TryReadStats(out _);
            engine.TryReadPosition(out _);
        }

        /// <summary>10 ms packets as they would arrive from a network, at the pace of the audio clock.</summary>
        private void Speak()
        {
            double now = Time.unscaledTimeAsDouble;
            if (_voiceDue == 0d || now - _voiceDue > 0.2d) _voiceDue = now - 0.03d;
            for (; _voiceDue <= now; _voiceDue += 0.01d) if (_voice!.Write(_packet).IsOk) Packets++;
        }

        private void FixedUpdate()
        {
            // Back and forth on the planks: one long scrape per crossing.
            float direction = Mathf.Repeat(Time.fixedTime, 4f) < 2f ? 1.5f : -1.5f;
            Vector3 velocity = _slider!.linearVelocity;
            velocity.x = direction;
            _slider.linearVelocity = velocity;
            _slider.angularVelocity = Vector3.zero;
        }

        private void OnDestroy()
        {
            foreach (Object owned in _owned) Destroy(owned);
        }
    }

    /// <summary>What the stage plays, made in memory. The clips are created with samples, never with a PCM callback.</summary>
    internal sealed class KlangStageBank
    {
        private const int Rate = 48000;
        private readonly List<Object> _owned = new List<Object>();

        internal readonly KlangBankSO Bank;
        internal readonly KlangEventSO[] Loops = new KlangEventSO[4];
        internal readonly KlangEventSO Shot;
        internal readonly KlangMusicTrackSO Theme;
        internal readonly KlangAcousticMaterialSO Planks, Stone, Pot;

        internal KlangStageBank()
        {
            Bank = New<KlangBankSO>("Stage/Bank");
            for (int i = 0; i < Loops.Length; i++)
            {
                KlangNode voice = i == 3
                    ? new KlangContinuousSynthNode { id = 1, model = KlangContinuousSynthNode.Model.Wind, turbulence = 0.6f }
                    : (KlangNode)new KlangSampleNode { id = 1, clip = Tone("Loop " + i, 110f * (i + 2), 0.5f), loop = true, gainDb = -12f };
                Loops[i] = Event("Stage/Loop" + i, voice);
                Loops[i].maxInstances = 32;
                Loops[i].parameters.Add(new KlangRtpcCurve { parameter = "Rpm", target = KlangRtpcCurve.Target.PitchSemitones, curve = AnimationCurve.Linear(0f, -5f, 1f, 7f) });
                Loops[i].parameters.Add(new KlangRtpcCurve { parameter = "Rpm", target = KlangRtpcCurve.Target.LowPassHz, curve = AnimationCurve.Linear(0f, 900f, 1f, 12000f) });
            }

            Shot = Event("Stage/Shot", new KlangSampleNode { id = 1, clip = Tone("Shot", 660f, 0.1f) });
            Bank.events.AddRange(Loops);
            Bank.events.Add(Shot);
            Theme = New<KlangMusicTrackSO>("Stage/Theme");
            Theme.bpm = 120f;
            Theme.stems.Add(new KlangMusicTrackSO.Stem { name = "Bass" });
            Theme.stems.Add(new KlangMusicTrackSO.Stem { name = "Lead", gainDb = -6f });
            Theme.segments.Add(new KlangMusicTrackSO.Segment { name = "Calm", bars = 1, loop = true, clips = { Tone("Bass 1", 65f, 2f), Tone("Lead 1", 523f, 2f) } });
            Theme.segments.Add(new KlangMusicTrackSO.Segment { name = "Fight", bars = 1, loop = true, clips = { Tone("Bass 2", 82f, 2f), Tone("Lead 2", 659f, 2f) } });
            Theme.stingers.Add(new KlangMusicTrackSO.Stinger { name = "Hit", clip = Tone("Hit", 988f, 0.3f), at = KlangQuantize.NextBeat, duckDb = -4f });
            Bank.music.Add(Theme);
            Bank.materials = Own(KlangAssetFactory.MaterialMatrix("Stage/Matrix"));
            Bank.mixer = Own(KlangAssetFactory.Mixer("Stage/Mixer"));
            Planks = Own(KlangAssetFactory.AcousticMaterial(KlangMaterialKind.HollowPlank, "Stage"));
            Stone = Own(KlangAssetFactory.AcousticMaterial(KlangMaterialKind.StoneConcrete, "Stage"));
            Pot = Own(KlangAssetFactory.AcousticMaterial(KlangMaterialKind.EnamelPot, "Stage"));
            Bank.acousticMaterials.AddRange(new[] { Planks, Stone, Pot });
        }

        private T Own<T>(T item) where T : Object { _owned.Add(item); return item; }
        private T New<T>(string key) where T : KlangAssetSO => Own(KlangAssetFactory.Create<T>(key));

        private KlangEventSO Event(string key, KlangNode root)
        {
            KlangEventSO asset = New<KlangEventSO>(key);
            asset.nodes.Add(root);
            asset.rootId = root.id;
            return asset;
        }

        private AudioClip Tone(string label, float hertz, float seconds)
        {
            var samples = new float[(int)(seconds * Rate)];
            for (int i = 0; i < samples.Length; i++)
                samples[i] = 0.3f * Mathf.Sin(2f * Mathf.PI * hertz * i / Rate) * Mathf.Min(1f, Mathf.Min(i, samples.Length - 1 - i) / (0.002f * Rate));
            AudioClip clip = Own(AudioClip.Create(label, samples.Length, 1, Rate, false));
            clip.SetData(samples, 0);
            return clip;
        }

        internal void Destroy()
        {
            foreach (Object item in _owned) if (item != null) Object.DestroyImmediate(item);
            _owned.Clear();
        }
    }
}
