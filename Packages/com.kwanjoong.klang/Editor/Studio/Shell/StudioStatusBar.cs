#nullable enable
using System.Collections.Generic;
using System.Globalization;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Always visible: the most important warning, the output, the CPU share and the voice count.</summary>
    internal sealed class StudioStatusBar : VisualElement
    {
        private readonly StudioIcon _icon = new StudioIcon(Icon.Check);
        private readonly Label _message = new Label().Class("klang-ellipsis"), _output = new Label().Class("klang-statusbar__item", "klang-hide-compact"),
            _cpu = Ui.Number("", "klang-statusbar__item"), _voices = Ui.Number("", "klang-statusbar__item");
        private readonly StudioButton _show, _next;
        private readonly List<StudioFinding> _findings = new List<StudioFinding>();
        private IReadOnlyList<StudioFinding> _all = new List<StudioFinding>();
        private bool _usesPreview = true;
        private int _index;

        public StudioStatusBar()
        {
            this.Class("klang-statusbar");
            _show = new StudioButton(null, "Show", "Open the place where this can be changed", () => _findings[_index].Show?.Invoke(), "klang-button--quiet");
            _next = new StudioButton(null, "1/1", "Next message", () => { _index = (_index + 1) % _findings.Count; ShowFinding(); }, "klang-button--quiet");
            this.With(_icon, _message, _show, _next, Ui.Spacer(),
                Ui.Text("Space", "klang-key", "klang-hide-compact"), Ui.Text("play", "klang-dim", "klang-hide-compact"), Ui.Text("1-5", "klang-key", "klang-hide-compact"), Ui.Text("tabs", "klang-dim", "klang-hide-compact"),
                _output, _cpu, _voices);
            _message.name = "doctor";
            ShowFinding();
        }

        public void SetFindings(IReadOnlyList<StudioFinding> findings) { _all = findings; Filter(); }

        /// <summary>Notes explain the built-in preview. They would be wrong while another engine plays; warnings always stay.</summary>
        private void Filter()
        {
            _findings.Clear();
            foreach (StudioFinding finding in _all) if (finding.IsWarning || _usesPreview) _findings.Add(finding);
            _index = 0;
            ShowFinding();
        }

        private void ShowFinding()
        {
            bool any = _findings.Count > 0;
            _message.text = any ? _findings[_index].Message : "No problems found";
            _message.tooltip = any ? _findings[_index].Detail : "";
            _icon.Shape = any && _findings[_index].IsWarning ? Icon.Warning : any ? Icon.Unknown : Icon.Check;
            _icon.EnableInClassList("klang-warm-text", any && _findings[_index].IsWarning);
            _icon.EnableInClassList("klang-safe-text", !any);
            _show.Show(any && _findings[_index].Show != null);
            _next.Show(_findings.Count > 1);
            _next.Text = (_index + 1) + "/" + _findings.Count;
        }

        /// <param name="device">The connected game, or an empty text.</param>
        public void Show(in KlangEngineStats stats, bool hasStats, bool usesPreview, string device = "")
        {
            if (usesPreview != _usesPreview) { _usesPreview = usesPreview; Filter(); }
            _output.Set(!hasStats ? "No telemetry" : device.Length > 0 ? device : stats.Output switch
            {
                KlangOutputKind.NativeMixerEffect => "Native mixer effect", KlangOutputKind.ManagedFilter => "Managed fallback output",
                KlangOutputKind.Offline => "Editor preview output", _ => "No output",
            });
            _cpu.Set("CPU " + (stats.CpuLoad * 100f).ToString("0.0", CultureInfo.InvariantCulture) + " %");
            _voices.Set("Voices " + (stats.RealVoices + stats.VirtualVoices));
        }
    }
}
