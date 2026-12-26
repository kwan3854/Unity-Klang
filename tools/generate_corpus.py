#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11,<3.15"
# dependencies = ["numpy==2.3.5", "scipy==1.16.3"]
# ///
"""Render the original Klang Foley Playground, including the score.

    uv run --python 3.13 tools/generate_corpus.py [--reels DIR]
    python3 tools/audio_verify.py Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio --json

Alternatively install the two pinned dependencies in a Python 3.13 venv.
No audio files, soundfonts or network services are inputs. Every asset has
its own stable random seed. Code under MIT, rendered sounds under CC0-1.0.
"""

import argparse
import hashlib
import json
import sys
import wave
from pathlib import Path

import numpy as np
from scipy import signal

sys.dont_write_bytecode = True
from audio_verify import integrated_lufs

SR = 48000
ROOT = Path(__file__).resolve().parents[1]
AUDIO = ROOT / "Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio"
STEPS = ("wood", "stairs", "grass", "gravel", "concrete", "puddle")
HITS = (
    "bald_slap",
    "enamel_pot",
    "hard_hat",
    "colander",
    "plunger_pop",
    "wood_plank",
    "glass_clink",
    "cloth_thump",
)
TEXTURES = ("wood_scrape", "rope_creak", "water_flow", "room_tone_warm")
STEMS = ("bass", "drums", "chords", "melody")
rng = np.random.default_rng(0)


def seed(name):
    global rng
    key = hashlib.sha256(("klang:1:" + name).encode()).digest()
    rng = np.random.default_rng(int.from_bytes(key[:8], "little"))


def frames(seconds):
    return round(seconds * SR)


def clock(seconds):
    return np.arange(frames(seconds)) / SR


def place(out, at, x, gain=1.0):
    start = frames(at)
    end = min(len(out), start + len(x))
    if end > start:
        out[start:end] += x[: end - start] * gain


def normalize(x):
    return x / np.sqrt(np.mean(x * x) + 1e-30)


def band(x, low, high, order=2):
    sos = signal.butter(order, (low, high), "bandpass", output="sos", fs=SR)
    return signal.sosfilt(sos, x, axis=0)


def noise(n, low, high):
    return normalize(band(rng.standard_normal(n), low, high))


def envelope(t, attack, decay):
    return -np.expm1(-t / attack) * np.exp(-t / decay)


def burst(out, at, level, low, high, decay, attack=0.001):
    t = clock(7 * decay + attack)
    place(out, at, noise(len(t), low, high) * envelope(t, attack, decay), level)


def pressure(out, at, level, freq, drop, decay, attack=0.0006):
    """Rapidly damped change of pressure with an exponentially settling pitch."""
    t = clock(7 * decay)
    glide = decay * 0.45
    phase = freq * t - drop * glide * np.expm1(-t / glide)
    place(out, at, np.sin(2 * np.pi * phase) * envelope(t, attack, decay), level)


def modes(out, at, level, bank, pitch=1.0, sustain=1.0, doublets=False):
    """Inharmonic partials, with optional split mode pairs for plate beating."""
    for hz, weight, tau in bank:
        freq = hz * pitch * rng.uniform(0.995, 1.005)
        amp = weight * level * rng.uniform(0.76, 1.18)
        decay = tau * sustain * rng.uniform(0.87, 1.08)
        drift = freq * rng.uniform(0.002, 0.012)
        pressure(out, at, amp, freq, drift, decay, 0.00022)
        if doublets:
            pressure(
                out,
                at + rng.uniform(0.0002, 0.001),
                amp * 0.55,
                freq + rng.uniform(3.0, 12.0),
                -drift * 0.4,
                decay * 0.85,
                0.0005,
            )


def room(x, amount=0.16, tail=0.39):
    """Dry object, a handful of early reflections, then a diffuse dark decay."""
    t = clock(tail)
    ir = np.zeros(len(t))
    for i, at in enumerate((0.005, 0.008, 0.013, 0.017, 0.022, 0.029, 0.036)):
        ir[frames(at * rng.uniform(0.85, 1.15))] = (-1) ** i * 0.78**i
    ir += rng.standard_normal(len(t)) * np.minimum(1, (t / 0.028) ** 2) * np.exp(-6 * t / tail) * 0.045
    ir = band(ir, 95, 7600)
    return x + amount * signal.fftconvolve(x, ir)[: len(x)]


