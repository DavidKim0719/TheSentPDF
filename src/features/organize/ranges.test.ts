import { describe, expect, it } from "vitest";
import { movedSelection, parseRanges, splitEvery } from "./ranges";

describe("splitEvery", () => {
  it("chunks pages with a shorter last group", () => {
    expect(splitEvery(3, 7)).toEqual([[0, 1, 2], [3, 4, 5], [6]]);
    expect(splitEvery(0, 2)).toEqual([[0], [1]]);
  });
});

describe("parseRanges", () => {
  it("parses ranges, single pages and open ends", () => {
    expect(parseRanges("1-3, 5, 8-", 9)).toEqual([[0, 1, 2], [4], [7, 8]]);
    expect(parseRanges("-2", 5)).toEqual([[0, 1]]);
  });
  it("reports errors", () => {
    expect(parseRanges("", 5)).toMatch(/입력/);
    expect(parseRanges("3-1", 5)).toMatch(/벗어남/);
    expect(parseRanges("1-9", 5)).toMatch(/벗어남/);
    expect(parseRanges("a", 5)).toMatch(/알 수 없는/);
  });
});

describe("movedSelection", () => {
  it("matches Rust move_pages", () => {
    // [4,1] → 0: 결과 순서 1,4,0,2,3,5 이므로 고른 것은 0,1
    expect(movedSelection([1, 4], 0)).toEqual([0, 1]);
    // [0,1] → 5: 2,3,4,0,1,5 → 3,4
    expect(movedSelection([0, 1], 5)).toEqual([3, 4]);
  });
});
