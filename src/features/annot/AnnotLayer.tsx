// 페이지 위에 겹치는 주석 UI: 그리는 중인 도형 미리보기, 선택 테두리, 떠 있는 도구 상자, 글 편집기.
// 저장될 주석 자체는 PDFium이 페이지 이미지에 그린다(저장 결과와 같은 모양).
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Annotation, DocId, PageSize, Rect } from "../../ipc/api";
import { cssColor, PALETTE, useAnnots, useDraft, type Tool } from "../../stores/annotStore";
import { selectedText, useSelection, writeClipboard } from "../../stores/selectionStore";
import { rangeRects, selectionRanges } from "../text/geometry";
import { loadText, peekText } from "../text/textCache";
import { annotBounds, quadFromRect, TYPE_LABEL } from "./shapes";

interface LayerProps {
  docId: DocId;
  page: number;
  size: PageSize; // pt
}

const stop = (e: React.SyntheticEvent) => e.stopPropagation();

/** 주석 하나를 SVG로(미리보기용). 좌표계는 pt(viewBox = 페이지 크기). */
function Shape({ a, size }: { a: Annotation; size: PageSize }) {
  const X = (x: number) => x * size.width;
  const Y = (y: number) => y * size.height;
  const stroke = cssColor(a.color);
  switch (a.type) {
    case "highlight":
    case "underline":
    case "strikeOut":
      return (
        <g fill={cssColor(a.color, 0.4)}>
          {a.quads.map((q, i) => {
            const r = annotBounds({ type: "highlight", quads: [q] }, size);
            return <rect key={i} x={X(r.x0)} y={Y(r.y0)} width={X(r.x1 - r.x0)} height={Y(r.y1 - r.y0)} />;
          })}
        </g>
      );
    case "ink":
      return (
        <g fill="none" stroke={stroke} strokeWidth={a.width} strokeLinecap="round" strokeLinejoin="round" opacity={a.opacity}>
          {a.strokes.map((s, i) => (
            <polyline key={i} points={s.map((p) => `${X(p.x)},${Y(p.y)}`).join(" ")} />
          ))}
        </g>
      );
    case "square":
      return (
        <rect
          x={X(a.rect.x0)}
          y={Y(a.rect.y0)}
          width={X(a.rect.x1 - a.rect.x0)}
          height={Y(a.rect.y1 - a.rect.y0)}
          fill={a.fill ? cssColor(a.fill) : "none"}
          stroke={stroke}
          strokeWidth={a.width}
        />
      );
    case "circle":
      return (
        <ellipse
          cx={X((a.rect.x0 + a.rect.x1) / 2)}
          cy={Y((a.rect.y0 + a.rect.y1) / 2)}
          rx={X((a.rect.x1 - a.rect.x0) / 2)}
          ry={Y((a.rect.y1 - a.rect.y0) / 2)}
          fill={a.fill ? cssColor(a.fill) : "none"}
          stroke={stroke}
          strokeWidth={a.width}
        />
      );
    case "freeText":
      return (
        <rect
          x={X(a.rect.x0)}
          y={Y(a.rect.y0)}
          width={X(a.rect.x1 - a.rect.x0)}
          height={Y(a.rect.y1 - a.rect.y0)}
          fill="none"
          stroke={stroke}
          strokeDasharray="4 3"
          strokeWidth={1}
        />
      );
    case "note": {
      const r = annotBounds(a, size);
      return <rect x={X(r.x0)} y={Y(r.y0)} width={20} height={20} rx={3} fill={cssColor(a.color)} stroke="#555" strokeWidth={1} />;
    }
  }
}

function pct(r: Rect): React.CSSProperties {
  return {
    left: `${r.x0 * 100}%`,
    top: `${r.y0 * 100}%`,
    width: `${(r.x1 - r.x0) * 100}%`,
    height: `${(r.y1 - r.y0) * 100}%`,
  };
}