def grind(out, at, duration, level, stone=False):
    """Pressure-dependent scatter of individual gravel grains or grass blades."""
    for _ in range(round(duration * (320 if stone else 670))):
        pos = rng.beta(1.6, 2.3)
        size = rng.uniform(0.5, 1.55)
        start = at + duration * pos
        gain = level * rng.uniform(0.2, 1.0) * size
        if stone:
            hz = rng.uniform(920, 3920) / size
            pressure(out, start, gain * 1.47, hz, hz * 0.26, rng.uniform(0.00085, 0.004), 0.00006)
            burst(out, start, gain * 0.62, 640, 8100 / size**0.5, 0.0016, 0.00014)
            if size > 1.3:
                pressure(out, start + 0.008 * size, gain * 0.5, hz * 0.82, 30, 0.003)
        else:
            burst(out, start, gain, 1800 / size, 6100 / size, 0.003 * size, 0.0007)
    burst(
        out,
        at,
        level * (0.81 if stone else 1.55),
        430 if stone else 810,
        3250,
        duration * 0.34,
        duration * 0.16,
    )


def liquid(out, at, duration, level, count):
    """Sheet breakup and tiny entrained air pockets. Small bubbles ring higher."""
    for _ in range(count):
        start = at + duration * rng.beta(1.2, 2.4)
        freq = np.exp(rng.uniform(np.log(610), np.log(9200)))
        tau = rng.uniform(2.5, 8.0) / freq
        amp = level * rng.uniform(0.1, 1.0) * (freq / 1750) ** 0.22
        pressure(out, start, amp, freq, -freq * rng.uniform(0.12, 0.33), tau, min(tau * 0.22, 0.001))
    burst(out, at, level * 1.21, 1450, 9800, 0.24 * duration, 0.056 * duration)


def strain(out, at, duration, level, base, wood):
    """Stick-slip excitation. A slowing pull skips teeth and releases in clusters."""
    pulse = np.zeros(frames(duration))
    t = 0.0
    while t < duration:
        u = t / duration
        speed = base * (0.75 + 0.56 * np.sin(np.pi * u) + 0.16 * np.sin(11 * u))
        idx = frames(t)
        if idx < len(pulse):
            pulse[idx] = rng.uniform(0.25, 1.3) * np.sin(np.pi * u) ** 0.7
        t += rng.uniform(0.57, 1.82) / speed
    t = clock(0.09)
    ir = np.zeros(len(t))
    for f, amp in ((315, 1), (620, 0.58), (1470, 0.33), (2320, 0.25), (4090, 0.12)):
        hz = f * rng.uniform(0.87, 1.23) * (1.0 if wood else 1.76)
        ir += amp * np.sin(2 * np.pi * hz * t) * np.exp(-t * (187 + hz * 0.065))
    x = signal.fftconvolve(pulse, ir)
    place(out, at, x, level)
    burst(out, at, level * 0.44, 510, 4200, duration * 0.42, duration * 0.36)


def foot(surface, take):
    out = np.zeros(frames(0.81 if surface in ("stairs", "puddle") else 0.62))
    pitch = rng.uniform(0.91, 1.08)
    weight = (1.0, 0.87, 1.11, 0.93)[take]
    toe = rng.uniform(0.045, 0.096) / weight
    hard = surface in ("wood", "stairs", "concrete")
    burst(out, 0.001, 0.058, 450, 3300, 0.028, 0.008)
    for heel, at, gain in ((True, 0.012, 1.0), (False, toe, rng.uniform(0.34, 0.64))):
        p = pitch * (1 if heel else 1.22)
        attack = 0.013 if surface == "grass" else 0.002
        pressure(out, at, gain * 0.98, 63 * p, 86, 0.029, attack)
        burst(out, at, gain * 0.72, 74, 221, 0.041, attack)
        burst(out, at + 0.003, gain * 0.52, 214, 610, 0.024, attack)
        if hard:
            burst(out, at, gain * 0.58, 740, 3500, 0.011, 0.00031)
            burst(out, at + 0.002, gain * 0.34, 1900, 6900, 0.007, 0.00033)
        if surface in ("wood", "stairs"):
            modes(
                out,
                at,
                gain,
                [
                    (103, 0.7, 0.064),
                    (179, 0.56, 0.049),
                    (281, 0.65, 0.042),
                    (478, 0.46, 0.027),
                    (751, 0.32, 0.021),
                    (1487, 0.22, 0.012),
                ],
                pitch * (0.79 if surface == "stairs" else 1),
                1.26 if surface == "stairs" else 0.93,
            )
        elif surface == "concrete":
            burst(out, at, 0.53 * gain, 670, 1450, 0.018, 0.0002)
            pressure(out, at, 0.82 * gain, 480 * p, 220, 0.009)
            grind(out, at + 0.009, 0.073, 0.088 * gain, True)
        elif surface == "grass":
            grind(out, at - 0.009, 0.276, 0.091 * gain)
            burst(out, at, 0.43 * gain, 350, 1050, 0.068, 0.021)
            grind(out, at + 0.162, 0.178, 0.063 * gain)
        elif surface == "gravel":
            for delay in (0.0, 0.026, 0.084, 0.112, 0.178, 0.255):
                grind(out, at + delay, rng.uniform(0.026, 0.064), 1.13 * gain * (1.0 - delay * 2.9), True)
            burst(out, at + 0.002, 0.65 * gain, 320, 1600, 0.052, 0.007)
        elif surface == "puddle":
            liquid(out, at + 0.004, 0.31, 0.44 * gain, 193)
            burst(out, at + 0.001, 0.7 * gain, 420, 3400, 0.043, 0.003)
    if surface == "stairs":
        strain(out, toe * 0.65, rng.uniform(0.21, 0.36), 0.29, rng.uniform(53, 135), True)
        strain(out, toe * 1.46, rng.uniform(0.12, 0.23), 0.23, rng.uniform(70, 163), False)
        burst(out, toe, 0.22, 86, 310, 0.081)
    if surface == "puddle":
        liquid(out, toe + 0.143, 0.32, 0.143, 41)
        pressure(out, toe + 0.143, 0.19, 317 * pitch, -118, 0.012)
        burst(out, toe + 0.092, 0.16, 560, 2100, 0.061, 0.013)
    if hard:
        burst(out, toe * 0.66, 0.18, 380, 4300, 0.063, 0.015)
        out = room(out, 0.23 if surface == "concrete" else 0.14)
    else:
        out = room(out, 0.065)
    return out


