// 텍스트 선택 계산. 좌표는 모두 페이지 기준 0–1 비율(왼쪽 위 원점).
// Rust(crates/tsp-text)와 같은 규칙: 글자 인덱스는 코드 포인트 단위, 범위는 [start, end).
import type { PageText, Rect } from "../../ipc/api";

/** 코드 포인트 배열로 바꾼 페이지 텍스트. JS 문자열 인덱스(UTF-16)와 섞이지 않게 한다. */
export interface LoadedText {
  chars: string[];
  boxes: Rect[];
}

export function toLoaded(t: PageText): LoadedText {
  return { chars: Array.from(t.text), boxes: t.boxes };
}

export interface Caret {
  page: number;
  index: number;
}

export function compareCaret(a: Caret, b: Caret): number {
  return a.page - b.page || a.index - b.index;
}

const isEmpty = (r: Rect) => r.x1 <= r.x0 || r.y1 <= r.y0;

/**
 * 점 (x, y)에 해당하는 캐럿 위치. 글자 위면 가운데를 기준으로 앞/뒤를 고르고,
 * 빈 곳이면 가장 가까운 줄의 가장 가까운 글자를 쓴다(세로 거리를 더 무겁게 본다).
 * 텍스트가 없으면 null.
 */
export function hitTest(t: LoadedText, x: number, y: number): number | null {
  let best = -1;
  let bestScore = Infinity;
  for (let i = 0; i < t.boxes.length; i++) {
    const r = t.boxes[i];
    if (isEmpty(r)) continue;
    const dx = x < r.x0 ? r.x0 - x : x > r.x1 ? x - r.x1 : 0;
    const dy = y < r.y0 ? r.y0 - y : y > r.y1 ? y - r.y1 : 0;
    const score = dy * 8 + dx;
    if (score < bestScore) {
      bestScore = score;
      best = i;
      if (score === 0) break;
    }
  }
  if (best < 0) return null;
  const r = t.boxes[best];
  return x > (r.x0 + r.x1) / 2 ? best + 1 : best;
}

function sameLine(a: Rect, b: Rect): boolean {
  const overlap = Math.min(a.y1, b.y1) - Math.max(a.y0, b.y0);
  return overlap > 0.5 * Math.min(a.y1 - a.y0, b.y1 - b.y0);
}

/** 글자 범위를 줄 단위 사각형으로 합친다. */
export function rangeRects(t: LoadedText, start: number, end: number): Rect[] {
  const out: Rect[] = [];
  for (let i = Math.max(0, start); i < Math.min(end, t.boxes.length); i++) {
    const r = t.boxes[i];
    if (isEmpty(r)) continue;
    const last = out[out.length - 1];
    if (last && sameLine(last, r)) {
      out[out.length - 1] = {
        x0: Math.min(last.x0, r.x0),
        y0: Math.min(last.y0, r.y0),
        x1: Math.max(last.x1, r.x1),
        y1: Math.max(last.y1, r.y1),
      };
    } else {
      out.push({ ...r });
    }
  }
  return out;
}

/** 복사용 문자열. PDFium이 넣은 \r\n은 \n으로 바꾼다. */
export function copyText(t: LoadedText, start: number, end: number): string {
  return t.chars.slice(Math.max(0, start), end).join("").replace(/\r\n?/g, "\n");
}

/** 선택이 걸친 페이지마다 [start, end) 범위. */
export function selectionRanges(
  anchor: Caret,
  focus: Caret,
  lengthOf: (page: number) => number,
): { page: number; start: number; end: number }[] {
  const [a, b] = compareCaret(anchor, focus) <= 0 ? [anchor, focus] : [focus, anchor];
  const out = [];
  for (let p = a.page; p <= b.page; p++) {
    const start = p === a.page ? a.index : 0;
    const end = p === b.page ? b.index : lengthOf(p);
    if (end > start) out.push({ page: p, start, end });
  }
  return out;
}
