// 스캔 문서를 열면 한 번 글자 인식을 권하는 안내 띠. 닫으면 그 문서에는 다시 띄우지 않는다.
import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { create } from "zustand";
import { commands, type DocId } from "../../ipc/api";
import { useOcrDialog } from "./OcrDialog";

interface ScanState {
  /** 문서 → 스캔으로 보이는가(확인한 것만). */
  scanned: Record<DocId, boolean>;
  dismissed: Record<DocId, true>;
  check: (doc: DocId) => Promise<void>;
  dismiss: (doc: DocId) => void;
}

export const useScan = create<ScanState>((set, get) => ({
  scanned: {},
  dismissed: {},
  check: async (doc) => {
    if (doc in get().scanned) return;
    set((s) => ({ scanned: { ...s.scanned, [doc]: false } }));
    try {
      const yes = await commands.looksScanned(doc);
      set((s) => ({ scanned: { ...s.scanned, [doc]: yes } }));
    } catch {
      // 확인하지 못하면 띄우지 않는다.
    }
  },
  dismiss: (doc) => set((s) => ({ dismissed: { ...s.dismissed, [doc]: true } })),
}));

export function ScanBanner({ doc, current, pageCount }: { doc: DocId; current: number; pageCount: number }) {
  const { t } = useTranslation();
  const show = useScan((s) => s.scanned[doc] === true && !s.dismissed[doc]);
  useEffect(() => {
    void useScan.getState().check(doc);
  }, [doc]);
  if (!show) return null;
  return (
    <div className="scan-banner" role="status">
      <span>{t("ocr.banner")}</span>
      <button
        type="button"
        className="primary"
        onClick={() => {
          useScan.getState().dismiss(doc);
          useOcrDialog.getState().show(doc, current, pageCount);
        }}
      >
        {t("ocr.button")}
      </button>
      <button type="button" onClick={() => useScan.getState().dismiss(doc)} aria-label={t("common.close")} title={t("common.close")}>
        ×
      </button>
    </div>
  );
}
