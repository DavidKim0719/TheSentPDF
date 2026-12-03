// 압축 대화상자: 단계를 고르면 줄어든 크기를 미리 계산해 보여 주고, 다른 이름으로 저장한다(열린 문서는 그대로).
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import { create } from "zustand";
import { commands, describeError, type CompressLevel, type CompressReport, type DocId } from "../../ipc/api";
import { useModal } from "../settings/SettingsDialog";

interface CompressDialogState {
  open: { doc: DocId; path: string } | null;
  show: (doc: DocId, path: string) => void;
  close: () => void;
}

export const useCompressDialog = create<CompressDialogState>((set) => ({
  open: null,
  show: (doc, path) => set({ open: { doc, path } }),
  close: () => set({ open: null }),
}));

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(n < 10 * 1024 ? 1 : 0)} KB`;
  return `${(n / 1024 / 1024).toFixed(n < 10 * 1024 * 1024 ? 1 : 0)} MB`;
}

/** `a/b/이름.pdf` → `a/b/이름-압축.pdf` */
export function compressedPath(path: string, suffix: string): string {
  const m = path.match(/^(.*?)(\.pdf)?$/i);
  return `${m?.[1] ?? path}-${suffix}.pdf`;
}

const LEVELS: CompressLevel[] = ["low", "medium", "high"];

export function CompressDialog() {
  const open = useCompressDialog((s) => s.open);
  if (!open) return null;
  return <CompressDialogInner key={open.doc} {...open} />;
}

function CompressDialogInner({ doc, path }: { doc: DocId; path: string }) {
  const { t } = useTranslation();
  const close = useCompressDialog((s) => s.close);
  const ref = useModal(close);
  const [level, setLevel] = useState<CompressLevel>("medium");
  const [preview, setPreview] = useState<CompressReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState<{ path: string; report: CompressReport } | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    setPreview(null);
    setError(null);
    commands
      .compressPreview(doc, level)
      .then((r) => alive && setPreview(r))
      .catch((e) => alive && setError(describeError(e)));
    return () => {
      alive = false;
    };
  }, [doc, level]);

  const saveAs = async () => {
    const picked = await saveDialog({
      defaultPath: compressedPath(path, t("compress.suffix")),
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (!picked) return;
    const target = picked.toLowerCase().endsWith(".pdf") ? picked : `${picked}.pdf`;
    setBusy(true);
    setError(null);
    try {
      const report = await commands.compressSave(doc, level, target);
      setSaved({ path: target, report });
    } catch (e) {
      setError(describeError(e));
    } finally {
      setBusy(false);
    }
  };

  const ratio = (r: CompressReport) => Math.max(0, Math.round((1 - r.compressed / Math.max(1, r.original)) * 100));

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && !busy && close()}>
      <div ref={ref} className="modal compress" role="dialog" aria-modal="true" aria-labelledby="compress-title">
        <h2 id="compress-title">{t("compress.title")}</h2>
        {saved ? (
          <p role="status">
            {t("compress.saved", {
              name: saved.path.split("/").pop(),
              size: formatBytes(saved.report.compressed),
              ratio: ratio(saved.report),
            })}
          </p>
        ) : (
          <>
            <p className="hint">{t("compress.intro")}</p>
            <fieldset className="ocr-scope" disabled={busy}>
              <legend>{t("compress.level")}</legend>
              {LEVELS.map((l) => (
                <label key={l} className="compress-level">
                  <input type="radio" name="compress-level" checked={level === l} onChange={() => setLevel(l)} />
                  <span>
                    <strong>{t(`compress.levels.${l}.label`)}</strong>
                    <span className="hint">{t(`compress.levels.${l}.desc`)}</span>
                  </span>
                </label>
              ))}
            </fieldset>
            <p className="compress-result" role="status" aria-live="polite">
              {preview
                ? preview.compressed >= preview.original
                  ? t("compress.noGain", { size: formatBytes(preview.original) })
                  : t("compress.preview", {
                      from: formatBytes(preview.original),
                      to: formatBytes(preview.compressed),
                      ratio: ratio(preview),
                    })
                : !error && t("compress.calculating")}
            </p>
          </>
        )}
        {error && <p className="field-error">{error}</p>}
        <div className="modal-actions">
          <span className="spacer" />
          {saved ? (
            <button type="button" className="primary" onClick={close}>
              {t("common.close")}
            </button>
          ) : (
            <>
              <button type="button" onClick={close} disabled={busy}>
                {t("common.cancel")}
              </button>
              <button
                type="button"
                className="primary"
                disabled={busy || !preview || preview.compressed >= preview.original}
                onClick={() => void saveAs()}
              >
                {t("compress.save")}
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
