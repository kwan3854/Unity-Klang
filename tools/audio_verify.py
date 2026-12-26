#!/usr/bin/env python3
"""Offline WAV QA, Python 3.10+ standard library. Exit 1 on any failed test.

    python3 tools/audio_verify.py file.wav [directory ...] [--json]
    python3 tools/audio_verify.py candidate.wav --loop --rate 44100

Supports mono/stereo RIFF PCM and IEEE float. All peaks, DC and jumps use
the worst channel. Silence is reported as -300 dB (also for gated-out LUFS).
Clips shorter than 400 ms are zero-padded to one loudness window. Onset
is the first crossing of -60 dBFS. A jump flag is a heuristic, not proof
of a click. Thresholds can be adjusted for other types of renders.
Use --loop for arbitrary names. Directories with CORPUS_MANIFEST.json are
also checked for missing/modified files and a correctly aligned stem mix.
"""

import argparse
import hashlib
import itertools
import json
import math
import struct
import sys
from functools import lru_cache
from pathlib import Path


def db(amplitude):
    return 20 * math.log10(max(1e-15, abs(amplitude)))


def read_wav(path):
    """Decode explicitly so even float NaNs, Inf and >1.0 peaks survive."""
    raw = path.read_bytes()
    magic, size, form = struct.unpack_from("<4sI4s", raw)
    if magic != b"RIFF" or form != b"WAVE" or size + 8 > len(raw):
        raise ValueError("Not a complete little-endian RIFF/WAVE")
    chunks = {}
    offset = 12
    while offset + 8 <= size + 8:
        tag, length = struct.unpack_from("<4sI", raw, offset)
        offset += 8
        if offset + length > size + 8:
            raise ValueError("Truncated RIFF chunk")
        if tag in (b"fmt ", b"data"):
            if tag in chunks:
                raise ValueError("Duplicate format or audio chunk")
            chunks[tag] = memoryview(raw)[offset : offset + length]
        offset += length + (length & 1)
    fmt, data = chunks[b"fmt "], chunks[b"data"]
    kind, count, rate, _, stride, bits = struct.unpack_from("<HHIIHH", fmt)
    if kind == 0xFFFE:
        if bytes(fmt[28:40]) != bytes.fromhex("00001000800000aa00389b71"):
            raise ValueError("Unknown extensible WAV format")
        (kind,) = struct.unpack_from("<I", fmt, 24)
    if count not in (1, 2) or not 8000 <= rate <= 768000:
        raise ValueError("Expected mono or stereo at 8–768 kHz")
    if not data or stride != count * (bits // 8) or not stride or len(data) % stride:
        raise ValueError("Empty or misaligned PCM data")
    if kind == 1 and bits in (8, 16, 24, 32):
        scale = 2.0 ** (1 - bits)
        if bits == 24:
            values = [(low + 65536 * high) * scale for low, high in struct.iter_unpack("<Hb", data)]
        elif bits == 8:
            values = [(x - 128) * scale for x in data]
        else:
            values = [x * scale for (x,) in struct.iter_unpack("<h" if bits == 16 else "<i", data)]
    elif kind == 3 and bits in (32, 64):
        values = [x for (x,) in struct.iter_unpack("<f" if bits == 32 else "<d", data)]
    else:
        raise ValueError(f"Unsupported WAV format {kind}/{bits}")
    return rate, bits, [values[i::count] for i in range(count)]


# BS.1770 K-weighting. These bilinear transforms reproduce the published
# 48 kHz coefficients and adjust their cutoff frequencies for other rates.
def k_weight(x, rate):
    k = math.tan(math.pi * 1681.974450955533 / rate)
    q = 0.7071752369554196
    vh = 10 ** (3.999843853973347 / 20)
    vb = vh**0.4996667741545416
    d = 1 + k / q + k * k
    b0, b1, b2 = (vh + vb * k / q + k * k) / d, 2 * (k * k - vh) / d, (vh - vb * k / q + k * k) / d
    a1, a2 = 2 * (k * k - 1) / d, (1 - k / q + k * k) / d
    k = math.tan(math.pi * 38.13547087602444 / rate)
    q = 0.5003270373238773
    d = 1 + k / q + k * k
    c1, c2 = 2 * (k * k - 1) / d, (1 - k / q + k * k) / d
    s1 = s2 = s3 = s4 = 0.0
    for sample in x:
        y = b0 * sample + s1
        s1, s2 = b1 * sample - a1 * y + s2, b2 * sample - a2 * y
        z = y + s3
        s3, s4 = -2 * y - c1 * z + s4, y - c2 * z
        yield z


def integrated_lufs(channels, rate):
    """400 ms windows, 75% overlap, -70 LUFS absolute and -10 LU relative gates."""
    step = round(rate / 10)
    size = 4 * step
    energies = [0.0] * max(1, len(channels[0]) // step - 3)
    for channel in channels:
        x = channel if len(channel) >= size else channel + [0.0] * (size - len(channel))
        weighted = list(k_weight(x, rate))
        blocks = [
            sum(v * v for v in weighted[i : i + step]) / size for i in range(0, len(x) - step + 1, step)
        ]
        for i in range(len(energies)):
            energies[i] += sum(blocks[i : i + 4])
    absolute = [e for e in energies if e > 10 ** ((-70 + 0.691) / 10)]
    if not absolute:
        return -300.0
    threshold = 0.1 * sum(absolute) / len(absolute)
    gated = [e for e in absolute if e > threshold]
    return -0.691 + 10 * math.log10(sum(gated) / len(gated))


def interpolation_phase(fraction):
    # Blackman-windowed sinc, 48 taps per fractional phase.
    taps = []
    for i in range(-23, 25):
        t = math.pi * (i - fraction)
        w = 0.42 + 0.5 * math.cos(t / 24) + 0.08 * math.cos(t / 12)
        taps.append(w * math.sin(t) / t)
    return tuple(v / sum(taps) for v in taps)


PHASES = tuple(interpolation_phase(p / 4) for p in (1, 2, 3))


def true_peak(x, loop=False):
    """4x intersample reconstruction. Include the original sample instants."""
    if loop:
        pad = [x[i % len(x)] for i in range(-23, 0)] + x + [x[i % len(x)] for i in range(24)]
    else:
        pad = [0.0] * 47 + x + [0.0] * 47
    peak = max(map(abs, x))
    dot = getattr(math, "sumprod", lambda a, b: sum(i * j for i, j in zip(a, b)))
    for i in range(len(pad) - 47):
        block = pad[i : i + 48]
        for phase in PHASES:
            peak = max(peak, abs(dot(block, phase)))
    return peak


@lru_cache(None)
def twiddles(n):
    return [complex(math.cos(-math.tau * i / n), math.sin(-math.tau * i / n)) for i in range(n // 2)]


def fft(x):
    if len(x) == 2:
        return [x[0] + x[1], x[0] - x[1]]
    even, odd = fft(x[::2]), fft(x[1::2])
    rotated = [v * w for v, w in zip(odd, twiddles(len(x)))]
    return [a + b for a, b in zip(even, rotated)] + [a - b for a, b in zip(even, rotated)]


def centroid(channels, rate):
    """Magnitude-weighted centroid over Hann-windowed 2048-sample spectra."""
    n = 2048
    size = min(n, len(channels[0]))
    window = [0.5 - 0.5 * math.cos(math.tau * (i + 0.5) / size) for i in range(size)]
    total = moment = 0.0
    for x in channels:
        # Spread the overlap evenly. Zero-padding a cropped last window
        # before tapering can inject broadband energy into a pure tone.
        count = math.ceil(len(x) / n)
        for i in range(count):
            start = i * (len(x) - size) // max(1, count - 1)
            frame = x[start : start + size]
            spectrum = fft([s * w for s, w in zip(frame, window)] + [0.0] * (n - size))
            magnitudes = list(map(abs, spectrum[: n // 2 + 1]))
            total += sum(magnitudes)
            moment += sum(i * m for i, m in enumerate(magnitudes))
    return rate * moment / (n * total) if total else 0.0


def measure(name, channels, rate, bits, loop, args):
    errors = []
    nan = sum(sum(map(math.isnan, ch)) for ch in channels)
    inf = sum(sum(map(math.isinf, ch)) for ch in channels)
    if nan or inf:
        errors.append("non-finite samples")
        channels = [[v if math.isfinite(v) else 0.0 for v in ch] for ch in channels]
    n = len(channels[0])
    if rate != args.rate:
        errors.append("sample rate")
    peak = max(max(map(abs, ch)) for ch in channels)
    if peak > 1e100:
        raise ValueError("Out-of-range float data")
    tp = max(true_peak(ch, loop) for ch in channels)
    dc = max(abs(math.fsum(ch)) / n for ch in channels)
    rms = math.sqrt(sum(sum(v * v for v in ch) for ch in channels) / (n * len(channels)))
    jump, pos, index = max(
        (
            (abs(b - a), i, k)
            for k, ch in enumerate(channels)
            for i, (a, b) in enumerate(itertools.pairwise(ch), 1)
        ),
        default=(0.0, 0, 0),
    )
    seam = max(abs(ch[-1] - ch[0]) for ch in channels)
    onset = next((i for i, samples in enumerate(zip(*channels)) if max(map(abs, samples)) >= 0.001), None)
    if peak == 0:
        errors.append("silence")
    if db(tp) > args.peak:
        errors.append("true peak")
    if dc > args.dc:
        errors.append("DC offset")
    if jump > args.jump:
        errors.append("adjacent jump")
    if loop and db(seam) >= args.seam:
        errors.append("loop seam")
    return {
        "path": name,
        "passed": not errors,
        "errors": errors,
        "sample_rate": rate,
        "channels": len(channels),
        "bits": bits,
        "frames": n,
        "duration_s": n / rate,
        "loop": loop,
        "rms": rms,
        "rms_dbfs": db(rms),
        "integrated_lufs": integrated_lufs(channels, rate),
        "sample_peak_dbfs": db(peak),
        "true_peak_dbtp": db(tp),
        "nan_count": nan,
        "inf_count": inf,
        "dc_offset": dc,
        "max_jump": jump,
        "jump_frame": pos,
        "jump_channel": index,
        "loop_seam_dbfs": db(seam) if loop else None,
        "spectral_centroid_hz": centroid(channels, rate),
        "onset_ms": None if onset is None else onset * 1000 / rate,
    }


def verify(paths, args):
    files, expected = set(), {}
    checks, errors = [], []
    for path in paths:
        if path.is_dir():
            found = {p for p in path.rglob("*") if p.is_file() and p.suffix.lower() == ".wav"}
            if not found:
                errors.append(f"No WAV files in {path}")
            files.update(found)
            manifest = path / "CORPUS_MANIFEST.json"
            if manifest.exists():
                try:
                    corpus = json.loads(manifest.read_text(encoding="utf-8"))
                    entries = {path / row["file"]: row for row in corpus["assets"]}
                    if len(entries) != len(corpus["assets"]):
                        errors.append(f"{manifest}: duplicate asset names")
                    depth = {"PCM_S16LE": 16, "PCM_S24LE": 24}.get(corpus["encoding"])
                    if corpus["sample_rate"] != args.rate or depth is None:
                        errors.append(f"{manifest}: unexpected rate or encoding")
                    expected.update({file: (row, depth) for file, row in entries.items()})
                    if found != set(entries):
                        errors.append(f"{path}: inventory mismatch {sorted(map(str, found ^ set(entries)))}")
                except (OSError, ValueError, KeyError, TypeError) as exc:
                    errors.append(f"{manifest}: {exc}")
        else:
            files.add(path)
    mixes = {}
    for path in sorted(files):
        try:
            rate, bits, channels = read_wav(path)
            row, expected_bits = expected.get(path, (None, None))
            stem = path.name.startswith("music_120_stem_")
            loop = args.loop or stem or path.stem.lower().startswith("loop_") or bool(row and row["loop"])
            result = measure(str(path), channels, rate, bits, loop, args)
            if row:
                if hashlib.sha256(path.read_bytes()).hexdigest() != row["sha256"]:
                    result["errors"].append("manifest SHA-256")
                if (len(channels), len(channels[0]), bits) != (row["channels"], row["frames"], expected_bits):
                    result["errors"].append("manifest channels, frames or bits")
            if stem and row:
                if (rate, len(channels), len(channels[0])) != (48000, 2, 384000):
                    result["errors"].append("stem format or length")
                else:
                    if path.parent not in mixes:
                        mixes[path.parent] = ([[0.0] * 384000 for _ in channels], set())
                    mix, names = mixes[path.parent]
                    names.add(path.stem.removeprefix("music_120_stem_"))
                    for i, ch in enumerate(channels):
                        mix[i] = [a + b for a, b in zip(mix[i], ch)]
            result["passed"] = not result["errors"]
            checks.append(result)
        except (OSError, ValueError, KeyError, TypeError, struct.error, ArithmeticError) as exc:
            checks.append({"path": str(path), "passed": False, "errors": [f"Invalid WAV or metadata: {exc}"]})
    mixes_out = []
    for path, (mix, names) in mixes.items():
        if names != {"bass", "drums", "chords", "melody"}:
            errors.append(f"{path}: incomplete 120 BPM stem set")
            continue
        r = measure(str(path / "music_120_mix"), mix, 48000, None, True, args)
        if abs(r["integrated_lufs"] + 16) > 0.1:
            r["errors"].append("summed stem LUFS outside -16 ± 0.1")
        r["passed"] = not r["errors"]
        mixes_out.append(r)
    passed = sum(r["passed"] for r in checks)
    ok = not errors and passed == len(checks) and all(r["passed"] for r in mixes_out)
    return {
        "passed": ok,
        "total": len(checks),
        "passed_files": passed,
        "failed_files": len(checks) - passed,
        "errors": errors,
        "files": checks,
        "mixes": mixes_out,
    }


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("paths", nargs="+", type=Path)
    parser.add_argument("--json", action="store_true", help="Write a single JSON report to stdout")
    parser.add_argument("--loop", action="store_true", help="Check all files for a seamless wrap")
    parser.add_argument("--rate", type=int, default=48000, help="Expected sample rate in Hz (48000)")
    parser.add_argument("--peak", type=float, default=-0.5, help="True peak limit in dBTP (-0.5)")
    parser.add_argument("--dc", type=float, default=0.001, help="Maximum absolute channel mean (0.001)")
    parser.add_argument("--jump", type=float, default=0.5, help="Maximum adjacent step in full scale (0.5)")
    parser.add_argument("--seam", type=float, default=-55, help="Exclusive loop seam limit in dBFS (-55)")
    args = parser.parse_args()
    report = verify(args.paths, args)
    if args.json:
        print(json.dumps(report, indent=2, allow_nan=False))
    else:
        for row in report["files"] + report["mixes"]:
            if row["passed"]:
                print(
                    f"PASS  {row['path']}  {row['integrated_lufs']:.2f} LUFS  "
                    f"{row['true_peak_dbtp']:.2f} dBTP  {row['rms_dbfs']:.2f} dB RMS"
                )
            else:
                print(f"FAIL  {row['path']}  {', '.join(row['errors'])}")
        for error in report["errors"]:
            print("FAIL ", error)
        print(
            f"{report['passed_files']}/{report['total']} files passed. "
            f"Overall {'PASS' if report['passed'] else 'FAIL'}"
        )
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
