// 문서 암호·권한 대화상자. 정한 내용은 저장할 때 적용된다(⌘Z로 되돌릴 수 있다).
import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { create } from "zustand";
import { commands, describeError, type DocId, type Security, type SecurityChange, type SecurityInfo } from "../../ipc/api";
import { useAnnots } from "../../stores/annotStore";
import { useModal } from "../settings/SettingsDialog";

interface SecurityDialogState {
  doc: DocId | null;
  show: (doc: DocId) => void;
  close: () => void;
}

export const useSecurityDialog = create<SecurityDialogState>((set) => ({
  doc: null,
  show: (doc) => set({ doc }),
  close: () => set({ doc: null }),
}));

const EMPTY: Security = {
  userPassword: "",
  ownerPassword: "",
  allowPrint: true,
  allowCopy: true,
  allowEdit: true,
  allowAnnotate: true,
};

export function SecurityDialog() {
  const doc = useSecurityDialog((s) => s.doc);
  if (doc === null) return null;
  return <SecurityDialogInner key={doc} doc={doc} />;
}

function SecurityDialogInner({ doc }: { doc: DocId }) {
  const { t } = useTranslation();
  const close = useSecurityDialog((s) => s.close);
  const ref = useModal(close);
  const [info, setInfo] = useState<SecurityInfo | null>(null);
  const [sec, setSec] = useState<Security>(EMPTY);
  const [confirm, setConfirm] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let alive = true;
    commands
      .securityInfo(doc)
      .then((i) => {
        if (!alive) return;
        setInfo(i);
        if (i.pending.kind === "set") {
          const { kind: _kind, ...rest } = i.pending;
          setSec(rest);
          setConfirm(rest.userPassword);
        }
      })
      .catch((e) => alive && setError(describeError(e)));
    return () => {
      alive = false;
    };
  }, [doc]);

  const restricted = !sec.allowPrint || !sec.allowCopy || !sec.allowEdit || !sec.allowAnnotate;
  const problem = useMemo(() => {
    if (sec.userPassword !== confirm) return t("security.mismatch");
    if (!sec.userPassword && !restricted && !sec.ownerPassword) return t("security.nothing");
    if (restricted && !sec.ownerPassword && !sec.userPassword) return t("security.needOwner");
    return null;
  }, [sec, confirm, restricted, t]);

  const run = async (change: SecurityChange) => {
    setBusy(true);
    setError(null);
    try {
      const st = await commands.setSecurity(doc, change);
      useAnnots.getState().apply(doc, st);
      close();
    } catch (e) {
      setError(describeError(e));
    } finally {
      setBusy(false);
    }
  };

  const status = !info
    ? ""
    : info.pending.kind === "set"
      ? t("security.statusPendingSet")
      : info.pending.kind === "remove"
        ? t("security.statusPendingRemove")
        : info.encrypted
          ? t("security.statusEncrypted")
          : t("security.statusNone");
  const canRemove = !!info && (info.encrypted || info.pending.kind === "set") && info.pending.kind !== "remove";
  const check = (key: keyof Security, label: string) => (
    <label className="check">
      <input
        type="checkbox"
        checked={sec[key] as boolean}
        onChange={(e) => setSec({ ...sec, [key]: e.target.checked })}
      />
      {label}
    </label>
  );

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div ref={ref} className="modal security" role="dialog" aria-modal="true" aria-labelledby="security-title">
        <h2 id="security-title">{t("security.title")}</h2>
        <p className="hint" role="status">
          {status}
        </p>
        <label className="field">
          <span>{t("security.userPassword")}</span>
          <input
            type="password"
            autoComplete="new-password"
            value={sec.userPassword}
            onChange={(e) => setSec({ ...sec, userPassword: e.target.value })}
          />
        </label>
        <label className="field">
          <span>{t("security.confirm")}</span>
          <input
            type="password"
            autoComplete="new-password"
            value={confirm}
            onChange={(e) => setConfirm(e.target.value)}
          />
        </label>
        <p className="hint">{t("security.userHint")}</p>
        <fieldset className="security-perms">
          <legend>{t("security.permissions")}</legend>
          {check("allowPrint", t("security.print"))}
          {check("allowCopy", t("security.copy"))}
          {check("allowEdit", t("security.edit"))}
          {check("allowAnnotate", t("security.annotate"))}
        </fieldset>
        <label className="field">
          <span>{t("security.ownerPassword")}</span>
          <input
            type="password"
            autoComplete="new-password"
            value={sec.ownerPassword}
            onChange={(e) => setSec({ ...sec, ownerPassword: e.target.value })}
          />
        </label>
        <p className="hint">{t("security.ownerHint")}</p>
        {/[^\x20-\x7e]/.test(sec.userPassword + sec.ownerPassword) && (
          <p className="hint security-warn">{t("security.nonAscii")}</p>
        )}
                {error && <p className="field-error">{error}</p>}
        {problem && <p className="hint decor-why">{problem}</p>}
        <div className="modal-actions">
          <button type="button" disabled={busy || !canRemove} onClick={() => void run({ kind: "remove" })}>
            {t("security.remove")}
          </button>
          <span className="spacer" />
          <button type="button" onClick={close}>
            {t("common.cancel")}
          </button>
          <button
            type="button"
            className="primary"
            disabled={busy || !!problem}
            onClick={() => void run({ kind: "set", ...sec })}
          >
            {t("security.apply")}
          </button>
        </div>
      </div>
    </div>
  );
}