# Modal frequencies, relative amplitudes and decay time constants in seconds.
BANKS = {
    "enamel_pot": [
        (177, 0.59, 0.089),
        (319, 0.93, 0.157),
        (471, 0.78, 0.24),
        (782, 0.64, 0.271),
        (1172, 0.55, 0.265),
        (1618, 0.68, 0.19),
        (2247, 0.38, 0.28),
        (2913, 0.43, 0.15),
        (3560, 0.24, 0.119),
        (4283, 0.19, 0.09),
        (6058, 0.13, 0.061),
        (7110, 0.1, 0.042),
    ],
    "hard_hat": [
        (172, 0.58, 0.048),
        (335, 0.98, 0.065),
        (526, 0.88, 0.046),
        (819, 0.72, 0.033),
        (1313, 0.54, 0.029),
        (1980, 0.38, 0.018),
        (2804, 0.25, 0.016),
        (4677, 0.1, 0.013),
    ],
    "colander": [
        (440, 0.42, 0.057),
        (852, 0.49, 0.087),
        (1337, 0.73, 0.149),
        (1773, 0.6, 0.089),
        (2382, 0.69, 0.137),
        (2953, 0.57, 0.134),
        (3496, 0.52, 0.12),
        (3907, 0.58, 0.085),
        (5143, 0.43, 0.097),
        (6068, 0.37, 0.073),
        (7278, 0.3, 0.062),
        (8142, 0.23, 0.043),
    ],
    "wood_plank": [
        (159, 0.47, 0.031),
        (278, 0.75, 0.06),
        (621, 0.89, 0.043),
        (1061, 0.62, 0.027),
        (1698, 0.62, 0.019),
        (2662, 0.42, 0.014),
        (3696, 0.24, 0.012),
        (5803, 0.14, 0.009),
    ],
    "glass_clink": [
        (697, 0.15, 0.075),
        (1175, 0.43, 0.132),
        (1852, 0.93, 0.235),
        (2988, 0.62, 0.199),
        (3966, 0.41, 0.156),
        (5112, 0.32, 0.096),
        (6788, 0.2, 0.076),
        (8426, 0.16, 0.063),
    ],
}


