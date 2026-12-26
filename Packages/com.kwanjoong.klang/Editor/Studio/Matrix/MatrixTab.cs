#nullable enable
using System;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Tab 2: which sound every pair of materials makes. One click plays a cell and selects it for editing.</summary>
    internal sealed class MatrixTab : StudioTab, IDisposable
    {
        public const float MaxSpeed = 8f;

        private readonly AssetPicker<KlangMaterialMatrixSO> _picker;
        private readonly Label _count = Ui.Text("", "klang-dim"), _message = Ui.Text("", "klang-dim", "klang-ellipsis");
        private readonly MatrixGrid _grid = new MatrixGrid();
        private readonly StudioButton[] _modifiers;
        private readonly ValueBar _speed, _mass, _wetness;
        private readonly CellInspector _inspector;
        private KlangHandle _scrape;
        private float _slide, _force;
        private double _renderAt = -1;

        public MatrixTab(StudioSession session, StudioState state) : base(session, state)
        {
            _picker = new AssetPicker<KlangMaterialMatrixSO>("Matrix", Open, static () => StudioAssets.Create<KlangMaterialMatrixSO>("Material Matrix"));
            _picker.With(Ui.Spacer(), _message, _count);

            // The buttons come from the frozen enum, so a modifier added there appears here.
            var names = (KlangSurfaceModifier[])Enum.GetValues(typeof(KlangSurfaceModifier));
            _modifiers = new StudioButton[names.Length];
            VisualElement surface = Ui.Row(Ui.Text("Surface", "klang-picker__label"));
            for (int i = 0; i < names.Length; i++)
            {
                KlangSurfaceModifier modifier = names[i];
                _modifiers[i] = new StudioButton(null, modifier.ToString(), "What lies on the target: " + modifier, () => SetModifier(modifier)) { name = "modifier-" + modifier };
                surface.Add(_modifiers[i]);
            }
            VisualElement legend = Ui.Row(Ui.Text("dull", "klang-caption"), new ToneLegend(), Ui.Text("bright", "klang-caption"), Ui.Text("     ● authored", "klang-caption"));
            legend.style.flexShrink = 0;
            surface.With(Ui.Spacer(), legend);
            surface.style.height = 30;
            surface.style.flexShrink = 0;
            Label help = Ui.Text("Click plays a cell. Drag compares cells. Arrows move, Enter edits, M mirrors, hold S and move the pointer to scrape.", "klang-caption", "klang-ellipsis", "klang-matrix__help");

            _speed = new ValueBar("Velocity", 0f, MaxSpeed, 3.2f, Units.Speed) { name = "speed", tooltip = "Contact speed. 6 m/s is a full-strength hit" };
            _speed.SetWithoutNotify(state.strikeSpeed);
            _speed.Changed += v => { state.strikeSpeed = v; RenderSoon(); };
            _mass = new ValueBar("Mass", 0.02f, 100f, 1f, Units.Mass, logarithmic: true) { name = "mass", AutoText = "auto", IsAuto = true, tooltip = "Mass that rings. 'auto' is the reference mass of the target" };
            _wetness = new ValueBar("Wetness", 0f, 1f, 0f, Units.Plain) { name = "wetness", tooltip = "From 0.2 up the engine always uses the Wet surface" };
            foreach (ValueBar bar in new[] { _mass, _wetness }) bar.Changed += _ => RenderSoon();
            _mass.Cleared += RenderSoon;
            var fromClick = new Toggle("Speed from click position") { value = state.speedFromPosition, tooltip = "Left edge of a cell is soft, right edge is hard" };
            fromClick.RegisterValueChangedCallback(e => state.speedFromPosition = e.newValue);

            _inspector = new CellInspector(new VisualElement().With(_speed, _mass, _wetness, fromClick), () => Audition(), Author, ResetCell, MirrorCell,
                () => Command("Copy", true), () => Command("Paste", true), Edited);
            VisualElement left = new VisualElement().Class("klang-matrix__left").With(surface, _grid, help);
            this.With(_picker, new VisualElement().Class("klang-matrix").With(left, _inspector));

            _grid.Struck += OnStruck;
            _grid.Moved += (s, t) => SelectCell(s, t);
            _grid.Edit += Author;
            _grid.Mirror += MirrorCell;
            _grid.ScrapeStarted += BeginScrape;
            _grid.Scraped += (speed, force) => { _slide = Mathf.Max(_slide, speed); _force = Mathf.Clamp(_force + force, 1f, 80f); };
            _grid.ScrapeEnded += EndScrape;
            Refresh();
        }

        public KlangMaterialMatrixSO? Matrix => State.matrix;
        public MatrixKey Key => new MatrixKey((KlangMaterialKind)State.striker, (KlangMaterialKind)State.target, (KlangSurfaceModifier)State.modifier);
        public MatrixGrid Grid => _grid;
        public CellInspector Inspector => _inspector;
        public ValueBar Speed => _speed;

        public void Open(KlangMaterialMatrixSO? matrix) { State.matrix = matrix; Refresh(); }
        public void Dispose() => _inspector.Release();
        public override void Hidden() => EndScrape();

        public override void Refresh()
        {
            _picker.SetWithoutNotify(Matrix);
            Session.Preview.Matrix = Matrix;
            for (int i = 0; i < _modifiers.Length; i++) _modifiers[i].IsOn = i == State.modifier;
            Paint();
            _grid.Select(State.striker, State.target);
            _inspector.Show(Matrix, Key);
            RenderSoon();
        }

        public void SetModifier(KlangSurfaceModifier modifier) { State.modifier = (int)modifier; Refresh(); Audition(); }

        public void SelectCell(int striker, int target)
        {
            State.striker = striker; State.target = target;
            _grid.Select(striker, target);
            _inspector.Show(Matrix, Key);
            RenderSoon();
        }

        private void Paint()
        {
            for (int s = 0; s < PreviewMaterial.Count; s++)
                for (int t = 0; t < PreviewMaterial.Count; t++)
                {
                    var key = new MatrixKey((KlangMaterialKind)s, (KlangMaterialKind)t, (KlangSurfaceModifier)State.modifier);
                    float hz = MatrixTone.CentroidHz(Matrix, key);
                    bool authored = MatrixEdit.IndexOf(Matrix, key) >= 0;
                    _grid.Paint(s, t, MatrixTone.Normalize(hz), authored, key.Title + "\ncentre about " + Units.Hertz(hz) + (authored ? "\nauthored" : ""));
                }
            _count.text = Matrix == null ? "No matrix: every pair plays its built-in default" : MatrixEdit.CountDry(Matrix) + " of 256 dry pairs authored";
        }

        // ---- strike and scrape ----

        private float MassKg => _mass.IsAuto ? PreviewMaterial.Of(Key.Target).ReferenceMassKg : _mass.Value;
        private KlangImpact Impact(float speed) => new KlangImpact(Key.Striker, Key.Target, Vector3.zero, speed, MassKg, Key.Modifier, _wetness.Value);

        private void OnStruck(int striker, int target, float x)
        {
            SelectCell(striker, target);
            Strike(State.speedFromPosition ? Mathf.Lerp(0.3f, MaxSpeed, x) : _speed.Value);
        }

        /// <summary>This tab is not about the connected game: it goes on with the preview.</summary>
        public override bool CanAudition => true;

        public override bool Audition() => Strike(_speed.Value);

        private bool Strike(float speed)
        {
            KlangResult<KlangHandle> result = Session.Strike(Matrix, Impact(speed));
            _message.text = result.IsOk ? "" : result.Error == KlangError.InvalidArgument ? "Too slow: below the minimum speed of this cell" : result.Error.ToString();
            return result.IsOk;
        }

        private void BeginScrape(int striker, int target)
        {
            SelectCell(striker, target);
            _slide = 0f; _force = 10f;
            _scrape = Session.BeginScrape(Matrix, Impact(0f)).ValueOr(default);
        }

        private void EndScrape()
        {
            if (_scrape.IsAssigned) Session.Stop(_scrape, 0.08f);
            _scrape = default;
        }

        // ---- edits ----

        private void Author()
        {
            if (Matrix == null) { _message.text = "Create a matrix first: New, top left"; return; }
            MatrixEdit.Author(Matrix, Key);
            Refresh();
        }

        private void ResetCell() { if (Matrix != null) { MatrixEdit.Remove(Matrix, Key); Refresh(); } }

        private void MirrorCell()
        {
            _message.text = MatrixEdit.Mirror(Matrix, Key) ? "Copied to " + Key.Mirrored.Title : "Author this cell first, then mirror it";
            Refresh();
        }

        public override bool Command(string name, bool execute)
        {
            if (name == "Copy") return !execute || MatrixEdit.Copy(Matrix, Key) && Done("Copied " + Key.Title);
            if (name == "Paste") return MatrixEdit.HasCopy && Matrix != null && (!execute || MatrixEdit.Paste(Matrix, Key) && Done("Pasted into " + Key.Title));
            return false;

            bool Done(string message) { Refresh(); _message.text = message; return true; }
        }

        private void Edited()
        {
            Paint();
            RenderSoon();
        }

        private void RenderSoon() => _renderAt = Session.Now + 0.12;

        public override void Tick(double now)
        {
            if (_scrape.IsAssigned)
            {
                Session.Foley?.UpdateScrape(_scrape, Vector3.zero, _slide, _force);
                _slide *= 0.82f; // The pointer sends nothing while it rests.
            }
            if (_renderAt < 0 || now < _renderAt) return;
            _renderAt = -1;
            KlangImpact impact = Impact(_speed.Value);
            KlangMaterialMatrixSO? matrix = Matrix;
            _inspector.ShowRender(new PreviewRender(engine => { engine.Matrix = matrix; engine.Strike(impact); }));
        }
    }
}