export function AnnotLayer({ docId, page, size }: LayerProps) {
  const draft = useDraft((s) => (s.draft && s.draft.doc === docId && s.draft.a.page === page ? s.draft.a : null));
  const selected = useAnnots((s) =>
    s.selected?.doc === docId ? (s.docs[docId]?.annotations.find((a) => a.id === s.selected!.id && a.page === page) ?? null) : null,
  );
  const editing = useAnnots((s) => (s.editing?.doc === docId && s.editing.draft.page === page ? s.editing.draft : null));

  return (
    <>
      <svg
        className="annot-svg"
        viewBox={`0 0 ${size.width} ${size.height}`}
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        {draft && <Shape a={draft} size={size} />}
      </svg>
      {selected && !editing && (
        <>
          <div className="annot-selected" style={pct(annotBounds(selected, size))} />
          <AnnotPopup docId={docId} a={selected} size={size} />
        </>
      )}
      {editing && <TextEditor docId={docId} draft={editing} size={size} />}
      <SelectionPopup docId={docId} page={page} />
    </>
  );
}

/** 선택한 주석의 도구 상자: 색, 글 편집, 삭제. */
function AnnotPopup({ docId, a, size }: { docId: DocId; a: Annotation; size: PageSize }) {
  const { update, remove, setEditing } = useAnnots.getState();
  const { t } = useTranslation();
  const b = annotBounds(a, size);
  const below = b.y1 < 0.85;
  return (
    <div
      className="annot-popup"
      style={{ left: `${b.x0 * 100}%`, top: below ? `calc(${b.y1 * 100}% + 6px)` : undefined, bottom: below ? undefined : `calc(${(1 - b.y0) * 100}% + 6px)` }}
      onMouseDown={stop}
      onDoubleClick={stop}
    >
      <span className="annot-popup-label">{t(TYPE_LABEL[a.type])}</span>
      {PALETTE.map((p) => (
        <button
          key={p.labelKey}
          className="swatch"
          style={{ background: cssColor(p.color) }}
          title={t(p.labelKey)}
          aria-label={t("annot.colorLabel", { name: t(p.labelKey) })}
          onClick={() => void update(docId, { ...a, color: p.color })}
        />
      ))}
      {(a.type === "note" || a.type === "freeText") && (
        <button onClick={() => setEditing({ doc: docId, draft: a })}>{t("annot.edit")}</button>
      )}
      <button onClick={() => void remove(docId, a.id)} title={t("common.deleteShortcut")}>
        {t("common.delete")}
      </button>
    </div>
  );
}

/** 텍스트를 선택하면 뜨는 빠른 마크업 상자. 선택이 끝나는 페이지에 붙는다. */
function SelectionPopup({ docId, page }: { docId: DocId; page: number }) {
  const sel = useSelection((s) => s.sel);
  const dragging = useSelection((s) => s.dragging);
  const tool = useAnnots((s) => s.tool);
  const { t } = useTranslation();
  const last = useMemo(() => {
    if (!sel || sel.doc !== docId || dragging || tool !== "select") return null;
    const endPage = Math.max(sel.anchor.page, sel.focus.page);
    if (endPage !== page) return null;
    const t = peekText(docId, page);
    if (!t) return null;
    const r = selectionRanges(sel.anchor, sel.focus, (p) => (p === page ? t.chars.length : Infinity)).find((x) => x.page === page);
    const rects = r ? rangeRects(t, r.start, r.end) : [];
    return rects[rects.length - 1] ?? null;
  }, [sel, dragging, tool, docId, page]);
  if (!last) return null;
  return (
    <div className="annot-popup" style={{ left: `${last.x0 * 100}%`, top: `calc(${last.y1 * 100}% + 6px)` }} onMouseDown={stop}>
      <button onClick={() => void markupSelection("highlight")}>{t("annot.types.highlight")}</button>
      <button onClick={() => void markupSelection("underline")}>{t("annot.types.underline")}</button>
      <button onClick={() => void markupSelection("strikeOut")}>{t("annot.types.strikeOut")}</button>
      <button onClick={() => void selectedText().then(writeClipboard)}>{t("annot.copy")}</button>
    </div>
  );
}

