// 워터마크·머리글/바닥글 대화상자. 적용하면 모든 페이지를 다시 그리고, ⌘Z로 되돌릴 수 있다.
import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { create } from "zustand";
import {
  commands,
  describeError,
  type DecorInfo,
  type DocId,
  type EditState,
  type HeaderFooter,
  type PageFilter,
  type Rgb,
  type Watermark,
} from "../../ipc/api";
import { useAnnots } from "../../stores/annotStore";
import { useModal } from "../settings/SettingsDialog";

export type DecorTab = "watermark" | "headerFooter";

interface DecorDialogState {
  open: { doc: DocId; tab: DecorTab } | null;
  show: (doc: DocId, tab?: DecorTab) => void;
  close: () => void;
}

export const useDecorDialog = create<DecorDialogState>((set) => ({
  open: null,
  show: (doc, tab = "watermark") => set({ open: { doc, tab } }),
  close: () => set({ open: null }),
}));

const BLACK: Rgb = { r: 0, g: 0, b: 0 };

export const DEFAULT_WATERMARK: Watermark = {
  text: "",
  imagePath: null,
  size: 60,
  color: { r: 0.85, g: 0.1, b: 0.1 },
  bold: true,
  opacity: 0.3,
  rotation: 45,
  scale: 0.5,
  tiled: false,
  behind: false,
  pages: { kind: "all" },
};

export const today = () => {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
};

export const DEFAULT_HEADER_FOOTER: HeaderFooter = {
  slots: ["", "", "", "", "{page} / {total}", ""],
  size: 10,
  color: BLACK,
  margin: 28,
  start: 1,
  date: "",
  pages: { kind: "all" },
};

const toHex = (c: Rgb) =>
  "#" + [c.r, c.g, c.b].map((v) => Math.round(Math.min(1, Math.max(0, v)) * 255).toString(16).padStart(2, "0")).join("");
const fromHex = (h: string): Rgb => ({
  r: parseInt(h.slice(1, 3), 16) / 255,
  g: parseInt(h.slice(3, 5), 16) / 255,
  b: parseInt(h.slice(5, 7), 16) / 255,
});

export function DecorDialog() {
  const open = useDecorDialog((s) => s.open);
  if (!open) return null;
  return <DecorDialogInner key={open.doc} doc={open.doc} initialTab={open.tab} />;
}

