#!/usr/bin/env bash
# PDFium 사전 빌드(bblanchon/pdfium-binaries)를 받아 유니버설 dylib로 묶는다.
# 태그를 고정해 빌드를 재현 가능하게 한다. 갱신할 때는 PDFIUM_TAG만 바꾼다.
set -euo pipefail

PDFIUM_TAG="${PDFIUM_TAG:-chromium/8193}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="$ROOT/vendor/pdfium"
BASE="https://github.com/bblanchon/pdfium-binaries/releases/download/$PDFIUM_TAG"

if [ -f "$DEST/libpdfium.dylib" ] && [ "$(cat "$DEST/TAG" 2>/dev/null)" = "$PDFIUM_TAG" ]; then
  echo "PDFium $PDFIUM_TAG 이미 있음: $DEST/libpdfium.dylib"
  exit 0
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
for arch in arm64 x64; do
  curl -fsSL -o "$TMP/$arch.tgz" "$BASE/pdfium-mac-$arch.tgz"
  mkdir -p "$TMP/$arch"
  tar xzf "$TMP/$arch.tgz" -C "$TMP/$arch"
done

mkdir -p "$DEST"
lipo -create "$TMP/arm64/lib/libpdfium.dylib" "$TMP/x64/lib/libpdfium.dylib" -output "$DEST/libpdfium.dylib"
cp "$TMP/arm64/LICENSE" "$DEST/LICENSE" 2>/dev/null || true
# PDFium과 그 안에 든 서드파티(FreeType, libjpeg-turbo, zlib 등)의 라이선스: 앱 오픈소스 고지에 쓴다.
rm -rf "$DEST/licenses"
cp -R "$TMP/arm64/licenses" "$DEST/licenses" 2>/dev/null || true
echo "$PDFIUM_TAG" > "$DEST/TAG"
lipo -info "$DEST/libpdfium.dylib"
