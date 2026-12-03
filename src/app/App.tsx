import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { saveDoc } from "../features/annot/saving";
import { OrganizeView } from "../features/organize/OrganizeView";
import { forgetDoc } from "../features/text/textCache";
import { ContentTools } from "../features/content/ContentLayer";
import { useForm } from "../features/form/formStore";
import { DecorDialog, useDecorDialog } from "../features/decor/DecorDialog";
import { SecurityDialog, useSecurityDialog } from "../features/security/SecurityDialog";
import { OcrDialog, useOcrDialog } from "../features/ocr/OcrDialog";
import { ScanBanner } from "../features/ocr/ScanBanner";
import { RedactTools } from "../features/redact/RedactLayer";
import { ToolsMenu } from "./ToolsMenu";
import { CompressDialog, useCompressDialog } from "../features/compress/CompressDialog";
import { ConvertDialogs, useConvert } from "../features/convert/ConvertDialogs";
import {
  deleteSelectedContent,
  useContent,
} from "../features/content/contentStore";
import { Sidebar } from "../features/sidebar/Sidebar";
import { Viewer } from "../features/viewer/Viewer";
import { commands, describeError, type DocId } from "../ipc/api";
import {
  cssColor,
  onStructureChange,
  PALETTE,
  useAnnots,
  useDocEdits,
  type Tool,
} from "../stores/annotStore";
import {
  gotoPage,
  useActiveTab,
  useDocument,
  ZOOM_STEPS,
  type ZoomMode,
} from "../stores/documentStore";
import { useSearch } from "../stores/searchStore";
import { useSettings } from "../stores/settingsStore";
import { SettingsDialogs } from "../features/settings/SettingsDialog";
import {
  selectedText,
  useSelection,
  writeClipboard,
} from "../stores/selectionStore";

async function pickAndOpen() {
  const picked = await openDialog({
    multiple: true,
    directory: false,
    filters: [{ name: "PDF", extensions: ["pdf"] }],
  });
  const paths = Array.isArray(picked) ? picked : picked ? [picked] : [];
  for (const p of paths) await useDocument.getState().open(p);
}

function fileName(path: string): string {
  return path.split("/").pop() ?? path;
}