def impact(kind, take):
    length = {"glass_clink": 1.55, "colander": 1.17, "enamel_pot": 2.2}.get(kind, 0.65)
    out = np.zeros(frames(length))
    p = (1.0, 0.907, 1.092)[take] * rng.uniform(0.98, 1.02)
    at = 0.003
    if kind == "bald_slap":
        # Four fingers arrive just behind a cupped palm, then rebound.
        pressure(out, at, 1.86, 125 * p, 281, 0.025)
        burst(out, at, 1.04, 220, 770, 0.022, 0.0005)
        for j in range(5):
            delay = at + j * rng.uniform(0.00115, 0.0032)
            burst(out, delay, 0.88 - j * 0.08, 1090, 5400, 0.007, 0.00015)
            burst(out, delay, 0.62 - j * 0.062, 3200, 9500, 0.005, 0.00019)
        pressure(out, at + 0.006, 1.12, 713 * p, -405, 0.011)
        burst(out, at + 0.022, 0.42, 820, 3620, 0.018)
        liquid(out, at + 0.012, 0.043, 0.18, 11)
        burst(out, at + 0.047, 0.11, 660, 5200, 0.031, 0.007)
    elif kind == "plunger_pop":
        strain(out, 0.001, 0.054, 0.067, 116 * p, False)
        at = 0.051
        pressure(out, at, 1.96, 672 * p, -563 * p, 0.032, 0.0007)
        pressure(out, at, 0.87, 1329 * p, -1093 * p, 0.016)
        burst(out, at, 0.42, 574, 4210, 0.008, 0.00017)
        pressure(out, at + 0.019, 0.39, 128 * p, 120, 0.029)
        burst(out, at + 0.015, 0.23, 98, 580, 0.031)
        liquid(out, at + 0.008, 0.108, 0.136, 12)
        burst(out, at + 0.073, 0.1, 610, 3500, 0.031)
    elif kind == "cloth_thump":
        burst(out, 0.001, 0.15, 410, 2890, 0.079, 0.017)
        pressure(out, 0.023, 1.0, 64 * p, 88, 0.035, 0.003)
        burst(out, 0.018, 1.05, 85, 293, 0.049, 0.006)
        burst(out, 0.019, 0.48, 185, 842, 0.039, 0.005)
        burst(out, 0.094, 0.21, 250, 2260, 0.049, 0.022)
        grind(out, 0.083, 0.164, 0.038)
    else:
        metal = kind in ("enamel_pot", "colander")
        glass = kind == "glass_clink"
        modes(out, at, 0.93, BANKS[kind], p, rng.uniform(0.91, 1.06), metal or glass)
        if metal:
            for _ in range(14):
                f = rng.uniform(480, 4600)
                pressure(out, at + rng.uniform(0, 0.005), 0.29, f, 0.008 * f, rng.uniform(0.04, 0.19))
        burst(out, at, 0.89, 1100, 8700, 0.008, 0.00017)
        burst(out, at, 0.23 if glass else 0.84, 240, 1350, 0.018, 0.00042)
        burst(out, at + 0.001, 0.48, 1200, 3900, 0.024)
        if kind == "hard_hat":
            pressure(out, at, 1.67, 211 * p, 143, 0.045)
            modes(out, at + 0.008, 0.75, BANKS[kind][:3], p * 0.88, 1.43)
            burst(out, at + 0.043, 0.18, 450, 2410, 0.018)
        if kind == "wood_plank":
            pressure(out, at, 1.43, 115 * p, 148, 0.025)
            burst(out, at, 0.75, 561, 2050, 0.015)
            modes(out, at + 0.003, 0.89, BANKS[kind][1:4], p * 0.83, 0.58)
        if metal or glass:
            # Handle rattle or contact with a second vessel.
            for j in range(5 if kind == "colander" else 2):
                delay = at + rng.uniform(0.033, 0.061) * (j + 1)
                amount = (0.68 if kind == "colander" else 0.3) * 0.78**j
                modes(out, delay, amount, BANKS[kind][1:], p * (1.18 if glass else 0.978), 0.37)
                burst(out, delay, amount * 0.76, 1700, 8160, 0.009)
    return room(out, 0.12 if kind in ("plunger_pop", "bald_slap") else 0.18, 0.47)


def texture(kind):
    t = clock(5.0)
    if kind == "wood_scrape":
        speed = 0.48 + 0.27 * np.sin(10 * t) + 0.13 * np.cos(17 * t) + 0.09 * np.sin(21 * t)
        x = (
            0.24 * noise(len(t), 106, 343)
            + 0.15 * noise(len(t), 420, 1380)
            + 0.067 * noise(len(t), 1470, 4300)
        ) * speed
        for at in np.arange(0.0, 5.0, 0.11):
            strain(x, at, rng.uniform(0.08, 0.34), 0.14 * speed[frames(at)], rng.uniform(39, 120), True)
            grind(x, at, 0.12, 0.021 * speed[frames(at)], True)
            burst(x, at, 0.38 * speed[frames(at)], 230, 789, 0.046, 0.02)
        x = room(x)
    elif kind == "rope_creak":
        x = 0.025 * noise(len(t), 250, 1800)
        for at in (0.0, 0.35, 0.51, 0.87, 1.49, 1.68, 2.07, 2.73, 2.98, 3.36, 3.99, 4.42, 4.58):
            duration = rng.uniform(0.13, 0.53)
            level = rng.uniform(0.22, 0.47)
            for i in range(2):
                strain(x, at + 0.027 * i, duration, level / (i + 1), rng.uniform(21, 89), False)
            burst(x, at, level * 0.81, 105, 456, 0.121, 0.031)
            grind(x, at, duration, 0.025)
        x = room(x)
    elif kind == "water_flow":
        bed = 0.38 * noise(len(t), 105, 705) + 0.071 * noise(len(t), 2525, 12400)
        x = np.empty((len(t), 2))
        for side in x.T:
            side[:] = bed + 0.28 * noise(len(t), 420, 3250) + 0.18 * noise(len(t), 1580, 7340)
            for at in np.arange(0.0, 5.0, 0.19):
                liquid(side, at, rng.uniform(0.32, 0.63), rng.uniform(0.12, 0.34), 148)
                for _ in range(24):
                    f = rng.uniform(470, 2600)
                    pressure(side, at + rng.uniform(0, 0.25), rng.uniform(0.14, 0.72), f, -f * 0.27, 9 / f)
            side *= 1.0 + 0.11 * np.sin(5 * t) + 0.07 * np.sin(11 * t)
    else:
        bed = (
            0.73 * noise(len(t), 38, 192)
            + 0.27 * noise(len(t), 170, 545)
            + 0.28 * np.sin(2 * np.pi * 60 * t)
            + 0.18 * np.sin(2 * np.pi * 120 * t + 0.5)
        )
        x = np.empty((len(t), 2))
        for side in x.T:
            side[:] = (
                bed
                + 0.34 * noise(len(t), 59, 338)
                + 0.18 * noise(len(t), 350, 1440)
                + 0.087 * noise(len(t), 1200, 5610)
            ) * (1.0 + 0.09 * np.sin(1.88 * t))
    # Use the pre-roll as the incoming side of the crossfade. At wrap the
    # sample following the pre-roll is the first unmodified sample.
    x = band(x, 38, 14800, 3)
    overlap = frames(1.0)
    w = np.linspace(0, np.pi / 2, overlap)
    x[-overlap:] = (x[-overlap:].T * np.cos(w) + x[:overlap].T * np.sin(w)).T
    return x[overlap:]


