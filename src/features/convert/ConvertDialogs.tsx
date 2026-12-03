// 변환 대화상자: 페이지 → 이미지 파일(진행·취소), 이미지 파일들 → 새 PDF(순서 바꾸기, 페이지 크기).
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { create } from "zustand";
import { commands, describeError, type DocId, type ImageKind, type PageLayout } from "../../ipc/api";
import { useDocument } from "../../stores/documentStore";
import { NumField } from "../decor/DecorDialog";
import { useModal } from "../settings/SettingsDialog";

interface ConvertState {
  exporting: { doc: DocId; path: string; current: number; pageCount: number } | null;
  combining: boolean;
  showExport: (doc: DocId, path: string, current: number, pageCount: number) => void;
  showCombine: () => void;
  close: () => void;
}

export const useConvert = create<ConvertState>((set) => ({
  exporting: null,
  combining: false,
  showExport: (doc, path, current, pageCount) => set({ exporting: { doc, path, current, pageCount } }),
  showCombine: () => set({ combining: true }),
  close: () => set({ exporting: null, combining: false }),
}));

const baseName = (p: string) => (p.split("/").pop() ?? p).replace(/\.pdf$/i, "");
const dirName = (p: string) => p.slice(0, Math.max(0, p.lastIndexOf("/")));

/** `이름-001.png`처럼 쪽 번호를 자릿수 맞춰 붙인 파일 이름. */
export function imageFileName(stem: string, page: number, total: number, kind: ImageKind): string {
  const width = Math.max(2, String(total).length);
  return `${stem}-${String(page + 1).padStart(width, "0")}.${kind === "png" ? "png" : "jpg"}`;
}

export function ConvertDialogs() {
  const exporting = useConvert((s) => s.exporting);
  const combining = useConvert((s) => s.combining);
  if (exporting) return <ExportImages key={exporting.doc} {...exporting} />;
  if (combining) return <CombineImages />;
  return null;
}

type Scope = "all" | "current" | "range";

