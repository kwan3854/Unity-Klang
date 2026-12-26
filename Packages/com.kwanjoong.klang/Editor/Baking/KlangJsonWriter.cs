#nullable enable
using System;
using System.Collections;
using System.Reflection;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;
using Object = UnityEngine.Object;

namespace Klang.Editor.Baking
{
    /// <summary>Turns the serialized fields of an asset into JSON. What cannot be written exactly is an error, never a guess.</summary>
    internal sealed class KlangJsonWriter
    {
        private readonly KlangReport _report;

        internal KlangJsonWriter(KlangReport report) => _report = report;

        internal void Fields(KlangJson into, object source, string path)
        {
            foreach (FieldInfo field in KlangJsonTypes.Fields(source.GetType()))
            {
                string name = KlangJsonTypes.Name(field);
                into.Add(name, Value(field.GetValue(source), field.FieldType, path.Length == 0 ? name : path + "." + name));
            }
        }

        private KlangJson Value(object? value, Type type, string path)
        {
            if (typeof(Object).IsAssignableFrom(type)) return Reference((Object?)value, path);
            if (value == null)
            {
                if (type == typeof(string)) return KlangJson.Of("");
                return KlangJson.Null();
            }

            switch (value)
            {
                case string text: return KlangJson.Of(text);
                case bool flag: return KlangJson.Of(flag);
                case float number: return Float(number, path);
                case Enum _:
                    long bits = Convert.ToInt64(value);
                    return Enum.IsDefined(type, value) ? KlangJson.Of(value.ToString()!) : KlangJson.Of(bits);
                case AnimationCurve curve: return Curve(curve, path);
                case LayerMask mask: return KlangJson.Of(mask.value);
                case int number: return KlangJson.Of(number);
                case IList list:
                    Type item = type.IsArray ? type.GetElementType()! : type.GetGenericArguments()[0];
                    KlangJson array = KlangJson.Array();
                    for (int i = 0; i < list.Count; i++) array.Items.Add(Value(list[i], item, path + "[" + i + "]"));
                    return array;
            }

            if (value.GetType().IsPrimitive)
            {
                _report.Error(KlangIssueCode.JsonSchema, path, "fields of type " + type.Name + " are not supported");
                return KlangJson.Null();
            }

            KlangJson result = KlangJson.Object();
            if (type.IsAbstract) result.Add("type", KlangJsonTypes.ShortName(value.GetType()));
            Fields(result, value, path);
            return result;
        }

        private KlangJson Float(float value, string path)
        {
            if (!float.IsNaN(value) && !float.IsInfinity(value)) return KlangJson.Of(value);
            _report.Error(KlangIssueCode.NotFinite, path, "the value is not a finite number");
            return KlangJson.Null();
        }

        /// <summary>Klang assets by key, everything else by asset path; <c>path#name</c> is an object inside a file.</summary>
        private KlangJson Reference(Object? value, string path)
        {
            if (value == null)
            {
                // A deleted asset still has an id. Writing null for it would hide the loss.
                if (value is null || IsNone(value)) return KlangJson.Null();
                _report.Error(value is AudioClip ? KlangIssueCode.MissingClip : KlangIssueCode.UnresolvedReference, path, "refers to an asset that no longer exists");
                return KlangJson.Null();
            }

            if (value is KlangAssetSO asset)
            {
                if (asset.Key.Length > 0) return KlangJson.Of(asset.Key);
                _report.Error(KlangIssueCode.UnresolvedReference, path, "'" + asset.name + "' has no key, so nothing can refer to it");
                return KlangJson.Null();
            }

            string? address = KlangAssetPath.Of(value);
            if (address != null) return KlangJson.Of(address);
            _report.Error(KlangIssueCode.UnresolvedReference, path, "'" + value.name + "' is not saved in the project");
            return KlangJson.Null();
        }

        /// <summary>Unity fills an empty field with an object that has no id.</summary>
        private static bool IsNone(Object value)
#if UNITY_6000_3_OR_NEWER
            => value.GetEntityId() == EntityId.None;
#else
            => value.GetInstanceID() == 0;
#endif

        private KlangJson Curve(AnimationCurve curve, string path)
        {
            KlangJson keys = KlangJson.Array();
            for (int i = 0; i < curve.length; i++)
            {
                Keyframe key = curve[i];
                string at = path + ".keys[" + i + "]";
                KlangJson item = KlangJson.Object().Add("time", Float(key.time, at + ".time")).Add("value", Float(key.value, at + ".value"))
                    .Add("inTangent", Tangent(key.inTangent, at)).Add("outTangent", Tangent(key.outTangent, at));
                // Only what differs from a new key, to keep curves readable.
                int mode = KlangKeyframes.TangentMode(key);
                if (mode != 0) item.Add("tangentMode", mode);
                if (key.weightedMode != WeightedMode.None) item.Add("weightedMode", key.weightedMode.ToString());
                if (!IsZero(key.inWeight)) item.Add("inWeight", Float(key.inWeight, at + ".inWeight"));
                if (!IsZero(key.outWeight)) item.Add("outWeight", Float(key.outWeight, at + ".outWeight"));
                keys.Items.Add(item);
            }

            return KlangJson.Object().Add("preWrapMode", KlangJson.Of(curve.preWrapMode.ToString())).Add("postWrapMode", KlangJson.Of(curve.postWrapMode.ToString())).Add("keys", keys);
        }

        private static bool IsZero(float value) => BitConverter.SingleToInt32Bits(value) == 0;

        /// <summary>A stepped key has infinite tangents. JSON has no number for that, so they are strings.</summary>
        private KlangJson Tangent(float value, string path)
        {
            if (float.IsPositiveInfinity(value)) return KlangJson.Of("Infinity");
            return float.IsNegativeInfinity(value) ? KlangJson.Of("-Infinity") : Float(value, path);
        }
    }

    internal static class KlangKeyframes
    {
        // AnimationUtility can only set tangent modes by recomputing the tangents, which would change the curve. The raw flags
        // are the only exact way to copy them.
#pragma warning disable CS0618
        internal static int TangentMode(Keyframe key) => key.tangentMode;
        internal static Keyframe WithTangentMode(Keyframe key, int mode) { key.tangentMode = mode; return key; }
#pragma warning restore CS0618
    }

    /// <summary>Addresses of ordinary Unity assets: readable, and stable as long as the file keeps its place.</summary>
    internal static class KlangAssetPath
    {
        internal static string? Of(Object asset)
        {
            string path = AssetDatabase.GetAssetPath(asset);
            if (string.IsNullOrEmpty(path)) return null;
            if (AssetDatabase.LoadAssetAtPath(path, asset.GetType()) == asset) return path;
            string address = path + "#" + asset.name;
            // Two objects with one name in one file cannot be told apart.
            return Find(address, asset.GetType()) == asset ? address : null;
        }

        internal static Object? Find(string address, Type type)
        {
            Object? direct = AssetDatabase.LoadAssetAtPath(address, type);
            if (direct != null) return direct;
            int split = address.LastIndexOf('#');
            if (split < 0) return null;
            string name = address.Substring(split + 1);
            foreach (Object item in AssetDatabase.LoadAllAssetsAtPath(address.Substring(0, split)))
                if (item != null && item.name == name && type.IsInstanceOfType(item)) return item;
            return null;
        }
    }
}
