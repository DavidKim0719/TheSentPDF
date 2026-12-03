// 주석 도형 계산(순수 함수). 좌표는 페이지 기준 0–1 비율(왼쪽 위 원점).
// 선 굵기·아이콘 크기는 pt이므로 페이지 크기(pt)가 필요한 곳은 인자로 받는다.
import type { AnnotKind, Annotation, PageSize, Point, Quad, Rect } from "../../ipc/api";

/** 메모 아이콘 크기(pt). crates/tsp-annot/src/model.rs의 NOTE_SIZE와 같다. */
export const NOTE_SIZE = 20;

export function quadFromRect(r: Rect): Quad {
  return [
    { x: r.x0, y: r.y0 },
    { x: r.x1, y: r.y0 },
    { x: r.x0, y: r.y1 },
    { x: r.x1, y: r.y1 },
  ];
}

export function rectFromPoints(a: Point, b: Point): Rect {
  return { x0: Math.min(a.x, b.x), y0: Math.min(a.y, b.y), x1: Math.max(a.x, b.x), y1: Math.max(a.y, b.y) };
}

function boundsOf(points: Point[]): Rect {
  let r: Rect = { x0: Infinity, y0: Infinity, x1: -Infinity, y1: -Infinity };
  for (const p of points) {
    r = { x0: Math.min(r.x0, p.x), y0: Math.min(r.y0, p.y), x1: Math.max(r.x1, p.x), y1: Math.max(r.y1, p.y) };
  }
  return r;
}

/** 주석이 차지하는 사각형(선택 표시·클릭 판정용). */
export function annotBounds(a: AnnotKind, page: PageSize): Rect {
  switch (a.type) {
    case "highlight":
    case "underline":
    case "strikeOut":
      return boundsOf(a.quads.flat());
    case "ink": {
      const r = boundsOf(a.strokes.flat());
      const dx = a.width / 2 / page.width;
      const dy = a.width / 2 / page.height;
      return { x0: r.x0 - dx, y0: r.y0 - dy, x1: r.x1 + dx, y1: r.y1 + dy };
    }
    case "square":
    case "circle":
    case "freeText":
      return a.rect;
    case "note":
      return { x0: a.at.x, y0: a.at.y, x1: a.at.x + NOTE_SIZE / page.width, y1: a.at.y + NOTE_SIZE / page.height };
  }
}

function distToSegment(p: Point, a: Point, b: Point): number {
  const vx = b.x - a.x;
  const vy = b.y - a.y;
  const len2 = vx * vx + vy * vy;
  const t = len2 === 0 ? 0 : Math.max(0, Math.min(1, ((p.x - a.x) * vx + (p.y - a.y) * vy) / len2));
  return Math.hypot(p.x - (a.x + t * vx), p.y - (a.y + t * vy));
}

/**
 * 점 `p`(0–1)가 주석 위인지. `tol`은 허용 거리(0–1, 가로 기준).
 * 펜은 획 근처, 빈 사각형·원은 테두리 근처만 맞는 것으로 본다(안쪽 글자를 선택할 수 있게).
 */
export function hitAnnot(a: Annotation, p: Point, page: PageSize, tol: number): boolean {
  const r = annotBounds(a, page);
  const inside = (q: Rect, d = 0) => p.x >= q.x0 - d && p.x <= q.x1 + d && p.y >= q.y0 - d && p.y <= q.y1 + d;
  if (!inside(r, tol)) return false;
  switch (a.type) {
    case "ink": {
      // 가로·세로 비율을 맞춰 거리를 잰다.
      const k = page.height / page.width;
      const s = (q: Point) => ({ x: q.x, y: q.y * k });
      const limit = tol + a.width / 2 / page.width;
      return a.strokes.some((st) =>
        st.length === 1
          ? Math.hypot(st[0].x - p.x, (st[0].y - p.y) * k) <= limit
          : st.slice(1).some((q, i) => distToSegment(s(p), s(st[i]), s(q)) <= limit),
      );
    }
    case "square":
    case "circle": {
      if (a.fill) return true;
      const inner = { x0: r.x0 + tol, y0: r.y0 + tol, x1: r.x1 - tol, y1: r.y1 - tol };
      return !(inner.x0 < inner.x1 && inner.y0 < inner.y1 && inside(inner));
    }
    case "highlight":
    case "underline":
    case "strikeOut":
      return a.quads.some((q) => inside(boundsOf(q), tol / 2));
    default:
      return true;
  }
}

/** 위에 그려진 것(나중에 추가된 것)부터 찾는다. */
export function annotAt(list: Annotation[], page: number, p: Point, size: PageSize, tol: number): Annotation | null {
  for (let i = list.length - 1; i >= 0; i--) {
    const a = list[i];
    if (a.page === page && hitAnnot(a, p, size, tol)) return a;
  }
  return null;
}

const movePoint = (p: Point, dx: number, dy: number): Point => ({ x: p.x + dx, y: p.y + dy });
const moveRect = (r: Rect, dx: number, dy: number): Rect => ({
  x0: r.x0 + dx,
  y0: r.y0 + dy,
  x1: r.x1 + dx,
  y1: r.y1 + dy,
});

/** 주석을 (dx, dy)만큼 옮긴다. */
export function translate<A extends AnnotKind>(a: A, dx: number, dy: number): A {
  switch (a.type) {
    case "highlight":
    case "underline":
    case "strikeOut":
      return { ...a, quads: a.quads.map((q) => q.map((p) => movePoint(p, dx, dy)) as Quad) };
    case "ink":
      return { ...a, strokes: a.strokes.map((s) => s.map((p) => movePoint(p, dx, dy))) };
    case "square":
    case "circle":
    case "freeText":
      return { ...a, rect: moveRect(a.rect, dx, dy) };
    case "note":
      return { ...a, at: movePoint(a.at, dx, dy) };
  }
}

/** 펜 획 단순화(Ramer–Douglas–Peucker). `eps`는 0–1 비율. */
export function simplify(points: Point[], eps: number): Point[] {
  if (points.length < 3) return points;
  let maxD = 0;
  let idx = 0;
  const last = points.length - 1;
  for (let i = 1; i < last; i++) {
    const d = distToSegment(points[i], points[0], points[last]);
    if (d > maxD) {
      maxD = d;
      idx = i;
    }
  }
  if (maxD <= eps) return [points[0], points[last]];
  return [...simplify(points.slice(0, idx + 1), eps).slice(0, -1), ...simplify(points.slice(idx), eps)];
}

/** 주석 종류 이름의 번역 키. 그릴 때 `t()`로 바꾼다. */
export const TYPE_LABEL: Record<AnnotKind["type"], string> = {
  highlight: "annot.types.highlight",
  underline: "annot.types.underline",
  strikeOut: "annot.types.strikeOut",
  ink: "annot.types.ink",
  square: "annot.types.square",
  circle: "annot.types.circle",
  freeText: "annot.types.freeText",
  note: "annot.types.note",
};
