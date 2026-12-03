// 페이지 텍스트 캐시(프런트엔드). 선택·복사가 동기적으로 텍스트를 읽을 수 있게 결과도 따로 둔다.
import { commands, type DocId } from "../../ipc/api";
import { toLoaded, type LoadedText } from "./geometry";

const loaded = new Map<string, LoadedText>();
const pending = new Map<string, Promise<LoadedText>>();
const key = (doc: DocId, page: number) => `${doc}:${page}`;

/** 이미 받아 둔 텍스트(없으면 undefined). */
export function peekText(doc: DocId, page: number): LoadedText | undefined {
  return loaded.get(key(doc, page));
}

export function loadText(doc: DocId, page: number): Promise<LoadedText> {
  const k = key(doc, page);
  const hit = loaded.get(k);
  if (hit) return Promise.resolve(hit);
  let p = pending.get(k);
  if (!p) {
    p = commands
      .pageText(doc, page)
      .then((t) => {
        const v = toLoaded(t);
        loaded.set(k, v);
        return v;
      })
      .finally(() => pending.delete(k));
    pending.set(k, p);
  }
  return p;
}

export function forgetDoc(doc: DocId) {
  const prefix = `${doc}:`;
  for (const k of [...loaded.keys()]) if (k.startsWith(prefix)) loaded.delete(k);
}

/** 페이지 내용이 바뀌었을 때(내용 편집·실행 취소) 그 페이지 텍스트를 버린다. */
export function forgetPage(doc: DocId, page: number) {
  loaded.delete(key(doc, page));
}
