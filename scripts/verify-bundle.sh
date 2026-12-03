#!/usr/bin/env bash
# 배포 번들 점검: 아키텍처(유니버설), PDFium 동봉·로드 경로, 코드서명, (Developer ID면) Gatekeeper·공증 스테이플.
# 사용: scripts/verify-bundle.sh <bundle 폴더>   예) target/universal-apple-darwin/release/bundle
#       ADHOC=1 이면 서명·공증 검사를 건너뛴다(인증서 없이 로컬에서 구조만 확인).
set -uo pipefail

BUNDLE="${1:?bundle 폴더}"
APP="$(ls -d "$BUNDLE"/macos/*.app | head -1)"
DMG="$(ls "$BUNDLE"/dmg/*.dmg 2>/dev/null | head -1 || true)"
BIN="$APP/Contents/MacOS/thesentpdf"
LIB="$APP/Contents/Frameworks/libpdfium.dylib"
fail=0
check() { if "$@" >/dev/null 2>&1; then echo "  ok   $DESC"; else echo "  FAIL $DESC"; fail=1; fi; }

echo "== $APP"
DESC="실행 파일이 arm64+x86_64" check bash -c "lipo -archs '$BIN' | grep -q arm64 && lipo -archs '$BIN' | grep -q x86_64"
DESC="Frameworks/libpdfium.dylib 동봉" check test -f "$LIB"
DESC="libpdfium.dylib가 arm64+x86_64" check bash -c "lipo -archs '$LIB' | grep -q arm64 && lipo -archs '$LIB' | grep -q x86_64"
DESC="Info.plist에 PDF 문서 연결" check bash -c "plutil -p '$APP/Contents/Info.plist' | grep -q 'com.adobe.pdf\|pdf'"
DESC="최소 macOS 12.0" check bash -c "plutil -extract LSMinimumSystemVersion raw '$APP/Contents/Info.plist' | grep -q '^12'"
# 프런트엔드는 압축되어 실행 파일에 들어가므로, 같은 빌드의 dist에서 고지 묶음을 확인한다.
DESC="오픈소스 고지 포함(dist)" check bash -c "grep -lqs 'pdfium-binaries' dist/assets/notices-*.js"

if [ "${ADHOC:-0}" != "1" ]; then
  DESC="코드서명 유효(--deep --strict)" check codesign --verify --deep --strict "$APP"
  DESC="Hardened Runtime" check bash -c "codesign -dv '$APP' 2>&1 | grep -q 'flags=.*runtime'"
  DESC="Developer ID 서명" check bash -c "codesign -dv '$APP' 2>&1 | grep -q 'Authority=Developer ID Application'"
  DESC="dylib도 같은 팀으로 서명" check bash -c "[ \"\$(codesign -dv '$LIB' 2>&1 | grep TeamIdentifier)\" = \"\$(codesign -dv '$APP' 2>&1 | grep TeamIdentifier)\" ]"
  DESC="Gatekeeper 통과(app)" check spctl -a -vvv -t exec "$APP"
  DESC="공증 스테이플(app)" check xcrun stapler validate "$APP"
  if [ -n "$DMG" ]; then
    DESC="Gatekeeper 통과(dmg)" check spctl -a -vvv -t install "$DMG"
    DESC="공증 스테이플(dmg)" check xcrun stapler validate "$DMG"
  fi
else
  echo "  (ADHOC=1: 서명·공증 검사 건너뜀)"
fi

# 번들에서 바로 실행해 PDFium이 Frameworks에서 로드되는지(3초 뒤 종료)
LOG="$(mktemp)"
TSP_LOG=info TSP_LOG_STDERR=1 "$BIN" >"$LOG" 2>&1 &
PID=$!
for _ in 1 2 3 4 5 6; do sleep 0.5; grep -q "pdfium" "$LOG" && break; done
sleep 2
kill "$PID" 2>/dev/null; wait "$PID" 2>/dev/null
DESC="번들에서 실행 시 PDFium 시작" check bash -c "! grep -q 'PDFium 시작 실패' '$LOG' && grep -q 'pdfium' '$LOG'"
grep -i "pdfium" "$LOG" | head -2 | sed 's/^/       /'
rm -f "$LOG"

[ "$fail" = 0 ] && echo "모두 통과" || { echo "실패 항목 있음"; exit 1; }
