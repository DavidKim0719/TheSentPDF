// 앱 설정: Rust가 settings.json에 저장하고, 여기서는 받아서 화면에 적용한다(테마·언어).
import { create } from "zustand";
import { setLanguage, type Language } from "../i18n";
import { commands, describeError } from "../ipc/api";

export type Theme = "system" | "light" | "dark";
export type ZoomSetting = { kind: "fitWidth" } | { kind: "fitPage" } | { kind: "scale"; value: number };

export interface Settings {
  zoom: ZoomSetting;
  theme: Theme;
  language: Language;
  /** 자동 백업 주기(초). 0이면 끔. */
  backupIntervalSecs: number;
}

export const DEFAULT_SETTINGS: Settings = {
  zoom: { kind: "fitWidth" },
  theme: "system",
  language: "ko",
  backupIntervalSecs: 30,
};

/** Rust `settings::BACKUP_CHOICES`와 같아야 한다. */
export const BACKUP_CHOICES = [0, 15, 30, 60, 120, 300] as const;
export const ZOOM_CHOICES = [0.5, 0.75, 1, 1.25, 1.5, 2] as const;

/** 테마·언어를 문서에 적용한다. */
export function applySettings(s: Settings) {
  const root = document.documentElement;
  if (s.theme === "system") delete root.dataset.theme;
  else root.dataset.theme = s.theme;
  setLanguage(s.language);
}

interface SettingsState {
  settings: Settings;
  loaded: boolean;
  dialog: "settings" | "notices" | null;
  error: string | null;
  load: () => Promise<void>;
  update: (patch: Partial<Settings>) => Promise<void>;
  setDialog: (d: "settings" | "notices" | null) => void;
}

export const useSettings = create<SettingsState>((set, get) => ({
  settings: DEFAULT_SETTINGS,
  loaded: false,
  dialog: null,
  error: null,

  load: async () => {
    try {
      const s = await commands.getSettings();
      applySettings(s);
      set({ settings: s, loaded: true });
    } catch (e) {
      applySettings(DEFAULT_SETTINGS);
      set({ loaded: true, error: describeError(e) });
    }
  },

  update: async (patch) => {
    const next = { ...get().settings, ...patch };
    // 바로 적용하고(반응이 빠르게) 저장 결과(고친 값)로 맞춘다.
    applySettings(next);
    set({ settings: next });
    try {
      const saved = await commands.setSettings(next);
      applySettings(saved);
      set({ settings: saved, error: null });
    } catch (e) {
      set({ error: describeError(e) });
    }
  },

  setDialog: (dialog) => set({ dialog }),
}));
