#nullable enable
using System;
using System.Collections;
using System.Collections.Generic;
using System.Reflection;
using Klang.Authoring;
using UnityEngine;
using Object = UnityEngine.Object;

namespace Klang.Editor.Baking
{
    /// <summary>
    /// Fills the serialized fields of an object from JSON. A field that is left out keeps its default. A field that does not
    /// exist, has the wrong type or refers to nothing is an error with its path, so a typo never passes silently.
    /// </summary>
    internal sealed class KlangJsonReader
    {
        private readonly KlangReport _report;
        private readonly KlangAssetIndex _index;

        internal KlangJsonReader(KlangReport report, KlangAssetIndex index) { _report = report; _index = index; }

        internal void Fields(KlangJson json, object target, string path, params string[] ignored)
        {
            FieldInfo[] fields = KlangJsonTypes.Fields(target.GetType());
            for (int i = 0; i < json.Items.Count; i++)
            {
                string name = json.Names[i], at = path.Length == 0 ? name : path + "." + name;
                if (Array.IndexOf(ignored, name) >= 0) continue;
                FieldInfo? field = Array.Find(fields, candidate => KlangJsonTypes.Name(candidate) == name);
                if (field == null)
                {
                    _report.Error(KlangIssueCode.JsonSchema, at, "unknown field; known are " + string.Join(", ", Array.ConvertAll(fields, KlangJsonTypes.Name)));
                    continue;
                }

                if (Value(json.Items[i], field.FieldType, at, out object? value, field.GetValue(target))) field.SetValue(target, value);
            }
        }

        /// <param name="current">What the field holds now. The parts of a struct that are left out keep it.</param>
        private bool Value(KlangJson json, Type type, string path, out object? value, object? current = null)
        {
            value = null;
            if (typeof(Object).IsAssignableFrom(type)) return Reference(json, type, path, out value);
            if (type == typeof(string)) return json.Type == KlangJson.Kind.String ? Take(value = json.Text) : Wrong(path, "a string");
            if (type == typeof(bool)) return json.Type == KlangJson.Kind.Bool ? Take(value = json.Text == "true") : Wrong(path, "true or false");
            if (type == typeof(float)) { bool ok = json.TryFloat(out float number); value = number; return ok || Wrong(path, "a number"); }
            if (type == typeof(int) || type == typeof(LayerMask))
            {
                if (!json.TryInteger(out long number) || number < int.MinValue || number > int.MaxValue) return Wrong(path, "a whole number");
                value = type == typeof(int) ? (object)(int)number : (LayerMask)(int)number;
                return true;
            }

            if (type.IsEnum) return EnumValue(json, type, path, out value);
            if (type == typeof(AnimationCurve)) return Curve(json, path, out value);
            if (typeof(IList).IsAssignableFrom(type) && type.IsGenericType) return List(json, type, path, out value);
            if (type.IsAbstract && json.Type == KlangJson.Kind.Null) return true;
            if (json.Type != KlangJson.Kind.Object) return Wrong(path, "an object");

            Type concrete = type;
            if (type.IsAbstract)
            {
                KlangJson? name = json.Find("type");
                Type? resolved = name == null || name.Type != KlangJson.Kind.String ? null : KlangJsonTypes.Resolve(type, name.Text);
                if (resolved == null) return Wrong(path + ".type", "one of " + KlangJsonTypes.Known(type));
                concrete = resolved;
            }

            // A class sets its defaults itself. A struct cannot, so its defaults are those of the object around it.
            value = type.IsValueType && current != null ? current : Activator.CreateInstance(concrete)!;
            if (type.IsAbstract) Fields(json, value, path, "type"); else Fields(json, value, path);
            return true;
        }

        private static bool Take(object _) => true;

        private bool Wrong(string path, string expected)
        {
            _report.Error(KlangIssueCode.JsonSchema, path, "expected " + expected);
            return false;
        }

        private bool EnumValue(KlangJson json, Type type, string path, out object? value)
        {
            value = null;
            if (json.Type == KlangJson.Kind.String && Array.IndexOf(Enum.GetNames(type), json.Text) >= 0) { value = Enum.Parse(type, json.Text); return true; }
            // A number is for values without a name, such as bus 9.
            if (json.TryInteger(out long number) && number >= 0 && number <= (Enum.GetUnderlyingType(type) == typeof(byte) ? 255 : int.MaxValue)) { value = Enum.ToObject(type, number); return true; }
            return Wrong(path, "one of " + string.Join(", ", Enum.GetNames(type)));
        }

        private bool List(KlangJson json, Type type, string path, out object? value)
        {
            var list = (IList)Activator.CreateInstance(type)!;
            value = list;
            if (json.Type != KlangJson.Kind.Array) return Wrong(path, "a list");
            Type item = type.GetGenericArguments()[0];
            for (int i = 0; i < json.Items.Count; i++)
                if (Value(json.Items[i], item, path + "[" + i + "]", out object? entry)) list.Add(entry);
            return true;
        }

