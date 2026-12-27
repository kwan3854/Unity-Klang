"""Probe the just-built native pair on its own CI runner."""
import ctypes
import math
from pathlib import Path
import subprocess
import sys
import tempfile

package = Path("Packages/com.kwanjoong.klang").resolve()
platform = sys.argv[1]
library = {
    "macOS": "libaudioplugin_klang.dylib",
    "Linux": "libaudioplugin_klang.so",
    "Windows": "audioplugin_klang.dll",
}[platform]
plugin = package / "Runtime/Plugins" / platform / library
baker = package / "Editor/Tools~" / platform / ("klang-bake.exe" if platform == "Windows" else "klang-bake")
if platform == "macOS":
    for binary in (plugin, baker):
        subprocess.run(["lipo", binary, "-verify_arch", "arm64", "x86_64"], check=True)

native = ctypes.CDLL(str(plugin))
native.klang_capabilities.restype = ctypes.c_uint64
abi = native.klang_abi_version()
bits = native.klang_capabilities()
print(f"{platform} ABI {abi:#010x}, capabilities {bits:#010x}")
if abi != 0x00010001 or bits & 0x07ffffff != 0x07ffffff:
    sys.exit("Missing Klang ABI 1.1 or desktop feature bits")

# The encoder computes its score by decoding the blocks it just wrote.
source = package / "Samples~/FoleyPlayground/Audio/foot_wood_01.wav"
with tempfile.TemporaryDirectory() as folder:
    output = Path(folder) / "wood.adpcm"
    score = float(subprocess.check_output([baker, "encode", source, output, "adpcm"], text=True))
    if not math.isfinite(score) or output.stat().st_size != ((24000 + 504) // 505) * 256:
        sys.exit("ADPCM smoke test failed")
    print(f"{baker.name} encoded and decoded 24,000 samples at {score:.3f} dB SNR")
