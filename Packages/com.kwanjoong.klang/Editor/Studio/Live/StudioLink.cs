#nullable enable
using System;
using System.Collections.Generic;
using System.Globalization;
using Klang.LiveLink;
using UnityEditor;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// Studio's side of live link: which game it is connected to, which ones it could be, and what was changed there. The
    /// changes stay here when the connection is lost, so they can still be written to the asset or sent again.
    /// </summary>
    internal sealed class StudioLink : IDisposable
    {
        private const string ResumeKey = "Klang.Studio.LiveLink.Resume";
        private readonly StudioState _state;
        private KlangLinkClient? _client;
        private KlangLinkFinder? _finder;

        public StudioLink(StudioState state)
        {
            _state = state;
            Overrides = new StudioOverrides(state);
            AssemblyReloadEvents.beforeAssemblyReload += RememberForReload;
        }

        /// <summary>Raised when the connection, its problem or the list of games has changed.</summary>
        public event Action? Changed;

        public StudioOverrides Overrides { get; }
        /// <summary>The connected game, or null.</summary>
        public RemoteEngine? Engine { get; private set; }
        public bool IsConnected => Engine != null;
        public bool IsConnecting => _client != null && Engine == null;
        /// <summary>Why there is no connection, in words for the user. Empty when nobody asked for one.</summary>
        public string Problem { get; private set; } = "";
        /// <summary>The last game, also after it is gone.</summary>
        public string GameName { get; private set; } = "";
        public string DeviceName { get; private set; } = "";
        public string Platform { get; private set; } = "";
        public string Address => _state.liveHost + ":" + _state.livePort.ToString(CultureInfo.InvariantCulture);
        public float LatencyMs => _client?.LatencyMs ?? 0f;
        public IReadOnlyList<KlangLinkFinder.Entry> Found => _finder != null ? _finder.Entries : (IReadOnlyList<KlangLinkFinder.Entry>)Array.Empty<KlangLinkFinder.Entry>();
        /// <summary>False when another program holds the port on which games announce themselves.</summary>
        public bool CanFind => _finder == null || _finder.IsListening;

        /// <summary>"host" or "host:port".</summary>
        public static bool TryParse(string text, out string host, out int port)
        {
            text = text.Trim();
            port = KlangLinkRules.Port;
            int colon = text.LastIndexOf(':');
            host = colon >= 0 ? text.Substring(0, colon).Trim() : text;
            if (colon >= 0 && (!int.TryParse(text.Substring(colon + 1), NumberStyles.None, CultureInfo.InvariantCulture, out port) || port < 1 || port > 65535)) return false;
            return host.Length > 0 && host.IndexOf(' ') < 0 && host.IndexOf(':') < 0;
        }

        /// <summary>Games are looked for only while the device list is open.</summary>
        public void Find(bool on)
        {
            if (on == (_finder != null)) return;
            _finder?.Dispose();
            _finder = on ? new KlangLinkFinder() : null;
            Changed?.Invoke();
        }

        public void Connect(string host, int port)
        {
            Close();
            _state.liveHost = host;
            _state.livePort = port;
            Problem = "";
            try { _client = new KlangLinkClient(host, port, StudioSecret.Read()); }
            catch (Exception error) when (error is System.Net.Sockets.SocketException || error is ArgumentException) { Problem = "Cannot connect to " + Address + ": " + error.Message; }
            Changed?.Invoke();
        }

        public void Reconnect() => Connect(_state.liveHost, _state.livePort);

        /// <summary>The game gets its own values back 5 s later. The list of changes stays.</summary>
        public void Disconnect()
        {
            Close();
            Problem = "";
            Changed?.Invoke();
        }

        /// <summary>After a script reload: the game has kept the overrides if this is quick enough.</summary>
        public void Resume()
        {
            bool wanted = SessionState.GetBool(ResumeKey, false);
            SessionState.EraseBool(ResumeKey);
            if (wanted) Reconnect();
        }

        /// <summary>For a window that builds its interface again.</summary>
        public void RememberForReload() { if (IsConnected) SessionState.SetBool(ResumeKey, true); }

        /// <summary>Never waits. The session calls it on every Editor update.</summary>
        /// <param name="now">Of the clock of the window.</param>
        public void Pump(double now)
        {
            bool changed = _finder != null && _finder.Pump();
            if (_client != null)
            {
                Engine?.Pump(now);
                _client.Pump();
                if (_client.Current == KlangLinkClient.State.Closed)
                {
                    Problem = _client.Problem;
                    Close();
                    changed = true;
                }
                else if (Engine == null && _client.IsConnected)
                {
                    GameName = _client.Project; DeviceName = _client.Device; Platform = _client.Platform;
                    Engine = new RemoteEngine(_client, now);
                    changed = true;
                }
            }

            if (changed) Changed?.Invoke();
        }

        /// <summary>Takes back everything, here and in the game.</summary>
        public void RevertAll()
        {
            Overrides.Clear();
            Engine?.RevertAll();
            Changed?.Invoke();
        }

        private void Close()
        {
            Engine = null;
            KlangLinkClient? client = _client;
            _client = null;
            client?.Dispose();
        }

        public void Dispose()
        {
            AssemblyReloadEvents.beforeAssemblyReload -= RememberForReload;
            Close();
            _finder?.Dispose();
            _finder = null;
            Overrides.Dispose();
        }
    }
}
