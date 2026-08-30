#!/usr/bin/env bash
# Stage the MinGW/UCRT64 runtime DLLs next to the Windows exe.
#
# Native MSYS2 builds dynamically link libgfortran / libfftw3f / libstdc++.
# Official SLOCTOP installers are Linux-cross and statically link those, so they
# need no extra DLLs. Our installer does. If they are missing, Windows picks
# whatever libgfortran-5.dll is first on PATH (Elmer, WSJT-X, …) and the first
# FT8 decode heap-corrupts the process (APPCRASH 0xc0000374).
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="$REPO/src-tauri/resources/mingw-runtime"
mkdir -p "$DEST"

BIN="$(dirname "$(command -v gfortran)")"
[ -n "$BIN" ] && [ -d "$BIN" ] || BIN="/ucrt64/bin"
[ -d "$BIN" ] || BIN="C:/msys64/ucrt64/bin"

WANT=(
  libgfortran-5.dll
  libquadmath-0.dll
  libstdc++-6.dll
  libgcc_s_seh-1.dll
  libwinpthread-1.dll
  libfftw3f-3.dll
)

missing=0
for f in "${WANT[@]}"; do
  src="$BIN/$f"
  if [ ! -f "$src" ]; then
    printf '  missing %s (looked in %s)\n' "$f" "$BIN" >&2
    missing=1
    continue
  fi
  cp -f "$src" "$DEST/$f"
done
[ "$missing" = 0 ] || exit 1
printf 'MinGW runtime staged in %s from %s\n' "$DEST" "$BIN"