def smooth_seam(x):
    # Flatten just the tangent over ±0.25 ms at an already continuous wrap.
    # Preserve the signal at the join instead of dipping to silence.
    n = 12
    middle = (x[-1] + x[0]) * 0.5
    w = np.sin(np.linspace(0.0, np.pi / 2, n)) ** 2
    for edge in (x[:n], x[: -n - 1 : -1]):
        edge[:] = middle + ((edge - middle).T * w).T
    return x


def shape(x, level, loop=False):
    if loop:
        x = smooth_seam(x)
    else:
        x = band(x, 37, 13100, 3)
        x[-2400:] *= np.linspace(1.0, 0.0, 2400) ** 2
    x -= x.mean(axis=0)
    # Light saturation of isolated contact spikes, then leave reconstruction
    # headroom. Also constrain the derivative of very bright transients.
    x = np.tanh(x * 1.15 / np.max(np.abs(x)))
    gain = min(10 ** (level / 20) / np.max(np.abs(x)), 0.41 / np.max(np.abs(np.diff(x, axis=0))))
    return gain * x


def write_wav(path, x):
    """Quantize with 24-bit TPDF dither and zero integer sum per channel."""
    if x.ndim == 1:
        x = x[:, None]
    seed(path.stem + ":dither")
    x = x - x.mean(axis=0)
    pcm = np.rint(x * 8388608 + rng.random(x.shape) - rng.random(x.shape)).astype(np.int32)
    for ch in pcm.T:
        # Distribute rounding residuals evenly, never at the seam.
        residual = int(ch.sum(dtype=np.int64))
        if residual:
            indices = np.linspace(1, len(ch) - 2, abs(residual), dtype=int)
            ch[indices] -= 1 if residual > 0 else -1
        assert ch.sum(dtype=np.int64) == 0 and np.max(np.abs(ch)) < 8388608
    with wave.open(str(path), "wb") as writer:
        writer.setparams((x.shape[1], 3, SR, 0, "NONE", "not compressed"))
        writer.writeframes(pcm.astype("<i4", order="C").view(np.uint8).reshape(-1, 4)[:, :3].tobytes())


def foley():
    for family, kinds, count, render in (("foot", STEPS, 4, foot), ("hit", HITS, 3, impact)):
        for kind in kinds:
            for i in range(count):
                name = f"{family}_{kind}_{i + 1:02d}"
                seed(name)
                level = (-5.1 if family == "foot" else -3.6) + (0, -0.8, 0.35, -0.4)[i]
                if kind in ("glass_clink", "colander"):
                    level -= 3.0
                if kind in ("grass", "gravel"):
                    level -= 1.5
                yield name, shape(render(kind, i), level)
    for kind, level in zip(TEXTURES, (-10.0, -9.0, -11.0, -27.0)):
        seed("loop_" + kind)
        yield "loop_" + kind, shape(texture(kind), level, True)


