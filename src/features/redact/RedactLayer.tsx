// 가리기 도구: 끌어서(또는 낱말을 찾아) 가릴 영역을 **표시**해 두고, "가리기 적용"으로 한꺼번에 지운다.
// 적용하면 영역 안의 글자·이미지 픽셀을 실제로 지우고 검은 상자로 덮는다(⌘Z 한 번으로 되돌림, 저장하면 파일 전체를 다시 쓴다).
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { create } from "zustand";
import { commands, describeError, type DocId, type RedactMark, type ViewRect } from "../../ipc/api";
import { useAnnots } from "../../stores/annotStore";
import { t as tr } from "../../i18n";

interface Props {
  docId: DocId;
  page: number;
}

/** 너무 작은 끌기(실수로 누른 것)는 무시한다(페이지 비율). */
const MIN = 0.004;

interface RedactState {
  /** 문서 → 페이지 → 표시한 영역. */
  marks: Record<DocId, Record<number, ViewRect[]>>;
  add: (doc: DocId, page: number, rects: ViewRect[]) => void;
  remove: (doc: DocId, page: number, index: number) => void;
  clear: (doc: DocId) => void;
}

export const useRedact = create<RedactState>((set) => ({
  marks: {},
  add: (doc, page, rects) =>
    set((s) => {
      const d = { ...(s.marks[doc] ?? {}) };
      d[page] = [...(d[page] ?? []), ...rects];
      return { marks: { ...s.marks, [doc]: d } };
    }),
  remove: (doc, page, index) =>
    set((s) => {
      const d = { ...(s.marks[doc] ?? {}) };
      const list = (d[page] ?? []).filter((_, i) => i !== index);
      if (list.length) d[page] = list;
      else delete d[page];
      return { marks: { ...s.marks, [doc]: d } };
    }),
  clear: (doc) =>
    set((s) => {
      const marks = { ...s.marks };
      delete marks[doc];
      return { marks };
    }),
}));

export function markCount(doc: DocId): number {
  return Object.values(useRedact.getState().marks[doc] ?? {}).reduce((n, l) => n + l.length, 0);
}

/** 표시한 영역을 모두 가린다. */
export async function applyMarks(doc: DocId): Promise<boolean> {
  const byPage = useRedact.getState().marks[doc] ?? {};
  const marks: RedactMark[] = Object.entries(byPage).map(([page, rects]) => ({ page: Number(page), rects }));
  if (!marks.length) return false;
  try {
    const res = await commands.redactMany(doc, marks);
    useAnnots.getState().apply(doc, res.state);
    useRedact.getState().clear(doc);
    if (res.leftover > 0) useAnnots.setState({ error: tr("redact.leftover", { count: res.leftover }) });
    return true;
  } catch (e) {
    useAnnots.setState({ error: describeError(e) });
    return false;
  }
}

export function RedactLayer({ docId, page }: Props) {
  const tool = useAnnots((s) => s.tool);
  if (tool !== "redact") return null;
  return <RedactLayerInner docId={docId} page={page} />;
}

const pct = (r: ViewRect) => ({
  left: `${r[0] * 100}%`,
  top: `${r[1] * 100}%`,
  width: `${(r[2] - r[0]) * 100}%`,
  height: `${(r[3] - r[1]) * 100}%`,
});

function RedactLayerInner({ docId, page }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<ViewRect | null>(null);
  const marks = useRedact((s) => s.marks[docId]?.[page]);
  const { t } = useTranslation();

  const onMouseDown = (e: React.MouseEvent) => {
    e.stopPropagation();
    if (e.button !== 0 || !ref.current) return;
    e.preventDefault();
    const r = ref.current.getBoundingClientRect();
    const at = (ev: { clientX: number; clientY: number }) =>
      [Math.min(1, Math.max(0, (ev.clientX - r.left) / r.width)), Math.min(1, Math.max(0, (ev.clientY - r.top) / r.height))] as const;
    const [sx, sy] = at(e);
    const rectOf = (ev: MouseEvent): ViewRect => {
      const [x, y] = at(ev);
      return [Math.min(sx, x), Math.min(sy, y), Math.max(sx, x), Math.max(sy, y)];
    };
    setDrag([sx, sy, sx, sy]);
    const mm = (ev: MouseEvent) => setDrag(rectOf(ev));
    const mu = (ev: MouseEvent) => {
      window.removeEventListener("mousemove", mm);
      window.removeEventListener("mouseup", mu);
      const rect = rectOf(ev);
      setDrag(null);
      if (rect[2] - rect[0] >= MIN && rect[3] - rect[1] >= MIN) useRedact.getState().add(docId, page, [rect]);
    };
    window.addEventListener("mousemove", mm);
    window.addEventListener("mouseup", mu);
  };

  return (
    <div ref={ref} className="redact-layer" onMouseDown={onMouseDown} role="application" aria-label={t("redact.layerLabel")}>
      {marks?.map((m, i) => (
        <button
          key={i}
          type="button"
          className="redact-mark"
          style={pct(m)}
          title={t("redact.removeMark")}
          aria-label={t("redact.removeMark")}
          onMouseDown={(e) => {
            e.stopPropagation();
            useRedact.getState().remove(docId, page, i);
          }}
        />
      ))}
      {drag && <div className="redact-preview" style={pct(drag)} />}
    </div>
  );
}

/** 가리기 도구 막대: 찾아서 표시, 적용, 표시 지우기. */
export function RedactTools({ doc }: { doc: DocId }) {
  const { t } = useTranslation();
  const count = useRedact((s) => Object.values(s.marks[doc] ?? {}).reduce((n, l) => n + l.length, 0));
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [found, setFound] = useState<number | null>(null);

  const find = async () => {
    if (!query.trim()) return;
    setBusy(true);
    try {
      const marks = await commands.findForRedaction(doc, query, { caseSensitive: false, wholeWord: false });
      for (const m of marks) useRedact.getState().add(doc, m.page, m.rects);
      setFound(marks.reduce((n, m) => n + m.rects.length, 0));
    } catch (e) {
      useAnnots.setState({ error: describeError(e) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <span className="redact-tools">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void find();
        }}
      >
        <input
          type="search"
          value={query}
          placeholder={t("redact.findPlaceholder")}
          aria-label={t("redact.findPlaceholder")}
          onChange={(e) => {
            setQuery(e.target.value);
            setFound(null);
          }}
          onKeyDown={(e) => e.stopPropagation()}
        />
        <button type="submit" disabled={busy || !query.trim()}>
          {t("redact.find")}
        </button>
      </form>
      {found !== null && <span className="tool-hint">{t("redact.found", { count: found })}</span>}
      <button
        type="button"
        className="primary"
        disabled={busy || count === 0}
        onClick={() => {
          setBusy(true);
          void applyMarks(doc).finally(() => setBusy(false));
        }}
      >
        {t("redact.apply", { count })}
      </button>
      <button type="button" disabled={busy || count === 0} onClick={() => useRedact.getState().clear(doc)}>
        {t("redact.clear")}
      </button>
      {count === 0 && <span className="tool-hint">{t("redact.hint")}</span>}
    </span>
  );
}
