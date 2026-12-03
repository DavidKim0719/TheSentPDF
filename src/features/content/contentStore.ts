// 내용 편집 모드 상태: 페이지별 편집할 수 있는 텍스트·이미지, 선택, 글 편집기.
import { create } from "zustand";
import {
  commands,
  describeError,
  type ContentCommand,
  type DocId,
  type FontStyle,
  type PageContent,
  type ViewRect,
} from "../../ipc/api";
import { useAnnots } from "../../stores/annotStore";

export interface ContentSelection {
  doc: DocId;
  page: number;
  id: string;
  kind: "text" | "image";
}

/** 무엇을 고치는지: 원래 줄·새 텍스트(`text`), 문단(`block`), 새로 쓰기(`add`). */
export type EditTarget = { kind: "text"; id: string } | { kind: "block"; id: string } | { kind: "add"; x: number; y: number };

export interface ContentEditing {
  doc: DocId;
  page: number;
  target: EditTarget;
  /** 처음 글(바뀌지 않았으면 아무것도 하지 않는다). */
  original: string;
  bounds: ViewRect;
  /** pt */
  size: number;
  color: [number, number, number];
  font: FontStyle | null;
  multiline: boolean;
}

interface ContentState {
  pages: Record<string, PageContent>;
  selected: ContentSelection | null;
  editing: ContentEditing | null;
  load: (doc: DocId, page: number) => Promise<void>;
  /** 커맨드를 실행하고 페이지 내용을 다시 받는다. 성공하면 true. */
  run: (doc: DocId, page: number, cmd: ContentCommand) => Promise<boolean>;
  select: (sel: ContentSelection | null) => void;
  setEditing: (e: ContentEditing | null) => void;
  forgetDoc: (doc: DocId) => void;
}

export const pageKey = (doc: DocId, page: number) => `${doc}:${page}`;

export const useContent = create<ContentState>((set, get) => ({
  pages: {},
  selected: null,
  editing: null,

  load: async (doc, page) => {
    try {
      const c = await commands.pageContent(doc, page);
      set((s) => {
        const sel = s.selected;
        const stillThere =
          !sel ||
          sel.doc !== doc ||
          sel.page !== page ||
          (sel.kind === "text" ? c.texts : c.images).some((x) => x.id === sel.id);
        return { pages: { ...s.pages, [pageKey(doc, page)]: c }, selected: stillThere ? sel : null };
      });
    } catch (e) {
      useAnnots.setState({ error: describeError(e) });
    }
  },

  run: async (doc, page, cmd) => {
    try {
      const st = await commands.contentCommand(doc, page, cmd);
      useAnnots.getState().apply(doc, st);
      await get().load(doc, page);
      return true;
    } catch (e) {
      useAnnots.setState({ error: describeError(e) });
      return false;
    }
  },

  select: (selected) => set({ selected }),
  setEditing: (editing) => set({ editing }),
  forgetDoc: (doc) =>
    set((s) => {
      const pages = { ...s.pages };
      for (const k of Object.keys(pages)) if (k.startsWith(`${doc}:`)) delete pages[k];
      return { pages, selected: s.selected?.doc === doc ? null : s.selected };
    }),
}));

/** 선택한 텍스트·이미지를 지운다. 지운 것이 있으면 true. */
export function deleteSelectedContent(): boolean {
  const { selected, run, select } = useContent.getState();
  if (!selected) return false;
  const cmd: ContentCommand =
    selected.kind === "text" ? { type: "deleteText", id: selected.id } : { type: "deleteImage", id: selected.id };
  select(null);
  void run(selected.doc, selected.page, cmd);
  return true;
}