        private bool Reference(KlangJson json, Type type, string path, out object? value)
        {
            value = null;
            if (json.Type == KlangJson.Kind.Null) return true;
            bool isKlang = typeof(KlangAssetSO).IsAssignableFrom(type);
            if (json.Type != KlangJson.Kind.String) return Wrong(path, isKlang ? "the key of an asset, or null" : "the path of an asset, or null");
            Object? found = isKlang ? _index.Find(KlangKey.Normalize(json.Text)) : KlangAssetPath.Find(json.Text, type);
            if (found != null && type.IsInstanceOfType(found)) { value = found; return true; }
            string kind = isKlang ? KlangJsonTypes.ShortName(type) + " with the key '" : type.Name + " at '";
            _report.Error(KlangIssueCode.UnresolvedReference, path, "there is no " + kind + json.Text + "'");
            return false;
        }

        private bool Curve(KlangJson json, string path, out object? value)
        {
            var curve = new AnimationCurve();
            value = curve;
            if (json.Type != KlangJson.Kind.Object) return Wrong(path, "a curve object with keys");
            for (int i = 0; i < json.Items.Count; i++)
                if (json.Names[i] != "keys" && json.Names[i] != "preWrapMode" && json.Names[i] != "postWrapMode") Wrong(path + "." + json.Names[i], "keys, preWrapMode or postWrapMode");
            var keys = new List<Keyframe>();
            KlangJson? items = json.Find("keys");
            if (items == null || items.Type != KlangJson.Kind.Array) return Wrong(path + ".keys", "a list");
            var points = new List<(float Time, float Value)>();
            for (int i = 0; i < items.Items.Count; i++)
            {
                string at = path + ".keys[" + i + "]";
                if (items.Items[i].Type != KlangJson.Kind.Object) return Wrong(at, "an object");
                bool hasTime = Number(items.Items[i], "time", at, true, out float time), hasValue = Number(items.Items[i], "value", at, true, out float level);
                if (!hasTime || !hasValue) return false;
                if (i > 0 && time <= points[i - 1].Time) return Wrong(at + ".time", "a time after the previous key");
                points.Add((time, level));
            }

            for (int i = 0; i < points.Count; i++) keys.Add(Key(items.Items[i], points, i, path + ".keys[" + i + "]"));
            curve.keys = keys.ToArray();
            if (json.Find("preWrapMode") is { } pre && EnumValue(pre, typeof(WrapMode), path + ".preWrapMode", out object? before)) curve.preWrapMode = (WrapMode)before!;
            if (json.Find("postWrapMode") is { } post && EnumValue(post, typeof(WrapMode), path + ".postWrapMode", out object? after)) curve.postWrapMode = (WrapMode)after!;
            return true;
        }

        /// <summary>A tangent that is left out points straight at the neighbouring key, so hand-written keys give straight lines.</summary>
        private Keyframe Key(KlangJson json, List<(float Time, float Value)> points, int i, string path)
        {
            foreach (string name in json.Names)
                if (Array.IndexOf(KeyFields, name) < 0) Wrong(path + "." + name, "one of " + string.Join(", ", KeyFields));
            float Slope(int a, int b) => a < 0 || b >= points.Count ? 0f : (points[b].Value - points[a].Value) / (points[b].Time - points[a].Time);
            if (!Number(json, "inTangent", path, false, out float inTangent)) inTangent = Slope(i - 1, i);
            if (!Number(json, "outTangent", path, false, out float outTangent)) outTangent = Slope(i, i + 1);
            Number(json, "inWeight", path, false, out float inWeight);
            Number(json, "outWeight", path, false, out float outWeight);
            var key = new Keyframe(points[i].Time, points[i].Value, inTangent, outTangent, inWeight, outWeight) { weightedMode = WeightedMode.None };
            if (json.Find("weightedMode") is { } weighted && EnumValue(weighted, typeof(WeightedMode), path + ".weightedMode", out object? mode)) key.weightedMode = (WeightedMode)mode!;
            if (json.Find("tangentMode") is { } flags && Value(flags, typeof(int), path + ".tangentMode", out object? bits)) key = KlangKeyframes.WithTangentMode(key, (int)bits!);
            return key;
        }

        private static readonly string[] KeyFields = { "time", "value", "inTangent", "outTangent", "tangentMode", "weightedMode", "inWeight", "outWeight" };

        private bool Number(KlangJson json, string name, string path, bool required, out float value)
        {
            value = 0f;
            KlangJson? item = json.Find(name);
            if (item == null) return required && Wrong(path + "." + name, "a number");
            if (item.TryFloat(out value)) return true;
            bool tangent = name.EndsWith("Tangent", StringComparison.Ordinal) && item.Type == KlangJson.Kind.String;
            if (tangent && item.Text == "Infinity") { value = float.PositiveInfinity; return true; }
            if (tangent && item.Text == "-Infinity") { value = float.NegativeInfinity; return true; }
            return Wrong(path + "." + name, "a number");
        }
    }
}
