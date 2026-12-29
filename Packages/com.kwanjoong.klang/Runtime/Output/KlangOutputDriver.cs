#nullable enable
using System;
using UnityEngine;

namespace Klang.Output
{
    /// <summary>
    /// Owns the hidden object of a realtime engine: it picks the output, updates the engine after all game scripts, and
    /// starts the output again when Unity restarts its audio system.
    /// </summary>
    [ExecuteAlways, AddComponentMenu(""), DisallowMultipleComponent, DefaultExecutionOrder(32000)]
    internal sealed class KlangOutputDriver : MonoBehaviour, IDisposable
    {
        internal const string ObjectName = "Klang Output";
        private const double StartTimeout = 1.5d; // seconds of audio time

        private KlangEngine? _engine;
        private KlangNativeOutput? _native;
        private KlangFilterOutput? _filter;
        private KlangFeeder? _filterFeeder;
        private double _startedAt;
        private ulong _clockAtStart;
        private bool _confirmed, _nativeFailed, _retryDeviceChange;

        internal KlangOutputKind Kind { get; private set; }

        internal static KlangError Attach(KlangEngine engine, out KlangOutputDriver? driver)
        {
            var host = new GameObject(ObjectName) { hideFlags = HideFlags.HideAndDontSave };
            driver = host.AddComponent<KlangOutputDriver>();
            driver._engine = engine;
            KlangError error = driver.Rebind();
            if (error != KlangError.None)
            {
                driver.Dispose();
                driver = null;
                return error;
            }

            AudioSettings.OnAudioConfigurationChanged += driver.OnAudioConfigurationChanged;
            return KlangError.None;
        }

        /// <summary>Connects the engine to the device. Safe to repeat; whatever was connected before is released first.</summary>
        internal KlangError Rebind()
        {
            Release();
            if (this == null || _engine == null) return KlangError.AudioDeviceUnavailable;
            if (!_engine.IsNative) return KlangError.None; // nothing to hear; time runs on the wall clock
            _startedAt = AudioSettings.dspTime;
            _clockAtStart = _engine.Clock;
            _confirmed = false;
            KlangOutputMode mode = _engine.Config.output;
            if (mode != KlangOutputMode.ManagedFilter && !_nativeFailed)
            {
                _native = KlangNativeOutput.TryCreate(gameObject, _engine.Api, _engine.NativeHandle, _engine.Config.outputGroup);
                if (_native != null)
                {
                    Kind = KlangOutputKind.NativeMixerEffect;
                    return KlangError.None;
                }
            }

            if (mode == KlangOutputMode.NativeMixerEffect) return KlangError.AudioDeviceUnavailable;
            if (mode == KlangOutputMode.Auto) KlangLog.Content("the native mixer effect is not available, so sound goes through a managed audio filter. Garbage collections can interrupt it.");
            _filterFeeder = new KlangFeeder(gameObject, _engine.Config.outputGroup);
            _filter = gameObject.AddComponent<KlangFilterOutput>();
            _filter.Bind(_engine.NativeHandle);
            Kind = KlangOutputKind.ManagedFilter;
            return KlangError.None;
        }

        /// <summary>When this returns, no audio callback renders the engine any more.</summary>
        internal void Release()
        {
            _retryDeviceChange = false;
            Kind = KlangOutputKind.None;
            _native?.Release();
            _native = null;
            if (_filter != null)
            {
                // Destroying the engine waits for a callback that is still inside it.
                _filter.Bind(0UL);
                DestroyImmediate(_filter);
            }

            _filter = null;
            _filterFeeder?.Release();
            _filterFeeder = null;
        }

        private void OnAudioConfigurationChanged(bool deviceWasChanged) => _engine?.OnDeviceChanged();

        private void LateUpdate()
        {
            // In Edit Mode this runs only when the scene changes; there the Editor's own update ticks the engine.
            if (Application.isPlaying) Tick();
        }

        internal void RetryDeviceChange() => _retryDeviceChange = true;

        internal void Tick()
        {
            if (_engine == null) return;
            if (_retryDeviceChange)
            {
                _retryDeviceChange = false;
                _engine.OnDeviceChanged();
                return;
            }
            _engine.Update();
            if (Kind == KlangOutputKind.None) return;
            KlangFeeder feeder = _native != null ? _native.Feeder : _filterFeeder!;
            // Unity raises OnAudioConfigurationChanged only in Play Mode, so look for the traces of a reset as well.
            if (feeder.IsEmpty || (AudioSettings.outputSampleRate > 0 && AudioSettings.outputSampleRate != _engine.OutputSampleRate))
            {
                _engine.OnDeviceChanged();
                return;
            }

            feeder.KeepAlive();
            if (!_confirmed) WatchStart(_engine);
        }

        /// <summary>
        /// The effect can exist and still never be called, for example in a custom mixer group without it. If audio time
        /// passes and the engine renders nothing, use the filter. Later stalls are the project's choice: a muted group
        /// stops the effect, and Klang must not get around that.
        /// </summary>
        private void WatchStart(KlangEngine engine)
        {
            // A reconnected engine can already have hours on its clock.
            _confirmed = engine.Clock != _clockAtStart;
            if (_confirmed || AudioSettings.dspTime - _startedAt < StartTimeout) return;
            _confirmed = true; // decide once
            if (Kind != KlangOutputKind.NativeMixerEffect || engine.Config.output != KlangOutputMode.Auto)
            {
                KlangLog.Content("the audio device is running, but it never asked Klang for sound. Check the output mixer group.");
                return;
            }

            _nativeFailed = true;
            Rebind();
        }

        public void Dispose()
        {
            AudioSettings.OnAudioConfigurationChanged -= OnAudioConfigurationChanged;
            Release();
            _engine = null;
            if (this != null) DestroyImmediate(gameObject);
        }

        private void OnDestroy()
        {
            // Somebody destroyed the hidden object. The engine must not stay connected to an output nobody controls.
            AudioSettings.OnAudioConfigurationChanged -= OnAudioConfigurationChanged;
            if (_engine != null) Release();
        }
    }
}
