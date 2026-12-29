#nullable enable
using System.Collections.Generic;

namespace Klang.Authoring
{
    public enum KlangSeverity : byte { Info = 0, Warning = 1, Error = 2 }

    /// <summary>What is wrong. <c>KlangCli</c> prints the names in JSON, so scripts depend on them: add, never rename.</summary>
    public enum KlangIssueCode : byte
    {
        None = 0,
        MissingKey, InvalidKey, DuplicateKey, HashCollision,
        EmptyGraph, MissingRoot, MissingNode, DuplicateNodeId, GraphCycle, UnreachableNode, SharedNode, EmptyContainer,
        MissingClip, MissingReference, DuplicateEntry, CountMismatch, InvalidName, InvalidCurve, ClipLength,
        OutOfRange, NotFinite, CapacityExceeded,
        JsonSyntax, JsonSchema, UnresolvedReference, FileAccess,
        ManagedAudioCallback, ProjectSetting, WeightHistory,
    }

    /// <summary>One problem: where, what, and how bad.</summary>
    public readonly struct KlangIssue
    {
        public readonly KlangSeverity Severity;
        public readonly KlangIssueCode Code;
        /// <summary>The asset key, or a file path when there is no asset.</summary>
        public readonly string Source;
        /// <summary>The field inside the asset, such as <c>nodes[id 4].weights</c>. May be empty.</summary>
        public readonly string Field;
        public readonly string Message;
        /// <summary>For pinging in the Editor. May be null.</summary>
        public readonly UnityEngine.Object? Context;

        public KlangIssue(KlangSeverity severity, KlangIssueCode code, string source, string field, string message, UnityEngine.Object? context = null)
        {
            Severity = severity; Code = code; Source = source; Field = field; Message = message; Context = context;
        }

        public override string ToString()
            => Severity + " " + Code + ": " + Source + (Field.Length == 0 ? "" : " (" + Field + ")") + ": " + Message;
    }

    /// <summary>Collects issues. Validation reports, it never changes an asset and never throws.</summary>
    public sealed class KlangReport
    {
        private readonly List<KlangIssue> _issues = new List<KlangIssue>();
        private KlangAssetSO? _asset;

        public IReadOnlyList<KlangIssue> Issues => _issues;
        public int ErrorCount { get; private set; }
        public int WarningCount { get; private set; }
        public bool HasErrors => ErrorCount > 0;

        /// <summary>Errors that make an asset unusable. A missing clip is an error too, but only that layer stays silent.</summary>
        internal int BlockingCount { get; private set; }

        /// <summary>Sets the asset that the following calls are about.</summary>
        public void Begin(KlangAssetSO? asset) => _asset = asset;

        public void Error(KlangIssueCode code, string field, string message) => Add(KlangSeverity.Error, code, field, message);
        public void Warn(KlangIssueCode code, string field, string message) => Add(KlangSeverity.Warning, code, field, message);

        public void Add(in KlangIssue issue)
        {
            _issues.Add(issue);
            if (issue.Severity == KlangSeverity.Warning) WarningCount++;
            if (issue.Severity != KlangSeverity.Error) return;
            ErrorCount++;
            if (issue.Code != KlangIssueCode.MissingClip) BlockingCount++;
        }

        /// <summary>Reports a value that is not finite or not in [min, max]. True when the value is fine.</summary>
        public bool Range(string field, float value, float min, float max)
        {
            if (float.IsNaN(value) || float.IsInfinity(value))
            {
                Error(KlangIssueCode.NotFinite, field, "the value is not a finite number");
                return false;
            }

            if (value >= min && value <= max) return true;
            Error(KlangIssueCode.OutOfRange, field, value + " is outside " + min + " to " + max);
            return false;
        }

        public bool Contains(KlangIssueCode code)
        {
            for (int i = 0; i < _issues.Count; i++)
                if (_issues[i].Code == code) return true;
            return false;
        }

        private void Add(KlangSeverity severity, KlangIssueCode code, string field, string message)
        {
            string source = _asset == null ? "" : _asset.Key.Length > 0 ? _asset.Key : _asset.name;
            Add(new KlangIssue(severity, code, source, field, message, _asset));
        }
    }
}
