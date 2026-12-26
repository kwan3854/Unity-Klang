#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// The built-in audition engine: a C# mixer behind the frozen runtime interfaces, so every Studio control works before
    /// the native engine is there. It follows SPEC_02 closely enough to judge a pot against a bald head, but it is not the
    /// shipping sound, and the window says so. The same seed and the same calls give the same samples.
    /// It runs on the main thread only and never installs an audio callback, so it does not affect garbage collection.
    /// </summary>
    internal sealed partial class PreviewEngine : IKlangEngine, IKlangFoley, IKlangMixer, IKlangMusic, IKlangTelemetry, IDisposable
    {
        public const int BlockFrames = 256, MaxVoices = 64, BusCount = 32;

        private static ushort s_token = 0x4B00;
        private readonly ushort _token = ++s_token;
        private readonly int[] _generations = new int[MaxVoices];
        private readonly PreviewVoice?[] _voices = new PreviewVoice?[MaxVoices];
        private readonly Dictionary<ulong, KlangEventSO> _events = new Dictionary<ulong, KlangEventSO>();
        private readonly Dictionary<ulong, KlangSnapshotSO> _snapshots = new Dictionary<ulong, KlangSnapshotSO>();
        private readonly Dictionary<ulong, float> _globals = new Dictionary<ulong, float>();
        private readonly Dictionary<ulong, long> _lastPlayed = new Dictionary<ulong, long>();
        private readonly Dictionary<(ulong, int), List<int>> _history = new Dictionary<(ulong, int), List<int>>();
        private readonly Dictionary<(ulong, int), ulong> _bags = new Dictionary<(ulong, int), ulong>();
        private readonly Dictionary<(ulong, int), int> _sequence = new Dictionary<(ulong, int), int>();
        private readonly Dictionary<(KlangHandle, ulong), KlangId> _switches = new Dictionary<(KlangHandle, ulong), KlangId>();
        private KlangListenerPose _listener = new KlangListenerPose { Forward = Vector3.forward, Up = Vector3.up };
        private uint _seed = 0x1D872B41;
        private long _stolen, _rejected;
        private bool _disposed;

        public PreviewEngine(int sampleRate = 48000)
        {
            SampleRate = sampleRate;
            Music = new PreviewMusic(sampleRate);
            CreateBuses();
        }

        public int SampleRate { get; }
        public PreviewMusic Music { get; }
        public KlangMaterialMatrixSO? Matrix { get; set; }
        public KlangMixerSO? Mixer { get; set; }
        public KlangEngineState State => _disposed ? KlangEngineState.Stopped : KlangEngineState.Running;
        /// <summary>Room of the last <see cref="SetRoom"/> call. The preview reverb does not follow it.</summary>
        public KlangAcousticProbeSnapshot Room { get; private set; }

        public void Register(KlangEventSO asset) { if (asset.Id.IsValid) _events[asset.Id.Value] = asset; }
        public void Register(KlangSnapshotSO asset) { if (asset.Id.IsValid) _snapshots[asset.Id.Value] = asset; }

        public void Dispose() => _disposed = true;

        // ---- IKlangEngine ----

        public KlangResult<KlangHandle> Play(in KlangPlayRequest request)
        {
            if (_disposed) return KlangError.EngineNotRunning;
            if (!request.Event.IsValid) return KlangError.InvalidId;
            if (!_events.TryGetValue(request.Event.Value, out KlangEventSO? asset) || asset == null) return KlangError.UnknownEvent;
            return Play(asset, request, asset.rootId);
        }

        /// <summary>Plays one branch of an event, so a single layer can be heard on its own.</summary>
        public KlangResult<KlangHandle> Play(KlangEventSO asset, in KlangPlayRequest request, int rootId)
        {
            if (_disposed) return KlangError.EngineNotRunning;
            bool ignoreLimits = (request.Flags & KlangPlayFlags.IgnoreCooldown) != 0;
            if (!ignoreLimits && _lastPlayed.TryGetValue(asset.Id.Value, out long last) && Clock - last < asset.cooldownSeconds * SampleRate) return KlangError.CooldownActive;

            int instances = 0;
            PreviewVoice? weakest = null;
            foreach (PreviewVoice? other in _voices)
            {
                if (other == null || other.Asset != asset || other.Stopping) continue;
                instances++;
                if (weakest == null || Weaker(asset.steal, other, weakest)) weakest = other;
            }
            if (instances >= asset.maxInstances)
            {
                if (asset.steal == KlangEventSO.Steal.RejectNew || weakest == null) { _rejected++; return KlangError.PolyphonyLimitReached; }
                weakest.Stop(0.005f, SampleRate);
                _stolen++;
            }

            var random = new XorShift(request.Seed != 0 ? request.Seed : NextSeed());
            var voice = new PreviewVoice
            {
                Event = asset.Id, Asset = asset, Bus = asset.bus, Globals = _globals, SendDb = asset.reverbSendDb,
                HasPosition = request.HasPosition, Position = request.Position, Velocity = request.Velocity,
                GainDb = request.GainDb + random.Range(asset.gainDb), PitchSemitones = request.PitchSemitones + random.Range(asset.pitchSemitones),
                Paused = (request.Flags & KlangPlayFlags.StartPaused) != 0,
            };
            voice.Seed = ModulatorShape.Mix(random.Next());
            KlangNode? root = EventGraph.Find(asset, rootId);
            if (root != null) Build(asset, voice, root, new List<PreviewLayer.Step>(), 0f, 0f, 0f, ref random, 0);
            if (voice.Layers.Count == 0) return KlangError.AssetNotBaked;

            KlangResult<KlangHandle> handle = Start(voice);
            if (handle.IsOk)
            {
                _lastPlayed[asset.Id.Value] = Clock;
                if (request.Quantize != KlangQuantize.Immediate && Music.TryReadPosition(out KlangMusicPosition position))
                {
                    long at = request.Quantize == KlangQuantize.NextBeat ? position.NextBeatSample : position.NextBarSample;
                    foreach (PreviewLayer layer in voice.Layers) layer.DelayFrames += (int)Math.Max(0, at - Music.Clock);
                }
            }
            return handle;
        }

        private static bool Weaker(KlangEventSO.Steal rule, PreviewVoice a, PreviewVoice b)
            => rule == KlangEventSO.Steal.Quietest ? a.Audibility < b.Audibility
                : rule == KlangEventSO.Steal.Farthest ? a.Position.sqrMagnitude > b.Position.sqrMagnitude : a.Handle.Generation < b.Handle.Generation;

        private uint NextSeed() { _seed = _seed * 1664525u + 1013904223u; return _seed == 0 ? 1u : _seed; }

        private KlangResult<KlangHandle> Start(PreviewVoice voice)
        {
            for (int i = 0; i < MaxVoices; i++)
            {
                if (_voices[i] != null) continue;
                voice.Handle = KlangHandle.Create(i, ++_generations[i], _token);
                _voices[i] = voice;
                return voice.Handle;
            }
            _rejected++;
            return KlangError.VoiceLimitReached;
        }

        private void Build(KlangEventSO asset, PreviewVoice voice, KlangNode node, List<PreviewLayer.Step> path, float delay, float fadeIn, float fadeOut, ref XorShift random, int depth)
        {
            if (depth > 16) return; // A damaged graph with a cycle.
            var parent = path.Count > 0 ? path[path.Count - 1].Node as KlangBlendNode : null;
            path.Add(new PreviewLayer.Step { Node = node, Blend = parent, ChildIndex = parent?.children.IndexOf(node.id) ?? 0 });
            switch (node)
            {
                case KlangSampleNode sample:
                    if (sample.clip != null)
                        Add(new SampleSource(PreviewClip.Of(sample.clip), sample.loop, sample.startOffsetSeconds, Mathf.Max(fadeIn, sample.fadeInSeconds), Mathf.Max(fadeOut, sample.fadeOutSeconds)));
                    break;
                case KlangModalSynthNode modal:
                    PreviewDrive drive = InitialDrive();
                    Add(new ModalSource(ImpactLayer.Body, modal.striker, modal.target, PreviewMaterial.ModesOrDefault(modal.modes, modal.target),
                        modal.sizeScale, modal.dampingScale, modal.brightness, modal.hardness, modal.strikePosition, drive, SampleRate));
                    break;
                case KlangContinuousSynthNode synth: Add(new ContinuousSource(synth, random.Next())); break;
                case KlangRandomNode r when r.children.Count > 0: Child(ChooseRandom(asset, r, ref random), delay, ref random); break;
                case KlangShuffleNode u when u.children.Count > 0: Child(ChooseShuffled(asset, u, ref random), delay, ref random); break;
                case KlangSequenceNode s when s.children.Count > 0:
                    var key = (asset.Id.Value, s.id);
                    int step = _sequence.TryGetValue(key, out int next) ? next : 0;
                    _sequence[key] = step + 1;
                    Child(step % s.children.Count, delay, ref random);
                    break;
                case KlangSwitchNode s when s.children.Count > 0: Child(ChooseSwitch(voice.Handle, s), delay, ref random); break;
                case KlangTimelineNode t:
                    foreach (KlangTimelineNode.Clip clip in t.clips)
                        if (EventGraph.Find(asset, clip.nodeId) is { } timed)
                            Build(asset, voice, timed, path, delay + clip.startSeconds, clip.fadeInSeconds, clip.fadeOutSeconds, ref random, depth + 1);
                    break;
                case KlangBlendNode b: for (int i = 0; i < b.children.Count; i++) Child(i, delay, ref random); break;
            }
            path.RemoveAt(path.Count - 1);

            void Child(int index, float at, ref XorShift rng)
            {
                if (EventGraph.Find(asset, node.children[index]) is { } child) Build(asset, voice, child, path, at, fadeIn, fadeOut, ref rng, depth + 1);
            }

            void Add(PreviewSource source) => voice.Layers.Add(new PreviewLayer(source, path.ToArray(), (int)(delay * SampleRate)));

            PreviewDrive InitialDrive()
            {
                PreviewDrive d = PreviewDrive.Default;
                if (_globals.TryGetValue(KlangRtpcId.Velocity.Value, out float v)) d.Velocity01 = v;
                if (_globals.TryGetValue(KlangRtpcId.Mass.Value, out float m)) d.MassKg = m;
                if (_globals.TryGetValue(KlangRtpcId.Wetness.Value, out float w)) d.Wetness = w;
                d.BrightnessScale = voice.Curve(KlangRtpcCurve.Target.SynthBrightness, 0, 1f) * voice.Curve(KlangRtpcCurve.Target.SynthBrightness, node.id, 1f);
                d.DampingScale = voice.Curve(KlangRtpcCurve.Target.SynthDamping, 0, 1f) * voice.Curve(KlangRtpcCurve.Target.SynthDamping, node.id, 1f);
                return d;
            }
        }

        private int ChooseRandom(KlangEventSO asset, KlangRandomNode node, ref XorShift random)
        {
            int count = node.children.Count;
            var key = (asset.Id.Value, node.id);
            if (!_history.TryGetValue(key, out List<int>? recent)) _history[key] = recent = new List<int>();
            while (recent.Count > Mathf.Min(node.avoidRepeats, count - 1)) recent.RemoveAt(0);
            float total = 0f;
            for (int i = 0; i < count; i++) if (!recent.Contains(i)) total += Weight(i);
            float roll = random.Unit() * total;
            int chosen = 0;
            for (int i = 0; i < count; i++)
            {
                if (recent.Contains(i) || Weight(i) <= 0f) continue;
                chosen = i;
                roll -= Weight(i);
                if (roll < 0f) break;
            }
            if (node.avoidRepeats > 0 && count > 1) recent.Add(chosen);
            return chosen;

            float Weight(int i) => i < node.weights.Count ? Mathf.Max(0f, node.weights[i]) : 1f;
        }

        /// <summary>
        /// SPEC_04, 5.3: every child once before any repeats, and none of the last picks across the end of a round. The preview
        /// has no emitters, so it keeps one bag for each container.
        /// </summary>
        private int ChooseShuffled(KlangEventSO asset, KlangShuffleNode node, ref XorShift random)
        {
            int count = Mathf.Min(64, node.children.Count), window = Mathf.Min(node.noRepeat, count - 1);
            var key = (asset.Id.Value, node.id);
            if (!_history.TryGetValue(key, out List<int>? recent)) _history[key] = recent = new List<int>();
            while (recent.Count > window) recent.RemoveAt(0);
            ulong all = count == 64 ? ulong.MaxValue : (1UL << count) - 1UL;
            _bags.TryGetValue(key, out ulong bag);
            bag &= all;
            if (bag == 0UL) bag = all;
            ulong eligible = bag;
            foreach (int last in recent) if (last < count) eligible &= ~(1UL << last);
            if (eligible == 0UL) eligible = bag; // only after the number of children has changed
            int left = 0;
            for (int i = 0; i < count; i++) if ((eligible >> i & 1UL) != 0UL) left++;
            int skip = Mathf.Min(left - 1, (int)(random.Unit() * left)), pick = 0;
            for (int i = 0; i < count; i++) if ((eligible >> i & 1UL) != 0UL && skip-- == 0) { pick = i; break; }
            _bags[key] = bag & ~(1UL << pick);
            if (window > 0) recent.Add(pick);
            return pick;
        }

        private int ChooseSwitch(KlangHandle handle, KlangSwitchNode node)
        {
            ulong group = KlangId.From(node.group).Value;
            if (!_switches.TryGetValue((handle, group), out KlangId value) && !_switches.TryGetValue((default, group), out value)) return 0;
            for (int i = 0; i < node.children.Count; i++) if (i < node.values.Count && KlangId.From(node.values[i]) == value) return i;
            return 0;
        }

        private KlangResult Find(KlangHandle handle, out PreviewVoice voice)
        {
            voice = null!;
            if (_disposed) return KlangError.EngineNotRunning;
            if (!handle.IsAssigned) return KlangError.InvalidArgument;
            if (handle.EngineToken != _token) return KlangError.ForeignHandle;
            if (handle.Index >= MaxVoices || !(_voices[handle.Index] is { } found) || found.Handle != handle) return KlangError.StaleHandle;
            voice = found;
            return KlangResult.Ok;
        }

        public KlangResult Stop(KlangHandle handle, float fadeSeconds = 0.02f)
        {
            KlangResult result = Find(handle, out PreviewVoice voice);
            if (result.IsOk) voice.Stop(fadeSeconds, SampleRate);
            return result;
        }

        public KlangResult SetPaused(KlangHandle handle, bool paused)
        {
            KlangResult result = Find(handle, out PreviewVoice voice);
            if (result.IsOk) voice.Paused = paused;
            return result;
        }

        public KlangResult SetMotion(KlangHandle handle, Vector3 position, Vector3 velocity)
        {
            KlangResult result = Find(handle, out PreviewVoice voice);
            if (result.IsOk) { voice.Position = position; voice.Velocity = velocity; voice.HasPosition = true; }
            return result;
        }

        public KlangResult SetObstruction(KlangHandle handle, in KlangObstruction obstruction)
        {
            KlangResult result = Find(handle, out PreviewVoice voice);
            if (result.IsOk) voice.Obstruction = obstruction;
            return result;
        }

        public KlangResult SetRtpc(KlangHandle handle, KlangRtpcId parameter, float value)
        {
            if (!parameter.IsValid) return KlangError.InvalidId;
            if (float.IsNaN(value) || float.IsInfinity(value)) return KlangError.NotFinite;
            KlangResult result = Find(handle, out PreviewVoice voice);
            if (result.IsOk) voice.Parameters[parameter.Value] = value;
            return result;
        }

        public KlangResult SetGlobalRtpc(KlangRtpcId parameter, float value)
        {
            if (!parameter.IsValid) return KlangError.InvalidId;
            if (float.IsNaN(value) || float.IsInfinity(value)) return KlangError.NotFinite;
            _globals[parameter.Value] = value;
            return KlangResult.Ok;
        }

        /// <summary>Back to "not set", which makes the Mass parameter follow each material again.</summary>
        public void ClearGlobalRtpc(KlangRtpcId parameter) => _globals.Remove(parameter.Value);

        /// <summary>The preview reads a switch when an event starts. <see cref="KlangHandle.None"/> sets it for every event.</summary>
        public KlangResult SetSwitch(KlangHandle handle, KlangId group, KlangId value)
        {
            if (!group.IsValid) return KlangError.InvalidId;
            _switches[(handle, group.Value)] = value;
            return KlangResult.Ok;
        }

        public KlangResult SetListener(in KlangListenerPose pose) { _listener = pose; return KlangResult.Ok; }
        public KlangResult SetRoom(in KlangAcousticProbeSnapshot room) { Room = room; return KlangResult.Ok; }
        public bool IsPlaying(KlangHandle handle) => Find(handle, out PreviewVoice voice).IsOk && !voice.Stopping;

        public void StopAll(float fadeSeconds = 0.03f)
        {
            foreach (PreviewVoice? voice in _voices) voice?.Stop(fadeSeconds, SampleRate);
            Music.Stop(fadeSeconds);
        }

        // ---- IKlangFoley ----

        /// <summary>
        /// Resolves the matrix like SPEC_02: exact cell, then the Dry cell with a procedural surface, then the defaults of
        /// the pair. Returns null when the pair is not authored.
        /// </summary>
        public static KlangMaterialMatrixSO.Cell? Resolve(KlangMaterialMatrixSO? matrix, KlangMaterialKind striker, KlangMaterialKind target, KlangSurfaceModifier modifier)
        {
            if (matrix == null) return null;
            KlangMaterialMatrixSO.Cell? dry = null;
            foreach (KlangMaterialMatrixSO.Cell cell in matrix.cells)
            {
                if (cell.striker != striker || cell.target != target) continue;
                if (cell.modifier == modifier) return cell;
                if (cell.modifier == KlangSurfaceModifier.Dry) dry = cell;
            }
            return dry;
        }

        public KlangResult<KlangHandle> Strike(in KlangImpact impact)
        {
            if (_disposed) return KlangError.EngineNotRunning;
            if (float.IsNaN(impact.NormalSpeed) || float.IsInfinity(impact.NormalSpeed)) return KlangError.NotFinite;
            KlangSurfaceModifier modifier = impact.Wetness >= 0.2f ? KlangSurfaceModifier.Wet : impact.Modifier;
            KlangMaterialMatrixSO.Cell? cell = Resolve(Matrix, impact.Striker, impact.Target, modifier);
            if (impact.NormalSpeed < (cell?.minSpeed ?? 0.15f)) return KlangError.InvalidArgument;

            uint seed = NextSeed();
            var random = new XorShift(seed);
            KlangMaterialKind striker = impact.Striker, target = impact.Target;
            PreviewVoice voice = FoleyVoice(impact);
            voice.Drive.Velocity01 = Mathf.Clamp01(impact.NormalSpeed / 6f);
            Vector3 gains = cell?.layerGainDb ?? Vector3.zero;
            float hardness = PreviewMaterial.Of(impact.Striker).Hardness;
            float clipGain = Mathf.Sqrt(voice.Drive.Velocity01);

            Add(Pick(cell?.transients, ref random, clipGain) ?? Modal(ImpactLayer.Transient, voice.Drive), gains.x);
            Add(Modal(ImpactLayer.Body, voice.Drive), gains.y);
            if (Pick(cell?.tails, ref random, clipGain * 0.35f) is { } tail) Add(tail, gains.y);
            PreviewSource? surface = cell != null && cell.modifier == modifier ? Pick(cell.surface, ref random, clipGain) : null;
            Add(surface ?? new SurfaceSource(modifier, voice.Drive, random.Next(), SampleRate), gains.z);
            return Start(voice);

            void Add(PreviewSource source, float gainDb) => voice.Layers.Add(new PreviewLayer(source, Array.Empty<PreviewLayer.Step>(), 0) { GainDb = gainDb });

            ModalSource Modal(ImpactLayer layer, in PreviewDrive drive)
                => new ModalSource(layer, striker, target, PreviewMaterial.ModesOrDefault(cell?.modes, target),
                    cell?.sizeScale ?? 1f, cell?.dampingScale ?? 1f, cell?.brightness ?? 1f, hardness, 0.37f, drive, SampleRate);
        }

        private PreviewVoice FoleyVoice(in KlangImpact impact)
        {
            var voice = new PreviewVoice
            {
                Event = Matrix != null ? Matrix.Id : default, Bus = Matrix != null ? Matrix.bus : KlangBusKind.Foley,
                HasPosition = impact.Position != Vector3.zero, Position = impact.Position,
            };
            voice.Drive.MassKg = impact.EffectiveMass;
            voice.Drive.Wetness = Mathf.Clamp01(impact.Wetness);
            return voice;
        }

        private static PreviewSource? Pick(List<AudioClip?>? clips, ref XorShift random, float gain)
        {
            if (clips == null) return null;
            AudioClip? clip = clips.Count > 0 ? clips[random.Pick(clips.Count)] : null;
            return clip != null ? new SampleSource(PreviewClip.Of(clip), gain: gain) : null;
        }

        public KlangResult<KlangHandle> BeginScrape(in KlangImpact contact)
        {
            if (_disposed) return KlangError.EngineNotRunning;
            KlangMaterialMatrixSO.Cell? cell = Resolve(Matrix, contact.Striker, contact.Target, contact.Modifier);
            var node = new KlangContinuousSynthNode { body = contact.Target, surface = contact.Striker, roughness = cell?.roughness ?? 0.5f, tension = cell?.tension ?? 0.3f };
            PreviewVoice voice = FoleyVoice(contact);
            voice.Drive.SlideSpeed = contact.NormalSpeed;
            voice.Drive.NormalForce = contact.EffectiveMass * 9.81f;
            voice.Layers.Add(new PreviewLayer(new ContinuousSource(node, NextSeed(), PreviewMaterial.ModesOrDefault(cell?.modes, contact.Target)), Array.Empty<PreviewLayer.Step>(), 0));
            return Start(voice);
        }

        public KlangResult UpdateScrape(KlangHandle scrape, Vector3 position, float tangentialSpeed, float normalForce)
        {
            KlangResult result = Find(scrape, out PreviewVoice voice);
            if (!result.IsOk) return result;
            voice.Drive.SlideSpeed = Mathf.Max(0f, tangentialSpeed);
            voice.Drive.NormalForce = Mathf.Max(0f, normalForce);
            if (voice.HasPosition) voice.Position = position;
            return KlangResult.Ok;
        }

        // ---- IKlangMusic ----

        public KlangResult<KlangHandle> PlayTrack(KlangId track, KlangQuantize at = KlangQuantize.Immediate) => Music.Play(track, at, _token);
        public KlangResult TransitionTo(KlangId segment, KlangQuantize at = KlangQuantize.NextBar) => Music.TransitionTo(segment, at);
        public KlangResult SetStemGain(KlangId stem, float decibels, float fadeSeconds = 0.5f) => Music.SetStemGain(stem, decibels, fadeSeconds);
        public KlangResult PlayStinger(KlangId stinger, KlangQuantize at = KlangQuantize.NextBeat) => Music.PlayStinger(stinger, at);
        public KlangResult StopTrack(float fadeSeconds = 1f, KlangQuantize at = KlangQuantize.Immediate) => Music.Stop(fadeSeconds, at);
        public bool TryReadPosition(out KlangMusicPosition position) => Music.TryReadPosition(out position);
    }
}
