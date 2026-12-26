#nullable enable
using System;
using System.Collections.Generic;
using System.Globalization;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Why voices were stolen, replaced or never started, newest first.</summary>
    internal sealed class VoiceLog : VisualElement
    {
        private const int MaxRows = 60;

        private sealed class Row : VisualElement
        {
            public readonly Label Age = Ui.Number("", "klang-log__age"), Name = Ui.Text("", "klang-log__name", "klang-ellipsis"), Reason = Ui.Text("", "klang-ellipsis", "klang-grow"), Count = Ui.Number("", "klang-log__count");
            public readonly StudioIcon Icon = new StudioIcon(Studio.Icon.Remove);
            public Row() => this.Class("klang-log__row").With(Age, Icon, Name, Reason, Count);
        }

        private readonly Func<KlangId, string> _nameOf;
        private readonly ScrollView _rows = new ScrollView().Class("klang-grow");
        private readonly Label _empty = Ui.Text("", "klang-dim", "klang-wrap", "klang-panel__body");
        private readonly List<Row> _pool = new List<Row>();
        private int _shown = -1;

        public VoiceLog(Func<KlangId, string> nameOf)
        {
            _nameOf = nameOf;
            name = "voice-log";
            this.Class("klang-log").With(_empty, _rows);
        }

        /// <summary>Lines on show.</summary>
        public int Count { get; private set; }
        public string LineText(int index) => _pool[index].Name.text + ": " + _pool[index].Reason.text;

        public void Show(LiveData? data, double now)
        {
            if (data == null || data.Log.Count == 0)
            {
                _empty.Set(data == null ? "The C# preview does not say why a voice ends. Enter Play Mode or connect a game." : "No voice was stolen, replaced or refused.");
                _empty.Show(true);
                _rows.Show(false);
                Count = 0;
                _shown = -1;
                return;
            }

            _empty.Show(false);
            _rows.Show(true);
            Count = Math.Min(MaxRows, data.Log.Count);
            while (_pool.Count < Count) { var row = new Row(); _pool.Add(row); _rows.Add(row); }
            bool changed = _shown != data.LogRevision;
            _shown = data.LogRevision;
            for (int i = 0; i < _pool.Count; i++)
            {
                Row row = _pool[i];
                if (changed) row.Show(i < Count);
                if (i >= Count) { if (changed) continue; break; }
                LiveLogLine line = data.Log[data.Log.Count - 1 - i];
                double age = Math.Max(0.0, now - line.Time);
                row.Age.Set(age < 60.0 ? age.ToString("0", CultureInfo.InvariantCulture) + " s" : (age / 60.0).ToString("0", CultureInfo.InvariantCulture) + " min");
                if (!changed) continue;
                row.Icon.Shape = line.IsRefusal ? Icon.Mute : Icon.Remove;
                row.Icon.EnableInClassList("klang-warm-text", true);
                row.Name.Set(line.Event.IsValid ? _nameOf(line.Event) : "Start refused");
                row.Reason.Set(line.Text);
                row.Reason.tooltip = line.Text;
                row.Count.Set(line.Count > 1 ? "x " + line.Count.ToString("#,0", CultureInfo.InvariantCulture) : "");
            }
        }
    }
}
