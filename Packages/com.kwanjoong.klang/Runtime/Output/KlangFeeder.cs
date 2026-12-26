#nullable enable
using UnityEngine;
using UnityEngine.Audio;

namespace Klang.Output
{
    /// <summary>
    /// A hidden AudioSource that loops silence. Unity stops processing a mixer group or filter that nothing plays into;
    /// this keeps it awake while all of Klang's sound comes from the native engine.
    /// </summary>
    internal sealed class KlangFeeder
    {
        private readonly AudioSource _source;
        private AudioClip? _silence;

        internal KlangFeeder(GameObject host, AudioMixerGroup? group)
        {
            _source = host.TryGetComponent(out AudioSource existing) ? existing : host.AddComponent<AudioSource>();
            _source.playOnAwake = false;
            _source.priority = 0;       // never stolen by the game's own sources
            _source.spatialBlend = 0f;  // audible without a listener nearby
            _source.loop = true;
            _source.volume = _source.pitch = 1f;
            _source.dopplerLevel = _source.reverbZoneMix = 0f;
            _source.ignoreListenerPause = true; // Klang has its own pause
            _source.bypassEffects = _source.bypassListenerEffects = _source.bypassReverbZones = true;
            _source.outputAudioMixerGroup = group;
            // Always a new clip: AudioSettings.Reset empties procedural ones, and then the source plays nothing. No PCM
            // callback, because that would attach the audio thread to the scripting runtime.
            int rate = Mathf.Max(8000, AudioSettings.outputSampleRate);
            _silence = AudioClip.Create("Klang Silence", rate, 1, rate, false);
            _silence.hideFlags = HideFlags.HideAndDontSave;
            _source.clip = _silence;
            _source.Play();
        }

        /// <summary>True after Unity restarted its audio system. The source is dead then; only a new feeder helps.</summary>
        internal bool IsEmpty => _silence == null || _silence.samples == 0;

        /// <summary>Starts again if something stopped the source, for example a script that stops all AudioSources.</summary>
        internal void KeepAlive()
        {
            if (_source != null && !_source.isPlaying && _source.isActiveAndEnabled) _source.Play();
        }

        internal void Release()
        {
            if (_source != null)
            {
                _source.Stop();
                _source.clip = null;
            }

            if (_silence != null) Object.DestroyImmediate(_silence);
            _silence = null;
        }
    }
}