export function App() {
  const {
    error,
    notice,
    loading,
    passwordPrompt,
    closePrompt,
    recoveryPrompt,
    quitPrompt,
    recent,
    sidebar,
    clearError,
    setNotice,
  } = useDocument();
  const annotError = useAnnots((s) => s.error);
  const tab = useActiveTab();
  const [dragging, setDragging] = useState(false);
  const { t } = useTranslation();

  // Finder "다음으로 열기"·Dock 드롭으로 들어온 파일, 그리고 드래그앤드롭.
  useEffect(() => {
    const openPdfs = async (paths: string[]) => {
      for (const p of paths.filter((x) => x.toLowerCase().endsWith(".pdf"))) {
        await useDocument.getState().open(p);
      }
    };
    // Rust는 경로를 대기 목록에 넣고 알림만 보낸다. 대기 목록에서 꺼내야 다시 열리지 않는다.
    const drainPending = () => void commands.takePendingOpens().then(openPdfs);
    drainPending();
    const unlistenOpen = listen("open-files", drainPending);
    // 창 닫기·⌘Q: 저장하지 않은 문서가 있으면 Rust가 막고 묻게 한다.
    const unlistenQuit = listen("confirm-quit", () =>
      useDocument.getState().setQuitPrompt(true),
    );
    const unlistenDrop = getCurrentWebview().onDragDropEvent((e) => {
      if (e.payload.type === "enter" || e.payload.type === "over")
        setDragging(true);
      else if (e.payload.type === "leave") setDragging(false);
      else if (e.payload.type === "drop") {
        setDragging(false);
        void openPdfs(e.payload.paths);
      }
    });
    return () => {
      void unlistenOpen.then((f) => f());
      void unlistenQuit.then((f) => f());
      void unlistenDrop.then((f) => f());
    };
  }, []);

  // 페이지 구성이 바뀌면 페이지 번호에 묶인 것(텍스트·선택·검색 결과)을 모두 버린다.
  useEffect(
    () =>
      onStructureChange((info) => {
        useDocument.getState().updateDoc(info);
        forgetDoc(info.id);
        useContent.getState().forgetDoc(info.id);
        if (useSelection.getState().sel?.doc === info.id)
          useSelection.getState().clear();
        if (useSearch.getState().doc === info.id) useSearch.getState().reset();
      }),
    [],
  );

  // 탭을 바꾸면 선택과 이전 문서의 검색 결과를 비운다.
  const activeId = tab?.doc.id ?? null;
  useEffect(() => {
    useSelection.getState().clear();
    if (useSearch.getState().doc !== activeId) useSearch.getState().reset();
  }, [activeId]);

  useKeyboardShortcuts();
  useMenuEvents();
  useEffect(() => {
    void useSettings.getState().load();
  }, []);

  return (
    <div className="app">
      <TabBar />
      <Toolbar />
      {tab && !tab.organize && (
        <ScanBanner doc={tab.doc.id} current={tab.currentPage} pageCount={tab.doc.pageCount} />
      )}
      {error && (
        <div className="banner" role="alert">
          {error}
          <button onClick={clearError}>{t("common.close")}</button>
        </div>
      )}
      {notice && (
        <div className="banner notice" role="status">
          {notice}
          <button onClick={() => setNotice(null)}>{t("common.close")}</button>
        </div>
      )}
      {annotError && (
        <div className="banner" role="alert">
          {annotError}
          <button onClick={() => useAnnots.getState().clearError()}>
            {t("common.close")}
          </button>
        </div>
      )}
      <main className="main">
        {tab ? (
          <div className="workspace">
            {tab.organize ? (
              <OrganizeView key={tab.doc.id} tab={tab} />
            ) : (
              <>
                {sidebar && <Sidebar tab={tab} mode={sidebar} />}
                <div className="viewer-pane">
                  <Viewer key={tab.doc.id} tab={tab} />
                </div>
              </>
            )}
          </div>
        ) : (
          <div className="empty">
            <button
              className="primary"
              onClick={pickAndOpen}
              disabled={loading}
            >
              {t("app.openPdf")}
            </button>
            <p className="hint">{t("app.dropHint")}</p>
            <button onClick={() => useConvert.getState().showCombine()}>{t("convert.combineButtonLong")}</button>
            {recent.length > 0 && (
              <section className="recent">
                <h2>{t("app.recentFiles")}</h2>
                <ul>
                  {recent.map((p) => (
                    <li key={p}>
                      <button
                        onClick={() => void useDocument.getState().open(p)}
                        title={p}
                      >
                        {fileName(p)}
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            )}
          </div>
        )}
        {dragging && <div className="drop-overlay">{t("app.dropOverlay")}</div>}
      </main>
      {passwordPrompt && <PasswordDialog key={passwordPrompt.path} />}
      {closePrompt !== null && <ClosePrompt doc={closePrompt} />}
      {recoveryPrompt && <RecoveryPrompt />}
      {quitPrompt && <QuitPrompt />}
      <SettingsDialogs />
      <DecorDialog />
      <SecurityDialog />
      <OcrDialog />
      <CompressDialog />
      <ConvertDialogs />
    </div>
  );
}

function TabBar() {
  const { tabs, activeId, activate, closeTab } = useDocument();
  const { t } = useTranslation();
  if (tabs.length === 0) return null;
  return (
    <nav className="tabbar" role="tablist">
      {tabs.map((tb) => (
        <div
          key={tb.doc.id}
          role="tab"
          aria-selected={tb.doc.id === activeId}
          className={`tab ${tb.doc.id === activeId ? "active" : ""}`}
          title={tb.doc.path}
          onMouseDown={(e) => {
            if (e.button === 1)
              void closeTab(tb.doc.id); // 가운데 클릭으로 닫기
            else activate(tb.doc.id);
          }}
        >
          <TabTitle
            id={tb.doc.id}
            label={tb.doc.title ?? fileName(tb.doc.path)}
          />
          <button
            className="tab-close"
            aria-label={t("tabs.close")}
            onMouseDown={(e) => e.stopPropagation()}
            onClick={() => void closeTab(tb.doc.id)}
          >
            ×
          </button>
        </div>
      ))}
      <button
        className="tab-new"
        onClick={pickAndOpen}
        title={t("toolbar.openTitle")}
        aria-label={t("tabs.openFile")}
      >
        +
      </button>
    </nav>
  );
}

function TabTitle({ id, label }: { id: DocId; label: string }) {
  const dirty = useDocEdits(id).dirty;
  const { t } = useTranslation();
  return (
    <span>
      {dirty && (
        <span className="dirty-dot" title={t("tabs.unsaved")}>
          ●{" "}
        </span>
      )}
      {label}
    </span>
  );
}

// 이름·설명은 `annot.tools.<tool>.label`·`.title` 번역 키에서 그릴 때 가져온다.
const TOOLS: Tool[] = [
  "select",
  "content",
  "redact",
  "highlight",
  "underline",
  "strikeOut",
  "note",
  "freeText",
  "square",
  "circle",
  "ink",
];

/** 양식이 있는 문서에서만: 필드 강조 켜고 끄기. */
function FormToggle({ doc }: { doc: DocId }) {
  const count = useForm((s) => s.fields[doc]?.length ?? 0);
  const highlight = useForm((s) => s.highlight);
  const { t } = useTranslation();
  if (!count) return null;
  return (
    <button
      className={highlight ? "pressed" : ""}
      aria-pressed={highlight}
      title={t("form.highlightTitle", { count })}
      onClick={() => useForm.getState().setHighlight(!highlight)}
    >
      {t("form.highlight")}
    </button>
  );
}

function AnnotTools({ doc, page }: { doc: DocId; page: number }) {
  const tool = useAnnots((s) => s.tool);
  const color = useAnnots((s) => s.colors[s.tool]);
  const { setTool, setColor } = useAnnots.getState();
  const { t } = useTranslation();
  return (
    <div
      className="annot-tools"
      role="toolbar"
      aria-label={t("annot.toolsLabel")}
    >
      {TOOLS.map((x) => (
        <button
          key={x}
          className={tool === x ? "pressed" : ""}
          aria-pressed={tool === x}
          title={t(`annot.tools.${x}.title`)}
          aria-label={t(`annot.tools.${x}.title`)}
          onClick={() => setTool(x)}
        >
          {t(`annot.tools.${x}.label`)}
        </button>
      ))}
      {tool === "content" && <ContentTools doc={doc} page={page} />}
      {tool === "select" && <FormToggle doc={doc} />}
      {tool === "redact" && <RedactTools doc={doc} />}
      {tool !== "select" && tool !== "redact" && (
        <span
          className="palette"
          role="radiogroup"
          aria-label={t("annot.colorGroup")}
        >
          {PALETTE.map((p) => {
            const on =
              p.color.r === color.r &&
              p.color.g === color.g &&
              p.color.b === color.b;
            return (
              <button
                key={p.labelKey}
                role="radio"
                aria-checked={on}
                className={`swatch ${on ? "on" : ""}`}
                style={{ background: cssColor(p.color) }}
                title={t(p.labelKey)}
                aria-label={t(p.labelKey)}
                onClick={() => setColor(p.color)}
              />
            );
          })}
        </span>
      )}
      <UndoSave doc={doc} />
    </div>
  );
}

function UndoSave({ doc }: { doc: DocId }) {
  const edits = useDocEdits(doc);
  const { t } = useTranslation();
  return (
    <>
      <button
        onClick={() => void useAnnots.getState().undo(doc)}
        disabled={!edits.canUndo}
        title={t("toolbar.undo")}
        aria-label={t("toolbar.undo")}
      >
        ↶
      </button>
      <button
        onClick={() => void useAnnots.getState().undo(doc, true)}
        disabled={!edits.canRedo}
        title={t("toolbar.redo")}
        aria-label={t("toolbar.redo")}
      >
        ↷
      </button>
      <button
        onClick={() => void saveDoc(doc)}
        disabled={!edits.dirty}
        title={t("toolbar.saveTitle")}
      >
        {t("common.save")}
      </button>
    </>
  );
}

function Toolbar() {
  const tab = useActiveTab();
  const { sidebar, setSidebar, setZoom } = useDocument();
  const [pageInput, setPageInput] = useState("");
  const { t } = useTranslation();
  const currentPage = tab?.currentPage ?? 0;
  useEffect(() => setPageInput(String(currentPage + 1)), [currentPage]);

  if (!tab) {
    return (
      <header className="toolbar">
        <button onClick={pickAndOpen} title={t("toolbar.openTitle")}>
          {t("toolbar.open")}
        </button>
        <span className="spacer" />
        <SettingsButton />
      </header>
    );
  }

  const { doc, zoom } = tab;
  const organizeButton = (
    <button
      className={tab.organize ? "pressed" : ""}
      aria-pressed={tab.organize}
      onClick={() => useDocument.getState().setOrganize(!tab.organize)}
      title={t("toolbar.organizeTitle")}
    >
      {t("toolbar.organize")}
    </button>
  );
  const decorButton = <ToolsMenu run={runMenuAction} />;
  if (tab.organize) {
    return (
      <header className="toolbar">
        {organizeButton}
        {decorButton}
        <button onClick={pickAndOpen} title={t("toolbar.openTitle")}>
          {t("toolbar.open")}
        </button>
        <span className="spacer" />
        <UndoSave doc={doc.id} />
      </header>
    );
  }
  const zoomLabel =
    zoom.kind === "fitWidth"
      ? t("toolbar.fitWidth")
      : zoom.kind === "fitPage"
        ? t("toolbar.fitPage")
        : `${Math.round(zoom.value * 100)}%`;
  const goto = () => {
    const n = Number.parseInt(pageInput, 10);
    if (Number.isFinite(n))
      gotoPage(Math.min(doc.pageCount, Math.max(1, n)) - 1);
  };

  return (
    <header className="toolbar">
      <button
        className={sidebar ? "pressed" : ""}
        onClick={() => setSidebar(sidebar ? null : "thumbs")}
        title={t("toolbar.sidebarTitle")}
        aria-pressed={!!sidebar}
      >
        {t("toolbar.sidebar")}
      </button>
      <button onClick={pickAndOpen} title={t("toolbar.openTitle")}>
        {t("toolbar.open")}
      </button>
      {organizeButton}
      {decorButton}
      <AnnotTools doc={doc.id} page={currentPage} />
      {/* 오른쪽 묶음: 좁으면 통째로 다음 줄로 넘어간다 */}
      <div className="toolbar-group toolbar-right">
      <form
        className="page-nav"
        onSubmit={(e) => {
          e.preventDefault();
          goto();
        }}
      >
        <input
          aria-label={t("toolbar.pageNumber")}
          value={pageInput}
          onChange={(e) => setPageInput(e.target.value)}
          onBlur={() => setPageInput(String(currentPage + 1))}
          inputMode="numeric"
        />
        <span>/ {doc.pageCount}</span>
      </form>
      <button
        onClick={() => setZoom(stepZoom(zoom, -1))}
        title={t("toolbar.zoomOut")}
        aria-label={t("toolbar.zoomOut")}
      >
        −
      </button>
      <button
        className="zoom-label"
        onClick={() =>
          setZoom(
            zoom.kind === "fitWidth"
              ? { kind: "fitPage" }
              : { kind: "fitWidth" },
          )
        }
        title={t("toolbar.zoomToggle")}
      >
        {zoomLabel}
      </button>
      <button
        onClick={() => setZoom(stepZoom(zoom, 1))}
        title={t("toolbar.zoomIn")}
        aria-label={t("toolbar.zoomIn")}
      >
        +
      </button>
      <button onClick={openSearch} title={t("toolbar.searchTitle")}>
        {t("toolbar.search")}
      </button>
      <SettingsButton />
      </div>
    </header>
  );
}

function SettingsButton() {
  const { t } = useTranslation();
  return (
    <button
      onClick={() => useSettings.getState().setDialog("settings")}
      title={t("settings.open")}
      aria-label={t("settings.title")}
    >
      ⚙
    </button>
  );
}

function openSearch() {
  useDocument.getState().setSidebar("search");
  // 패널이 이미 열려 있으면 입력칸에 다시 초점을 준다.
  setTimeout(() => window.dispatchEvent(new Event("tsp:focus-search")), 0);
}

/** 현재 배율에서 한 단계 확대·축소. 폭 맞춤 상태면 100%를 기준으로 한다. */
function stepZoom(zoom: ZoomMode, dir: 1 | -1): ZoomMode {
  const cur = zoom.kind === "scale" ? zoom.value : 1;
  const next =
    dir > 0
      ? ZOOM_STEPS.find((z) => z > cur + 1e-6)
      : [...ZOOM_STEPS].reverse().find((z) => z < cur - 1e-6);
  return { kind: "scale", value: next ?? cur };
}

function isTextInput(el: EventTarget | null): boolean {
  return (
    el instanceof HTMLInputElement ||
    el instanceof HTMLTextAreaElement ||
    el instanceof HTMLSelectElement
  );
}

/** 선택한 주석(활성 문서). */
function selectedAnnot(doc: DocId): string | null {
  const s = useAnnots.getState().selected;
  return s && s.doc === doc ? s.id : null;
}

/** 인쇄: 지금 편집 상태를 macOS 인쇄 창으로. */
async function printDoc(doc: DocId) {
  try {
    await commands.printDocument(doc);
  } catch (e) {
    useAnnots.setState({ error: describeError(e) });
  }
}

/** 메뉴 막대 항목(Rust `menu.rs`의 ID) → 앱 동작. 단축키와 같은 동작을 부른다. */
export function runMenuAction(id: string) {
  const s = useDocument.getState();
  const tab = s.tabs.find((t) => t.doc.id === s.activeId);
  switch (id) {
    case "open":
      return void pickAndOpen();
    case "settings":
      return useSettings.getState().setDialog("settings");
    case "images_to_pdf":
      return useConvert.getState().showCombine();
  }
  if (!tab) return;
  const doc = tab.doc;
  switch (id) {
    case "close":
      return void s.closeTab();
    case "save":
      return void saveDoc(doc.id, false);
    case "save_as":
      return void saveDoc(doc.id, true);
    case "export_images":
      return useConvert.getState().showExport(doc.id, doc.path, tab.currentPage, doc.pageCount);
    case "compress":
      return useCompressDialog.getState().show(doc.id, doc.path);
    case "print":
      return void printDoc(doc.id);
    case "undo":
    case "redo":
      // 글 입력칸에 초점이 있으면 입력칸의 실행 취소(단축키를 앱이 넘긴 경우)
      if (isTextInput(document.activeElement)) return void document.execCommand(id);
      return void useAnnots.getState().undo(doc.id, id === "redo");
    case "zoom_in":
      return s.setZoom(stepZoom(tab.zoom, 1));
    case "zoom_out":
      return s.setZoom(stepZoom(tab.zoom, -1));
    case "fit_width":
      return s.setZoom({ kind: "fitWidth" });
    case "fit_page":
      return s.setZoom({ kind: "fitPage" });
    case "sidebar":
      return s.setSidebar(s.sidebar ? null : "thumbs");
    case "organize":
      return s.setOrganize(!tab.organize);
    case "find":
      return openSearch();
    case "watermark":
      return useDecorDialog.getState().show(doc.id);
    case "security":
      return useSecurityDialog.getState().show(doc.id);
    case "ocr":
      return useOcrDialog.getState().show(doc.id, tab.currentPage, doc.pageCount);
  }
}

function useMenuEvents() {
  useEffect(() => {
    const un = listen<string>("menu", (e) => runMenuAction(e.payload));
    return () => void un.then((f) => f());
  }, []);
}

function useKeyboardShortcuts() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const s = useDocument.getState();
      const tab = s.tabs.find((t) => t.doc.id === s.activeId);

      // 페이지 관리 화면은 자체 단축키(⌘A, ⌫, Esc)를 쓴다.
      const organizing = tab?.organize ?? false;
      if (e.altKey && e.metaKey && e.code === "KeyP" && tab) {
        e.preventDefault();
        s.setOrganize(!tab.organize);
        return;
      }
      if (e.key === "Escape" && !isTextInput(e.target) && !organizing) {
        useSelection.getState().clear();
        if (useContent.getState().selected) {
          useContent.getState().select(null);
          return;
        }
        const a = useAnnots.getState();
        if (a.selected) a.select(0, null);
        else a.setTool("select");
        return;
      }
      if (
        (e.key === "Backspace" || e.key === "Delete") &&
        tab &&
        !organizing &&
        !isTextInput(e.target)
      ) {
        if (useAnnots.getState().tool === "content") {
          if (deleteSelectedContent()) e.preventDefault();
          return;
        }
        const id = selectedAnnot(tab.doc.id);
        if (id) {
          e.preventDefault();
          void useAnnots.getState().remove(tab.doc.id, id);
        }
        return;
      }
      if (!e.metaKey) return;
      const key = e.key.toLowerCase();
      const run = (f: () => void) => {
        e.preventDefault();
        f();
      };

      if (key === "o") return run(() => void pickAndOpen());
      if (e.key === ",")
        return run(() => useSettings.getState().setDialog("settings"));
      if (!tab) return;
      if (key === "w") return run(() => void s.closeTab());
      if (key === "p" && !e.altKey) return run(() => void printDoc(tab.doc.id));
      if (key === "s") return run(() => void saveDoc(tab.doc.id, e.shiftKey));
      if (key === "z" && !isTextInput(e.target))
        return run(
          () => void useAnnots.getState().undo(tab.doc.id, e.shiftKey),
        );
      if (key === "f") return run(openSearch);
      if (key === "g")
        return run(() => useSearch.getState().step(e.shiftKey ? -1 : 1));
      if (e.shiftKey && (e.key === "]" || e.key === "}"))
        return run(() => s.cycleTab(1));
      if (e.shiftKey && (e.key === "[" || e.key === "{"))
        return run(() => s.cycleTab(-1));
      if (e.altKey && key === "s")
        return run(() => s.setSidebar(s.sidebar ? null : "thumbs"));
      if (key === "=" || key === "+")
        return run(() => s.setZoom(stepZoom(tab.zoom, 1)));
      if (key === "-") return run(() => s.setZoom(stepZoom(tab.zoom, -1)));
      if (key === "0") return run(() => s.setZoom({ kind: "fitWidth" }));
      if (key === "9") return run(() => s.setZoom({ kind: "fitPage" }));
      if (
        key === "c" &&
        !isTextInput(e.target) &&
        useSelection.getState().sel
      ) {
        return run(() => void selectedText().then(writeClipboard));
      }
      if (key === "a" && !isTextInput(e.target) && !organizing) {
        // 현재 페이지 전체 선택
        return run(() => {
          const sel = useSelection.getState();
          sel.begin(tab.doc.id, { page: tab.currentPage, index: 0 });
          sel.extend({ page: tab.currentPage, index: Number.MAX_SAFE_INTEGER });
          sel.end();
        });
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

function PasswordDialog() {
  const { passwordPrompt, open, cancelPassword, loading } = useDocument();
  const [value, setValue] = useState("");
  const { t } = useTranslation();
  if (!passwordPrompt) return null;
  return (
    <div className="modal-backdrop">
      <form
        className="modal"
        onSubmit={(e) => {
          e.preventDefault();
          void open(passwordPrompt.path, value);
        }}
      >
        <h2>{t("dialogs.password.title")}</h2>
        <p>
          {t("dialogs.password.message", {
            file: fileName(passwordPrompt.path),
          })}
        </p>
        <input
          type="password"
          autoFocus
          value={value}
          onChange={(e) => setValue(e.target.value)}
          aria-label={t("dialogs.password.label")}
        />
        {passwordPrompt.retry && (
          <p className="field-error">{t("dialogs.password.retry")}</p>
        )}
        <div className="modal-actions">
          <button type="button" onClick={cancelPassword}>
            {t("common.cancel")}
          </button>
          <button
            type="submit"
            className="primary"
            disabled={loading || value.length === 0}
          >
            {t("common.open")}
          </button>
        </div>
      </form>
    </div>
  );
}

function ClosePrompt({ doc }: { doc: DocId }) {
  const { tabs, closeTab, setClosePrompt } = useDocument();
  const { t } = useTranslation();
  const tab = tabs.find((t) => t.doc.id === doc);
  if (!tab) return null;
  const close = () => {
    setClosePrompt(null);
    void closeTab(doc, true);
  };
  return (
    <div className="modal-backdrop">
      <div className="modal" role="alertdialog" aria-labelledby="close-title">
        <h2 id="close-title">{t("dialogs.close.title")}</h2>
        <p>{t("dialogs.close.message", { file: fileName(tab.doc.path) })}</p>
        <div className="modal-actions">
          <button onClick={close}>{t("dialogs.close.dontSave")}</button>
          <span className="spacer" />
          <button onClick={() => setClosePrompt(null)}>
            {t("common.cancel")}
          </button>
          <button
            className="primary"
            autoFocus
            onClick={() => void saveDoc(doc).then((ok) => ok && close())}
          >
            {t("common.save")}
          </button>
        </div>
      </div>
    </div>
  );
}

function RecoveryPrompt() {
  const { recoveryPrompt, tabs, setRecoveryPrompt } = useDocument();
  const { t, i18n } = useTranslation();
  if (!recoveryPrompt) return null;
  const { doc, info } = recoveryPrompt;
  const tab = tabs.find((t) => t.doc.id === doc);
  const when = new Date(info.savedAt).toLocaleString(
    i18n.language === "ko" ? "ko-KR" : i18n.language,
  );
  return (
    <div className="modal-backdrop">
      <div
        className="modal"
        role="alertdialog"
        aria-labelledby="recovery-title"
      >
        <h2 id="recovery-title">{t("dialogs.recovery.title")}</h2>
        <p>
          {t("dialogs.recovery.message", {
            file: tab
              ? fileName(tab.doc.path)
              : t("dialogs.recovery.thisDocument"),
            when,
          })}
        </p>
        <div className="modal-actions">
          <button
            onClick={() => {
              setRecoveryPrompt(null);
              void commands.discardRecovery(doc);
            }}
          >
            {t("dialogs.recovery.discard")}
          </button>
          <button
            className="primary"
            autoFocus
            onClick={() => {
              setRecoveryPrompt(null);
              void useAnnots.getState().restore(doc);
            }}
          >
            {t("dialogs.recovery.recover")}
          </button>
        </div>
      </div>
    </div>
  );
}

function QuitPrompt() {
  const { tabs, setQuitPrompt } = useDocument();
  const dirty = tabs.filter((t) => useAnnots.getState().docs[t.doc.id]?.dirty);
  const [busy, setBusy] = useState(false);
  const { t } = useTranslation();
  const quitWithoutSaving = async () => {
    for (const d of dirty) await commands.discardRecovery(d.doc.id);
    await commands.quitApp();
  };
  const saveAllAndQuit = async () => {
    setBusy(true);
    for (const d of dirty) {
      if (!(await saveDoc(d.doc.id))) {
        setBusy(false);
        return; // 실패한 문서가 있으면 끝내지 않는다(오류 배너를 본다).
      }
    }
    await commands.quitApp();
  };
  return (
    <div className="modal-backdrop">
      <div className="modal" role="alertdialog" aria-labelledby="quit-title">
        <h2 id="quit-title">{t("dialogs.quit.title")}</h2>
        <ul className="quit-list">
          {dirty.map((d) => (
            <li key={d.doc.id}>{fileName(d.doc.path)}</li>
          ))}
        </ul>
        <div className="modal-actions">
          <button onClick={() => void quitWithoutSaving()} disabled={busy}>
            {t("dialogs.quit.quitWithoutSaving")}
          </button>
          <span className="spacer" />
          <button onClick={() => setQuitPrompt(false)} disabled={busy}>
            {t("common.cancel")}
          </button>
          <button
            className="primary"
            autoFocus
            onClick={() => void saveAllAndQuit()}
            disabled={busy}
          >
            {t("dialogs.quit.saveAllAndQuit")}
          </button>
        </div>
      </div>
    </div>
  );
}
