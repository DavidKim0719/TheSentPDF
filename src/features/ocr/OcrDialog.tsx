// 글자 인식(OCR) 대화상자: 고른 페이지를 차례로 인식하고(진행 표시·취소), 끝나면 한 번에 넣는다(⌘Z 한 번으로 되돌림).
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { create } from "zustand";
import { commands, describeError, type DocId, type OcrPage } from "../../ipc/api";
import { useAnnots } from "../../stores/annotStore";
import { useModal } from "../settings/SettingsDialog";

interface OcrDialogState {
  open: { doc: DocId; current: number; pageCount: number } | null;
  show: (doc: DocId, current: number, pageCount: number) => void;
  close: () => void;
}

export const useOcrDialog = create<OcrDialogState>((set) => ({
  open: null,
  show: (doc, current, pageCount) => set({ open: { doc, current, pageCount } }),
  close: () => set({ open: null }),
}));

type Scope = "scanned" | "current" | "all";

export function OcrDialog() {
  const open = useOcrDialog((s) => s.open);
  if (!open) return null;
  return <OcrDialogInner key={open.doc} {...open} />;
}

function OcrDialogInner({ doc, current, pageCount }: { doc: DocId; current: number; pageCount: number }) {
  const { t } = useTranslation();
  const close = useOcrDialog((s) => s.close);
  const [scanned, setScanned] = useState<number[] | null>(null);
  const [scope, setScope] = useState<Scope>("scanned");
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [result, setResult] = useState<{ pages: number; words: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const cancelled = useRef(false);
  const running = progress !== null && result === null;
  const ref = useModal(() => {
    if (running) cancelled.current = true;
    else close();
  });

  useEffect(() => {
    let alive = true;
    commands
      .scannedPages(doc)
      .then((p) => {
        if (!alive) return;
        setScanned(p);
        if (p.length === 0) setScope("current");
      })
      .catch((e) => alive && setError(describeError(e)));
    return () => {
      alive = false;
    };
  }, [doc]);

  const pages = (): number[] =>
    scope === "scanned"
      ? (scanned ?? [])
      : scope === "current"
        ? [current]
        : Array.from({ length: pageCount }, (_, i) => i);

  const start = async () => {
    const list = pages();
    if (!list.length) return;
    cancelled.current = false;
    setError(null);
    setProgress({ done: 0, total: list.length });
    const results: OcrPage[] = [];
    try {
      for (const [i, p] of list.entries()) {
        if (cancelled.current) {
          setProgress(null);
          return;
        }
        results.push(await commands.recognizePage(doc, p));
        setProgress({ done: i + 1, total: list.length });
      }
      const st = await commands.applyOcr(doc, results);
      useAnnots.getState().apply(doc, st);
      setResult({
        pages: results.filter((r) => r.words.length > 0).length,
        words: results.reduce((n, r) => n + r.words.length, 0),
      });
    } catch (e) {
      setError(describeError(e));
      setProgress(null);
    }
  };

  const scopes: Scope[] = ["scanned", "current", "all"];
  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && !running && close()}>
      <div ref={ref} className="modal ocr" role="dialog" aria-modal="true" aria-labelledby="ocr-title">
        <h2 id="ocr-title">{t("ocr.title")}</h2>
        <p className="hint">{t("ocr.intro")}</p>

        {result ? (
          <p role="status">{t("ocr.done", { pages: result.pages, words: result.words })}</p>
        ) : (
          <fieldset className="ocr-scope" disabled={running}>
            <legend>{t("ocr.pages")}</legend>
            {scopes.map((s) => (
              <label key={s} className="check">
                <input
                  type="radio"
                  name="ocr-scope"
                  checked={scope === s}
                  disabled={s === "scanned" && !scanned?.length}
                  onChange={() => setScope(s)}
                />
                {s === "scanned"
                  ? scanned === null
                    ? t("ocr.scopes.checking")
                    : t("ocr.scopes.scanned", { count: scanned.length })
                  : s === "current"
                    ? t("ocr.scopes.current", { page: current + 1 })
                    : t("ocr.scopes.all", { count: pageCount })}
              </label>
            ))}
            {scope !== "scanned" && <p className="hint">{t("ocr.duplicateHint")}</p>}
          </fieldset>
        )}

        {progress && !result && (
          <div className="ocr-progress">
            <progress max={progress.total} value={progress.done} />
            <span role="status">{t("ocr.progress", { done: progress.done, total: progress.total })}</span>
          </div>
        )}
        {error && <p className="field-error">{error}</p>}

        <div className="modal-actions">
          <span className="spacer" />
          {result ? (
            <button type="button" className="primary" onClick={close}>
              {t("common.close")}
            </button>
          ) : running ? (
            <button type="button" onClick={() => (cancelled.current = true)}>
              {t("common.cancel")}
            </button>
          ) : (
            <>
              <button type="button" onClick={close}>
                {t("common.cancel")}
              </button>
              <button type="button" className="primary" disabled={!pages().length} onClick={() => void start()}>
                {t("ocr.start")}
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
