#nullable enable
using System;
using Klang.Authoring;
using Klang.Components;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        private static readonly float[] SurfaceWeight = { 0f, 0.32f, 0.26f, 0.21f, 0.17f, 0.11f }; // SPEC_02, in modifier order
        private const float ThudHz = 180f; // SPEC_02: load strengthens a shoe below this frequency
        private int _strikes;
        private KlangFoleyTable? _foleyRules; // whose limits the native engine has
        private int _foleySlot; // the event of all strikes
        private double _lastStrike = double.NegativeInfinity;

        /// <summary>What a footstep knows about its contact and a plain impact does not.</summary>
        private struct StrikerShape
        {
            internal float Hardness, Position, Pitch, Thud;
        }

        /// <summary>
        /// One contact: the body rings as a modal voice, authored clips lie on top. A contact slower than the pair's
        /// threshold makes no sound; that is a success with <see cref="KlangHandle.None"/>.
        /// </summary>
        public KlangResult<KlangHandle> Strike(in KlangImpact impact)
        {
            return Contact(impact, new StrikerShape { Hardness = KlangMaterialPresets.Get(impact.Striker).Hardness, Position = 0.37f, Pitch = 1f, Thud = 1f }, "Strike");
        }

        /// <summary>
        /// A step is one contact with the shoe's own hardness, struck under the heel or the toe. A heavier load lowers the
        /// recorded shoe and adds bass to it; the floor keeps its pitch. It starts with the next audio block.
        /// </summary>
        public KlangResult<KlangHandle> StrikeFoot(in KlangFootfall footfall)
        {
            if (!float.IsFinite(footfall.PitchRatio) || !float.IsFinite(footfall.ThudGain)) return Refused(KlangError.NotFinite, "StrikeFoot");
            return Contact(footfall.Impact, new StrikerShape
            {
                Hardness = Mathf.Clamp01(footfall.Hardness), Position = Mathf.Clamp01(footfall.StrikePosition),
                Pitch = Mathf.Clamp(footfall.PitchRatio, 0.5f, 2f), Thud = Mathf.Clamp(footfall.ThudGain, 0f, 2f),
            }, "StrikeFoot");
        }

        private KlangResult<KlangHandle> Contact(in KlangImpact impact, in StrikerShape striker, string call)
        {
            KlangError error = CheckContact(impact, out KlangSurfaceModifier modifier);
            if (error != KlangError.None) return Refused(error, call);
            ref readonly KlangMatrixEntry cell = ref _foley.Resolve(impact.Striker, impact.Target, modifier, out ulong patch);
            if (impact.NormalSpeed < cell.MinSpeed) return KlangHandle.None;
            float root = HitGain(impact.NormalSpeed), hardness = striker.Hardness, reference = cell.ReferenceMassKg;
            // The target's mass sets the pitch. How hard the contact is depends on what both sides bring along.
            float weight = Mathf.Clamp(Mathf.Pow(Mathf.Max(impact.EffectiveMass, 0.001f) / (reference * 0.5f), 0.2f), 0.5f, 1.5f);
            error = StartStrike(impact, patch, root * weight * cell.BodyGain, out int index);
            if (error != KlangError.None) return Refused(error, call);
            ref KlangInstance instance = ref _instances[index];
            var trigger = new NativeModalTrigger
            {
                striker_material = (uint)impact.Striker, target_material = (uint)impact.Target,
                // The recorded surface replaces the synthetic one.
                surface_modifier = cell.Surface.Count > 0 ? (uint)KlangSurfaceModifier.Dry : (uint)modifier,
                velocity_mps = impact.NormalSpeed, mass_kg = reference, hardness = hardness, strike_position = striker.Position,
                size_scale = cell.SizeScale * KlangMath.NextRange(ref instance.Rng, 0.985f, 1.015f), damping_scale = cell.DampingScale, brightness = cell.Brightness,
                wetness = Mathf.Clamp01(impact.Wetness), gain = weight * cell.BodyGain, seed = KlangMath.Next(ref instance.Rng),
            };
            KlangVoiceMix mix = ContactMix(ref instance);
            NativeVoiceCommand command = Command(ref instance, index, mix);
            command.source_kind = KlangAbi.KLANG_SOURCE_MODAL;
            command.source = patch;
            command.flags |= KlangAbi.KLANG_VOICE_FLAG_SPATIAL | KlangAbi.KLANG_VOICE_FLAG_END_WHEN_INAUDIBLE;
            NativeSpatialParams spatial;
            Place(ref instance, _spatial, &spatial);
            error = AddContactVoice(index, _api.PlayModal(_engine, &command, &spatial, &trigger, out ulong voice), voice, mix);
            // One command per layer, but the same frame and the same handle.
            command.source_kind = KlangAbi.KLANG_SOURCE_CLIP;
            KlangError layers = PlayLayer(index, command, &spatial, cell.Transients, root * (0.2f + 0.13f * hardness) * weight * cell.TransientGain, striker.Pitch, striker.Thud);
            if (layers == KlangError.None) layers = PlayLayer(index, command, &spatial, cell.Tails, root * 0.35f * weight * cell.BodyGain);
            float surface = SurfaceWeight[(int)modifier] * (modifier == KlangSurfaceModifier.Wet ? Mathf.Clamp01(impact.Wetness > 0f ? impact.Wetness : 1f) : 1f);
            // An authored overlay on a dry cell has no weight of its own; it takes its gain from the asset.
            if (surface == 0f) surface = 0.26f;
            if (layers == KlangError.None) layers = PlayLayer(index, command, &spatial, cell.Surface, root * surface * cell.SurfaceGain);
            if (instance.FirstVoice < 0)
            {
                CloseNative(ref instance);
                Release(index);
                return Refused(error != KlangError.None ? error : layers, call);
            }

            return HandleOf(index);
        }

        /// <summary>A sliding contact. Feed it with <see cref="UpdateScrape"/>; it is silent while nothing slides.</summary>
        public KlangResult<KlangHandle> BeginScrape(in KlangImpact contact)
        {
            KlangError error = CheckContact(contact, out KlangSurfaceModifier modifier);
            if (error != KlangError.None) return Refused(error, "BeginScrape");
            ref readonly KlangMatrixEntry cell = ref _foley.Resolve(contact.Striker, contact.Target, modifier, out _);
            int index = StartContact(KlangInstanceKind.Scrape, contact);
            if (index < 0) return Refused(KlangError.CapacityExceeded, "BeginScrape");
            ref KlangInstance instance = ref _instances[index];
            instance.Scrape = new NativeContinuousSynthParams
            {
                model = KlangAbi.KLANG_CONTINUOUS_FRICTION, body_material = (uint)contact.Target, surface_material = (uint)contact.Striker,
                // Water between the surfaces lets them slip.
                roughness = cell.Roughness * (1f - 0.5f * Mathf.Clamp01(contact.Wetness)), tension = cell.Tension,
                slide_speed_mps = 0f, normal_force_n = contact.EffectiveMass * 9.81f, formant_shift = 1f, smoothing_ms = 15f, gain = 1f,
            };
            KlangVoiceMix mix = ContactMix(ref instance);
            NativeVoiceCommand command = Command(ref instance, index, mix);
            command.source_kind = KlangAbi.KLANG_SOURCE_CONTINUOUS;
            command.flags |= KlangAbi.KLANG_VOICE_FLAG_SPATIAL;
            command.fade_in_ms = 10f;
            NativeSpatialParams spatial;
            Place(ref instance, _spatial, &spatial);
            NativeContinuousSynthParams synth = instance.Scrape;
            error = AddContactVoice(index, _api.PlayContinuous(_engine, &command, &spatial, &synth, out ulong voice), voice, mix);
            if (error == KlangError.None) return HandleOf(index);
            Release(index);
            return Refused(error, "BeginScrape");
        }

        public KlangResult UpdateScrape(KlangHandle scrape, Vector3 position, float tangentialSpeed, float normalForce)
        {
            KlangError error = Resolve(scrape, out int index);
            if (error != KlangError.None) return error;
            if (_instances[index].Kind != KlangInstanceKind.Scrape) return KlangError.InvalidArgument;
            if (!KlangMath.IsFinite(position) || !float.IsFinite(tangentialSpeed) || !float.IsFinite(normalForce)) return KlangError.NotFinite;
            ref KlangInstance instance = ref _instances[index];
            if (instance.Position != position)
            {
                instance.Position = position;
                instance.MotionDirty = true;
            }

            float speed = Math.Abs(tangentialSpeed), force = Math.Max(0f, normalForce);
            if (!Differs(speed, instance.Scrape.slide_speed_mps) && !Differs(force, instance.Scrape.normal_force_n)) return KlangResult.Ok;
            instance.Scrape.slide_speed_mps = speed;
            instance.Scrape.normal_force_n = force;
            instance.ScrapeDirty = true;
            return KlangResult.Ok;
        }

        private static KlangResult<KlangHandle> Refused(KlangError error, string call)
        {
            KlangLog.Failure(error, call);
            return error;
        }

        private KlangError CheckContact(in KlangImpact impact, out KlangSurfaceModifier modifier)
        {
            modifier = impact.Wetness >= KlangMatrixTable.WetThreshold ? KlangSurfaceModifier.Wet : impact.Modifier;
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (!KlangMath.IsFinite(impact.Position) || !float.IsFinite(impact.NormalSpeed) || !float.IsFinite(impact.EffectiveMass) || !float.IsFinite(impact.Wetness)) return KlangError.NotFinite;
            return KlangMatrixTable.IsValid(impact.Striker, impact.Target, modifier) ? KlangError.None : KlangError.InvalidArgument;
        }

        /// <summary>
        /// Strikes share the limits of the material matrix. A scrape has none, because it would not come back. What
        /// <paramref name="gain"/> and the body predict decides whether anybody could hear the strike.
        /// </summary>
        private KlangError StartStrike(in KlangImpact impact, ulong patch, float gain, out int index)
        {
            index = -1;
            bool native = DefineFoley();
            if (!native)
            {
                KlangError refusal = AdmitStrike(impact);
                if (refusal != KlangError.None) return refusal;
            }

            uint rng = _rng;
            index = StartContact(KlangInstanceKind.Strike, impact);
            if (index < 0) return KlangError.CapacityExceeded;
            KlangError error = KlangError.None;
            if (native)
            {
                NativeSpatialParams spatial;
                Place(ref _instances[index], _spatial, &spatial);
                var desc = new NativeInstanceDesc { @event = (uint)_foleySlot, bus = (uint)_foley.Bus, source = patch, source_kind = KlangAbi.KLANG_SOURCE_MODAL, gain = Mathf.Min(4f, gain) };
                error = Begin(index, ref desc, &spatial);
            }

            if (error == KlangError.None)
            {
                _lastStrike = _clock / (double)_sampleRate;
                return KlangError.None;
            }

            Release(index);
            _rng = rng;
            return error;
        }

        /// <summary>Tells the native engine the limits of the matrix, once per matrix. False when this side has to keep them.</summary>
        private bool DefineFoley()
        {
            if (!Has(KlangAbi.KLANG_CAP_EVENT_INSTANCES)) return false;
            if (_foleyRules == _foley) return true;
            ref readonly KlangBankInfo limits = ref _foley.Limits;
            NativeEventRules rules = Rules(128, _foley.MaxInstances, (KlangEventSO.Steal)limits.FoleySteal, limits.FoleyCooldownSeconds, limits.FoleyCullDb, limits.FoleyMaxDistance, limits.FoleyHdrLevelDb);
            if (!Accept(_api.EventDefine(_engine, (uint)_foleySlot, &rules, null, 0u), "the limits of the material matrix")) return false;
            _foleyRules = _foley;
            return true;
        }

        private KlangError AdmitStrike(in KlangImpact impact)
        {
            ref readonly KlangBankInfo limits = ref _foley.Limits;
            if (limits.FoleyMaxDistance > 0f && Vector3.Distance(impact.Position, _listener.Position) > limits.FoleyMaxDistance) return KlangError.Culled;
            double now = _clock / (double)_sampleRate;
            if (limits.FoleyCooldownSeconds > 0f && now >= _lastStrike && now - _lastStrike < limits.FoleyCooldownSeconds) return KlangError.CooldownActive;
            int count = 0, oldest = -1;
            for (int a = 0; a < _activeCount; a++)
            {
                ref KlangInstance other = ref _instances[_active[a]];
                if (other.Kind != KlangInstanceKind.Strike || other.Stopping) continue;
                count++;
                if (oldest < 0 || other.Order - _instances[oldest].Order < 0) oldest = _active[a];
            }

            if (count < _foley.MaxInstances) return KlangError.None;
            if (limits.FoleySteal == (int)KlangEventSO.Steal.RejectNew) return KlangError.PolyphonyLimitReached;
            StopInstance(oldest, StealFadeMs);
            return KlangError.None;
        }

        private int StartContact(KlangInstanceKind kind, in KlangImpact impact)
        {
            int index = Allocate(kind);
            if (index < 0) return -1;
            ref KlangInstance instance = ref _instances[index];
            instance.Order = ++_strikes;
            instance.Bus = _foley.Bus;
            instance.Position = impact.Position;
            instance.HasPosition = true;
            instance.ReverbSendDb = -12f;
            instance.MinDistance = _spatial.min_distance_m;
            instance.MaxDistance = _spatial.max_distance_m;
            return index;
        }

        private static KlangVoiceMix ContactMix(ref KlangInstance instance)
            => new KlangVoiceMix { Gain = KlangMath.DbToGain(instance.GainDb), Pitch = 1f, LowPass = 22000f, Reverb = KlangMath.DbToGain(instance.ReverbSendDb), RampMs = 10f };

        private KlangError AddContactVoice(int index, int status, ulong id, in KlangVoiceMix mix)
        {
            if (status != KlangAbi.KLANG_STATUS_OK) return KlangResult.MapNative(status);
            int slot = TakeVoice(index);
            if (slot < 0)
            {
                StopVoice(id, 0f);
                return KlangError.VoiceLimitReached;
            }

            _voices[slot].Id = id;
            _voices[slot].Sent = mix;
            OnVoiceStarted(slot);
            return KlangError.None;
        }

        private KlangError PlayLayer(int index, NativeVoiceCommand command, NativeSpatialParams* spatial, in KlangSlice layer, float gain, float pitch = 1f, float thud = 1f)
        {
            if (layer.Count == 0) return KlangError.None;
            ref KlangInstance instance = ref _instances[index];
            ref KlangClipStore.Entry clip = ref _clips.Entries[_foley.Clip(layer, KlangMath.NextIndex(ref instance.Rng, layer.Count))];
            if (clip.Id == 0UL) return clip.Error;
            var mix = ContactMix(ref instance);
            float level = mix.Gain * gain;
            mix.Gain = command.gain = Mathf.Min(4f, level);
            mix.Pitch = command.pitch = pitch * KlangMath.NextRange(ref instance.Rng, 0.97f, 1.03f);
            command.source = clip.Id;
            KlangError error = AddContactVoice(index, _api.Play(_engine, &command, spatial, out ulong voice), voice, mix);
            if (error != KlangError.None || thud < 1.05f) return error;
            // The bass alone once more: together a low shelf. Without a free voice the step only sounds lighter.
            mix.Gain = command.gain = Mathf.Min(4f, level * (thud - 1f));
            mix.LowPass = command.lowpass_hz = ThudHz;
            AddContactVoice(index, _api.Play(_engine, &command, spatial, out voice), voice, mix);
            return KlangError.None;
        }

        /// <summary>Placement of everything that is not an event.</summary>
        private NativeSpatialParams ContactSpatial(ref KlangInstance instance)
        {
            NativeSpatialParams spatial = _spatial;
            if (instance.Kind != KlangInstanceKind.Stream) return spatial;
            spatial.mode = (uint)instance.StreamMode;
            spatial.doppler_factor = 0f; // keeps the timing of speech
            return spatial;
        }
    }
}
