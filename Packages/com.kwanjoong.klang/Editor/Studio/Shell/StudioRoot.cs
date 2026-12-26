#nullable enable
using System;
using System.Collections.Generic;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// Everything inside the window: bars, tabs and keyboard. It does not need an EditorWindow, so tests and captures host
    /// it in any panel.
    /// </summary>
    internal sealed class StudioRoot : VisualElement, IDisposable
    {
        public const int CompactWidth = 1180, NarrowWidth = 860;

        private static readonly (string Title, Icon Icon, Func<StudioSession, StudioState, StudioTab> Create)[] Pages =
        {
            ("Events", Icon.Event, static (s, state) => new EventsTab(s, state)),
            ("Materials", Icon.Matrix, static (s, state) => new MatrixTab(s, state)),
            ("Mixer", Icon.Mixer, static (s, state) => new MixerTab(s, state)),
            ("Music", Icon.Music, static (s, state) => new MusicTab(s, state)),
            ("Profiler", Icon.Profiler, static (s, state) => new ProfilerTab(s, state)),
        };

        private readonly StudioTab?[] _tabs = new StudioTab?[Pages.Length];
        private readonly VisualElement _content = new VisualElement().Class("klang-content");
        private readonly StudioTopBar _topBar;
        private readonly StudioStatusBar _statusBar;
        private readonly StudioLiveBar _liveBar;
        private readonly StudioDevicePanel _devices;
        private readonly StudioState _state;
        private double _nextStatus;

        public StudioRoot(StudioSession session, StudioState state, bool dark)
        {
            Session = session;
            _state = state;
            name = "klang-studio";
            StudioTheme.Apply(this, dark);
            var titles = new (string, Icon)[Pages.Length];
            for (int i = 0; i < Pages.Length; i++) titles[i] = (Pages[i].Title, Pages[i].Icon);
            _topBar = new StudioTopBar(session, titles, SelectTab, ToggleAudition, () => _devices!.Toggle(!_devices.IsOpen));
            _statusBar = new StudioStatusBar();
            _liveBar = new StudioLiveBar(session);
            _devices = new StudioDevicePanel(session);
            this.With(_topBar, _liveBar, _content, _statusBar, _devices);
            session.SetMixer(state.mixer);

            RegisterCallback<KeyDownEvent>(OnKey, TrickleDown.TrickleDown);
            RegisterCallback<ValidateCommandEvent>(e => { if (Current.Command(e.commandName, false)) e.StopPropagation(); });
            RegisterCallback<ExecuteCommandEvent>(e => { if (Current.Command(e.commandName, true)) e.StopPropagation(); });
            RegisterCallback<GeometryChangedEvent>(e => SetWidth(e.newRect.width));
            RegisterCallback<PointerDownEvent>(OnPointer, TrickleDown.TrickleDown);
            Undo.undoRedoPerformed += RefreshAll;
            session.BackendChanged += OnBackend;
            session.Link.Overrides.Restored += RefreshAll;
            SelectTab(Mathf.Clamp(state.tab, 0, Pages.Length - 1));
        }

        public StudioSession Session { get; }
        public int TabIndex { get; private set; } = -1;
        public static int TabCount => Pages.Length;
        public StudioTab Current => _tabs[TabIndex]!;
        public StudioLiveBar LiveBar => _liveBar;
        public StudioDevicePanel Devices => _devices;

        public void SetFindings(IReadOnlyList<StudioFinding> findings) => _statusBar.SetFindings(findings);

        public void SelectTab(int index)
        {
            if (index < 0 || index >= Pages.Length || index == TabIndex) return;
            if (TabIndex >= 0) { Current.Hidden(); Current.RemoveFromHierarchy(); }
            StudioTab? tab = _tabs[index];
            bool isNew = tab == null;
            _tabs[index] = tab ??= Pages[index].Create(Session, _state);
            TabIndex = index;
            _content.Add(tab);
            if (!isNew) tab.Refresh();
            tab.Shown();
            _topBar.ShowTab(index);
            _state.tab = index;
        }

        /// <summary>Assets changed outside this window, or by Undo.</summary>
        public void RefreshAll()
        {
            Session.SetMixer(_state.mixer);
            Session.CompareLive();
            Current.Refresh();
        }

        private void OnBackend()
        {
            if (Session.IsRemote) _devices.Toggle(false);
            Current.Refresh();
        }

        /// <summary>A click anywhere else closes the device list.</summary>
        private void OnPointer(PointerDownEvent e)
        {
            if (_devices.IsOpen && e.target is VisualElement hit && !_devices.Contains(hit) && hit != _devices && hit.GetFirstAncestorOfType<StudioButton>()?.name != "device" && hit.name != "device") _devices.Toggle(false);
        }

        public void ToggleAudition()
        {
            if (Session.IsAuditioning) Session.StopAll(); else if (Current.CanAudition) Current.Audition();
        }

        public void SetWidth(float width)
        {
            if (float.IsNaN(width) || width <= 0f) return;
            EnableInClassList("klang-compact", width < CompactWidth);
            EnableInClassList("klang-narrow", width < NarrowWidth);
        }

        public void Tick(double now)
        {
            KlangEngineStats stats = default;
            bool hasStats = Session.Telemetry != null && Session.Telemetry.TryReadStats(out stats);
            Current.Tick(now);
            // The mixer tab reads the meters itself and shares the master frame; reading twice would split the peaks.
            _topBar.Show(stats, MasterMeter(), now, Current.CanAudition);
            _liveBar.Tick(now);
            if (now < _nextStatus) return;
            _nextStatus = now + 0.2;
            _statusBar.Show(stats, hasStats, Session.UsesPreview, Session.IsRemote ? "Live from " + Session.Link.DeviceName : "");
        }

        private KlangBusMeter MasterMeter()
        {
            if (Current is MixerTab mixer) return mixer.Master;
            return Session.Mixer != null && Session.Mixer.TryReadMeter(KlangBusKind.Master, out KlangBusMeter meter) ? meter : default;
        }

        private void OnKey(KeyDownEvent e)
        {
            bool typing = StudioShortcuts.IsTyping(e.target);
            StudioKey key = StudioShortcuts.Map(e.keyCode, e.actionKey, e.shiftKey || e.altKey, typing);
            if (!Handle(key)) return;
            // Space would also press the focused button.
            e.StopImmediatePropagation();
            focusController?.IgnoreEvent(e);
        }

        public bool Handle(StudioKey key)
        {
            switch (key)
            {
                case StudioKey.None: return false;
                case StudioKey.Audition: ToggleAudition(); return true;
                case StudioKey.Loop: _topBar.ToggleLoop(); return true;
                case StudioKey.Search: Current.FocusSearch(); return true;
                case StudioKey.Cancel:
                    if (_devices.IsOpen) { _devices.Toggle(false); return true; }
                    return Current.Cancel();
                default: SelectTab(key - StudioKey.Tab1); return true;
            }
        }

        public void Dispose()
        {
            Undo.undoRedoPerformed -= RefreshAll;
            Session.BackendChanged -= OnBackend;
            Session.Link.Overrides.Restored -= RefreshAll;
            _liveBar.Release();
            _devices.Release();
            if (TabIndex >= 0) Current.Hidden();
            foreach (StudioTab? tab in _tabs) (tab as IDisposable)?.Dispose();
        }
    }
}
