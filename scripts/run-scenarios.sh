#!/usr/bin/env bash
# A단계 시나리오 준비·비교.
#   scripts/run-scenarios.sh prep   # 작업 사본(work/) 만들기
#   scripts/run-scenarios.sh diff   # out/ 에 있는 저장본을 원본과 비교
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
W="${RE_WORK:-$HOME/re-work}/scenarios"
mkdir -p "$W/in" "$W/out" "$W/work" "$W/shots" "$W/diff"

src_of() {
  case "$1" in
    S07|S08) echo pages-10.pdf ;;
    *)       echo basic-ko-en.pdf ;;
  esac
}

case "${1:-diff}" in
  prep)
    cp -n "$ROOT"/tests/corpus/*.pdf "$W/in/" 2>/dev/null || true
    for id in S01 S02 S03 S04 S05 S06 S07 S08 S09 S10 S11 S12; do
      case $id in
        S01) f=long-500.pdf ;; S02) f=encrypted-aes256.pdf ;; *) f=$(src_of $id) ;;
      esac
      cp "$W/in/$f" "$W/work/$id-$f"
    done
    [ -f "$W/in/basic-ko-en.pdf" ] && cp "$W/in/basic-ko-en.pdf" "$W/work/S08-basic-ko-en.pdf"
    echo "작업 사본: $W/work"
    ls "$W/work"
    ;;
  diff)
    found=0
    for id in S05 S06 S07 S08 S09 S10 S11; do
      if [ "$id" = S11 ]; then out="$W/work/S11-basic-ko-en.pdf"; else out="$W/out/$id.pdf"; fi
      [ -f "$out" ] || continue
      if [ "$id" = S11 ] && cmp -s "$out" "$W/in/basic-ko-en.pdf"; then continue; fi
      found=1
      "$ROOT/scripts/qdf-diff.sh" "$W/in/$(src_of $id)" "$out" "$W/diff/$id" > /dev/null
      echo "== $id"
      sed -n '1,40p' "$W/diff/$id/summary.txt"
    done
    [ $found = 1 ] || echo "비교할 저장본이 없습니다: $W/out/<ID>.pdf"
    ;;
  *) echo "usage: $0 prep|diff" >&2; exit 2 ;;
esac
