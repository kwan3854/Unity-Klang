#!/usr/bin/env bash
# Build from the checkout containing this script, even when called from elsewhere.
if [ -n "${ZSH_VERSION:-}" ]; then exec bash "$0" "$@"; fi
set -euo pipefail
cd "$(dirname "$0")/.."

check=false
tools=false
universal=auto
for arg in "$@"; do
  case "$arg" in
    --check) check=true ;;
    --tools) tools=true ;;
    --universal) universal=true ;;
    -h|--help)
      echo "Usage: scripts/build-native.sh [--check] [--universal] [--tools]"
      echo "Run Clippy and tests first with --check. A Mac with both Rust targets builds a universal"
      echo "library; --universal makes a missing target an error. --tools also builds klang-bake, the"
      echo "tool of the Editor, into Editor/Tools~."
      exit 0 ;;
    *) echo "Unknown option: $arg (try --help)" >&2; exit 2 ;;
  esac
done

[[ -f native/Cargo.toml ]] || { echo "Missing native/Cargo.toml" >&2; exit 1; }
[[ -f Packages/com.kwanjoong.klang/package.json ]] || { echo "Missing Klang UPM package" >&2; exit 1; }
host=$(rustc -vV | tr -d '\r' | awk '/^host:/ {print $2}')
targets=("$host")
if [[ "$host" == *-apple-darwin ]]; then
  both=(aarch64-apple-darwin x86_64-apple-darwin)
  missing=()
  for target in "${both[@]}"; do
    [[ -d "$(rustc --target "$target" --print target-libdir)" ]] || missing+=("$target")
  done
  if [[ ${#missing[@]} == 0 ]]; then
    targets=("${both[@]}")
  elif [[ $universal == true ]]; then
    echo "Missing macOS Rust target. Run: rustup target add ${missing[*]}" >&2
    exit 1
  fi
elif [[ $universal == true ]]; then
  echo "--universal requires macOS" >&2
  exit 2
fi

# One library holds the Unity effects and the whole C ABI. Two copies would mean two engine tables.
# Cargo reports its actual path, including CARGO_TARGET_DIR.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
(
  cd native
  if $check; then
    cargo clippy --workspace -- -D warnings
    cargo test --workspace
  fi
  export CARGO_PROFILE_RELEASE_STRIP=symbols
  # Panic messages name source files. Do not ship the folders of this machine with them. The encoded
  # variable allows spaces in a path.
  sources=$PWD
  registry=${CARGO_HOME:-$HOME/.cargo}
  if command -v cygpath > /dev/null; then
    sources=$(cygpath -w "$sources")
    registry=$(cygpath -w "$registry")
  fi
  read -ra flags <<< "${RUSTFLAGS:-}"
  flags+=("--remap-path-prefix=$sources=klang" "--remap-path-prefix=$registry=cargo")
  CARGO_ENCODED_RUSTFLAGS=$(IFS=$'\037'; echo "${flags[*]}")
  export CARGO_ENCODED_RUSTFLAGS
  for target in "${targets[@]}"; do
    cargo build --locked --release -p klang-unity-plugin --target "$target" \
      --message-format=json-render-diagnostics > "$work/$target.jsonl"
    # On its own, so that the library is the same with and without the tool.
    if $tools; then
      cargo build --locked --release -p klang-bake --target "$target" \
        --message-format=json-render-diagnostics > "$work/$target.tools.jsonl"
    fi
  done
)

"${PYTHON:-python3}" - "$work" "${targets[@]}" <<'PY'
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import uuid

work = Path(sys.argv[1])
targets = sys.argv[2:]
host = targets[0]
if host.endswith("-apple-darwin"):
    platform, editor_os, player, prefix, ext = "macOS", "OSX", "OSXUniversal", "lib", ".dylib"
elif host.startswith("x86_64-unknown-linux-"):
    platform, editor_os, player, prefix, ext = "Linux", "Linux", "Linux64", "lib", ".so"
elif host.startswith("x86_64-pc-windows-"):
    platform, editor_os, player, prefix, ext = "Windows", "Windows", "Win64", "", ".dll"
else:
    sys.exit(f"Unsupported Unity desktop target: {host}")

cpu = "ARM64" if host.startswith("aarch64-") else "x86_64"
if len(targets) == 2:
    cpu = "AnyCPU"

package = Path("Packages/com.kwanjoong.klang")
runtime = package / "Runtime"
plugins = runtime / "Plugins" / platform
name = "audioplugin_klang"

def built(log, crate, kind):
    """The files of one crate, one per target."""
    files = []
    for target in targets:
        for line in (work / f"{target}{log}").read_text(encoding="utf-8").splitlines():
            item = json.loads(line)
            if item["reason"] != "compiler-artifact" or kind not in item["target"]["crate_types"]:
                continue
            if Path(item["manifest_path"]).parent.name == crate:
                files.extend(f for f in item["filenames"] if kind == "bin" or f.endswith(ext))
    files = [f for f in files if not f.endswith((".pdb", ".dSYM", ".dwp"))]
    if len(files) != len(targets):
        sys.exit(f"Expected one file per target from native/{crate}, got {files}")
    return files

def merge(files, staged):
    if len(files) == 2:
        subprocess.run(["lipo", "-create", *files, "-output", staged], check=True)
    else:
        shutil.copy2(files[0], staged)

def sign(staged):
    subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", staged], check=True)

def refuse_local_paths(staged):
    contents = staged.read_bytes()
    for folder in {str(Path.home()), os.getcwd()}:
        if folder.encode() in contents:
            sys.exit(f"{staged.name} contains the local path {folder}")

artifacts = built(".jsonl", "klang-unity-plugin", "cdylib")

def write_meta(path, body):
    meta = Path(str(path) + ".meta")
    if meta.exists():
        match = re.search(r"^guid: ([0-9a-fA-F]{32})$", meta.read_text(), re.M)
        if not match:
            sys.exit(f"Invalid GUID in {meta}")
        guid = match[1]
    else:
        guid = uuid.uuid5(uuid.NAMESPACE_URL, path.as_posix()).hex
    meta.write_bytes(f"fileFormatVersion: 2\nguid: {guid}\n{body}".encode("utf-8"))

def plugin_meta(path):
    # Unity finds audio effects only in plugins that load on startup.
    write_meta(path, f"""PluginImporter:
  externalObjects: {{}}
  serializedVersion: 2
  iconMap: {{}}
  executionOrder: {{}}
  defineConstraints: []
  isPreloaded: 1
  isOverridable: 0
  isExplicitlyReferenced: 0
  validateReferences: 1
  platformData:
  - first:
      Any:
    second:
      enabled: 0
      settings: {{}}
  - first:
      Editor: Editor
    second:
      enabled: 1
      settings:
        CPU: {cpu}
        DefaultValueInitialized: true
        OS: {editor_os}
  - first:
      Standalone: {player}
    second:
      enabled: 1
      settings:
        CPU: {cpu}
""")

for directory in (runtime, plugins.parent, plugins):
    directory.mkdir(exist_ok=True)
    if not directory.with_suffix(".meta").exists():
        write_meta(directory, "folderAsset: yes\nDefaultImporter: {}\n")

dest = plugins / f"{prefix}{name}{ext}"
staged = work / dest.name
merge(artifacts, staged)
if platform == "macOS":
    # The linker writes the build folder into the library's own name.
    subprocess.run(["install_name_tool", "-id", f"@rpath/{dest.name}", staged], check=True)
    sign(staged)

# Every function of the C header, the bridge to the Unity mixer, and Unity's entry point. A function
# that is missing here would only fail in a game, at its first call.
header = Path("native/klang-ffi/include/klang.h").read_text(encoding="utf-8")
header = re.sub(r"/\*.*?\*/|//[^\n]*", "", header, flags=re.S)
bridge = Path("native/klang-unity-plugin/src/lib.rs").read_text(encoding="utf-8")
engine_calls = set(re.findall(r"\b(klang_[a-z0-9_]+)\s*\(", header))
bridge_calls = set(re.findall(r'^pub (?:unsafe )?extern "C" fn (\w+)', bridge, re.M))
wanted = engine_calls | bridge_calls | {"UnityGetAudioEffectDefinitions"}

contents = staged.read_bytes()
if platform == "macOS":
    slices = [["-arch", "arm64" if t.startswith("aarch64-") else "x86_64"] for t in targets]
    listings = [subprocess.check_output(["nm", "-gU", *s, staged], text=True) for s in slices]
    exported = [{line.split()[-1].removeprefix("_") for line in text.splitlines() if line.strip()} for text in listings]
elif platform == "Linux":
    listing = subprocess.check_output(["nm", "-D", "--defined-only", staged], text=True)
    exported = [{line.split()[-1].split("@")[0] for line in listing.splitlines() if line.strip()}]
else:
    exported = [{f for f in wanted if b"\0" + f.encode() + b"\0" in contents}]
for names in exported:
    if absent := sorted(wanted - names):
        sys.exit(f"{dest.name} does not export {', '.join(absent)}")

refuse_local_paths(staged)

# A rename, so an Editor that has the old library loaded keeps running with it.
partial = plugins / f".{dest.name}"
shutil.copy2(staged, partial)
partial.replace(dest)
plugin_meta(dest)
print(f"Staged {dest} ({cpu}, {len(contents):,} bytes, {len(wanted)} functions)")

# Unity ignores folders that end with ~, so the tool needs no .meta file and cannot reach a player.
if (work / f"{host}.tools.jsonl").exists():
    tool = work / ("klang-bake.exe" if platform == "Windows" else "klang-bake")
    merge(built(".tools.jsonl", "klang-bake", "bin"), tool)
    if platform == "macOS":
        sign(tool)
    refuse_local_paths(tool)
    folder = package / "Editor/Tools~" / platform
    folder.mkdir(parents=True, exist_ok=True)
    shutil.copy2(tool, folder / f".{tool.name}")
    (folder / f".{tool.name}").replace(folder / tool.name)
    print(f"Staged {folder / tool.name} ({cpu}, {tool.stat().st_size:,} bytes)")
PY
