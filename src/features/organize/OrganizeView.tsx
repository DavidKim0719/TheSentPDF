// 페이지 관리 화면: 썸네일 그리드에서 여러 장 고르기, 끌어서 순서 바꾸기, 회전·삭제·빈 페이지·가져오기·추출·분할.
// 작업은 모두 Rust 편집 세션의 실행 취소 기록에 들어가고, 저장할 때 파일에 반영된다(추출·분할은 바로 새 파일).
import { useVirtualizer } from "@tanstack/react-virtual";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { commands, describeError, isAppError, pageImageUrl, type DocInfo } from "../../ipc/api";
import { useAnnots } from "../../stores/annotStore";
import { useDocument, type Tab } from "../../stores/documentStore";
import { usePageRev } from "../annot/AnnotLayer";
import { movedSelection, parseRanges, splitEvery } from "./ranges";

const BOX_W = 150; // 썸네일 상자(px)
const BOX_H = 200;
const CELL_W = BOX_W + 24;
const CELL_H = BOX_H + 40;
const DRAG_START_PX = 5;

function fileName(path: string): string {
  return path.split("/").pop() ?? path;
}

function stem(path: string): string {
  return fileName(path).replace(/\.pdf$/i, "");
}

function dirOf(path: string): string {
  return path.slice(0, path.lastIndexOf("/"));
}

/** 썸네일 상자에 맞춘 크기. */
function fit(doc: DocInfo, i: number): { w: number; h: number } {
  const p = doc.pages[i];
  const k = Math.min(BOX_W / p.width, BOX_H / p.height);
  return { w: Math.round(p.width * k), h: Math.round(p.height * k) };
}

