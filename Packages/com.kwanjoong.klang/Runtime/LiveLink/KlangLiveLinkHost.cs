#nullable enable
#pragma warning disable UAC0009 // Unity 7 has no DEVELOPMENT_BUILD: there UNITY_ENABLE_CHECKS decides
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
using System;
using Klang.Authoring;
using UnityEngine;
using UnityEngine.Scripting;

[assembly: AlwaysLinkAssembly] // nothing in the player refers to it

namespace Klang.LiveLink
{
    /// <summary>
    /// Starts live link in a development build when the project settings or the command line ask for it:
    /// <c>-klang-livelink</c>, <c>-klang-livelink Network</c>. It waits for the engine of the game and never starts one.
    /// </summary>
    [DefaultExecutionOrder(32000), AddComponentMenu("")]
    internal sealed class KlangLiveLinkHost : MonoBehaviour
    {
        internal const string Argument = "-klang-livelink";

        private KlangLinkSession? _session;
        private KlangBankSO? _bank;

#if !UNITY_EDITOR
        [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.AfterSceneLoad)]
        private static void StartInPlayer()
        {
            KlangSettings? settings = KlangSettings.Load();
            KlangLiveLinkMode mode = ModeOf(Environment.GetCommandLineArgs(), settings != null ? settings.liveLink : KlangLiveLinkMode.Off);
            if (mode == KlangLiveLinkMode.Off) return;
#if UNITY_WEBGL
            Debug.LogWarning("Klang: a web page cannot open a port, so there is no live link in web builds.");
#else
            StartWith(new KlangLinkOptions { Mode = mode, Secret = KlangLinkSecret.ReadFromPlayer() }, settings != null ? settings.bank : null);
#endif
        }
#endif

        /// <summary>The command line wins over the settings, so a tester needs no new build.</summary>
        internal static KlangLiveLinkMode ModeOf(string[] arguments, KlangLiveLinkMode setting)
        {
            for (int i = 0; i < arguments.Length; i++)
            {
                if (!string.Equals(arguments[i], Argument, StringComparison.OrdinalIgnoreCase)) continue;
                string value = i + 1 < arguments.Length ? arguments[i + 1] : "";
                if (string.Equals(value, "Network", StringComparison.OrdinalIgnoreCase)) return KlangLiveLinkMode.Network;
                return string.Equals(value, "Off", StringComparison.OrdinalIgnoreCase) ? KlangLiveLinkMode.Off : KlangLiveLinkMode.Local;
            }

            return setting;
        }

        internal static KlangLiveLinkHost? StartWith(KlangLinkOptions options, KlangBankSO? bank)
        {
            options.Project = Application.productName + " " + Application.version;
            options.Device = SystemInfo.deviceName;
            options.Platform = Application.platform.ToString();
            options.BuildId = KlangId.From(Application.buildGUID).Value;
            KlangLinkServer? server = KlangLinkServer.Start(options, out string problem);
            if (server == null)
            {
                Debug.LogWarning("Klang: " + problem);
                return null;
            }

            var target = new GameObject("Klang LiveLink") { hideFlags = HideFlags.HideAndDontSave };
            if (Application.isPlaying) DontDestroyOnLoad(target);
            var host = target.AddComponent<KlangLiveLinkHost>();
            host._session = new KlangLinkSession(server, options.KeepSeconds);
            host._bank = bank;
            Debug.Log("Klang: live link waits for Klang Studio on port " + server.Port + (options.Mode == KlangLiveLinkMode.Network ? " of all network interfaces." : " of this machine."));
            return host;
        }

        private void LateUpdate()
        {
            if (_session == null) return;
            KlangEngine? engine = KlangEngineRegistry.Realtime;
            _session.Attach(engine != null && !engine.IsPreview ? engine : null, _bank);
            _session.EndFrame();
        }

        private void OnDestroy()
        {
            _session?.Dispose();
            _session = null;
        }
    }
}
#endif
