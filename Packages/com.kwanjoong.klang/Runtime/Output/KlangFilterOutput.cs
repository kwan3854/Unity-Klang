#nullable enable
using System;
using System.Threading;
using Klang.Native;
using UnityEngine;

namespace Klang.Output
{
    /// <summary>
    /// Fallback output on a hidden AudioSource. It attaches the audio thread to the scripting runtime, so a garbage
    /// collection can interrupt all sound in the process: use the native output wherever it exists.
    /// </summary>
    [ExecuteAlways, AddComponentMenu(""), RequireComponent(typeof(AudioSource))]
    internal sealed class KlangFilterOutput : MonoBehaviour
    {
        private long _engine;

        /// <summary>
        /// 0 disconnects. A callback that still holds the old handle is safe: destroying an engine waits for its render,
        /// and a stale handle renders silence.
        /// </summary>
        internal void Bind(ulong engine) => Volatile.Write(ref _engine, unchecked((long)engine));

        private unsafe void OnAudioFilterRead(float[] data, int channels)
        {
            ulong engine = unchecked((ulong)Volatile.Read(ref _engine));
            if (engine == 0UL)
            {
                Array.Clear(data, 0, data.Length);
                return;
            }

            fixed (float* output = data)
            {
                KlangNative.klang_engine_render_interleaved_f32(engine, output, (uint)(data.Length / channels), (uint)channels);
            }
        }
    }
}
