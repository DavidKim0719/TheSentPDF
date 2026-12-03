import { create } from "zustand";
import {
  commands,
  describeError,
  type Annotation,
  type DocId,
  type DocInfo,
  type EditState,
  type PageCommand,
  type Rgb,
} from "../ipc/api";
import { forgetPage } from "../features/text/textCache";

/** 페이지 구성이 바뀌었을 때 부른다(탭의 문서 정보·텍스트 캐시·검색을 갱신). App이 등록한다. */
type StructureListener = (info: DocInfo) => void;
const structureListeners = new Set<StructureListener>();
export function onStructureChange(f: StructureListener): () => void {
  structureListeners.add(f);
  return () => structureListeners.delete(f);
}

export type Tool = "select" | "content" | "redact" | "highlight" | "underline" | "strikeOut" | "note" | "freeText" | "square" | "circle" | "ink";

/** 색 이름은 번역 키(`labelKey`). 그릴 때 `t()`로 바꾼다. */
export const PALETTE: { labelKey: string; color: Rgb }[] = [
  { labelKey: "annot.colors.yellow", color: { r: 1, g: 0.85, b: 0 } },
  { labelKey: "annot.colors.green", color: { r: 0.3, g: 0.85, b: 0.3 } },
  { labelKey: "annot.colors.blue", color: { r: 0.2, g: 0.55, b: 1 } },
  { labelKey: "annot.colors.pink", color: { r: 1, g: 0.4, b: 0.7 } },
  { labelKey: "annot.colors.red", color: { r: 0.9, g: 0.1, b: 0.1 } },
  { labelKey: "annot.colors.black", color: { r: 0, g: 0, b: 0 } },
];

/** 도구별 기본 색. */
const DEFAULT_COLORS: Record<Tool, Rgb> = {
  select: PALETTE[0].color,
  content: PALETTE[5].color,
  redact: PALETTE[5].color,
  highlight: PALETTE[0].color,
  underline: PALETTE[2].color,
  strikeOut: PALETTE[4].color,
  note: PALETTE[0].color,
  freeText: PALETTE[5].color,
  square: PALETTE[4].color,
  circle: PALETTE[4].color,
  ink: PALETTE[4].color,
};

/** 문서 하나의 편집 상태. `pageRev`는 페이지별 이미지 캐시 깨기용 리비전. */
export interface DocEdits {
  loaded: boolean;
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
  annotations: Annotation[];
  pageRev: Record<number, number>;
  /** 페이지 구성이 바뀔 때마다 오른다(모든 페이지 이미지를 새로 받는다). */
  epoch: number;
}

const EMPTY: DocEdits = {
  loaded: false,
  dirty: false,
  canUndo: false,
  canRedo: false,
  annotations: [],
  pageRev: {},
  epoch: 0,
};

/** 텍스트를 쓰는 중인 메모·텍스트 상자. `id`가 없으면 아직 만들지 않은 새 주석. */
export interface TextEditing {
  doc: DocId;
  draft: Annotation;
}

interface AnnotState {
  docs: Record<DocId, DocEdits>;
  tool: Tool;
  colors: Record<Tool, Rgb>;
  strokeWidth: number;
  fontSize: number;
  selected: { doc: DocId; id: string } | null;
  editing: TextEditing | null;
  error: string | null;

  setTool: (tool: Tool) => void;
  setColor: (color: Rgb) => void;
  setStrokeWidth: (w: number) => void;
  select: (doc: DocId, id: string | null) => void;
  setEditing: (e: TextEditing | null) => void;

  load: (doc: DocId) => Promise<void>;
  add: (doc: DocId, a: Annotation) => Promise<Annotation | null>;
  update: (doc: DocId, a: Annotation) => Promise<void>;
  remove: (doc: DocId, id: string) => Promise<void>;
  undo: (doc: DocId, redo?: boolean) => Promise<void>;
  /** Rust가 돌려준 편집 상태를 반영한다(커맨드를 직접 부른 경우). */
  apply: (doc: DocId, st: EditState) => void;
  /** 페이지 작업. 성공하면 true. */
  pageCommand: (doc: DocId, cmd: PageCommand) => Promise<boolean>;
  save: (doc: DocId, path?: string) => Promise<string | null>;
  restore: (doc: DocId) => Promise<void>;
  forget: (doc: DocId) => void;
  clearError: () => void;
}

