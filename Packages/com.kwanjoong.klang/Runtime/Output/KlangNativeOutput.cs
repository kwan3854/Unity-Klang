#nullable enable
using Klang.Native;
using UnityEngine;
using UnityEngine.Audio;

namespace Klang.Output
{
    /// <summary>
    /// The primary output: the "Klang Master Output" effect of the native plug-in renders the engine on the mixer thread.
    /// No managed code runs there, so a garbage collection cannot interrupt the sound.
    /// </summary>
    internal sealed class KlangNativeOutput
    {
        internal const string MixerResource = "KlangOutput", GroupName = "KlangOutput";

        private readonly KlangBackend _api;
        private readonly KlangFeeder _feeder;
        private ulong _token;

        private KlangNativeOutput(KlangBackend api, ulong token, KlangFeeder feeder)
        {
            _api = api;
            _token = token;
            _feeder = feeder;
        }

        /// <summary>Null when the effect or its mixer group does not exist here.</summary>
        internal static KlangNativeOutput? TryCreate(GameObject host, KlangBackend api, ulong engine, AudioMixerGroup? group)
        {
            // The effect first: without it Unity logs an error for every mixer that uses it.
            ulong token = api.BindOutput(engine);
            if (token == 0UL) return null;
            if (group == null) group = FindGroup();
            if (group != null) return new KlangNativeOutput(api, token, new KlangFeeder(host, group));
            api.UnbindOutput(token);
            return null;
        }

        private static AudioMixerGroup? FindGroup()
        {
            AudioMixer? mixer = Resources.Load<AudioMixer>(MixerResource);
            if (mixer == null) return null;
            AudioMixerGroup[] groups = mixer.FindMatchingGroups(GroupName);
            return groups.Length > 0 ? groups[0] : null;
        }

        internal KlangFeeder Feeder => _feeder;

        /// <summary>When this returns, the mixer thread has left the engine.</summary>
        internal void Release()
        {
            // Negative means that a render call is still running; each try waits up to two seconds for it. If it never
            // returns, destroying the engine waits for it as well, so its memory is not freed under the audio thread.
            for (int attempt = 0; attempt < 3 && _token != 0UL; attempt++) if (_api.UnbindOutput(_token) >= 0) _token = 0UL;
            _token = 0UL;
            _feeder.Release();
        }
    }
}
