#nullable enable
using System;
using System.Collections.Generic;
using System.Reflection;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Baking
{
    /// <summary>
    /// Which fields and type names appear in JSON. It follows Unity's own rules for serialized fields, so a field that is added
    /// to an asset later is exported without a change here, and nothing is dropped silently.
    /// </summary>
    internal static class KlangJsonTypes
    {
        private static readonly Dictionary<Type, FieldInfo[]> FieldsByType = new Dictionary<Type, FieldInfo[]>();

        /// <summary>Base class first, then in the order of declaration.</summary>
        internal static FieldInfo[] Fields(Type type)
        {
            if (FieldsByType.TryGetValue(type, out FieldInfo[]? known)) return known;
            var chain = new List<Type>();
            for (Type? t = type; t != null && t != typeof(object) && t != typeof(ValueType) && t != typeof(ScriptableObject); t = t.BaseType) chain.Insert(0, t);
            var fields = new List<FieldInfo>();
            foreach (Type part in chain)
            {
                var own = new List<FieldInfo>();
                foreach (FieldInfo field in part.GetFields(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly))
                {
                    bool marked = field.IsDefined(typeof(SerializeField)) || field.IsDefined(typeof(SerializeReference));
                    if (!field.IsDefined(typeof(NonSerializedAttribute), false) && !field.IsInitOnly && (field.IsPublic || marked)) own.Add(field);
                }

                own.Sort(static (a, b) => a.MetadataToken.CompareTo(b.MetadataToken));
                fields.AddRange(own);
            }

            return FieldsByType[type] = fields.ToArray();
        }

        /// <summary><c>_nextNodeId</c> becomes <c>nextNodeId</c>, and Unity's <c>m_Bits</c> becomes <c>bits</c>.</summary>
        internal static string Name(FieldInfo field)
        {
            string name = field.Name;
            if (name.StartsWith("m_", StringComparison.Ordinal)) name = char.ToLowerInvariant(name[2]) + name.Substring(3);
            return name.TrimStart('_');
        }

        /// <summary><c>KlangEventSO</c> is "Event", <c>KlangRandomNode</c> is "Random", <c>KlangEqDsp</c> is "Eq".</summary>
        internal static string ShortName(Type type)
        {
            string name = type.Name;
            if (type.Assembly != typeof(KlangAssetSO).Assembly) return type.FullName ?? name;
            if (name.StartsWith("Klang", StringComparison.Ordinal)) name = name.Substring(5);
            foreach (string suffix in new[] { "SO", "Node", "Dsp" })
                if (name.EndsWith(suffix, StringComparison.Ordinal)) return name.Substring(0, name.Length - suffix.Length);
            return name;
        }

        /// <summary>The concrete type with this short name below <paramref name="root"/>, or null.</summary>
        internal static Type? Resolve(Type root, string shortName)
        {
            foreach (Type type in TypeCache.GetTypesDerivedFrom(root))
                if (!type.IsAbstract && ShortName(type) == shortName) return type;
            return null;
        }

        internal static string Known(Type root)
        {
            var names = new List<string>();
            foreach (Type type in TypeCache.GetTypesDerivedFrom(root))
                if (!type.IsAbstract) names.Add(ShortName(type));
            names.Sort(StringComparer.Ordinal);
            return string.Join(", ", names);
        }
    }
}