export function OrganizeView({ tab }: { tab: Tab }) {
  const { doc } = tab;
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(800);
  const [selected, setSelected] = useState<number[]>([]);
  const [anchor, setAnchor] = useState<number | null>(null);
  const [dropAt, setDropAt] = useState<number | null>(null);
  const [splitOpen, setSplitOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const dpr = window.devicePixelRatio || 1;
  const { t } = useTranslation();

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    setWidth(el.clientWidth);
    return () => ro.disconnect();
  }, []);

  // 페이지 수가 줄면 범위를 벗어난 선택을 버린다.
  useEffect(() => {
    setSelected((sel) => sel.filter((i) => i < doc.pageCount));
  }, [doc.pageCount]);

  const cols = Math.max(1, Math.floor((width - 24) / CELL_W));
  const rows = Math.ceil(doc.pageCount / cols);
  const v = useVirtualizer({
    count: rows,
    getScrollElement: () => ref.current,
    estimateSize: () => CELL_H,
    overscan: 3,
  });

  // 처음 열 때 보던 페이지가 보이게
  useLayoutEffect(() => {
    v.scrollToIndex(Math.floor(tab.currentPage / cols), { align: "center" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const selSet = useMemo(() => new Set(selected), [selected]);
  const sorted = useMemo(() => [...selected].sort((a, b) => a - b), [selected]);
  const insertAt = sorted.length ? sorted[sorted.length - 1] + 1 : doc.pageCount;

  const run = async (f: () => Promise<boolean>, after?: () => void) => {
    setBusy(true);
    try {
      if (await f()) after?.();
    } finally {
      setBusy(false);
    }
  };
  const cmd = useAnnots.getState().pageCommand;

  const clickTile = (i: number, e: React.MouseEvent) => {
    if (e.shiftKey && anchor !== null) {
      const [a, b] = [Math.min(anchor, i), Math.max(anchor, i)];
      const range = Array.from({ length: b - a + 1 }, (_, k) => a + k);
      setSelected(e.metaKey ? [...new Set([...selected, ...range])] : range);
      return;
    }
    if (e.metaKey) {
      setSelected(selSet.has(i) ? selected.filter((x) => x !== i) : [...selected, i]);
    } else {
      setSelected([i]);
    }
    setAnchor(i);
  };

  /** 마우스 위치 → 놓을 자리(그 페이지 앞). */
  const dropIndex = (x: number, y: number): number | null => {
    const el = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-index]");
    if (!el) return null;
    const i = Number(el.dataset.index);
    const r = el.getBoundingClientRect();
    return x < r.left + r.width / 2 ? i : i + 1;
  };

  const onTileDown = (i: number, e: React.MouseEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const dragging = selSet.has(i) && !e.shiftKey && !e.metaKey ? sorted : null;
    if (!dragging) clickTile(i, e);
    const moving = dragging ?? (e.shiftKey || e.metaKey ? null : [i]);
    if (!moving) return;
    const x0 = e.clientX;
    const y0 = e.clientY;
    let started = false;
    let target: number | null = null;
    const onMove = (ev: MouseEvent) => {
      if (!started && Math.hypot(ev.clientX - x0, ev.clientY - y0) < DRAG_START_PX) return;
      started = true;
      target = dropIndex(ev.clientX, ev.clientY);
      setDropAt(target);
      const el = ref.current;
      if (el) {
        const r = el.getBoundingClientRect();
        if (ev.clientY < r.top + 40) el.scrollBy(0, -20);
        else if (ev.clientY > r.bottom - 40) el.scrollBy(0, 20);
      }
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      setDropAt(null);
      if (!started) {
        // 끌지 않았으면 클릭: 여러 장 중 하나를 누른 경우 그것만 고른다.
        if (dragging) {
          setSelected([i]);
          setAnchor(i);
        }
        return;
      }
      if (target === null) return;
      const to = target;
      void run(
        () => cmd(doc.id, { type: "move", pages: moving, to }),
        () => setSelected(movedSelection(moving, to)),
      );
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  const openPage = (i: number) => {
    const s = useDocument.getState();
    s.setCurrentPage(i);
    s.setOrganize(false);
  };

  const rotate = (delta: number) => void run(() => cmd(doc.id, { type: "rotate", pages: sorted, delta }));
  const remove = () => {
    if (sorted.length === 0) return;
    void run(
      () => cmd(doc.id, { type: "delete", pages: sorted }),
      () => setSelected([]),
    );
  };
  const insertBlank = () => {
    const ref = doc.pages[Math.min(insertAt, doc.pageCount) - 1] ?? doc.pages[0];
    void run(
      () => cmd(doc.id, { type: "insertBlank", at: insertAt, width: ref.width, height: ref.height }),
      () => setSelected([insertAt]),
    );
  };
  const importFiles = async () => {
    const picked = await openDialog({ multiple: true, filters: [{ name: "PDF", extensions: ["pdf"] }] });
    const paths = Array.isArray(picked) ? picked : picked ? [picked] : [];
    if (paths.length === 0) return;
    setBusy(true);
    const start = insertAt;
    let at = start;
    let count = doc.pageCount;
    try {
      for (const path of paths) {
        try {
          const st = await commands.pageCommand(doc.id, { type: "import", at, path, password: null });
          useAnnots.getState().apply(doc.id, st);
          const now = st.doc?.pageCount ?? count;
          at += now - count;
          count = now;
        } catch (e) {
          useDocument
            .getState()
            .setNotice(
              isAppError(e) && e.kind === "PasswordRequired"
                ? t("organize.importPasswordError", { file: fileName(path) })
                : `${fileName(path)}: ${describeError(e)}`,
            );
        }
      }
    } finally {
      setBusy(false);
    }
    if (at > start) setSelected(Array.from({ length: at - start }, (_, k) => start + k));
  };
  const extract = async () => {
    if (sorted.length === 0) return;
    const path = await saveDialog({
      defaultPath: `${dirOf(doc.path)}/${t("organize.extractDefaultName", { name: stem(doc.path) })}.pdf`,
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (!path) return;
    const target = path.toLowerCase().endsWith(".pdf") ? path : `${path}.pdf`;
    setBusy(true);
    try {
      await commands.extractPages(doc.id, sorted, target);
      useDocument.getState().setNotice(t("organize.extracted", { count: sorted.length, file: fileName(target) }));
    } catch (e) {
      useDocument.getState().setNotice(t("organize.extractFailed", { error: describeError(e) }));
    } finally {
      setBusy(false);
    }
  };

  // 페이지 관리 화면 단축키
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) return;
      if (e.metaKey && e.key.toLowerCase() === "a") {
        e.preventDefault();
        setSelected(Array.from({ length: doc.pageCount }, (_, i) => i));
      } else if (e.key === "Escape") {
        setSelected([]);
      } else if (e.key === "Backspace" || e.key === "Delete") {
        e.preventDefault();
        remove();
      } else if (e.key === "Enter" && sorted.length === 1) {
        openPage(sorted[0]);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const none = sorted.length === 0;
  return (
    <div className="organize">
      <div className="organize-bar" role="toolbar" aria-label={t("toolbar.organize")}>
        <span className="organize-count">
          {none
            ? t("organize.pageCount", { count: doc.pageCount })
            : t("organize.selectedCount", { count: sorted.length })}
        </span>
        <button onClick={() => rotate(-90)} disabled={none || busy} title={t("organize.rotateLeftTitle")}>
          {t("organize.rotateLeft")}
        </button>
        <button onClick={() => rotate(90)} disabled={none || busy} title={t("organize.rotateRightTitle")}>
          {t("organize.rotateRight")}
        </button>
        <button onClick={remove} disabled={none || busy} title={t("common.deleteShortcut")}>
          {t("common.delete")}
        </button>
        <span className="sep" />
        <button onClick={insertBlank} disabled={busy} title={t("organize.blankPageTitle")}>
          {t("organize.blankPage")}
        </button>
        <button onClick={() => void importFiles()} disabled={busy} title={t("organize.importPdfTitle")}>
          {t("organize.importPdf")}
        </button>
        <span className="sep" />
        <button onClick={() => void extract()} disabled={none || busy} title={t("organize.extractTitle")}>
          {t("organize.extract")}
        </button>
        <button onClick={() => setSplitOpen(true)} disabled={busy} title={t("organize.splitTitle")}>
          {t("organize.split")}
        </button>
        <span className="spacer" />
        <span className="hint">{t("organize.hint")}</span>
      </div>
      <div ref={ref} className="organize-scroll" onMouseDown={(e) => e.target === e.currentTarget && setSelected([])}>
        <div style={{ height: v.getTotalSize(), position: "relative" }}>
          {v.getVirtualItems().map((row) => (
            <div key={row.key} className="organize-row" style={{ top: row.start, height: CELL_H }}>
              {Array.from({ length: cols }, (_, c) => row.index * cols + c)
                .filter((i) => i < doc.pageCount)
                .map((i) => (
                  <Tile
                    key={i}
                    doc={doc}
                    index={i}
                    dpr={dpr}
                    selected={selSet.has(i)}
                    dropBefore={dropAt === i}
                    dropAfter={dropAt === i + 1 && (i + 1) % cols === 0}
                    onMouseDown={(e) => onTileDown(i, e)}
                    onDoubleClick={() => openPage(i)}
                  />
                ))}
            </div>
          ))}
        </div>
      </div>
      {splitOpen && <SplitDialog doc={doc} onClose={() => setSplitOpen(false)} />}
    </div>
  );
}

interface TileProps {
  doc: DocInfo;
  index: number;
  dpr: number;
  selected: boolean;
  dropBefore: boolean;
  dropAfter: boolean;
  onMouseDown: (e: React.MouseEvent) => void;
  onDoubleClick: () => void;
}

function Tile({ doc, index, dpr, selected, dropBefore, dropAfter, onMouseDown, onDoubleClick }: TileProps) {
  const rev = usePageRev(doc.id, index);
  const { w, h } = fit(doc, index);
  const { t } = useTranslation();
  return (
    <div
      className={`tile ${selected ? "selected" : ""} ${dropBefore ? "drop-before" : ""} ${dropAfter ? "drop-after" : ""}`}
      data-index={index}
      style={{ width: CELL_W }}
      onMouseDown={onMouseDown}
      onDoubleClick={onDoubleClick}
      role="option"
      aria-selected={selected}
      aria-label={t("common.page", { page: index + 1 })}
    >
      <div className="tile-box" style={{ height: BOX_H }}>
        <img
          src={pageImageUrl(doc.id, index, w * dpr, true, rev)}
          width={w}
          height={h}
          alt=""
          draggable={false}
          loading="lazy"
        />
      </div>
      <span className="tile-label">{index + 1}</span>
    </div>
  );
}

function SplitDialog({ doc, onClose }: { doc: DocInfo; onClose: () => void }) {
  const [mode, setMode] = useState<"every" | "ranges">("every");
  const [every, setEvery] = useState("10");
  const [ranges, setRanges] = useState("");
  const [busy, setBusy] = useState(false);
  const { t } = useTranslation();
  const groups = mode === "every" ? splitEvery(Number(every) || 1, doc.pageCount) : parseRanges(ranges, doc.pageCount);
  const error = typeof groups === "string" ? groups : null;

  const submit = async () => {
    if (typeof groups === "string") return;
    const dir = await openDialog({ directory: true, defaultPath: dirOf(doc.path), title: t("organize.splitDialog.folderTitle") });
    if (typeof dir !== "string") return;
    setBusy(true);
    try {
      const files = await commands.splitDocument(doc.id, groups, dir);
      useDocument
        .getState()
        .setNotice(t("organize.splitDialog.done", { count: files.length, files: files.map(fileName).join(", ") }));
      onClose();
    } catch (e) {
      useDocument.getState().setNotice(t("organize.splitDialog.failed", { error: describeError(e) }));
      setBusy(false);
    }
  };

  return (
    <div className="modal-backdrop">
      <form
        className="modal"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <h2>{t("organize.splitDialog.title")}</h2>
        <label className="radio">
          <input type="radio" checked={mode === "every"} onChange={() => setMode("every")} />
          <span>
            <input
              type="number"
              min={1}
              max={doc.pageCount}
              value={every}
              onChange={(e) => setEvery(e.target.value)}
              onFocus={() => setMode("every")}
              aria-label={t("organize.splitDialog.everyLabel")}
              className="inline-number"
            />
            {t("organize.splitDialog.every")}
          </span>
        </label>
        <label className="radio">
          <input type="radio" checked={mode === "ranges"} onChange={() => setMode("ranges")} />
          <span>{t("organize.splitDialog.byRanges")}</span>
        </label>
        {mode === "ranges" && (
          <input
            autoFocus
            value={ranges}
            onChange={(e) => setRanges(e.target.value)}
            placeholder={t("organize.splitDialog.rangesPlaceholder")}
            aria-label={t("organize.splitDialog.rangesLabel")}
          />
        )}
        <p className={error ? "field-error" : "hint"}>
          {error ?? t("organize.splitDialog.summary", { count: (groups as number[][]).length })}
        </p>
        <div className="modal-actions">
          <button type="button" onClick={onClose}>
            {t("common.cancel")}
          </button>
          <button type="submit" className="primary" disabled={!!error || busy}>
            {t("organize.splitDialog.chooseFolder")}
          </button>
        </div>
      </form>
    </div>
  );
}
