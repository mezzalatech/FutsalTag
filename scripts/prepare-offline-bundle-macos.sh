#!/usr/bin/env bash
set -euo pipefail

export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN_DIR="$REPO_ROOT/src-tauri/resources/bin-macos"
WHISPER_DIR="$REPO_ROOT/src-tauri/resources/whisper-macos"

mkdir -p "$BIN_DIR" "$WHISPER_DIR"
rm -f "$BIN_DIR"/*.dylib "$WHISPER_DIR"/*.dylib

for tool in ffmpeg ffprobe; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "Error: '$tool' tidak ditemukan di PATH. Jalankan: brew install ffmpeg" >&2
    exit 1
  fi
done

WHISPER_BIN=""
for cand in whisper-cli whisper-cpp; do
  if command -v "$cand" >/dev/null 2>&1; then
    WHISPER_BIN="$(command -v "$cand")"
    break
  fi
done

if [ -z "$WHISPER_BIN" ]; then
  echo "Error: 'whisper-cli' tidak ditemukan. Jalankan: brew install whisper-cpp" >&2
  exit 1
fi

FFMPEG_BIN="$(command -v ffmpeg)"
FFPROBE_BIN="$(command -v ffprobe)"

python3 - "$BIN_DIR" "$FFMPEG_BIN" "$FFPROBE_BIN" "$WHISPER_DIR" "$WHISPER_BIN" <<'PY'
from __future__ import annotations
import os
import shutil
import subprocess
import sys

def get_rpaths(macho_path: str, orig_dir: str) -> list[str]:
    out = subprocess.check_output(["otool", "-l", macho_path], text=True)
    lines = out.splitlines()
    rpaths = []
    for i, line in enumerate(lines):
        if "cmd LC_RPATH" in line:
            for j in range(i + 1, min(i + 6, len(lines))):
                s = lines[j].strip()
                if s.startswith("path "):
                    rp = s.split(" ", 1)[1].rsplit(" (", 1)[0]
                    rp = rp.replace("@loader_path", orig_dir).replace("@executable_path", orig_dir)
                    rpaths.append(rp)
                    break
    return rpaths

def get_deps(macho_path: str) -> list[str]:
    out = subprocess.check_output(["otool", "-L", macho_path], text=True)
    deps = []
    for line in out.splitlines()[1:]:
        s = line.strip()
        if not s:
            continue
        dep = s.split(" (", 1)[0]
        deps.append(dep)
    return deps

def resolve_dep(dep: str, referrer_orig_path: str, exec_orig_dir: str, rpaths: list[str]) -> str | None:
    if dep.startswith("/System/") or dep.startswith("/usr/lib/"):
        return None
    orig_dir = os.path.dirname(referrer_orig_path)
    candidates = []
    if dep.startswith("@loader_path/"):
        candidates.append(os.path.join(orig_dir, dep[len("@loader_path/"):]))
    elif dep.startswith("@executable_path/"):
        candidates.append(os.path.join(exec_orig_dir, dep[len("@executable_path/"):]))
    elif dep.startswith("@rpath/"):
        rel = dep[len("@rpath/"):]
        for rp in rpaths + [
            orig_dir,
            os.path.join(orig_dir, "../lib"),
            exec_orig_dir,
            os.path.join(exec_orig_dir, "../lib"),
            "/opt/homebrew/lib",
            "/usr/local/lib",
        ]:
            candidates.append(os.path.join(rp, rel))
    else:
        candidates.append(dep)
    for cand in candidates:
        if os.path.exists(cand):
            return os.path.realpath(cand)
    raise RuntimeError(f"Tidak bisa menemukan dylib '{dep}' yang dibutuhkan oleh {referrer_orig_path}")

def bundle_macho_dir(dest_dir: str, entries: list[tuple[str, str]]) -> None:
    real_to_name: dict[str, str] = {}
    used_names: set[str] = set()
    queue: list[tuple[str, str, bool]] = []
    exec_dirs: dict[str, str] = {}

    for out_name, src_path in entries:
        src_real = os.path.realpath(src_path)
        dst_path = os.path.join(dest_dir, out_name)
        shutil.copy2(src_real, dst_path)
        os.chmod(dst_path, 0o755)
        used_names.add(out_name)
        queue.append((dst_path, src_real, False))
        exec_dirs[dst_path] = os.path.dirname(src_real)

    all_targets: list[str] = [os.path.join(dest_dir, n) for n, _ in entries]
    while queue:
        dst_path, orig_real, is_dylib = queue.pop(0)
        exec_dir = exec_dirs.get(dst_path, os.path.dirname(orig_real))
        rpaths = get_rpaths(orig_real, os.path.dirname(orig_real))
        deps = get_deps(orig_real)
        if is_dylib:
            subprocess.check_call(["install_name_tool", "-id", f"@loader_path/{os.path.basename(dst_path)}", dst_path])
        # Skip first line for dylibs if it matches its own LC_ID_DYLIB
        for idx, dep in enumerate(deps):
            if is_dylib and idx == 0 and os.path.basename(dep) == os.path.basename(orig_real) and not dep.startswith("/"):
                continue
            dep_real = resolve_dep(dep, orig_real, exec_dir, rpaths)
            if dep_real is None:
                continue
            if dep_real == orig_real:
                continue
            canon_name = real_to_name.get(dep_real)
            if canon_name is None:
                canon_name = os.path.basename(dep)
                if canon_name in used_names:
                    canon_name = os.path.basename(dep_real)
                if canon_name in used_names:
                    raise RuntimeError(f"Konflik nama dylib di {dest_dir}: {canon_name} ({dep_real})")
                used_names.add(canon_name)
                real_to_name[dep_real] = canon_name
                dep_dst = os.path.join(dest_dir, canon_name)
                shutil.copy2(dep_real, dep_dst)
                os.chmod(dep_dst, 0o755)
                queue.append((dep_dst, dep_real, True))
                exec_dirs[dep_dst] = exec_dir
                all_targets.append(dep_dst)
            if dep != f"@loader_path/{canon_name}":
                subprocess.check_call(["install_name_tool", "-change", dep, f"@loader_path/{canon_name}", dst_path])

    for target in all_targets:
        subprocess.check_call(["codesign", "--force", "--sign", "-", target], stderr=subprocess.DEVNULL)
        out = subprocess.check_output(["otool", "-L", target], text=True)
        for line in out.splitlines()[1:]:
            ref = line.strip().split(" (", 1)[0]
            if ref.startswith("/opt/homebrew/") or ref.startswith("/usr/local/") or ref.startswith("@rpath/") or ref.startswith("@executable_path/"):
                raise RuntimeError(f"Relokasi dylib tidak lengkap pada {target}: masih merujuk {ref}")

bin_dir, ffmpeg_bin, ffprobe_bin, whisper_dir, whisper_bin = sys.argv[1:6]
bundle_macho_dir(bin_dir, [("ffmpeg", ffmpeg_bin), ("ffprobe", ffprobe_bin)])
bundle_macho_dir(whisper_dir, [("whisper-cli", whisper_bin)])
print(f"Relokasi dylib selesai: {bin_dir} & {whisper_dir}")
PY

"$BIN_DIR/ffmpeg" -version >/dev/null
"$BIN_DIR/ffprobe" -version >/dev/null
"$WHISPER_DIR/whisper-cli" --help >/dev/null

REQUIRED=(
  "src-tauri/resources/models/yolox_s.onnx"
  "src-tauri/resources/models/u2netp.onnx"
  "src-tauri/resources/models/ggml-base-q5_1.bin"
  "src-tauri/resources/whisper-macos/whisper-cli"
  "src-tauri/resources/bin-macos/ffmpeg"
  "src-tauri/resources/bin-macos/ffprobe"
)

for rel in "${REQUIRED[@]}"; do
  full="$REPO_ROOT/$rel"
  if [ ! -f "$full" ]; then
    echo "Error: Aset offline macOS wajib tidak ditemukan: $full" >&2
    exit 1
  fi
  size="$(wc -c < "$full" | tr -d ' ')"
  printf "OK  %-54s %12s bytes\n" "$rel" "$size"
done
