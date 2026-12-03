import { describe, expect, it } from "vitest";
import type { Rect } from "../../ipc/api";
import { copyText, hitTest, rangeRects, selectionRanges, toLoaded, type LoadedText } from "./geometry";

/** 한 줄에 글자를 0.01 폭으로 늘어놓는다. 줄 사이에는 위치 없는 \r\n. */
function page(lines: string[]): LoadedText {
  let text = "";
  const boxes: Rect[] = [];
  lines.forEach((line, row) => {
    if (row > 0) {
      text += "\r\n";
      boxes.push({ x0: 0, y0: 0, x1: 0, y1: 0 }, { x0: 0, y0: 0, x1: 0, y1: 0 });
    }
    Array.from(line).forEach((ch, col) => {
      text += ch;
      const x = col * 0.01;
      const y = row * 0.05;
      boxes.push({ x0: x, y0: y, x1: x + 0.01, y1: y + 0.02 });
    });
  });
  return toLoaded({ text, boxes });
}

describe("geometry", () => {
  const t = page(["한글 abc", "😀둘째"]);

  it("keeps code points aligned with boxes", () => {
    expect(t.chars.length).toBe(t.boxes.length);
    expect(t.chars).toContain("😀");
  });

  it("hit-tests before/after a glyph centre", () => {
    expect(hitTest(t, 0.001, 0.01)).toBe(0);
    expect(hitTest(t, 0.009, 0.01)).toBe(1);
    // 줄 오른쪽 빈 곳 → 그 줄의 끝
    expect(hitTest(t, 0.5, 0.01)).toBe(6);
    // 두 줄 사이에서는 가까운 줄
    expect(hitTest(t, 0.0, 0.045)).toBe(8);
  });

  it("copies across lines with \\n", () => {
    expect(copyText(t, 3, 10)).toBe("abc\n😀둘");
  });

  it("merges rects per line", () => {
    const rects = rangeRects(t, 1, t.chars.length);
    expect(rects).toHaveLength(2);
    expect(rects[0].x0).toBeCloseTo(0.01);
    expect(rects[0].x1).toBeCloseTo(0.06);
  });

  it("splits a multi-page selection regardless of drag direction", () => {
    const len = () => 10;
    const fwd = selectionRanges({ page: 1, index: 7 }, { page: 3, index: 2 }, len);
    const back = selectionRanges({ page: 3, index: 2 }, { page: 1, index: 7 }, len);
    expect(fwd).toEqual(back);
    expect(fwd).toEqual([
      { page: 1, start: 7, end: 10 },
      { page: 2, start: 0, end: 10 },
      { page: 3, start: 0, end: 2 },
    ]);
  });

  it("returns null on a page without text", () => {
    expect(hitTest(toLoaded({ text: "", boxes: [] }), 0.5, 0.5)).toBeNull();
  });
});
