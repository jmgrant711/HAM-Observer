#!/usr/bin/env bash
# Stage the DeepCW AI CW model into src-tauri/resources/deepcw/ so a Windows
# installer ships a working decoder. The weights are AGPL-3.0 © e04 and are
# NOT committed (see src-tauri/.gitignore). Official SLOCTOP publishes the
# already-folded pair as a build-asset release; we download that instead of
# re-running onnx-simplifier.
#
#   ./scripts/fetch-deepcw.sh        # idempotent; skips if already staged
set -euo pipefail

TAG=deepcw-model-v1
BASE="https://github.com/kd9taw/Nexus/releases/download/${TAG}"
ONNX_SHA=a7b3b4aa2610d3e88b8c7d4420eceee31be2d0ae595b3413264334f3ffb1eab5
JSON_SHA=b4342157b90229ee7380e165f3d8036179b80d1e6ae02f2557388b7fcd558c01

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="$REPO/src-tauri/resources/deepcw"

sha_of() {
  if command -v sha256sum >/dev/null; then
    sha256sum "$1" | awk '{print $1}'
  else
    # MSYS2 / Windows: certutil prints "SHA256 hash of file: <hex>"
    certutil -hashfile "$1" SHA256 | awk 'NR==2 {print tolower($0)}' | tr -d '\r'
  fi
}

staged() {
  [ -s "$DEST/model.onnx" ] && [ -s "$DEST/model.onnx.json" ] || return 1
  [ "$(sha_of "$DEST/model.onnx")" = "$ONNX_SHA" ] || return 1
  [ "$(sha_of "$DEST/model.onnx.json")" = "$JSON_SHA" ] || return 1
  return 0
}

if staged; then
  echo "DeepCW model already staged at $DEST"
  exit 0
fi

mkdir -p "$DEST"
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
echo "Downloading DeepCW model (${TAG})…"
get() {
  local url="$1" out="$2"
  (command -v curl >/dev/null && curl -fsSL -o "$out" "$url") || wget -qO "$out" "$url"
}
get "$BASE/model.onnx" "$tmp/model.onnx"
get "$BASE/model.onnx.json" "$tmp/model.onnx.json"

got_onnx=$(sha_of "$tmp/model.onnx")
got_json=$(sha_of "$tmp/model.onnx.json")
[ "$got_onnx" = "$ONNX_SHA" ] || { echo "DeepCW model.onnx sha256 mismatch: $got_onnx" >&2; exit 1; }
[ "$got_json" = "$JSON_SHA" ] || { echo "DeepCW model.onnx.json sha256 mismatch: $got_json" >&2; exit 1; }

cp "$tmp/model.onnx" "$DEST/model.onnx"
cp "$tmp/model.onnx.json" "$DEST/model.onnx.json"
echo "DeepCW model staged at $DEST ($(wc -c < "$DEST/model.onnx") bytes)"
