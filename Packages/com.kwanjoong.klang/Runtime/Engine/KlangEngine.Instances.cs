#nullable enable
using System;
using Klang.Native;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        private readonly KlangInstance[] _instances;
        private readonly int[] _active; // indices of playing instances, dense
        private readonly float[] _values; // parameters set on an instance, 16 each
        private readonly ulong[] _switches; // switch values, 4 each
        private readonly KlangVoiceSlot[] _voices;
        private readonly KlangProgram[] _programs;
        private int _activeCount, _freeInstance, _freeVoice, _freeProgram, _auditCursor;

        /// <summary>Playing instances: sounds, contacts, streams and the music.</summary>
        public int ActiveInstances => _activeCount;

        private void ResetPools()
        {
            for (int i = 0; i < _instances.Length; i++)
            {
                ref KlangInstance instance = ref _instances[i];
                instance = new KlangInstance { Generation = instance.Generation, Next = i + 1 < _instances.Length ? i + 1 : -1 };
            }

            for (int i = 0; i < _voices.Length; i++) _voices[i] = new KlangVoiceSlot { Instance = -1, Next = i + 1 < _voices.Length ? i + 1 : -1 };
            for (int i = 0; i < _programs.Length; i++) _programs[i] = new KlangProgram { Instance = -1, Next = i + 1 < _programs.Length ? i + 1 : -1 };
            _activeCount = _freeInstance = _freeVoice = _freeProgram = 0;
            foreach (KlangEventData data in _events.Values)
            {
                data.Active = 0;
                data.FirstInstance = data.LastInstance = -1;
                data.LastPlay = double.NegativeInfinity;
                data.LastPlays?.Clear();
            }

            ResetMusic();
        }

        private KlangHandle HandleOf(int index) => KlangHandle.Create(index, _instances[index].Generation, _token);

        private KlangError Resolve(KlangHandle handle, out int index)
        {
            index = handle.Index;
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (!handle.IsAssigned) return KlangError.StaleHandle;
            if (handle.EngineToken != _token) return KlangError.ForeignHandle;
            return (uint)index < (uint)_instances.Length && _instances[index].Generation == handle.Generation && _instances[index].Kind != KlangInstanceKind.Free
                ? KlangError.None : KlangError.StaleHandle;
        }

        private int Allocate(KlangInstanceKind kind)
        {
            int index = _freeInstance;
            if (index < 0) return -1;
            ref KlangInstance instance = ref _instances[index];
            _freeInstance = instance.Next;
            instance = new KlangInstance
            {
                Kind = kind, Generation = instance.Generation, FirstVoice = -1, FirstProgram = -1, Previous = -1, Next = -1,
                ActiveSlot = _activeCount, StartedFrame = _frame, Priority = 128, Rng = KlangMath.Next(ref _rng), ReverbSendDb = KlangMath.SilenceDb,
                MinDistance = 1f, MaxDistance = 50f,
            };
            _active[_activeCount++] = index;
            OnInstanceAllocated(index);
            return index;
        }

        /// <summary>Ends an instance: from here on its handle is stale. Native voices must have ended or been told to.</summary>
        private void Release(int index)
        {
            ref KlangInstance instance = ref _instances[index];
            if (instance.KeepOpen) CloseNative(ref instance);
            while (instance.FirstVoice >= 0) FreeVoice(ref instance, instance.FirstVoice, -1);
            FreePrograms(ref instance);
            Unlink(index);
            if (instance.Kind == KlangInstanceKind.Stream) ForgetStream(index);
            if (instance.Kind == KlangInstanceKind.Stinger) OnStingerEnded();
            int last = _active[--_activeCount];
            _active[instance.ActiveSlot] = last;
            _instances[last].ActiveSlot = instance.ActiveSlot;
            instance.Kind = KlangInstanceKind.Free;
            instance.Event = null;
            // 0 is never a valid generation.
            instance.Generation = instance.Generation >= KlangHandle.MaxIndex ? 1 : instance.Generation + 1;
            instance.Next = _freeInstance;
            _freeInstance = index;
        }

        /// <summary>Appends the instance to the list that counts for its event's polyphony.</summary>
        private void Link(int index, KlangEventData data)
        {
            ref KlangInstance instance = ref _instances[index];
            instance.Event = data;
            instance.Previous = data.LastInstance;
            if (data.LastInstance >= 0) _instances[data.LastInstance].Next = index;
            else data.FirstInstance = index;
            data.LastInstance = index;
            data.Active++;
        }

        /// <summary>A fading instance no longer counts, so its successor can start.</summary>
        private void Unlink(int index)
        {
            ref KlangInstance instance = ref _instances[index];
            KlangEventData? data = instance.Event;
            bool linked = data != null && (instance.Previous >= 0 || data.FirstInstance == index);
            if (!linked) return;
            if (instance.Previous >= 0) _instances[instance.Previous].Next = instance.Next;
            else data!.FirstInstance = instance.Next;
            if (instance.Next >= 0) _instances[instance.Next].Previous = instance.Previous;
            else data!.LastInstance = instance.Previous;
            instance.Previous = instance.Next = -1;
            data!.Active--;
        }

        // ---- Instances of the native engine, which keeps the limits --------------------------------------------------

        /// <summary>Asks whether the event may start. Everything that chooses a branch waits for the answer.</summary>
        private KlangError BeginEvent(int index, KlangEventData data, KlangPlayFlags flags)
        {
            ref KlangInstance instance = ref _instances[index];
            var desc = new NativeInstanceDesc
            {
                @event = (uint)data.Native, bus = (uint)data.Bus, emitter = instance.Emitter, flags = data.Endless ? KlangAbi.KLANG_INSTANCE_FLAG_LOOP : 0u,
                seed = (uint)KlangShuffle.SplitMix(instance.Rng) | 1u,
            };
            KlangError error = Predict(ref desc, data, instance.GainDb);
            if (error != KlangError.None) return error;
            NativeSpatialParams spatial;
            NativeSpatialParams* placed = null;
            if (data.Spatial != KlangSpatialMode.Flat2D)
            {
                Place(ref instance, data.SpatialTemplate, &spatial);
                placed = &spatial;
            }

            // The rules are the same for everybody, so an exception changes them for the length of this call.
            bool preview = (flags & KlangPlayFlags.Preview) != 0;
            bool lift = data.Cooldown > 0f && (preview || (flags & KlangPlayFlags.IgnoreCooldown) != 0) || preview && (data.CullDb > NoCullDb || data.MaxDistance > 0f);
            if (lift) Send(data, data.Native, flags, _curvesOf[data.Native]);
            error = Begin(index, ref desc, placed);
            if (lift) Send(data, data.Native, KlangPlayFlags.None, _curvesOf[data.Native]);
            instance.KeepOpen = data.HasSteps;
            if (error == KlangError.None && data.NativeParameters != 0u) SendParameters(index, data);
            return error;
        }

        /// <summary>The loudest source the event can reach and its gain, from which the engine predicts how loud it will be.</summary>
        private KlangError Predict(ref NativeInstanceDesc desc, KlangEventData data, float gainDb)
        {
            KlangError error = KlangError.AssetNotBaked;
            foreach (KlangLeafData leaf in data.Leaves)
            {
                ref KlangNodeData n = ref data.Nodes[leaf.Node];
                desc.gain = Math.Min(4f, KlangMath.DbToGain(gainDb + leaf.GainDb));
                switch (n.Kind)
                {
                    case KlangNodeKind.Sample:
                        KlangClipStore.Entry clip = n.Clip >= 0 ? _clips.Entries[n.Clip] : default;
                        if (clip.Id == 0UL)
                        {
                            if (n.Clip >= 0) error = clip.Error;
                            continue;
                        }

                        (desc.source, desc.source_kind) = (clip.Id, KlangAbi.KLANG_SOURCE_CLIP);
                        return KlangError.None;
                    case KlangNodeKind.Modal:
                        (desc.source, desc.source_kind) = (data.Modals[n.Synth].Patch, KlangAbi.KLANG_SOURCE_MODAL);
                        float speed = data.Velocity >= 0 && _parameters.IsSet[data.Parameters[data.Velocity]] ? _parameters.Shared(data.Parameters[data.Velocity]) : DefaultSpeed;
                        desc.gain *= HitGain(speed);
                        return KlangError.None;
                    default:
                        desc.source_kind = KlangAbi.KLANG_SOURCE_CONTINUOUS; // the engine has a typical level for these
                        return KlangError.None;
                }
            }

            // Later steps may have what the first ones miss.
            desc.gain = Math.Min(4f, KlangMath.DbToGain(gainDb));
            return data.HasSteps ? KlangError.None : error;
        }

        /// <summary>How much quieter a contact of this speed is than one at full speed.</summary>
        private static float HitGain(float speed) => MathF.Sqrt(Math.Min(Math.Max(speed, 0f) / KlangSynthTemplates.FullSpeed, 1f));

        /// <summary>Applies polyphony, cooldown and culling. After a refusal nothing has changed.</summary>
        private KlangError Begin(int index, ref NativeInstanceDesc desc, NativeSpatialParams* spatial)
        {
            desc.struct_size = (uint)sizeof(NativeInstanceDesc);
            desc.user_data = HandleOf(index).Raw;
            desc.room = RoomOf(index);
            NativeAdmission admission;
            int status;
            fixed (NativeInstanceDesc* from = &desc) status = _api.InstanceBegin(_engine, from, spatial, out _instances[index].Native, &admission);
            if (status != KlangAbi.KLANG_STATUS_OK) return KlangResult.MapNative(status);
            switch (admission.result)
            {
                case KlangAbi.KLANG_ADMIT_STOLE:
                    for (int a = 0; a < _activeCount; a++)
                    {
                        if (_instances[_active[a]].Native != admission.stolen) continue;
                        OnStolen(_active[a]);
                        break;
                    }

                    return KlangError.None;
                case KlangAbi.KLANG_ADMIT_OK: return KlangError.None;
                case KlangAbi.KLANG_ADMIT_CULLED_DISTANCE:
                case KlangAbi.KLANG_ADMIT_CULLED_AUDIBILITY: return KlangError.Culled;
                case KlangAbi.KLANG_ADMIT_COOLDOWN: return KlangError.CooldownActive;
                case KlangAbi.KLANG_ADMIT_CAPACITY: return KlangError.CapacityExceeded;
                default: return KlangError.PolyphonyLimitReached;
            }
        }

        /// <summary>The engine lets the instance fade out to make room. Its handle stays valid until the fade is over.</summary>
        private void OnStolen(int index)
        {
            ref KlangInstance instance = ref _instances[index];
            instance.Stopping = true;
            instance.StopFadeMs = StealFadeMs;
            FreePrograms(ref instance);
            Unlink(index);
            LeaveNative(ref instance);
            ReleaseIfDone(index);
        }

        /// <summary>Its voices have been told to fade and the native id is of no more use.</summary>
        private void LeaveNative(ref KlangInstance instance)
        {
            instance.Native = 0UL;
            instance.KeepOpen = false;
            for (int slot = instance.FirstVoice; slot >= 0; slot = _voices[slot].Next) _voices[slot].Fading = true;
        }

        /// <summary>Lets the native instance end after its last voice, without cutting that short.</summary>
        private void CloseNative(ref KlangInstance instance)
        {
            if (instance.Native == 0UL) return;
            if (_api.InstanceStop(_engine, instance.Native, LongFadeMs) == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL && _closingCount < _closing.Length) _closing[_closingCount++] = instance.Native;
            instance.Native = 0UL;
        }

        partial void OnInstanceEnded(in NativeEvent e)
        {
            if (Resolve(new KlangHandle(e.user_data), out int index) != KlangError.None) return;
            // Stolen for a polyphony group: only the first victim of a start is named at once.
            if (e.detail == KlangAbi.KLANG_END_STOLEN && !_instances[index].Stopping) OnStolen(index);
            else _instances[index].Native = 0UL;
        }

        private int TakeVoice(int index)
        {
            int slot = _freeVoice;
            if (slot < 0) return -1;
            ref KlangInstance instance = ref _instances[index];
            _freeVoice = _voices[slot].Next;
            _voices[slot] = new KlangVoiceSlot { Instance = index, Next = instance.FirstVoice, Leaf = -1, StartedFrame = _frame };
            instance.FirstVoice = slot;
            return slot;
        }

        private void FreeVoice(ref KlangInstance instance, int slot, int previous)
        {
            if (previous >= 0) _voices[previous].Next = _voices[slot].Next;
            else instance.FirstVoice = _voices[slot].Next;
            _voices[slot] = new KlangVoiceSlot { Instance = -1, Next = _freeVoice };
            _freeVoice = slot;
        }

        private int TakeProgram(int index)
        {
            int slot = _freeProgram;
            if (slot < 0) return -1;
            ref KlangInstance instance = ref _instances[index];
            _freeProgram = _programs[slot].Next;
            _programs[slot] = new KlangProgram { Instance = index, Next = instance.FirstProgram };
            instance.FirstProgram = slot;
            return slot;
        }

        private void FreeProgram(int slot)
        {
            ref KlangInstance instance = ref _instances[_programs[slot].Instance];
            if (instance.FirstProgram == slot) instance.FirstProgram = _programs[slot].Next;
            else
            {
                int previous = instance.FirstProgram;
                while (_programs[previous].Next != slot) previous = _programs[previous].Next;
                _programs[previous].Next = _programs[slot].Next;
            }

            _programs[slot].Instance = -1;
            _programs[slot].Next = _freeProgram;
            _freeProgram = slot;
        }

        private void FreePrograms(ref KlangInstance instance)
        {
            while (instance.FirstProgram >= 0) FreeProgram(instance.FirstProgram);
        }

        private void ReleaseIfDone(int index)
        {
            ref KlangInstance instance = ref _instances[index];
            if (instance.FirstVoice < 0 && instance.FirstProgram < 0 && instance.Kind != KlangInstanceKind.Free && instance.Kind != KlangInstanceKind.Track) Release(index);
        }

        /// <summary>The native engine reported the end of a voice.</summary>
        private void OnVoiceEnded(KlangHandle owner, ulong voice)
        {
            if (Resolve(owner, out int index) != KlangError.None) return;
            ref KlangInstance instance = ref _instances[index];
            for (int slot = instance.FirstVoice, previous = -1; slot >= 0; previous = slot, slot = _voices[slot].Next)
            {
                if (_voices[slot].Id != voice) continue;
                FreeVoice(ref instance, slot, previous);
                ReleaseIfDone(index);
                return;
            }
        }

        /// <summary>
        /// Asks for the state of a few voices per frame. Events can be dropped when the telemetry ring overflows, and a
        /// missed end would otherwise leave an instance playing forever.
        /// </summary>
        private void AuditVoices()
        {
            for (int i = 0; i < 4; i++)
            {
                _auditCursor = _auditCursor + 1 < _voices.Length ? _auditCursor + 1 : 0;
                int index = _voices[_auditCursor].Instance;
                // A new voice is left alone until the audio thread has certainly seen it.
                if (index < 0 || _frame - _voices[_auditCursor].StartedFrame < 60) continue;
                NativeVoiceState state;
                int status = _api.VoiceState(_engine, _voices[_auditCursor].Id, &state);
                if (status == KlangAbi.KLANG_STATUS_INVALID_HANDLE || (status == KlangAbi.KLANG_STATUS_OK && state.state == KlangAbi.KLANG_VOICE_STATE_ENDED))
                {
                    OnVoiceEnded(HandleOf(index), _voices[_auditCursor].Id);
                }
            }
        }
    }
}