def audition_foley(directory):
    from audio_verify import read_wav

    reel = np.zeros((frames(60), 2))
    at = 0.0
    for family, kinds, count in (("foot", STEPS, 4), ("hit", HITS, 3), ("loop", TEXTURES, 1)):
        for kind in kinds:
            for i in range(count):
                name = f"{family}_{kind}" + (f"_{i + 1:02d}" if count > 1 else "")
                _, _, channels = read_wav(AUDIO / (name + ".wav"))
                x = np.array(channels).T
                if family == "loop":
                    x = np.concatenate((x[-frames(1.1) :], x[: frames(1.1)]))
                    fade = np.linspace(0.0, 1.0, frames(0.06))[:, None]
                    x[: len(fade)] *= fade
                    x[-len(fade) :] *= fade[::-1]
                    if kind == "room_tone_warm":
                        x *= 4
                place(reel, at, x)
                at += 0.445 if family == "foot" else max(0.5, len(x) / SR * 0.69) if family == "hit" else 2.2
            at += 0.22
    write_wav(directory / "klang_corpus_foley_reel.wav", reel[: frames(at + 0.45)])


def hz(midi):
    return 440 * 2 ** ((midi - 69) / 12)


def marimba(midi):
    """Mallet strike, bar bending modes and a short breath from the resonator tube."""
    f = hz(midi) * rng.uniform(0.998, 1.002)
    x = np.zeros(frames(1.23))
    decay = 0.166 * (330 / f) ** 0.32
    modes(
        x,
        0.0,
        1.0,
        [(f, 1.0, decay), (4.01 * f, 0.34, 0.057), (9.87 * f, 0.112, 0.022), (14.4 * f, 0.025, 0.012)],
    )
    burst(x, 0.0, 0.174, 780, 3900, 0.007, 0.00048)
    burst(x, 0.0, 0.137, f * 0.78, f * 1.3, 0.032, 0.003)
    pressure(x, 0.0, 0.48, f * 0.999, 1.0, decay * 0.93, 0.008)
    return x


def upright(midi, duration):
    """Pluck position sets the harmonic nulls. Higher strings damp sooner."""
    f = hz(midi)
    t = clock(duration)
    x = np.zeros_like(t)
    pos = rng.uniform(0.15, 0.26)
    for h in range(1, 18):
        partial = f * h * np.sqrt(1 + 0.000047 * h * h)
        amp = np.sin(np.pi * h * pos) / h**1.31
        # Initial string stretch and pitch settling under the finger.
        phase = partial * (t - 0.00063 * np.expm1(-t / 0.025))
        x += amp * np.sin(2 * np.pi * phase) * envelope(t, 0.0028, 0.46 / (1 + 0.16 * h))
    burst(x, 0.0, 0.085, 550, 3100, 0.014)
    burst(x, 0.002, 0.18, 84, 251, 0.029)
    if duration < 0.8:
        burst(x, duration - 0.073, 0.016, 420, 1630, 0.024)
    x *= np.clip((duration - t) / 0.064, 0, 1) ** 2
    return np.tanh(1.6 * x)


def whistle(midi, duration, bend):
    """Breath, lip portamento, slow involuntary pitch drift and delayed vibrato."""
    t = clock(duration)
    f = hz(midi)
    release = np.clip((duration - t) / 0.076, 0.0, 1.0)
    air = np.minimum(t / 0.026, 1.0) * release
    vibrato = 0.21 * np.sin(2 * np.pi * rng.uniform(4.8, 5.8) * t) * np.clip((t - 0.07) * 4, 0, 1)
    drift = np.interp(t, np.linspace(0, duration, 9), rng.normal(0.0, 0.039, 9))
    pitch = bend * np.exp(-t / 0.026) + drift + vibrato - 0.58 * (1 - release) ** 2
    phase = 2 * np.pi * np.cumsum(f * 2 ** (pitch / 12)) / SR
    x = (np.sin(phase) + 0.051 * np.sin(2 * phase + 0.3) + 0.016 * np.sin(3 * phase)) * air
    x *= 0.96 + 0.061 * np.sin(2 * np.pi * 6 * t) + np.interp(t, [0.0, duration], [0.09, -0.13])
    x += (noise(len(t), 0.8 * f, 1.29 * f) * 0.056 + noise(len(t), 1650, 6450) * 0.021) * air
    burst(x, 0.0, 0.085, 1360, 5150, 0.024, 0.003)
    return x * np.minimum(1.0, release * 4)


