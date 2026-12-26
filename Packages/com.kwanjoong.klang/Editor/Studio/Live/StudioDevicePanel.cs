#nullable enable
using Klang.LiveLink;
using UnityEditor;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>What Studio listens to: this Editor, a game on this machine or behind a USB cable, or one in the network.</summary>
    internal sealed class StudioDevicePanel : VisualElement
    {
        private readonly StudioSession _session;
        private readonly VisualElement _targets = new VisualElement(), _notes = new VisualElement();
        private readonly TextField _address = new TextField { name = "live-address", tooltip = "Address of the device, for example 192.168.0.12 or 192.168.0.12:19276" }.Class("klang-grow");
        private readonly TextField _secret = new TextField { name = "live-secret", isPasswordField = true, isDelayed = true, tooltip = "Has to be the same as in the build" }.Class("klang-grow");
        private readonly Label _strength = Ui.Text("", "klang-caption", "klang-wrap");

        public StudioDevicePanel(StudioSession session)
        {
            _session = session;
            name = "device-panel";
            this.Class("klang-devices");
            var connect = new StudioButton(null, "Connect", "Connect to this address", ConnectToAddress) { name = "live-address-connect" };
            _address.RegisterCallback<KeyDownEvent>(e => { if (e.keyCode == UnityEngine.KeyCode.Return || e.keyCode == UnityEngine.KeyCode.KeypadEnter) ConnectToAddress(); });
            var reveal = new StudioButton(null, "Show", "Show the secret", () => _secret.isPasswordField = !_secret.isPasswordField, "klang-button--quiet");
            var generate = new StudioButton(Icon.Reroll, "New", "Make a new random secret. Builds with the old one need to be built again", () => { StudioSecret.Write(StudioSecret.Generate()); ShowSecret(); }) { name = "live-secret-new" };
            _secret.RegisterValueChangedCallback(e => { StudioSecret.Write(e.newValue); ShowSecret(); });
            this.With(Ui.Text("LISTEN TO", "klang-browser__group"), _targets,
                Ui.Text("ANOTHER ADDRESS", "klang-browser__group"), Ui.Row(_address, connect).Class("klang-devices__field"),
                Ui.Text("SHARED SECRET", "klang-browser__group"), Ui.Row(_secret, reveal, generate).Class("klang-devices__field"), _strength, _notes);
            this.Show(false);
            session.Link.Changed += Rebuild;
        }

        public bool IsOpen => this.IsShown();

        public void Toggle(bool open)
        {
            if (open == IsOpen) return;
            this.Show(open);
            _session.Link.Find(open);
            if (!open) return;
            ShowSecret();
            Rebuild();
        }

        private void ShowSecret()
        {
            string secret = StudioSecret.Read();
            _secret.SetValueWithoutNotify(secret);
            _strength.text = (secret.Length == 0 ? "Needed for games in the network. " : KlangLinkSecret.IsStrong(secret) ? "" : "Too short: the network needs at least " + KlangLinkAuth.MinSecretLength + " characters. ")
                + "It is kept in UserSettings, never in an asset. Development builds get a copy as a readable file, so give them only to people who may connect.";
        }

        private void ConnectToAddress()
        {
            if (!StudioLink.TryParse(_address.value ?? "", out string host, out int port)) { _address.Focus(); return; }
            _session.Link.Connect(host, port);
        }

        private void Rebuild()
        {
            if (!IsOpen) return;
            StudioLink link = _session.Link;
            _targets.Clear();
            bool busy = link.IsConnected || link.IsConnecting;
            Target("device-editor", Icon.Profiler, "This Editor", "The preview, or the game in Play Mode", !busy, () => { link.Disconnect(); });
            bool local = link.Address == "127.0.0.1:" + KlangLinkRules.Port;
            Target("device-local", Icon.Device, "This computer or USB", "A development build here, or a phone with its port forwarded", busy && local, () => link.Connect("127.0.0.1", KlangLinkRules.Port));
            foreach (KlangLinkFinder.Entry entry in link.Found)
            {
                KlangLinkFinder.Entry found = entry;
                Target("device-found", Icon.Link, found.Project + " on " + found.Device, found.Address + ":" + found.Port, busy && link.Address == found.Address + ":" + found.Port, () => link.Connect(found.Address, found.Port));
            }

            if (busy && !local && !Known(link)) Target("device-other", Icon.Link, link.IsConnected ? link.GameName + " on " + link.DeviceName : link.Address, link.Address, true, () => { });
            if (link.Found.Count == 0) _targets.Add(Ui.Text(link.CanFind ? "Looking for games in the network…" : "Another program holds port " + KlangLinkRules.BeaconPort + ", so games in the network cannot be listed. Enter the address instead.", "klang-caption", "klang-wrap", "klang-devices__note"));

            _notes.Clear();
            if (link.Problem.Length > 0) _notes.Add(Note(Icon.Warning, link.Problem, "klang-warm-text"));
            KlangSettings? settings = KlangSettings.Load();
            if (settings == null || settings.liveLink == KlangLiveLinkMode.Off)
                _notes.Add(Note(Icon.Unknown, settings == null ? "This project has no Klang settings, so its builds open a port only with -klang-livelink on the command line." : "Live link is off in the Klang settings. Development builds open a port only with -klang-livelink on the command line.", "",
                    settings == null ? null : new StudioButton(null, "Settings", "Select the Klang settings", () => { Selection.activeObject = settings; EditorGUIUtility.PingObject(settings); }, "klang-button--quiet")));
            _notes.Add(Ui.Column(Ui.Text("Android over USB:  adb forward tcp:19276 tcp:19276", "klang-caption"), Ui.Text("iPhone over USB:  iproxy 19276 19276", "klang-caption")).Class("klang-devices__note"));
        }

        private static bool Known(StudioLink link)
        {
            foreach (KlangLinkFinder.Entry entry in link.Found) if (link.Address == entry.Address + ":" + entry.Port) return true;
            return false;
        }

        private void Target(string id, Icon icon, string title, string detail, bool isOn, System.Action choose)
        {
            var button = new Button(choose) { name = id, tooltip = detail };
            button.ClearClassList();
            button.Class("klang-devices__target").EnableInClassList("klang-on", isOn);
            button.With(new StudioIcon(icon), Ui.Column(Ui.Text(title, "klang-devices__name", "klang-ellipsis"), Ui.Text(detail, "klang-caption", "klang-ellipsis")).Class("klang-grow"), isOn ? new StudioIcon(Icon.Check) : null);
            _targets.Add(button);
        }

        private static VisualElement Note(Icon icon, string text, string style, VisualElement? action = null)
        {
            var glyph = new StudioIcon(icon);
            if (style.Length > 0) glyph.AddToClassList(style);
            return Ui.Row(glyph, Ui.Text(text, "klang-wrap", "klang-grow"), action).Class("klang-devices__note");
        }

        public void Release() { _session.Link.Find(false); _session.Link.Changed -= Rebuild; }
    }
}
