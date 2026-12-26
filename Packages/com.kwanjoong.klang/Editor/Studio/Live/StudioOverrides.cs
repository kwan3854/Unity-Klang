#nullable enable
using System;
using System.Collections.Generic;
using System.Globalization;
using Klang.Authoring;
using Klang.LiveLink;
using Klang.Native;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>One value that the connected game has and the asset does not.</summary>
    internal sealed class StudioOverride
    {
        public string Path = "", Label = "", Old = "", New = "";
        /// <summary>False for a snapshot weight or a parameter: there is no asset that could hold it.</summary>
        public bool CanWrite;
    }

    /// <summary>
    /// Mixing for a connected game. All edits go into a copy of the mixer asset that is never saved. What differs from the
    /// asset is the list of overrides; what differs from the last state sent goes to the game. Only <see cref="Write"/>
    /// touches the asset, through SerializedObject, so Undo brings it back.
    /// </summary>
    internal sealed class StudioOverrides : IDisposable
    {
        private static readonly string[] Roots = { "buses", "ducking", "hdr", "polyphonyGroups" };

        private readonly StudioState _state;
        private readonly List<StudioOverride> _entries = new List<StudioOverride>();
        private readonly SortedDictionary<string, float> _parameters = new SortedDictionary<string, float>(StringComparer.Ordinal);
        private readonly Dictionary<KlangSnapshotSO, float> _weights = new Dictionary<KlangSnapshotSO, float>();
        private KlangMixerData? _sent;
        private KlangHdrSettings _sentHdr;
        private float _sentTrim;

        public StudioOverrides(StudioState state) => _state = state;

        /// <summary>Raised after the list has changed.</summary>
        public event Action? Changed;
        /// <summary>Raised after values of the copy went back: what shows them has to read them again.</summary>
        public event Action? Restored;

        public KlangMixerSO? Original => _state.liveOriginal;
        /// <summary>The copy that the mixer tab edits while a game is connected.</summary>
        public KlangMixerSO? Edited => _state.liveMixer;
        public IReadOnlyList<StudioOverride> Entries => _entries;
        /// <summary>Why the last edit was not sent, or an empty text.</summary>
        public string Problem { get; private set; } = "";
        public int WritableCount { get; private set; }

        /// <summary>
        /// The copy of a mixer. The same mixer goes on with its changes. Another one starts a new copy, but not while the old
        /// copy has changes that nobody has written or taken back.
        /// </summary>
        public KlangMixerSO? Open(KlangMixerSO? mixer)
        {
            if (_state.liveMixer != null && _state.liveOriginal != null && (_state.liveOriginal == mixer || WritableCount > 0)) return _state.liveMixer;
            Drop();
            if (mixer == null) return null;
            _state.liveOriginal = mixer;
            _state.liveMixer = Copy(mixer);
            _sent = null;
            Refresh();
            return _state.liveMixer;
        }

        private static KlangMixerSO Copy(KlangMixerSO mixer)
        {
            KlangMixerSO copy = UnityEngine.Object.Instantiate(mixer);
            copy.name = mixer.name;
            copy.hideFlags = HideFlags.DontSave; // it survives a script reload, and never reaches a file
            return copy;
        }

        private void Drop()
        {
            if (_state.liveMixer != null) { Undo.ClearUndo(_state.liveMixer); UnityEngine.Object.DestroyImmediate(_state.liveMixer); }
            _state.liveMixer = null;
            _state.liveOriginal = null;
            _sent = null;
        }

        // ---- the list ----

        public void SetParameter(string name, float value) { _parameters[name] = value; Refresh(); }
        public void SetWeight(KlangSnapshotSO snapshot, float weight) { if (weight > 0f) _weights[snapshot] = weight; else _weights.Remove(snapshot); Refresh(); }

        /// <summary>Compares the copy with the asset again.</summary>
        public void Refresh()
        {
            _entries.Clear();
            if (Edited != null && Original != null)
            {
                using SerializedObject old = new SerializedObject(Original), now = new SerializedObject(Edited);
                foreach (string root in Roots)
                {
                    SerializedProperty property = now.FindProperty(root), end = property.GetEndProperty();
                    for (bool more = true; more && !SerializedProperty.EqualContents(property, end); more = property.Next(!IsLeaf(property)))
                    {
                        if (!IsLeaf(property)) continue;
                        SerializedProperty? before = old.FindProperty(property.propertyPath);
                        if (before == null || SerializedProperty.DataEquals(before, property)) continue; // a new element comes with the size of its list
                        _entries.Add(new StudioOverride { Path = property.propertyPath, Label = Describe(Edited, property), Old = Format(before), New = Format(property), CanWrite = true });
                    }
                }
            }

            WritableCount = _entries.Count;
            foreach (KeyValuePair<KlangSnapshotSO, float> item in _weights) if (item.Key != null) _entries.Add(new StudioOverride { Label = "Snapshot " + ShortName(item.Key), Old = "of the game", New = Units.Percent(item.Value) });
            foreach (KeyValuePair<string, float> item in _parameters) _entries.Add(new StudioOverride { Label = "Parameter " + item.Key, Old = "of the game", New = Units.Plain(item.Value) });
            Changed?.Invoke();
        }

        /// <summary>As the panel of the snapshots names them.</summary>
        private static string ShortName(KlangSnapshotSO snapshot) { string title = StudioAssets.Title(snapshot); return title.Substring(title.LastIndexOf('/') + 1); }

        /// <summary>Whether anything below this path of the mixer is changed.</summary>
        public bool Touches(string path)
        {
            foreach (StudioOverride item in _entries) if (item.CanWrite && item.Path.StartsWith(path, StringComparison.Ordinal)) return true;
            return false;
        }

        private static bool IsLeaf(SerializedProperty p) => p.propertyType switch
        {
            SerializedPropertyType.Generic => false, SerializedPropertyType.ManagedReference => false, _ => true,
        };

        // ---- write and revert ----

        /// <summary>The click that changes the asset: one entry, or all of them without one. One step for Undo.</summary>
        public int Write(StudioOverride? only = null)
        {
            if (Edited == null || Original == null) return 0;
            int written = Copy(Edited, Original, only, "Write Live Changes");
            Refresh();
            return written;
        }

        /// <summary>Takes back one entry. The next <see cref="Sync"/> tells the game.</summary>
        public void Revert(StudioOverride entry)
        {
            if (Edited != null && Original != null) Copy(Original, Edited, entry, "Revert Live Change");
            Refresh();
            Restored?.Invoke();
        }

        /// <summary>Forgets every change. The caller tells the game with RevertAll.</summary>
        public void Clear()
        {
            _parameters.Clear();
            _weights.Clear();
            if (Edited != null && Original != null) Copy(Original, Edited, null, "Revert Live Changes");
            _sent = null;
            Refresh();
            Restored?.Invoke();
        }

        private int Copy(KlangMixerSO from, KlangMixerSO to, StudioOverride? only, string undoName)
        {
            int count = 0;
            using SerializedObject source = new SerializedObject(from), target = new SerializedObject(to);
            foreach (StudioOverride entry in _entries)
            {
                if (!entry.CanWrite || only != null && entry != only) continue;
                SerializedProperty? a = source.FindProperty(entry.Path), b = target.FindProperty(entry.Path);
                if (a == null || b == null) continue;
                CopyLeaf(a, b);
                if (a.propertyType == SerializedPropertyType.ArraySize) CopyElements(source, target, entry.Path);
                count++;
            }

            if (count == 0) return 0;
            Undo.SetCurrentGroupName(undoName);
            target.ApplyModifiedProperties();
            Undo.IncrementCurrentGroup();
            return count;
        }

        /// <summary>A list that has grown: its new elements have no entries of their own.</summary>
        private static void CopyElements(SerializedObject source, SerializedObject target, string sizePath)
        {
            SerializedProperty list = source.FindProperty(sizePath.Substring(0, sizePath.Length - ".Array.size".Length)), end = list.GetEndProperty();
            for (bool more = list.Next(true); more && !SerializedProperty.EqualContents(list, end); more = list.Next(!IsLeaf(list)))
                if (IsLeaf(list) && target.FindProperty(list.propertyPath) is { } to) CopyLeaf(list, to);
        }

        private static void CopyLeaf(SerializedProperty from, SerializedProperty to)
        {
            switch (from.propertyType)
            {
                case SerializedPropertyType.Float: to.floatValue = from.floatValue; break;
                case SerializedPropertyType.Boolean: to.boolValue = from.boolValue; break;
                case SerializedPropertyType.String: to.stringValue = from.stringValue; break;
                case SerializedPropertyType.ObjectReference: to.objectReferenceValue = from.objectReferenceValue; break;
                default: to.intValue = from.intValue; break; // integers, enums and list sizes
            }
        }

        // ---- texts ----

        private static string Describe(KlangMixerSO mixer, SerializedProperty p)
        {
            string path = p.propertyPath, field = ObjectNames.NicifyVariableName(p.name);
            foreach (string unit in new[] { " Db", " Ms", " Hz", " Seconds" }) if (field.EndsWith(unit, StringComparison.Ordinal)) field = field.Substring(0, field.Length - unit.Length);
            if (p.propertyType == SerializedPropertyType.ArraySize) field = "Number of entries";
            int first = Index(path, 0);
            if (path.StartsWith("hdr", StringComparison.Ordinal)) return "HDR, " + field.ToLowerInvariant();
            if (path.StartsWith("ducking", StringComparison.Ordinal))
                return first < 0 || first >= mixer.ducking.Count ? "Ducking" : "Duck " + MixerGraph.DisplayName(mixer.ducking[first].trigger) + " → " + MixerGraph.DisplayName(mixer.ducking[first].target) + ", " + field.ToLowerInvariant();
            if (path.StartsWith("polyphonyGroups", StringComparison.Ordinal)) return "Group " + (first >= 0 && first < mixer.polyphonyGroups.Count ? mixer.polyphonyGroups[first].name : "") + ", " + field.ToLowerInvariant();
            if (first < 0 || first >= mixer.buses.Count) return field;
            KlangMixerSO.Bus bus = mixer.buses[first];
            string label = MixerGraph.DisplayName(bus);
            int slot = path.IndexOf(".rack.", StringComparison.Ordinal), band = path.IndexOf(".bands.", StringComparison.Ordinal);
            if (slot > 0 && Index(path, slot) is int s && s >= 0 && s < bus.rack.Count) label += ", " + DspKinds.Name(bus.rack[s]);
            if (band > 0 && Index(path, band) is int b && b >= 0) label += " band " + (b + 1);
            return label + ", " + field.ToLowerInvariant();
        }

        /// <summary>The first [n] after a place in the path, or -1.</summary>
        private static int Index(string path, int from)
        {
            int open = path.IndexOf('[', from), close = open >= 0 ? path.IndexOf(']', open) : -1;
            return close > 0 && int.TryParse(path.Substring(open + 1, close - open - 1), NumberStyles.None, CultureInfo.InvariantCulture, out int index) ? index : -1;
        }

        private static string Format(SerializedProperty p)
        {
            if (p.propertyType == SerializedPropertyType.Boolean) return p.boolValue ? "on" : "off";
            if (p.propertyType == SerializedPropertyType.String) return p.stringValue;
            if (p.propertyType == SerializedPropertyType.Enum) return p.enumValueIndex >= 0 && p.enumValueIndex < p.enumDisplayNames.Length ? p.enumDisplayNames[p.enumValueIndex] : p.intValue.ToString(CultureInfo.InvariantCulture);
            if (p.propertyType != SerializedPropertyType.Float) return p.intValue.ToString(CultureInfo.InvariantCulture);
            float v = p.floatValue;
            if (p.name.EndsWith("Db", StringComparison.Ordinal)) return Units.Decibels(v);
            if (p.name.EndsWith("Ms", StringComparison.Ordinal)) return Units.Milliseconds(v);
            if (p.name.EndsWith("Hz", StringComparison.Ordinal)) return Units.Hertz(v);
            return p.name.EndsWith("Seconds", StringComparison.Ordinal) ? Units.Seconds(v) : Units.Plain(v);
        }

        // ---- to the game ----

        /// <summary>
        /// Sends what differs from the last state sent. A game that has just been connected has its own values, so it gets the
        /// difference to the asset: what was changed here, and nothing else.
        /// </summary>
        public unsafe void Sync(RemoteEngine remote, float masterTrimDb, bool isNew = false)
        {
            if (Edited == null || Original == null) return;
            if (isNew || _sent == null)
            {
                remote.RevertAll(); // of an earlier Studio that did not say goodbye
                _sent = Compile(Original, out _);
                _sentHdr = Original.hdr;
                _sentTrim = 0f;
                foreach (KeyValuePair<KlangSnapshotSO, float> item in _weights) if (item.Key != null) remote.SetSnapshot(item.Key.Id, item.Value, 0.05f);
                foreach (KeyValuePair<string, float> item in _parameters) remote.SetGlobalRtpc(KlangRtpcId.From(item.Key), item.Value);
            }

            KlangMixerData? now = Compile(Edited, out string problem);
            Problem = problem;
            KlangMixerData? sent = _sent;
            if (now == null || sent == null) return;
            for (uint bus = 0; bus < KlangAbi.KLANG_MAX_BUSES; bus++)
            {
                if ((now.Known & sent.Known & (1u << (int)bus)) == 0) continue;
                float trim = bus == 0 ? masterTrimDb : 0f, before = bus == 0 ? _sentTrim : 0f;
                if (now.GainDb[bus] + trim != sent.GainDb[bus] + before || now.ReturnGain[bus] != sent.ReturnGain[bus])
                    remote.Set(KlangAbi.Param(KlangAbi.KLANG_TARGET_BUS, bus, 0, KlangAbi.KLANG_BUS_P_GAIN), Mathf.Min(4f, KlangMath.DbToGain(now.GainDb[bus] + trim) * now.ReturnGain[bus]));
                if (now.ReverbSend[bus] != sent.ReverbSend[bus])
                    remote.Set(KlangAbi.Param(KlangAbi.KLANG_TARGET_SEND, bus, KlangAbi.KLANG_BUS_REVERB_SEND, 0), Mathf.Min(4f, now.ReverbSend[bus]));
            }

            for (int i = 0; i < now.Racks.Count && i < sent.Racks.Count; i++) SendSlot(remote, now.Racks[i], sent.Racks[i]);
            if (!Edited.hdr.Equals(_sentHdr)) remote.SetHdr(Hdr(Edited.hdr));
            _sent = now;
            _sentHdr = Edited.hdr;
            _sentTrim = masterTrimDb;
        }

        private static unsafe void SendSlot(RemoteEngine remote, in KlangDspSlot now, in KlangDspSlot sent)
        {
            if (now.Bus != sent.Bus || now.Slot != sent.Slot) return; // the structure cannot be changed over the link
            NativeDspParams a = now.Values, b = sent.Values;
            // On and off, the shape of a band, another key: the effect goes as a whole.
            if (a.kind != b.kind || a.flags != b.flags || a.mode != b.mode || a.key_bus != b.key_bus) { remote.SetDsp(now.Bus, now.Slot, a); return; }
            for (uint i = 0; i < 16; i++) if (a.p[i] != b.p[i]) remote.Set(KlangAbi.Param(KlangAbi.KLANG_TARGET_DSP, now.Bus, now.Slot, i), a.p[i]);
            if (a.wet != b.wet) remote.Set(KlangAbi.Param(KlangAbi.KLANG_TARGET_DSP, now.Bus, now.Slot, KlangAbi.KLANG_DSP_P_WET), a.wet);
        }

        private static KlangMixerData? Compile(KlangMixerSO mixer, out string problem)
        {
            problem = "";
            mixer.Invalidate(); // an edit through SerializedObject leaves the cached lookups behind
            var report = new KlangReport();
            KlangCompiledBank tables = KlangBankCompiler.Compile(mixer, report);
            if (report.BlockingCount == 0) return new KlangMixerData(tables, new List<KlangSnapshotRow>(), KlangSilentBackend.Instance);
            problem = "This edit is not valid, so the game did not get it";
            foreach (KlangIssue issue in report.Issues) { problem += ": " + issue.Message; break; }
            return null;
        }

        internal static unsafe NativeHdrConfig Hdr(in KlangHdrSettings s)
        {
            NativeHdrConfig config;
            KlangSilentBackend.Instance.HdrDefault(&config);
            config.flags = s.Enabled ? KlangAbi.KLANG_HDR_FLAG_ENABLE : 0u;
            config.window_top_db = s.WindowTopDb; config.window_size_db = s.WindowSizeDb; config.max_top_db = s.MaxTopDb; config.strength = s.Strength;
            config.attack_ms = s.AttackMs; config.hold_ms = s.HoldMs; config.release_db_per_s = s.ReleaseDbPerSecond; config.knee_db = s.KneeDb;
            return config;
        }

        public void Dispose() { }
    }
}
