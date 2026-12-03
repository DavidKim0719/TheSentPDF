#!/usr/bin/env bash
# 성능 예산 측정(개발 문서 10절): 앱 시작 → 프런트엔드 준비 시간, 유휴 메모리.
# 사용: scripts/measure-startup.sh [앱 번들] [반복 수]
#   기본 앱: target/release/bundle/macos/TheSentPDF.app (pnpm tauri build --bundles app)
# 메모리는 앱 프로세스와 WKWebView 웹 콘텐츠 프로세스(따로 뜬다)를 나눠 보고 합도 낸다.
set -euo pipefail

APP="${1:-target/release/bundle/macos/TheSentPDF.app}"
N="${2:-5}"
BIN="$APP/Contents/MacOS/thesentpdf"
[ -x "$BIN" ] || { echo "앱이 없음: $APP"; exit 1; }

# 활동 모니터 "메모리"와 같은 Physical footprint(공유 프레임워크 페이지를 뺀 값). RSS는 공유 페이지까지 세어 부풀려진다.
foot_mb() {
  vmmap --summary "$1" 2>/dev/null | awk '/^Physical footprint:/ {v=$3; u=substr(v,length(v)); n=substr(v,1,length(v)-1);
    if (u=="G") n*=1024; else if (u=="K") n/=1024; printf "%.0f", n}'
}
webcontent_pids() {
  # 앱 실행 뒤 새로 뜬 WebContent 프로세스(이 앱의 것)
  pgrep -f "com.apple.WebKit.WebContent" | while read -r p; do
    started=$(ps -o lstart= -p "$p" 2>/dev/null | xargs -I{} date -j -f "%a %b %d %T %Y" "{}" +%s 2>/dev/null || echo 0)
    [ "$started" -ge "$1" ] && echo "$p"
  done
}

times=()
for i in $(seq 1 "$N"); do
  LOG="$(mktemp)"
  t0=$(python3 -c 'import time; print(time.time())')
  epoch=$(date +%s)
  TSP_LOG=info TSP_LOG_STDERR=1 "$BIN" >"$LOG" 2>&1 &
  PID=$!
  until grep -q "frontend ready" "$LOG"; do
    sleep 0.01
    if ! kill -0 "$PID" 2>/dev/null; then echo "앱이 끝났음"; cat "$LOG"; exit 1; fi
  done
  t1=$(python3 -c 'import time; print(time.time())')
  ms=$(python3 -c "print(round(($t1-$t0)*1000))")
  times+=("$ms")
  if [ "$i" = "$N" ]; then
    sleep 5 # 유휴 상태가 되게
    app=$(foot_mb "$PID")
    web=0
    for p in $(webcontent_pids "$epoch"); do m=$(foot_mb "$p"); web=$((web + ${m:-0})); done
    echo "유휴 메모리(Physical footprint): 앱 ${app}MB + 웹 콘텐츠 ${web}MB = $((app + web))MB (예산 150MB)"
  fi
  kill "$PID" 2>/dev/null; wait "$PID" 2>/dev/null || true
  rm -f "$LOG"
  sleep 1
done
sorted=$(printf '%s\n' "${times[@]}" | sort -n | tr '\n' ' ')
median=$(printf '%s\n' "${times[@]}" | sort -n | awk '{a[NR]=$1} END {print a[int((NR+1)/2)]}')
echo "시작 → 프런트엔드 준비: ${sorted}ms, 중앙값 ${median}ms (예산 800ms, 첫 회는 디스크 캐시 영향)"