function ExportImages({ doc, path, current, pageCount }: { doc: DocId; path: string; current: number; pageCount: number }) {
  const { t } = useTranslation();
  const close = useConvert((s) => s.close);
  const [kind, setKind] = useState<ImageKind>("png");
  const [dpi, setDpi] = useState(150);
  const [quality, setQuality] = useState(85);
  const [scope, setScope] = useState<Scope>("all");
  const [range, setRange] = useState({ from: 1, to: pageCount });
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [done, setDone] = useState<{ count: number; dir: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const cancelled = useRef(false);
  const running = progress !== null && done === null;
  const ref = useModal(() => (running ? (cancelled.current = true) : close()));

  const pages = (): number[] =>
    scope === "current"
      ? [current]
      : scope === "range"
        ? Array.from({ length: Math.max(0, range.to - range.from + 1) }, (_, i) => range.from - 1 + i).filter((p) => p < pageCount)
        : Array.from({ length: pageCount }, (_, i) => i);

  const start = async () => {
    const picked = await openDialog({ directory: true, defaultPath: dirName(path) || undefined });
    if (typeof picked !== "string") return;
    const list = pages();
    cancelled.current = false;
    setError(null);
    setProgress({ done: 0, total: list.length });
    const stem = baseName(path);
    try {
      for (const [i, p] of list.entries()) {
        if (cancelled.current) {
          setProgress(null);
          return;
        }
        await commands.exportPageImage(doc, p, kind, dpi, quality, `${picked}/${imageFileName(stem, p, pageCount, kind)}`);
        setProgress({ done: i + 1, total: list.length });
      }
      setDone({ count: list.length, dir: picked });
    } catch (e) {
      setError(describeError(e));
      setProgress(null);
    }
  };

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && !running && close()}>
      <div ref={ref} className="modal convert" role="dialog" aria-modal="true" aria-labelledby="export-title">
        <h2 id="export-title">{t("convert.exportTitle")}</h2>
        {done ? (
          <p role="status">{t("convert.exported", { count: done.count, dir: done.dir })}</p>
        ) : (
          <fieldset className="decor-panel convert-panel" disabled={running}>
            <div className="segmented" role="radiogroup" aria-label={t("convert.format")}>
              {(["png", "jpeg"] as const).map((k) => (
                <label key={k} className={kind === k ? "on" : ""}>
                  <input type="radio" name="img-kind" checked={kind === k} onChange={() => setKind(k)} />
                  {k.toUpperCase()}
                </label>
              ))}
            </div>
            <label className="field">
              <span>{t("convert.dpi")}</span>
              <select value={dpi} onChange={(e) => setDpi(Number(e.target.value))}>
                {[72, 150, 300, 600].map((d) => (
                  <option key={d} value={d}>
                    {t(`convert.dpis.${d}`)}
                  </option>
                ))}
              </select>
            </label>
            {kind === "jpeg" && (
              <label className="field">
                <span>{t("convert.quality")}</span>
                <span className="decor-range">
                  <input type="range" min={30} max={100} value={quality} onChange={(e) => setQuality(Number(e.target.value))} />
                  <output>{quality}</output>
                </span>
              </label>
            )}
            <div className="field">
              <span>{t("decor.pages")}</span>
              <span className="decor-pages">
                <select value={scope} aria-label={t("decor.pages")} onChange={(e) => setScope(e.target.value as Scope)}>
                  <option value="all">{t("convert.scopes.all", { count: pageCount })}</option>
                  <option value="current">{t("convert.scopes.current", { page: current + 1 })}</option>
                  <option value="range">{t("decor.pageKinds.range")}</option>
                </select>
                {scope === "range" && (
                  <>
                    <NumField
                      min={1}
                      max={pageCount}
                      integer
                      value={range.from}
                      label={t("decor.from")}
                      onChange={(from) => setRange({ from, to: Math.max(from, range.to) })}
                    />
                    –
                    <NumField
                      min={1}
                      max={pageCount}
                      integer
                      value={range.to}
                      label={t("decor.to")}
                      onChange={(to) => setRange({ to, from: Math.min(range.from, to) })}
                    />
                  </>
                )}
              </span>
            </div>
            <p className="hint">{t("convert.exportHint", { name: imageFileName(baseName(path), 0, pageCount, kind) })}</p>
          </fieldset>
        )}
        {progress && !done && (
          <div className="ocr-progress">
            <progress max={progress.total} value={progress.done} />
            <span role="status">{t("convert.progress", { done: progress.done, total: progress.total })}</span>
          </div>
        )}
        {error && <p className="field-error">{error}</p>}
        <div className="modal-actions">
          <span className="spacer" />
          {done ? (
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
                {t("convert.exportStart")}
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

function CombineImages() {
  const { t } = useTranslation();
  const close = useConvert((s) => s.close);
  const ref = useModal(close);
  const [files, setFiles] = useState<string[]>([]);
  const [layout, setLayout] = useState<PageLayout>("a4");
  const [margin, setMargin] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const add = async () => {
    const picked = await openDialog({
      multiple: true,
      filters: [{ name: t("content.imageFilter"), extensions: ["png", "jpg", "jpeg", "heic", "heif", "tif", "tiff"] }],
    });
    const list = Array.isArray(picked) ? picked : typeof picked === "string" ? [picked] : [];
    setFiles((f) => [...f, ...list.filter((p) => !f.includes(p))]);
  };
  const move = (i: number, d: -1 | 1) =>
    setFiles((f) => {
      const j = i + d;
      if (j < 0 || j >= f.length) return f;
      const next = [...f];
      [next[i], next[j]] = [next[j], next[i]];
      return next;
    });

  const make = async () => {
    const first = files[0];
    const target = await saveDialog({
      defaultPath: `${dirName(first)}/${t("convert.defaultName")}.pdf`,
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (!target) return;
    const out = target.toLowerCase().endsWith(".pdf") ? target : `${target}.pdf`;
    setBusy(true);
    setError(null);
    try {
      await commands.imagesToPdf(files, layout, margin, out);
      close();
      await useDocument.getState().open(out);
    } catch (e) {
      setError(describeError(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && !busy && close()}>
      <div ref={ref} className="modal convert" role="dialog" aria-modal="true" aria-labelledby="combine-title">
        <h2 id="combine-title">{t("convert.combineTitle")}</h2>
        <p className="hint">{t("convert.combineIntro")}</p>
        <ol className="convert-files" aria-label={t("convert.files")}>
          {files.map((f, i) => (
            <li key={f}>
              <span className="convert-file" title={f}>
                {f.split("/").pop()}
              </span>
              <button type="button" onClick={() => move(i, -1)} disabled={i === 0} aria-label={t("convert.up")} title={t("convert.up")}>
                ↑
              </button>
              <button
                type="button"
                onClick={() => move(i, 1)}
                disabled={i === files.length - 1}
                aria-label={t("convert.down")}
                title={t("convert.down")}
              >
                ↓
              </button>
              <button
                type="button"
                onClick={() => setFiles(files.filter((x) => x !== f))}
                aria-label={t("convert.remove")}
                title={t("convert.remove")}
              >
                ×
              </button>
            </li>
          ))}
          {!files.length && <li className="hint">{t("convert.noFiles")}</li>}
        </ol>
        <button type="button" onClick={() => void add()} disabled={busy}>
          {t("convert.addImages")}
        </button>
        <label className="field">
          <span>{t("convert.pageSize")}</span>
          <select value={layout} onChange={(e) => setLayout(e.target.value as PageLayout)}>
            {(["fit", "a4", "letter"] as const).map((l) => (
              <option key={l} value={l}>
                {t(`convert.layouts.${l}`)}
              </option>
            ))}
          </select>
        </label>
        <label className="field">
          <span>{t("convert.margin")}</span>
          <select value={margin} onChange={(e) => setMargin(Number(e.target.value))}>
            {[0, 18, 36].map((m) => (
              <option key={m} value={m}>
                {t(`convert.margins.${m}`)}
              </option>
            ))}
          </select>
        </label>
        {error && <p className="field-error">{error}</p>}
        <div className="modal-actions">
          <span className="spacer" />
          <button type="button" onClick={close} disabled={busy}>
            {t("common.cancel")}
          </button>
          <button type="button" className="primary" disabled={busy || !files.length} onClick={() => void make()}>
            {t("convert.make")}
          </button>
        </div>
      </div>
    </div>
  );
}
