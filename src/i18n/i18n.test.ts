import { describe, expect, it } from "vitest";
import en from "./en.json";
import ko from "./ko.json";

type Tree = { [key: string]: string | Tree };

/** 중첩 리소스 → "a.b.c" 키와 값. */
function flatten(tree: Tree, prefix = ""): Map<string, string> {
  const out = new Map<string, string>();
  for (const [k, v] of Object.entries(tree)) {
    const key = prefix ? `${prefix}.${k}` : k;
    if (typeof v === "string") out.set(key, v);
    else for (const [kk, vv] of flatten(v, key)) out.set(kk, vv);
  }
  return out;
}

describe("i18n resources", () => {
  const koKeys = flatten(ko as Tree);
  const enKeys = flatten(en as Tree);

  it("ko와 en의 키가 같다", () => {
    expect([...enKeys.keys()].sort()).toEqual([...koKeys.keys()].sort());
  });

  it("빈 값이 없다", () => {
    for (const [lang, map] of [
      ["ko", koKeys],
      ["en", enKeys],
    ] as const) {
      for (const [k, v] of map) expect(v.trim(), `${lang}:${k}`).not.toBe("");
    }
  });

  it("보간 변수가 같다", () => {
    const vars = (s: string) => [...s.matchAll(/\{\{(\w+)\}\}/g)].map((m) => m[1]).sort();
    for (const [k, v] of koKeys) expect(vars(enKeys.get(k) ?? ""), k).toEqual(vars(v));
  });
});
