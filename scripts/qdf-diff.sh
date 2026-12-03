#!/usr/bin/env bash
# 두 PDF를 qpdf QDF(사람이 읽을 수 있는 정규화 형식)로 펼쳐 객체 단위로 비교한다.
# 용도: 같은 입력을 PDFgear(또는 TheSentPDF)로 편집·저장한 결과가 원본과 무엇이 다른지 기록 (로컬 docs/re/ 사양의 "관찰" 근거)
#
# 사용: scripts/qdf-diff.sh 원본.pdf 저장본.pdf [출력디렉터리]
# 결과: <출력>/a.qdf, <출력>/b.qdf, <출력>/diff.txt, <출력>/summary.txt
set -euo pipefail

if [[ $# -lt 2 ]]; then
  echo "usage: $0 original.pdf saved.pdf [outdir]" >&2
  exit 2
fi

A="$1"; B="$2"
OUT="${3:-$(mktemp -d -t qdfdiff)}"
mkdir -p "$OUT"

command -v qpdf >/dev/null || { echo "qpdf가 필요합니다: brew install qpdf" >&2; exit 1; }

# --qdf: 객체를 풀어 쓰고 스트림을 압축 해제, --object-streams=disable: 객체 스트림을 개별 객체로
qpdf --qdf --object-streams=disable --decode-level=generalized "$A" "$OUT/a.qdf"
qpdf --qdf --object-streams=disable --decode-level=generalized "$B" "$OUT/b.qdf"

diff -u "$OUT/a.qdf" "$OUT/b.qdf" > "$OUT/diff.txt" || true

{
  echo "# qdf-diff 요약"
  echo "원본: $A ($(stat -f%z "$A") bytes)"
  echo "저장본: $B ($(stat -f%z "$B") bytes)"
  echo
  echo "## 증분 저장 여부"
  # 증분 저장이면 원본 바이트가 저장본 앞부분에 그대로 남고 %%EOF가 2개 이상이다
  echo "원본 %%EOF 개수: $(grep -ac '%%EOF' "$A" || true)"
  echo "저장본 %%EOF 개수: $(grep -ac '%%EOF' "$B" || true)"
  if cmp -s "$A" "$B"; then
    echo "판정: 두 파일이 바이트 단위로 같음 (변경 없음)"
  elif [[ $(stat -f%z "$B") -gt $(stat -f%z "$A") ]] && cmp -s -n "$(stat -f%z "$A")" "$A" "$B"; then
    echo "판정: 저장본이 원본 바이트로 시작하고 뒤에 덧붙음 → 증분 저장으로 보임"
  else
    echo "판정: 원본 바이트가 보존되지 않음 → 전체 재작성으로 보임"
  fi
  echo
  echo "## 문서 정보 (저장본)"
  qpdf --show-npages "$B" | sed 's/^/페이지 수: /'
  grep -aoE '/(Producer|Creator) \([^)]*\)' "$OUT/b.qdf" | sort -u || true
  echo
  echo "## 저장본에 등장한 주석 유형"
  grep -aoE '/Subtype /(Text|Link|FreeText|Line|Square|Circle|Polygon|PolyLine|Highlight|Underline|Squiggly|StrikeOut|Stamp|Caret|Ink|Popup|FileAttachment|Widget|Watermark|Redact)\b' "$OUT/b.qdf" | sort | uniq -c || true
  echo
  echo "## 저장본의 글꼴"
  grep -aoE '/BaseFont /[A-Za-z0-9+_-]+' "$OUT/b.qdf" | sort | uniq -c || true
  echo
  echo "## diff 규모"
  echo "추가 줄: $(grep -c '^+[^+]' "$OUT/diff.txt" || true), 삭제 줄: $(grep -c '^-[^-]' "$OUT/diff.txt" || true)"
} > "$OUT/summary.txt"

cat "$OUT/summary.txt"
echo
echo "전체 diff: $OUT/diff.txt"
