import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { commands, type DocId, type Hit, type PageHits, type SearchDone, type SearchOptions } from "../ipc/api";
import { gotoPage } from "./documentStore";

export interface FlatHit extends Hit {
  page: number;
}

interface SearchState {
  doc: DocId | null;
  query: string;
  options: SearchOptions;
  searchId: number | null;
  /** 페이지 순서대로 쌓인 결과. */
  hits: FlatHit[];
  byPage: Map<number, Hit[]>;
  current: number;
  running: boolean;
  truncated: boolean;
  firstHitMs: number | null;

  setQuery: (q: string) => void;
  setOptions: (o: Partial<SearchOptions>) => void;
  run: (doc: DocId, pageCount: number) => Promise<void>;
  reset: () => void;
  select: (index: number) => void;
  step: (dir: 1 | -1) => void;
}

let startedAt = 0;
/** 이번 검색이 받아들일 최소 ID(= 직전 검색 ID + 1). */
let minAcceptedId = 1;

export const useSearch = create<SearchState>((set, get) => ({
  doc: null,
  query: "",
  options: { caseSensitive: false, wholeWord: false },
  searchId: null,
  hits: [],
  byPage: new Map(),
  current: -1,
  running: false,
  truncated: false,
  firstHitMs: null,

  setQuery: (query) => set({ query }),
  setOptions: (o) => set((s) => ({ options: { ...s.options, ...o } })),

  run: async (doc, pageCount) => {
    const { query, options } = get();
    set({ doc, hits: [], byPage: new Map(), current: -1, truncated: false, firstHitMs: null });
    if (query.trim() === "") {
      await commands.cancelSearch();
      set({ searchId: null, running: false });
      return;
    }
    startedAt = performance.now();
    minAcceptedId = (get().searchId ?? minAcceptedId - 1) + 1;
    set({ running: true, searchId: null });
    const searchId = await commands.startSearch(doc, pageCount, query, options);
    set({ searchId });
  },

  reset: () => {
    void commands.cancelSearch();
    set({ doc: null, searchId: null, hits: [], byPage: new Map(), current: -1, running: false, truncated: false });
  },

  select: (index) => {
    const hit = get().hits[index];
    if (!hit) return;
    set({ current: index });
    gotoPage(hit.page, hit.rects[0]?.y0);
  },

  step: (dir) => {
    const { hits, current, select } = get();
    if (hits.length === 0) return;
    select(current < 0 ? (dir > 0 ? 0 : hits.length - 1) : (current + dir + hits.length) % hits.length);
  },
}));

// 백엔드 이벤트 → 상태. 검색 ID는 백엔드에서 계속 커지므로, 이번 검색을 시작하기 전의 ID보다
// 큰 것만 받는다(시작 응답보다 이벤트가 먼저 와도 놓치지 않는다).
function accepts(id: number): boolean {
  const s = useSearch.getState();
  return s.running && id >= minAcceptedId && (s.searchId === null || id === s.searchId);
}

void listen<PageHits>("search-hits", (e) => {
  if (!accepts(e.payload.searchId)) return;
  const s = useSearch.getState();
  const page = e.payload.page;
  const hits = [...s.hits, ...e.payload.hits.map((h) => ({ ...h, page }))];
  const byPage = new Map(s.byPage).set(page, e.payload.hits);
  const first = s.hits.length === 0;
  useSearch.setState({
    hits,
    byPage,
    firstHitMs: first ? Math.round(performance.now() - startedAt) : s.firstHitMs,
  });
  if (first) useSearch.getState().select(0);
});

void listen<SearchDone>("search-done", (e) => {
  if (!accepts(e.payload.searchId) || e.payload.cancelled) return;
  useSearch.setState({ running: false, truncated: e.payload.truncated });
});