export const useAnnots = create<AnnotState>((set, get) => {
  /** Rust가 돌려준 상태를 반영한다. 바뀐 페이지의 리비전을 올린다. */
  const applyState = (doc: DocId, st: EditState) => {
    set((s) => {
      const prev = s.docs[doc] ?? EMPTY;
      const structural = st.doc !== null;
      const pageRev = structural ? {} : { ...prev.pageRev };
      for (const p of st.pages) pageRev[p] = st.revision;
      const selected =
        s.selected && s.selected.doc === doc && !st.annotations.some((a) => a.id === s.selected!.id) ? null : s.selected;
      return {
        selected,
        docs: {
          ...s.docs,
          [doc]: {
            loaded: true,
            dirty: st.dirty,
            canUndo: st.canUndo,
            canRedo: st.canRedo,
            annotations: st.annotations,
            pageRev,
            epoch: structural ? st.revision : prev.epoch,
          },
        },
      };
    });
    // 다시 그린 페이지는 글도 바뀌었을 수 있다(내용 편집·실행 취소).
    for (const p of st.pages) forgetPage(doc, p);
    if (st.doc) for (const f of structureListeners) f(st.doc);
  };

  /** 커맨드를 실행하고 결과를 반영한다. 실패하면 오류를 띄우고 null. */
  const run = async (doc: DocId, f: () => Promise<EditState>): Promise<EditState | null> => {
    try {
      const st = await f();
      applyState(doc, st);
      return st;
    } catch (e) {
      set({ error: describeError(e) });
      return null;
    }
  };

  return {
    docs: {},
    tool: "select",
    colors: { ...DEFAULT_COLORS },
    strokeWidth: 2,
    fontSize: 14,
    selected: null,
    editing: null,
    error: null,

    setTool: (tool) => set({ tool, selected: null }),
    setColor: (color) => set((s) => ({ colors: { ...s.colors, [s.tool]: color } })),
    setStrokeWidth: (strokeWidth) => set({ strokeWidth }),
    select: (doc, id) => set({ selected: id ? { doc, id } : null }),
    setEditing: (editing) => set({ editing }),

    load: async (doc) => {
      if (get().docs[doc]?.loaded) return;
      await run(doc, () => commands.annotations(doc));
    },
    add: async (doc, a) => {
      const before = new Set((get().docs[doc]?.annotations ?? []).map((x) => x.id));
      const st = await run(doc, () => commands.addAnnotation(doc, a));
      return st?.annotations.find((x) => !before.has(x.id)) ?? null;
    },
    update: async (doc, a) => {
      await run(doc, () => commands.updateAnnotation(doc, a));
    },
    remove: async (doc, id) => {
      await run(doc, () => commands.deleteAnnotation(doc, id));
    },
    undo: async (doc, redo = false) => {
      await run(doc, () => commands.undo(doc, redo));
    },
    apply: (doc, st) => applyState(doc, st),
    pageCommand: async (doc, cmd) => (await run(doc, () => commands.pageCommand(doc, cmd))) !== null,
    save: async (doc, path) => (await run(doc, () => commands.save(doc, path)))?.path ?? null,
    restore: async (doc) => {
      await run(doc, () => commands.restoreRecovery(doc));
    },
    forget: (doc) =>
      set((s) => {
        const docs = { ...s.docs };
        delete docs[doc];
        return { docs, selected: s.selected?.doc === doc ? null : s.selected };
      }),
    clearError: () => set({ error: null }),
  };
});

export function useDocEdits(doc: DocId): DocEdits {
  return useAnnots((s) => s.docs[doc] ?? EMPTY);
}

export function isDirty(doc: DocId): boolean {
  return useAnnots.getState().docs[doc]?.dirty ?? false;
}

/** CSS 색. */
export function cssColor(c: Rgb, alpha = 1): string {
  return `rgba(${Math.round(c.r * 255)}, ${Math.round(c.g * 255)}, ${Math.round(c.b * 255)}, ${alpha})`;
}

/** 그리는 중·옮기는 중인 주석 미리보기(화면에만). */
export const useDraft = create<{ draft: { doc: DocId; a: Annotation } | null }>(() => ({ draft: null }));
