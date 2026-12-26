#nullable enable
using System.Globalization;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// Below the top bar while a game is connected, or as long as changes for one are left: who it is, what was changed there,
    /// and the only button that puts it into the asset.
    /// </summary>
    internal sealed class StudioLiveBar : VisualElement
    {
        private readonly StudioSession _session;
        private readonly StudioIcon _icon = new StudioIcon(Icon.Link);
        private readonly Label _title = Ui.Text("", "klang-live__title", "klang-ellipsis"), _detail = Ui.Text("", "klang-dim", "klang-ellipsis"), _facts = Ui.Number("", "klang-live__facts", "klang-hide-compact");
        private readonly StudioButton _list, _write, _revert, _connect;
        private readonly ScrollView _rows = new ScrollView { name = "overrides" }.Class("klang-live__list");
        private bool _open;
        private double _next;

        public StudioLiveBar(StudioSession session)
        {
            _session = session;
            this.Class("klang-live");
            _list = new StudioButton(Icon.Chevron, "0 changes", "Every value that the game has and the asset does not", () => { _open = !_open; Rebuild(); }, "klang-button--quiet") { name = "live-changes" };
            _write = new StudioButton(Icon.Save, "Write to assets", "Put the changes into the mixer asset. Undo brings the old values back", () => Write(null), "klang-button--primary") { name = "live-write" };
            _revert = new StudioButton(null, "Revert all", "Take back every change, here and in the game", session.RevertLive) { name = "live-revert" };
            _connect = new StudioButton(null, "Disconnect", "The game gets its own values back after 5 s. The list of changes stays here", Toggle) { name = "live-connect" };
            this.With(new VisualElement().Class("klang-live__bar").With(_icon, _title, _detail, Ui.Spacer(), _facts, _list, _revert, _write, _connect), _rows);
            session.Link.Changed += Rebuild;
            session.Link.Overrides.Changed += Rebuild;
            Rebuild();
        }

        private void Toggle() { if (_session.Link.IsConnected || _session.Link.IsConnecting) _session.Link.Disconnect(); else _session.Link.Reconnect(); }

        /// <summary>Nothing else in Studio writes a change of a connected game into an asset.</summary>
        public void Write(StudioOverride? only) => _session.Link.Overrides.Write(only);

        private void Rebuild()
        {
            StudioLink link = _session.Link;
            StudioOverrides overrides = link.Overrides;
            int count = overrides.Entries.Count;
            bool shown = link.IsConnected || link.IsConnecting || count > 0;
            this.Show(shown);
            if (!shown) { _open = false; return; }

            EnableInClassList("klang-live--on", link.IsConnected);
            EnableInClassList("klang-live--lost", !link.IsConnected && !link.IsConnecting);
            _title.Set(link.IsConnected ? link.GameName + " on " + link.DeviceName : link.IsConnecting ? "Connecting to " + link.Address : "Not connected");
            _connect.Text = link.IsConnected ? "Disconnect" : link.IsConnecting ? "Cancel" : "Reconnect";
            _list.Text = count + (count == 1 ? " change" : " changes");
            _list.IsOn = _open;
            _list.SetEnabled(count > 0);
            _write.SetEnabled(overrides.WritableCount > 0);
            _revert.SetEnabled(count > 0);
            ShowDetail();

            _rows.Show(_open && count > 0);
            _rows.Clear();
            if (!_open) return;
            foreach (StudioOverride entry in overrides.Entries)
            {
                StudioOverride item = entry;
                VisualElement row = new VisualElement { name = "override" }.Class("klang-live__row").With(Ui.Text(item.Label, "klang-live__label", "klang-ellipsis"),
                    Ui.Number(item.Old, "klang-live__value", "klang-dim"), Ui.Text("→", "klang-dim"), Ui.Number(item.New, "klang-live__value"), Ui.Spacer());
                if (item.CanWrite)
                    row.With(new StudioButton(null, "Revert", "Take back this change", () => overrides.Revert(item), "klang-button--quiet") { name = "revert-one" },
                        new StudioButton(null, "Write", "Put this value into the asset", () => Write(item), "klang-button--quiet") { name = "write-one" });
                else row.Add(Ui.Text("in the game only", "klang-caption"));
                _rows.Add(row);
            }
        }

        private void ShowDetail()
        {
            StudioLink link = _session.Link;
            KlangError refusal = link.Engine?.Refusal ?? KlangError.None;
            string problem = link.Overrides.Problem.Length > 0 ? link.Overrides.Problem
                : refusal == KlangError.InvalidArgument ? "The game refused a change: this build has no such bus, effect or parameter"
                : refusal != KlangError.None ? "The game refused a change: " + refusal
                : link.IsConnected || link.IsConnecting ? "" : link.Problem.Length > 0 ? link.Problem : "Its changes are still here. They are in no asset yet.";
            _detail.Set(problem.Length > 0 ? problem : link.IsConnected ? link.Platform : "");
            _detail.tooltip = _detail.text;
            _detail.EnableInClassList("klang-dim", problem.Length == 0);
            _icon.Shape = link.IsConnected && problem.Length == 0 ? Icon.Link : link.IsConnecting ? Icon.Link : Icon.Warning;
        }

        public void Tick(double now)
        {
            if (!this.IsShown() || now < _next) return;
            _next = now + 0.25;
            StudioLink link = _session.Link;
            RemoteEngine? engine = link.Engine;
            _facts.Set(engine == null ? "" : link.LatencyMs.ToString("0", CultureInfo.InvariantCulture) + " ms" + (engine.DroppedTicks > 0 ? "   " + engine.DroppedTicks + " updates left out" : ""));
            _facts.tooltip = "Time there and back. The game leaves out updates when the network cannot keep up; it never waits";
            ShowDetail();
        }

        public void Release() { _session.Link.Changed -= Rebuild; _session.Link.Overrides.Changed -= Rebuild; }
    }
}