def drum(kind):
    x = np.zeros(frames(0.64))
    if kind == "kick":
        pressure(x, 0.0, 1.0, 58, 97, 0.072, 0.002)
        modes(x, 0.0, 0.5, [(114, 0.7, 0.043), (197, 0.6, 0.027), (339, 0.42, 0.024)])
        burst(x, 0.0, 0.27, 165, 1290, 0.018)
    elif kind == "brush":
        burst(x, 0.0, 0.56, 910, 6280, 0.066, 0.008)
        burst(x, 0.0, 0.44, 260, 2150, 0.041, 0.002)
        modes(x, 0.0, 0.56, [(183, 1.0, 0.041), (282, 0.76, 0.03), (513, 0.69, 0.019)])
        for _ in range(15):
            burst(x, rng.uniform(0.001, 0.031), 0.14, 1800, 9110, 0.017)
    elif kind == "sweep":
        burst(x, 0.0, 0.44, 735, 6540, 0.138, 0.093)
        burst(x, 0.097, 0.38, 1230, 8800, 0.085, 0.034)
    else:
        burst(x, 0.0, 0.66, 4840, 12600, 0.032, 0.001)
        for _ in range(28):
            pressure(x, 0.0, 0.084, rng.uniform(4750, 11700), -40, rng.uniform(0.025, 0.071))
    return x


def pan(out, at, x, level, balance):
    place(out[:, 0], at, x, level * np.sqrt(1 - balance))
    place(out[:, 1], at, x, level * np.sqrt(1 + balance))


def space(out, wet, loop):
    # Circular fold of the release tails *and* late reflections, so the
    # downbeat hears the same room as the last pickup.
    for i in range(2):
        out[:, i] = room(out[:, i], wet, 0.68)
    out = band(out, 32, 14400, 3)
    if loop:
        n = frames(8.0)
        out[: len(out) - n] += out[n:]
        out = smooth_seam(out[:n])
    else:
        out[-2400:] *= np.linspace(1.0, 0.0, 2400)[:, None] ** 2
    return out - out.mean(axis=0)


