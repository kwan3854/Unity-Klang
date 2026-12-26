#nullable enable
using UnityEngine;

namespace Klang.Components
{
    /// <summary>Turns a Collision into Klang inputs. Reads single contacts, never the allocating Collision.contacts.</summary>
    public static class KlangContactMath
    {
        /// <summary>False when there is no contact point or the closing speed is below <paramref name="minSpeed"/>.</summary>
        public static bool TryGetImpact(Collision collision, float ownMass, float minSpeed, out Vector3 point, out float normalSpeed, out float effectiveMass)
        {
            point = default; normalSpeed = 0f; effectiveMass = 0f;
            if (collision.contactCount == 0) return false;
            ContactPoint contact = collision.GetContact(0);
            point = contact.point;
            normalSpeed = Mathf.Abs(Vector3.Dot(collision.relativeVelocity, contact.normal));
            Rigidbody other = collision.rigidbody;
            effectiveMass = other != null && !other.isKinematic ? ownMass * other.mass / (ownMass + other.mass) : ownMass;
            return normalSpeed >= minSpeed;
        }

        /// <summary>Sliding speed (m/s) and normal force (N) for the scrape synth.</summary>
        public static void GetSlide(Collision collision, float fixedDeltaTime, out Vector3 point, out float tangentialSpeed, out float normalForce)
        {
            ContactPoint contact = collision.GetContact(0);
            point = contact.point;
            Vector3 normal = contact.normal;
            Vector3 v = collision.relativeVelocity;
            tangentialSpeed = (v - normal * Vector3.Dot(v, normal)).magnitude;
            normalForce = Mathf.Abs(Vector3.Dot(collision.impulse, normal)) / fixedDeltaTime;
        }
    }
}