function DecorDialogInner({ doc, initialTab }: { doc: DocId; initialTab: DecorTab }) {
  const { t } = useTranslation();
  const close = useDecorDialog((s) => s.close);
  const ref = useModal(close);
  const [tab, setTab] = useState<DecorTab>(initialTab);
  const [info, setInfo] = useState<DecorInfo | null>(null);
  const [wm, setWm] = useState<Watermark>(DEFAULT_WATERMARK);
  const [imageMode, setImageMode] = useState(false);
  const [hf, setHf] = useState<HeaderFooter>(DEFAULT_HEADER_FOOTER);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let alive = true;
    commands
      .decorInfo(doc)
      .then((i) => {
        if (!alive) return;
        setInfo(i);
        // 이번에 넣은 것, 없으면 파일에 남은 설정으로 채운다(크기만 바꿔 다시 적용할 수 있게).
        const w = i.watermark ?? i.fileWatermarkSettings;
        if (w) {
          setWm(w);
          setImageMode(!!w.imagePath);
        }
        const h = i.headerFooter ?? i.fileHeaderFooterSettings;
        if (h) setHf(h);
      })
      .catch((e) => alive && setError(describeError(e)));
    return () => {
      alive = false;
    };
  }, [doc]);

  const run = async (f: () => Promise<EditState>) => {
    setBusy(true);
    setError(null);
    try {
      const st = await f();
      useAnnots.getState().apply(doc, st);
      close();
    } catch (e) {
      setError(describeError(e));
    } finally {
      setBusy(false);
    }
  };

  const applyWatermark = () =>
    run(() => commands.setWatermark(doc, imageMode ? { ...wm, text: "" } : { ...wm, imagePath: null }));
  const removeWatermark = () => run(() => commands.setWatermark(doc, null));
  const applyHf = () => run(() => commands.setHeaderFooter(doc, { ...hf, date: today() }));
  const removeHf = () => run(() => commands.setHeaderFooter(doc, null));

  const pickImage = async () => {
    const p = await openDialog({
      multiple: false,
      filters: [{ name: t("content.imageFilter"), extensions: ["png", "jpg", "jpeg"] }],
    });
    if (typeof p === "string") setWm({ ...wm, imagePath: p });
  };

  const canApplyWm = imageMode ? !!wm.imagePath : wm.text.trim() !== "";
  const canApplyHf = hf.slots.some((s) => s.trim() !== "");
  const hasWm = !!info?.watermark || !!info?.fileWatermark;
  const hasHf = !!info?.headerFooter || !!info?.fileHeaderFooter;

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div ref={ref} className="modal decor" role="dialog" aria-modal="true" aria-labelledby="decor-title">
        <h2 id="decor-title">{t("decor.title")}</h2>
        <div className="segmented" role="tablist">
          {(["watermark", "headerFooter"] as const).map((k) => (
            <button
              key={k}
              type="button"
              role="tab"
              aria-selected={tab === k}
              className={tab === k ? "on" : ""}
              onClick={() => setTab(k)}
            >
              {t(`decor.tabs.${k}`)}
            </button>
          ))}
        </div>

        {tab === "watermark" ? (
          <div role="tabpanel" className="decor-panel">
            {info?.fileWatermark && !info.watermark && <p className="hint">{t("decor.fileWatermark")}</p>}
            <div className="segmented" role="radiogroup" aria-label={t("decor.kind")}>
              {[false, true].map((img) => (
                <label key={String(img)} className={imageMode === img ? "on" : ""}>
                  <input type="radio" name="wm-kind" checked={imageMode === img} onChange={() => setImageMode(img)} />
                  {t(img ? "decor.image" : "decor.text")}
                </label>
              ))}
            </div>
            {imageMode ? (
              <>
                <div className="field">
                  <span>{t("decor.image")}</span>
                  <span className="decor-file">
                    <button type="button" onClick={() => void pickImage()}>
                      {t("decor.pickImage")}
                    </button>
                    <span className="hint">{wm.imagePath?.split("/").pop() ?? t("decor.noImage")}</span>
                  </span>
                </div>
                <Range
                  label={t("decor.imageScale")}
                  min={5}
                  max={100}
                  value={Math.round(wm.scale * 100)}
                  unit="%"
                  onChange={(v) => setWm({ ...wm, scale: v / 100 })}
                />
              </>
            ) : (
              <>
                <label className="field">
                  <span>{t("decor.textLabel")}</span>
                  <input
                    value={wm.text}
                    placeholder={t("decor.textPlaceholder")}
                    onChange={(e) => setWm({ ...wm, text: e.target.value })}
                  />
                </label>
                <div className="decor-row">
                  <label className="field">
                    <span>{t("decor.size")}</span>
                    <NumField min={8} max={300} value={wm.size} onChange={(size) => setWm({ ...wm, size })} />
                  </label>
                  <label className="field">
                    <span>{t("decor.color")}</span>
                    <input type="color" value={toHex(wm.color)} onChange={(e) => setWm({ ...wm, color: fromHex(e.target.value) })} />
                  </label>
                  <label className="check">
                    <input type="checkbox" checked={wm.bold} onChange={(e) => setWm({ ...wm, bold: e.target.checked })} />
                    {t("decor.bold")}
                  </label>
                </div>
              </>
            )}
            <Range
              label={t("decor.opacity")}
              min={5}
              max={100}
              value={Math.round(wm.opacity * 100)}
              unit="%"
              onChange={(v) => setWm({ ...wm, opacity: v / 100 })}
            />
            <label className="field">
              <span>{t("decor.rotation")}</span>
              <select value={wm.rotation} onChange={(e) => setWm({ ...wm, rotation: Number(e.target.value) })}>
                {[0, 30, 45, 60, 90, -45].map((r) => (
                  <option key={r} value={r}>
                    {r}°
                  </option>
                ))}
              </select>
            </label>
            <div className="decor-row">
              <label className="check">
                <input type="checkbox" checked={wm.tiled} onChange={(e) => setWm({ ...wm, tiled: e.target.checked })} />
                {t("decor.tiled")}
              </label>
              <label className="check">
                <input type="checkbox" checked={wm.behind} onChange={(e) => setWm({ ...wm, behind: e.target.checked })} />
                {t("decor.behind")}
              </label>
            </div>
            <Pages value={wm.pages} onChange={(pages) => setWm({ ...wm, pages })} />
          </div>
        ) : (
          <div role="tabpanel" className="decor-panel">
            {info?.fileHeaderFooter && !info.headerFooter && <p className="hint">{t("decor.fileHeaderFooter")}</p>}
            <div className="decor-slots">
              {hf.slots.map((v, i) => (
                <input
                  key={i}
                  value={v}
                  aria-label={t(`decor.slots.${i}`)}
                  placeholder={t(`decor.slots.${i}`)}
                  onChange={(e) => {
                    const slots = [...hf.slots] as HeaderFooter["slots"];
                    slots[i] = e.target.value;
                    setHf({ ...hf, slots });
                  }}
                />
              ))}
            </div>
            <p className="hint">{t("decor.tokens")}</p>
            <div className="decor-row">
              <label className="field">
                <span>{t("decor.size")}</span>
                <NumField min={6} max={48} value={hf.size} onChange={(size) => setHf({ ...hf, size })} />
              </label>
              <label className="field">
                <span>{t("decor.color")}</span>
                <input type="color" value={toHex(hf.color)} onChange={(e) => setHf({ ...hf, color: fromHex(e.target.value) })} />
              </label>
              <label className="field">
                <span>{t("decor.margin")}</span>
                <NumField min={0} max={144} value={hf.margin} onChange={(margin) => setHf({ ...hf, margin })} />
              </label>
              <label className="field">
                <span>{t("decor.start")}</span>
                <NumField min={0} max={99999} integer value={hf.start} onChange={(start) => setHf({ ...hf, start })} />
              </label>
            </div>
            <Pages value={hf.pages} onChange={(pages) => setHf({ ...hf, pages })} />
          </div>
        )}

        {error && <p className="field-error">{error}</p>}
        {tab === "watermark" && !canApplyWm && (
          <p className="hint decor-why">{t(imageMode ? "decor.needImage" : "decor.needText")}</p>
        )}
        {tab === "headerFooter" && !canApplyHf && <p className="hint decor-why">{t("decor.needSlot")}</p>}
        <div className="modal-actions">
          {tab === "watermark" ? (
            <button type="button" disabled={busy || !hasWm} onClick={() => void removeWatermark()}>
              {t("decor.removeWatermark")}
            </button>
          ) : (
            <button type="button" disabled={busy || !hasHf} onClick={() => void removeHf()}>
              {t("decor.removeHeaderFooter")}
            </button>
          )}
          <span className="spacer" />
          <button type="button" onClick={close}>
            {t("common.cancel")}
          </button>
          <button
            type="button"
            className="primary"
            disabled={busy || (tab === "watermark" ? !canApplyWm : !canApplyHf)}
            onClick={() => void (tab === "watermark" ? applyWatermark() : applyHf())}
          >
            {t("decor.apply")}
          </button>
        </div>
      </div>
    </div>
  );
}