def accompaniment(name):
    """Four bars of F6, Dm9, Gm9 and C13. Time values are quarter-note beats."""
    out = np.zeros((frames(10.0), 2))
    if name == "bass":
        notes = [(41, 36, 40), (38, 45, 44), (43, 38, 37), (36, 43, 40)]
        for i, (root, fifth, pickup) in enumerate(notes):
            for beat, note, length, level in (
                (0.02, root, 0.71, 1.0),
                (1.58, fifth, 0.45, 0.76),
                (2.56, root + 12, 0.22, 0.54),
                (3.06, pickup, 0.39, 0.8),
            ):
                pan(out, i * 2 + beat * 0.5, upright(note, length), level, -0.03)
    elif name == "chords":
        for i, chord in enumerate(((53, 60, 62, 69), (53, 60, 64, 69), (55, 62, 65, 70), (52, 58, 62, 69))):
            for beat, indexes, level in (
                (0.035, (0, 1), 0.74),
                (0.57, (1, 2, 3), 0.72),
                (1.57, (2, 3), 0.56),
                (2.04, (0, 1, 2), 0.67),
                (2.58, (2, 3), 0.71),
                (3.58, (1, 3), 0.61),
            ):
                if i == 3 and beat == 2.58:
                    continue
                for j, key in enumerate(indexes):
                    start = i * 2 + beat * 0.5 + j * 0.009 + rng.uniform(-0.006, 0.006)
                    pan(out, start, marimba(chord[key]), level * rng.uniform(0.87, 1.08), key * 0.24 - 0.43)
    elif name == "drums":
        for i in range(16):
            pan(out, i * 0.5 + 0.008, drum("kick"), 0.95 if i % 2 == 0 else 0.29, 0.0)
            pan(out, i * 0.5 + 0.014, drum("tick"), 0.29 if i % 2 == 0 else 0.19, 0.32)
            pan(out, i * 0.5 + 0.292, drum("tick"), rng.uniform(0.09, 0.19), 0.29)
            pan(out, i * 0.5 + 0.19, drum("sweep"), (0.28, 0.17, 0.31, 0.23)[i % 4], -0.36)
            if i % 2:
                offset = (0.017, 0.022, 0.013, 0.026)[(i // 2) % 4]
                pan(out, i * 0.5 + offset, drum("brush"), 0.49 if i % 4 == 1 else 0.42, -0.16)
            if i in (3, 10, 14, 15):
                pan(out, i * 0.5 + 0.28, drum("brush"), 0.23, -0.24)
    else:
        # A lilting question, a lower answer and a two-note pickup to the repeat.
        notes = [
            (0.54, 69, 0.36),
            (1.0, 72, 0.45),
            (1.56, 77, 0.87),
            (2.56, 76, 0.39),
            (3.0, 74, 0.64),
            (4.54, 72, 0.32),
            (5.0, 69, 0.71),
            (6.0, 65, 0.46),
            (6.55, 69, 0.86),
            (8.03, 67, 0.41),
            (8.56, 70, 0.35),
            (9.0, 74, 0.71),
            (10.0, 77, 0.33),
            (10.54, 79, 0.35),
            (11.0, 77, 0.75),
            (12.05, 76, 0.73),
            (13.0, 72, 1.04),
            (15.0, 67, 0.37),
            (15.56, 64, 0.43),
        ]
        prev = 65
        for beat, note, length in notes:
            start = beat * 0.5 + rng.uniform(-0.008, 0.008)
            bend = np.clip((prev - note) * 0.51, -2.3, 1.1)
            pan(out, start, whistle(note, length * 0.5 + 0.045, bend), rng.uniform(0.81, 1.0), 0.049)
            prev = note
    return space(out, 0.09 if name == "bass" else 0.2, True)


def win():
    out = np.zeros((frames(2.35), 2))
    for i, note in enumerate((65, 69, 72, 79, 81)):
        at = 0.012 + i * 0.123
        pan(out, at, marimba(note), 0.77, -0.37 + i * 0.17)
        if i in (0, 2, 4):
            pan(out, at, whistle(note, 0.21 if i < 4 else 0.54, -1.8), 0.42, 0.0)
    for j, note in enumerate((53, 60, 65, 69, 74, 77)):
        pan(out, 0.51 + 0.012 * j, marimba(note), 0.48, -0.42 + 0.17 * j)
    pan(out, 0.504, upright(41, 0.88), 1.0, 0.0)
    pan(out, 0.504, drum("brush"), 0.47, -0.21)
    pan(out, 0.504, drum("tick"), 0.24, 0.32)
    return space(out, 0.22, False)


def loudness(x):
    return integrated_lufs(x.T.tolist(), SR)


def music():
    tracks = {}
    for name, level in zip(STEMS, (-22.6, -24.0, -21.4, -21.85)):
        stem = "music_120_stem_" + name
        seed(stem)
        x = accompaniment(name)
        tracks[stem] = x * 10 ** ((level - loudness(x)) / 20)
    gain = 10 ** ((-16.0 - loudness(sum(tracks.values()))) / 20)
    for stem, x in tracks.items():
        yield stem, x * gain
    name = "music_120_stinger_win"
    seed(name)
    x = win()
    yield name, x * min(0.72 / np.max(np.abs(x)), 10 ** ((-16 - loudness(x)) / 20))


def audition_music(directory):
    from audio_verify import read_wav

    def read(name):
        return np.array(read_wav(AUDIO / f"music_120_{name}.wav")[2]).T

    bass, drums, chords, melody = (read("stem_" + s) for s in STEMS)
    mixed = bass + drums + chords + melody
    # One bar per solo, full loop and its downbeat reprise, then win cue.
    intro = np.concatenate([s[: frames(2.0)].copy() for s in (bass, drums, chords, melody)])
    for start in range(0, len(intro), frames(2.0)):
        intro[start : start + 480] *= np.linspace(0.0, 1.0, 480)[:, None]
        end = start + frames(2.0)
        intro[end - 1200 : end] *= np.linspace(1.0, 0.0, 1200)[:, None]
    tail = mixed[: frames(2.0)].copy()
    tail[-4800:] *= np.linspace(1.0, 0.0, 4800)[:, None]
    reel = np.concatenate((intro, mixed, tail, read("stinger_win")))
    write_wav(directory / "klang_corpus_music_reel.wav", reel)


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--reels", type=Path, help="Also write the two contact reels to this directory")
    args = parser.parse_args()
    AUDIO.mkdir(parents=True, exist_ok=True)
    assets = []
    for render in (foley, music):
        for name, x in render():
            path = AUDIO / (name + ".wav")
            write_wav(path, x)
            entry = {
                "file": path.name,
                "frames": len(x),
                "channels": 1 if x.ndim == 1 else x.shape[1],
                "loop": name.startswith(("loop_", "music_120_stem_")),
                "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
            }
            assets.append(entry)
    manifest = {
        "title": "Klang Foley Playground",
        "license": "CC0-1.0",
        "license_url": "https://creativecommons.org/publicdomain/zero/1.0/",
        "provenance": "Original procedural synthesis and score. No external recordings or samples.",
        "generator": "tools/generate_corpus.py",
        "generator_license": "MIT",
        "sample_rate": SR,
        "encoding": "PCM_S24LE",
        "music": {
            "bpm": 120,
            "beats_per_bar": 4,
            "bars": 4,
            "loop_frames": 384000,
            "stems": list(STEMS),
            "unity_mix_lufs": -16,
        },
        "assets": assets,
    }
    (AUDIO / "CORPUS_MANIFEST.json").write_text(
        json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n"
    )
    print(f"Rendered {len(assets)} WAVs under {AUDIO}")
    if args.reels:
        args.reels.mkdir(parents=True, exist_ok=True)
        audition_foley(args.reels)
        audition_music(args.reels)


if __name__ == "__main__":
    main()
