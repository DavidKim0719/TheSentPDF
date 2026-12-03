import { create } from "zustand";
import { forgetDoc } from "../features/text/textCache";
import { commands, describeError, isAppError, type DocId, type DocInfo, type RecoveryInfo } from "../ipc/api";
import { isDirty, useAnnots } from "./annotStore";
import { useSettings } from "./settingsStore";
import { useContent } from "../features/content/contentStore";
import { useForm } from "../features/form/formStore";

const RECENT_KEY = "tsp.recentFiles";
const RECENT_MAX = 10;

export type ZoomMode = { kind: "fitWidth" } | { kind: "fitPage" } | { kind: "scale"; value: number };
export type SidebarMode = "thumbs" | "outline" | "annots" | "search";

export const ZOOM_STEPS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 2, 3, 4];

/** 탭 하나 = 열린 문서 하나와 그 보기 상태. */
export interface Tab {
  doc: DocInfo;
  zoom: ZoomMode;
  currentPage: number;
  /** 페이지 관리(썸네일 그리드) 화면인지. */
  organize: boolean;
}

interface PasswordPrompt {
  path: string;
  retry: boolean;
}

interface DocumentState {
  tabs: Tab[];
  activeId: DocId | null;
  sidebar: SidebarMode | null;
  error: string | null;
  /** 오류가 아닌 알림(분할 완료 등). */
  notice: string | null;
  loading: boolean;
  passwordPrompt: PasswordPrompt | null;
  /** 저장하지 않은 탭을 닫으려 할 때. */
  closePrompt: DocId | null;
  /** 지난번에 저장하지 못한 변경의 백업이 있을 때. */
  recoveryPrompt: { doc: DocId; info: RecoveryInfo } | null;
  /** 앱을 끝내려는데 저장하지 않은 문서가 있을 때. */
  quitPrompt: boolean;
  recent: string[];

  open: (path: string, password?: string) => Promise<void>;
  /** `force`가 아니면 저장하지 않은 변경이 있을 때 먼저 묻는다. */
  closeTab: (id?: DocId, force?: boolean) => Promise<void>;
  setPath: (id: DocId, path: string) => void;
  /** 페이지 구성이 바뀐 뒤 새 문서 정보로 바꾼다. */
  updateDoc: (info: DocInfo) => void;
  setOrganize: (on: boolean) => void;
  setNotice: (notice: string | null) => void;
  setClosePrompt: (id: DocId | null) => void;
  setRecoveryPrompt: (p: { doc: DocId; info: RecoveryInfo } | null) => void;
  setQuitPrompt: (v: boolean) => void;
  activate: (id: DocId) => void;
  cycleTab: (dir: 1 | -1) => void;
  cancelPassword: () => void;
  setZoom: (zoom: ZoomMode) => void;
  setCurrentPage: (page: number) => void;
  setSidebar: (mode: SidebarMode | null) => void;
  clearError: () => void;
}

function loadRecent(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x) => typeof x === "string") : [];
  } catch {
    return [];
  }
}

function pushRecent(list: string[], path: string): string[] {
  const next = [path, ...list.filter((p) => p !== path)].slice(0, RECENT_MAX);
  localStorage.setItem(RECENT_KEY, JSON.stringify(next));
  return next;
}

