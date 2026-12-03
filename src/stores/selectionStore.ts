import { create } from "zustand";
import { copyText, selectionRanges, type Caret } from "../features/text/geometry";
import { loadText, peekText } from "../features/text/textCache";
import type { DocId } from "../ipc/api";

interface Selection {
  doc: DocId;
  anchor: Caret;
  focus: Caret;
}

interface SelectionState {
  sel: Selection | null;
  dragging: boolean;
  begin: (doc: DocId, at: Caret) => void;
  extend: (at: Caret) => void;
  end: () => void;
  clear: () => void;
}

export const useSelection = create<SelectionState>((set) => ({
  sel: null,
  dragging: false,
  begin: (doc, at) => set({ sel: { doc, anchor: at, focus: at }, dragging: true }),
  extend: (at) => set((s) => (s.sel ? { sel: { ...s.sel, focus: at } } : s)),
  end: () => set({ dragging: false }),
  clear: () => set({ sel: null, dragging: false }),
}));

/** 선택한 텍스트. 사이 페이지가 아직 로드되지 않았으면 받아 온다. */
export async function selectedText(): Promise<string> {
  const sel = useSelection.getState().sel;
  if (!sel) return "";
  const lo = Math.min(sel.anchor.page, sel.focus.page);
  const hi = Math.max(sel.anchor.page, sel.focus.page);
  for (let p = lo; p <= hi; p++) await loadText(sel.doc, p);
  const ranges = selectionRanges(sel.anchor, sel.focus, (p) => peekText(sel.doc, p)?.chars.length ?? 0);
  return ranges
    .map((r) => copyText(peekText(sel.doc, r.page)!, r.start, r.end))
    .join("\n")
    .trimEnd();
}

/** 클립보드에 쓴다. WKWebView에서 확실히 동작하도록 숨긴 textarea + execCommand를 쓴다. */
export function writeClipboard(text: string) {
  const ta = document.createElement("textarea");
  ta.value = text;
  ta.style.position = "fixed";
  ta.style.opacity = "0";
  document.body.appendChild(ta);
  ta.select();
  document.execCommand("copy");
  ta.remove();
}
