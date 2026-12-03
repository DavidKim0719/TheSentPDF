// 분할 범위 계산(순수 함수). 화면에 보이는 페이지 번호는 1부터, 결과는 0부터.
import { t } from "../../i18n";

/** `n`페이지마다 나눈 묶음. */
export function splitEvery(n: number, pageCount: number): number[][] {
  const size = Math.max(1, Math.floor(n));
  const groups: number[][] = [];
  for (let start = 0; start < pageCount; start += size) {
    groups.push(Array.from({ length: Math.min(size, pageCount - start) }, (_, i) => start + i));
  }
  return groups;
}

/**
 * "1-3, 5, 8-" 같은 범위 목록 → 묶음. 각 쉼표 항목이 파일 하나가 된다.
 * 틀린 곳이 있으면 오류 문구를 돌려준다.
 */
export function parseRanges(text: string, pageCount: number): number[][] | string {
  const parts = text
    .split(/[,，;]/)
    .map((p) => p.trim())
    .filter(Boolean);
  if (parts.length === 0) return t("organize.ranges.empty");
  const groups: number[][] = [];
  for (const part of parts) {
    const m = /^(\d+)?\s*(?:([-~–])\s*(\d+)?)?$/.exec(part);
    if (!m || (!m[1] && !m[3])) return t("organize.ranges.invalid", { part });
    const from = m[1] ? Number(m[1]) : 1;
    const to = m[2] ? (m[3] ? Number(m[3]) : pageCount) : from;
    if (from < 1 || to > pageCount || from > to) return t("organize.ranges.outOfRange", { part, max: pageCount });
    groups.push(Array.from({ length: to - from + 1 }, (_, i) => from - 1 + i));
  }
  return groups;
}

/** 옮긴 뒤 고른 페이지들의 새 번호(src-tauri의 move_pages와 같은 규칙). */
export function movedSelection(selected: number[], to: number): number[] {
  const set = new Set(selected);
  const before = [...Array(to).keys()].filter((i) => !set.has(i)).length;
  return selected.map((_, i) => before + i);
}
