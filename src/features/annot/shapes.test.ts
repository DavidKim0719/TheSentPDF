import { describe, expect, it } from "vitest";
import type { Annotation, AnnotKind } from "../../ipc/api";
import { annotAt, annotBounds, hitAnnot, quadFromRect, simplify, translate } from "./shapes";

const page = { width: 600, height: 800 };

function annot(kind: AnnotKind, id = "a"): Annotation {
  return { ...kind, id, page: 0, color: { r: 1, g: 0, b: 0 }, opacity: 1, contents: "", author: null };
}

describe("annotBounds", () => {
  it("note icon spans NOTE_SIZE points", () => {
    const r = annotBounds({ type: "note", at: { x: 0.5, y: 0.5 } }, page);
    expect(r.x1 - r.x0).toBeCloseTo(20 / 600);
    expect(r.y1 - r.y0).toBeCloseTo(20 / 800);
  });

  it("markup bounds cover all quads", () => {
    const r = annotBounds(
      {
        type: "highlight",
        quads: [quadFromRect({ x0: 0.1, y0: 0.1, x1: 0.5, y1: 0.12 }), quadFromRect({ x0: 0.1, y0: 0.13, x1: 0.3, y1: 0.15 })],
      },
      page,
    );
    expect(r).toEqual({ x0: 0.1, y0: 0.1, x1: 0.5, y1: 0.15 });
  });
});

describe("hitAnnot", () => {
  const tol = 0.01;
  it("hollow square is hit only near its border", () => {
    const sq = annot({ type: "square", rect: { x0: 0.2, y0: 0.2, x1: 0.6, y1: 0.6 }, width: 2, fill: null });
    expect(hitAnnot(sq, { x: 0.2, y: 0.4 }, page, tol)).toBe(true);
    expect(hitAnnot(sq, { x: 0.4, y: 0.4 }, page, tol)).toBe(false);
    const filled = annot({ type: "square", rect: { x0: 0.2, y0: 0.2, x1: 0.6, y1: 0.6 }, width: 2, fill: { r: 1, g: 1, b: 0 } });
    expect(hitAnnot(filled, { x: 0.4, y: 0.4 }, page, tol)).toBe(true);
  });

  it("ink is hit near the stroke", () => {
    const ink = annot({
      type: "ink",
      strokes: [
        [
          { x: 0.1, y: 0.1 },
          { x: 0.5, y: 0.1 },
        ],
      ],
      width: 2,
    });
    expect(hitAnnot(ink, { x: 0.3, y: 0.105 }, page, tol)).toBe(true);
    expect(hitAnnot(ink, { x: 0.3, y: 0.2 }, page, tol)).toBe(false);
  });

  it("annotAt prefers the topmost annotation", () => {
    const a = annot({ type: "freeText", rect: { x0: 0, y0: 0, x1: 1, y1: 1 }, fontSize: 12 }, "under");
    const b = annot({ type: "freeText", rect: { x0: 0.4, y0: 0.4, x1: 0.6, y1: 0.6 }, fontSize: 12 }, "over");
    expect(annotAt([a, b], 0, { x: 0.5, y: 0.5 }, page, tol)?.id).toBe("over");
    expect(annotAt([a, b], 0, { x: 0.1, y: 0.1 }, page, tol)?.id).toBe("under");
    expect(annotAt([a, b], 1, { x: 0.1, y: 0.1 }, page, tol)).toBeNull();
  });
});

describe("translate", () => {
  it("moves every point and keeps the rest", () => {
    const k = translate({ type: "square", rect: { x0: 0.1, y0: 0.1, x1: 0.2, y1: 0.2 }, width: 3, fill: null }, 0.1, 0.2);
    expect(k.rect.x0).toBeCloseTo(0.2);
    expect(k.rect.y1).toBeCloseTo(0.4);
    expect(k.width).toBe(3);
    const n = translate({ type: "note", at: { x: 0, y: 0 } }, 0.5, 0.5);
    expect(n.at).toEqual({ x: 0.5, y: 0.5 });
  });
});

describe("simplify", () => {
  it("drops points on a straight line", () => {
    const pts = Array.from({ length: 50 }, (_, i) => ({ x: i / 50, y: 0.5 }));
    expect(simplify(pts, 0.001)).toHaveLength(2);
  });
  it("keeps corners", () => {
    const pts = [
      { x: 0, y: 0 },
      { x: 0.25, y: 0 },
      { x: 0.5, y: 0 },
      { x: 0.5, y: 0.25 },
      { x: 0.5, y: 0.5 },
    ];
    expect(simplify(pts, 0.001)).toEqual([pts[0], pts[2], pts[4]]);
  });
});
