// 설정 대화상자(⌘,): 언어·테마·기본 배율·자동 백업 주기. 바꾸면 바로 적용·저장된다.
// 오픈소스 고지도 여기서 연다.
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { BACKUP_CHOICES, useSettings, ZOOM_CHOICES, type Theme, type ZoomSetting } from "../../stores/settingsStore";

/** Esc로 닫고, 열릴 때 첫 컨트롤에 초점을 둔다(키보드만으로 쓸 수 있게). */
export function useModal(onClose: () => void) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const prev = document.activeElement as HTMLElement | null;
    ref.current?.querySelector<HTMLElement>("select, input, button, [tabindex]")?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      prev?.focus?.();
    };
  }, [onClose]);
  return ref;
}

const zoomValue = (z: ZoomSetting) => (z.kind === "scale" ? String(z.value) : z.kind);
const parseZoom = (v: string): ZoomSetting =>
  v === "fitWidth" || v === "fitPage" ? { kind: v } : { kind: "scale", value: Number(v) };

export function SettingsDialogs() {
  const dialog = useSettings((s) => s.dialog);
  if (dialog === "settings") return <SettingsDialog />;
  if (dialog === "notices") return <NoticesDialog />;
  return null;
}

function SettingsDialog() {
  const { t } = useTranslation();
  const { settings, update, setDialog, error } = useSettings();
  const close = useMemo(() => () => setDialog(null), [setDialog]);
  const ref = useModal(close);
  const themes: Theme[] = ["system", "light", "dark"];

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div ref={ref} className="modal settings" role="dialog" aria-modal="true" aria-labelledby="settings-title">
        <h2 id="settings-title">{t("settings.title")}</h2>

        <label className="field">
          <span>{t("settings.language")}</span>
          <select value={settings.language} onChange={(e) => void update({ language: e.target.value as "ko" | "en" })}>
            <option value="ko">한국어</option>
            <option value="en">English</option>
          </select>
        </label>

        <div className="field">
          <span id="settings-theme">{t("settings.theme")}</span>
          <div className="segmented" role="radiogroup" aria-labelledby="settings-theme">
            {themes.map((th) => (
              <label key={th} className={settings.theme === th ? "on" : ""}>
                <input
                  type="radio"
                  name="theme"
                  value={th}
                  checked={settings.theme === th}
                  onChange={() => void update({ theme: th })}
                />
                {t(`settings.themes.${th}`)}
              </label>
            ))}
          </div>
        </div>

        <label className="field">
          <span>{t("settings.zoom")}</span>
          <select value={zoomValue(settings.zoom)} onChange={(e) => void update({ zoom: parseZoom(e.target.value) })}>
            <option value="fitWidth">{t("settings.zooms.fitWidth")}</option>
            <option value="fitPage">{t("settings.zooms.fitPage")}</option>
            {ZOOM_CHOICES.map((z) => (
              <option key={z} value={String(z)}>
                {Math.round(z * 100)}%
              </option>
            ))}
          </select>
        </label>

        <label className="field">
          <span>{t("settings.backup")}</span>
          <select
            value={settings.backupIntervalSecs}
            onChange={(e) => void update({ backupIntervalSecs: Number(e.target.value) })}
          >
            {BACKUP_CHOICES.map((s) => (
              <option key={s} value={s}>
                {s === 0
                  ? t("settings.backupOff")
                  : s < 60
                    ? t("settings.seconds", { count: s })
                    : t("settings.minutes", { count: s / 60 })}
              </option>
            ))}
          </select>
        </label>
        <p className="hint">{t("settings.backupHint")}</p>
        {error && <p className="field-error">{error}</p>}

        <div className="modal-actions">
          <button type="button" onClick={() => setDialog("notices")}>
            {t("settings.notices")}
          </button>
          <span className="spacer" />
          <button type="button" className="primary" onClick={close}>
            {t("common.close")}
          </button>
        </div>
      </div>
    </div>
  );
}

interface Notices {
  packages: { name: string; version: string; license: string; url: string; texts: number[] }[];
  texts: string[];
}

/** 오픈소스 고지. 목록은 열 때 따로 받는다(번들 첫 로드를 가볍게). */
function NoticesDialog() {
  const { t } = useTranslation();
  const setDialog = useSettings((s) => s.setDialog);
  const close = useMemo(() => () => setDialog("settings"), [setDialog]);
  const ref = useModal(close);
  const [data, setData] = useState<Notices | null>(null);
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState<number | null>(null);

  useEffect(() => {
    let alive = true;
    void import("../../legal/notices.json").then((m) => alive && setData(m.default as Notices));
    return () => {
      alive = false;
    };
  }, []);

  const list = useMemo(() => {
    if (!data) return [];
    const q = query.trim().toLowerCase();
    return data.packages
      .map((p, i) => ({ ...p, i }))
      .filter((p) => !q || p.name.toLowerCase().includes(q) || p.license.toLowerCase().includes(q));
  }, [data, query]);

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div ref={ref} className="modal notices" role="dialog" aria-modal="true" aria-labelledby="notices-title">
        <h2 id="notices-title">{t("notices.title")}</h2>
        <p className="hint">{t("notices.intro")}</p>
        <input
          type="search"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={t("notices.search")}
          aria-label={t("notices.search")}
        />
        <div className="notices-list" role="list">
          {!data && <p className="hint">{t("notices.loading")}</p>}
          {list.map((p) => (
            <div key={p.i} role="listitem" className="notice-item">
              <button
                type="button"
                className="notice-head"
                aria-expanded={open === p.i}
                onClick={() => setOpen(open === p.i ? null : p.i)}
              >
                <span className="notice-name">
                  {p.name} {p.version}
                </span>
                <span className="notice-license">{p.license}</span>
              </button>
              {open === p.i && data && (
                <div className="notice-body">
                  {p.url && <p className="hint">{p.url}</p>}
                  {p.texts.map((ti) => (
                    <pre key={ti}>{data.texts[ti]}</pre>
                  ))}
                </div>
              )}
            </div>
          ))}
        </div>
        <div className="modal-actions">
          <span className="hint">{data && t("notices.count", { count: data.packages.length })}</span>
          <span className="spacer" />
          <button type="button" className="primary" onClick={close}>
            {t("common.close")}
          </button>
        </div>
      </div>
    </div>
  );
}