/** 숫자 칸: 입력하는 동안은 글 그대로 두고(지우고 다시 쓸 수 있게), 범위 안의 값일 때만 알린다.
 * 초점을 잃으면 마지막 올바른 값으로 맞춘다. */
export function NumField({
  value,
  min,
  max,
  integer,
  label,
  onChange,
}: {
  value: number;
  min: number;
  max: number;
  integer?: boolean;
  label?: string;
  onChange: (v: number) => void;
}) {
  const [text, setText] = useState(String(value));
  useEffect(() => setText(String(value)), [value]);
  const parsed = Number(text);
  const valid =
    text.trim() !== "" && Number.isFinite(parsed) && parsed >= min && parsed <= max && (!integer || Number.isInteger(parsed));
  return (
    <input
      aria-invalid={!valid}
      title={valid ? undefined : `${min}–${max}`}
      type="number"
      min={min}
      max={max}
      // step="any"이면 WebKit에서 ▲▼ 단추·화살표 키가 동작하지 않는다.
      step={1}
      value={text}
      aria-label={label}
      onChange={(e) => {
        setText(e.target.value);
        const v = Number(e.target.value);
        if (e.target.value.trim() !== "" && Number.isFinite(v) && v >= min && v <= max && (!integer || Number.isInteger(v)))
          onChange(v);
      }}
      onBlur={() => setText(String(value))}
    />
  );
}

function Range({
  label,
  min,
  max,
  value,
  unit,
  onChange,
}: {
  label: string;
  min: number;
  max: number;
  value: number;
  unit: string;
  onChange: (v: number) => void;
}) {
  return (
    <label className="field">
      <span>{label}</span>
      <span className="decor-range">
        <input type="range" min={min} max={max} value={value} onChange={(e) => onChange(Number(e.target.value))} />
        <output>
          {value}
          {unit}
        </output>
      </span>
    </label>
  );
}

function Pages({ value, onChange }: { value: PageFilter; onChange: (p: PageFilter) => void }) {
  const { t } = useTranslation();
  const range = value.kind === "range" ? value : null;
  const kinds = useMemo(() => ["all", "odd", "even", "range"] as const, []);
  return (
    <div className="field">
      <span>{t("decor.pages")}</span>
      <span className="decor-pages">
        <select
          value={value.kind}
          aria-label={t("decor.pages")}
          onChange={(e) => {
            const k = e.target.value as PageFilter["kind"];
            onChange(k === "range" ? { kind: "range", from: 1, to: 1 } : { kind: k });
          }}
        >
          {kinds.map((k) => (
            <option key={k} value={k}>
              {t(`decor.pageKinds.${k}`)}
            </option>
          ))}
        </select>
        {range && (
          <>
            <NumField
              min={1}
              max={99999}
              integer
              value={range.from}
              label={t("decor.from")}
              onChange={(from) => onChange({ ...range, from, to: Math.max(from, range.to) })}
            />
            –
            <NumField
              min={1}
              max={99999}
              integer
              value={range.to}
              label={t("decor.to")}
              onChange={(to) => onChange({ ...range, to, from: Math.min(range.from, to) })}
            />
          </>
        )}
      </span>
    </div>
  );
}
