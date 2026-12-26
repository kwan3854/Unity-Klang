#nullable enable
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