export const useDocument = create<DocumentState>((set, get) => {
  const updateActive = (f: (t: Tab) => Tab) =>
    set((s) => ({ tabs: s.tabs.map((t) => (t.doc.id === s.activeId ? f(t) : t)) }));

  return {
    tabs: [],
    activeId: null,
    sidebar: "thumbs",
    error: null,
    notice: null,
    loading: false,
    passwordPrompt: null,
    closePrompt: null,
    recoveryPrompt: null,
    quitPrompt: false,
    recent: loadRecent(),

    open: async (path, password) => {
      // 이미 열린 파일이면 그 탭으로.
      const existing = get().tabs.find((t) => t.doc.path === path);
      if (existing) {
        set({ activeId: existing.doc.id });
        return;
      }
      set({ loading: true, error: null });
      try {
        const doc = await commands.openDocument(path, password);
        set((s) => ({
          tabs: [...s.tabs, { doc, zoom: useSettings.getState().settings.zoom, currentPage: 0, organize: false }],
          activeId: doc.id,
          passwordPrompt: null,
          recent: pushRecent(s.recent, path),
        }));
        const info = await commands.recoveryInfo(doc.id).catch(() => null);
        if (info) set({ recoveryPrompt: { doc: doc.id, info } });
      } catch (e) {
        if (isAppError(e) && (e.kind === "PasswordRequired" || e.kind === "WrongPassword")) {
          set({ passwordPrompt: { path, retry: e.kind === "WrongPassword" } });
        } else {
          set({ error: describeError(e) });
        }
      } finally {
        set({ loading: false });
      }
    },

    closeTab: async (id, force = false) => {
      const target = id ?? get().activeId;
      if (target == null) return;
      if (!force && isDirty(target)) {
        set({ activeId: target, closePrompt: target });
        return;
      }
      set((s) => {
        const idx = s.tabs.findIndex((t) => t.doc.id === target);
        const tabs = s.tabs.filter((t) => t.doc.id !== target);
        const activeId =
          s.activeId === target ? (tabs[Math.min(idx, tabs.length - 1)]?.doc.id ?? null) : s.activeId;
        return { tabs, activeId };
      });
      forgetDoc(target);
      useAnnots.getState().forget(target);
      useContent.getState().forgetDoc(target);
      useForm.getState().forgetDoc(target);
      await commands.closeDocument(target).catch(() => {});
    },

    setPath: (id, path) =>
      set((s) => ({
        tabs: s.tabs.map((t) => (t.doc.id === id ? { ...t, doc: { ...t.doc, path } } : t)),
        recent: pushRecent(s.recent, path),
      })),
    updateDoc: (info) =>
      set((s) => ({
        tabs: s.tabs.map((t) =>
          t.doc.id === info.id
            ? {
                ...t,
                // 경로는 프런트엔드가 관리한다(다른 이름으로 저장).
                doc: { ...info, path: t.doc.path, title: t.doc.title },
                currentPage: Math.min(t.currentPage, info.pageCount - 1),
              }
            : t,
        ),
      })),
    setOrganize: (on) => updateActive((t) => ({ ...t, organize: on })),
    setNotice: (notice) => set({ notice }),
    setClosePrompt: (closePrompt) => set({ closePrompt }),
    setRecoveryPrompt: (recoveryPrompt) => set({ recoveryPrompt }),
    setQuitPrompt: (quitPrompt) => set({ quitPrompt }),

    activate: (id) => set({ activeId: id }),

    cycleTab: (dir) => {
      const { tabs, activeId } = get();
      if (tabs.length < 2) return;
      const i = tabs.findIndex((t) => t.doc.id === activeId);
      set({ activeId: tabs[(i + dir + tabs.length) % tabs.length].doc.id });
    },

    cancelPassword: () => set({ passwordPrompt: null }),
    setZoom: (zoom) => updateActive((t) => ({ ...t, zoom })),
    setCurrentPage: (page) => {
      const tab = get().tabs.find((t) => t.doc.id === get().activeId);
      if (tab && tab.currentPage !== page) updateActive((t) => ({ ...t, currentPage: page }));
    },
    setSidebar: (mode) => set({ sidebar: mode }),
    clearError: () => set({ error: null }),
  };
});

/** 활성 탭(없으면 null). */
export function useActiveTab(): Tab | null {
  return useDocument((s) => s.tabs.find((t) => t.doc.id === s.activeId) ?? null);
}

/** 뷰어에 페이지 이동을 요청한다. `y`를 주면 페이지 안의 그 높이(0–1)가 화면 위쪽 1/3에 오게 한다. */
export function gotoPage(page: number, y?: number) {
  window.dispatchEvent(new CustomEvent("tsp:goto-page", { detail: { page, y } }));
}