/** 현재 텍스트 선택으로 마크업 주석을 만든다(페이지마다 하나). */
export async function markupSelection(type: Extract<Tool, "highlight" | "underline" | "strikeOut">) {
  const sel = useSelection.getState().sel;
  if (!sel) return;
  const lo = Math.min(sel.anchor.page, sel.focus.page);
  const hi = Math.max(sel.anchor.page, sel.focus.page);
  for (let p = lo; p <= hi; p++) await loadText(sel.doc, p);
  const ranges = selectionRanges(sel.anchor, sel.focus, (p) => peekText(sel.doc, p)?.chars.length ?? 0);
  const { add, colors } = useAnnots.getState();
  for (const r of ranges) {
    const rects = rangeRects(peekText(sel.doc, r.page)!, r.start, r.end);
    if (rects.length === 0) continue;
    await add(sel.doc, {
      type,
      quads: rects.map(quadFromRect),
      id: "",
      page: r.page,
      color: colors[type],
      opacity: 1,
      contents: "",
      author: null,
    });
  }
  useSelection.getState().clear();
}

/** 메모·텍스트 상자의 글 편집기. ⌘↩ 저장, Esc 취소. */
function TextEditor({ docId, draft, size }: { docId: DocId; draft: Annotation; size: PageSize }) {
  const [text, setText] = useState(draft.contents);
  const ref = useRef<HTMLTextAreaElement>(null);
  useEffect(() => ref.current?.focus(), []);
  const { add, update, remove, setEditing } = useAnnots.getState();
  const { t } = useTranslation();

  const commit = async () => {
    setEditing(null);
    const value = text.trimEnd();
    if (!draft.id) {
      if (value) await add(docId, { ...draft, contents: value });
    } else if (!value && draft.type === "freeText") {
      await remove(docId, draft.id);
    } else if (value !== draft.contents) {
      await update(docId, { ...draft, contents: value });
    }
  };
  const onKey = (e: React.KeyboardEvent) => {
    e.stopPropagation();
    if (e.key === "Escape") setEditing(null);
    else if (e.key === "Enter" && e.metaKey) void commit();
  };

  if (draft.type === "freeText") {
    return (
      <textarea
        ref={ref}
        className="annot-freetext-editor"
        style={{ ...pct(draft.rect), color: cssColor(draft.color), fontSize: `calc(${draft.fontSize / size.width} * var(--page-w))` }}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={onKey}
        onBlur={() => void commit()}
        onMouseDown={stop}
        placeholder={t("annot.textPlaceholder")}
        aria-label={t("annot.textAria")}
      />
    );
  }
  const b = annotBounds(draft, size);
  return (
    <div className="annot-note-editor" style={{ left: `${b.x1 * 100}%`, top: `${b.y0 * 100}%` }} onMouseDown={stop}>
      <textarea
        ref={ref}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={onKey}
        placeholder={t("annot.notePlaceholder")}
        aria-label={t("annot.noteAria")}
      />
      <div className="modal-actions">
        <button onClick={() => setEditing(null)}>{t("common.cancel")}</button>
        <button className="primary" onClick={() => void commit()}>
          {t("annot.saveShortcut")}
        </button>
      </div>
    </div>
  );
}

/** 페이지 이미지의 캐시 깨기 값: 페이지 구성 리비전과 페이지 리비전. */
export function usePageRev(docId: DocId, page: number): string {
  return useAnnots((s) => {
    const d = s.docs[docId];
    return d ? `${d.epoch}.${d.pageRev[page] ?? 0}` : "";
  });
}
