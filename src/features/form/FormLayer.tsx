// 양식 채우기 층(선택 도구에서): 필드 자리를 강조하고, 누르면 입력칸·체크·목록이 동작한다.
// 보이는 값은 Rust가 만든 외관을 PDFium이 그린 페이지 이미지다. 입력칸은 초점이 있을 때만 글자를 보여 준다.
import { memo, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import type { DocId, FieldWidget, FormField, PageSize } from "../../ipc/api";
import { useAnnots } from "../../stores/annotStore";
import { isOn, useForm } from "./formStore";

interface Props {
  docId: DocId;
  page: number;
  size: PageSize; // pt
}

const stop = (e: React.SyntheticEvent) => e.stopPropagation();

const pct = (b: [number, number, number, number]) => ({
  left: `${b[0] * 100}%`,
  top: `${b[1] * 100}%`,
  width: `${(b[2] - b[0]) * 100}%`,
  height: `${(b[3] - b[1]) * 100}%`,
});

const EDITABLE = new Set(["text", "checkbox", "radio", "combo", "list"]);

export function FormLayer({ docId, page, size }: Props) {
  const tool = useAnnots((s) => s.tool);
  const fields = useForm((s) => s.fields[docId]);
  const highlight = useForm((s) => s.highlight);

  useEffect(() => {
    if (!fields) void useForm.getState().load(docId);
  }, [docId, fields]);

  if (tool !== "select" || !fields?.length) return null;
  const items: { f: FormField; w: FieldWidget; i: number }[] = [];
  for (const f of fields) {
    if (f.readOnly || !EDITABLE.has(f.kind.kind)) continue;
    f.widgets.forEach((w, i) => {
      if (w.page === page) items.push({ f, w, i });
    });
  }
  if (!items.length) return null;
  return (
    <div className={`form-layer ${highlight ? "highlight" : ""}`}>
      {items.map(({ f, w, i }) => (
        <Widget key={`${f.id}:${i}`} docId={docId} f={f} w={w} size={size} />
      ))}
    </div>
  );
}

/** 글자 크기: 필드에 정해진 크기, 자동이면 칸 높이에 맞춘다. 페이지 폭에 비례(--page-w). */
function fontSize(f: FormField, w: FieldWidget, size: PageSize, multiline: boolean): string {
  const hPt = (w.bounds[3] - w.bounds[1]) * size.height;
  const pt = f.fontSize > 0 ? f.fontSize : multiline ? 12 : Math.min(12, Math.max(4, (hPt - 4) / 1.15));
  return `calc(${pt / size.width} * var(--page-w))`;
}

const Widget = memo(function Widget({ docId, f, w, size }: { docId: DocId; f: FormField; w: FieldWidget; size: PageSize }) {
  const { t } = useTranslation();
  const label = f.name + (f.required ? ` (${t("form.required")})` : "");
  const cls = `form-field ${f.required ? "required" : ""}`;
  const style = pct(w.bounds);
  const set = useForm.getState().set;

  switch (f.kind.kind) {
    case "text":
      return <TextWidget docId={docId} f={f} w={w} size={size} className={cls} label={label} />;
    case "checkbox":
    case "radio": {
      const on = isOn(f.value, w.on);
      return (
        <button
          type="button"
          className={`${cls} form-toggle`}
          style={style}
          role={f.kind.kind}
          aria-checked={on}
          aria-label={label}
          title={label}
          onMouseDown={stop}
          onClick={() => {
            if (!w.on) return;
            // 체크박스는 켜고 끄기, 라디오는 고르기(다시 눌러도 그대로)
            const next = f.kind.kind === "checkbox" && on ? "Off" : w.on;
            void set(docId, f.id, { type: "state", value: next });
          }}
        />
      );
    }
    case "combo": {
      const current = f.value.type === "choice" ? (f.value.value[0] ?? "") : "";
      const known = f.options.some((o) => o.value === current);
      return (
        <div className={`${cls} form-combo`} style={style} onMouseDown={stop}>
          <select
            value={current}
            aria-label={label}
            title={label}
            onChange={(e) => void set(docId, f.id, { type: "choice", value: e.target.value ? [e.target.value] : [] })}
          >
            {!current && <option value="">—</option>}
            {current && !known && <option value={current}>{current}</option>}
            {f.options.map((o) => (
              <option key={o.value} value={o.value}>
                {o.label}
              </option>
            ))}
          </select>
        </div>
      );
    }
    case "list": {
      const selected = f.value.type === "choice" ? f.value.value : [];
      const multi = f.kind.multi;
      return (
        <div className={`${cls} form-list`} style={style} onMouseDown={stop}>
          <select
            multiple={multi}
            size={Math.max(2, f.options.length)}
            value={multi ? selected : (selected[0] ?? "")}
            aria-label={label}
            title={label}
            style={{ fontSize: fontSize(f, w, size, true) }}
            onChange={(e) => {
              const v = Array.from(e.target.selectedOptions, (o) => o.value);
              void set(docId, f.id, { type: "choice", value: v });
            }}
          >
            {f.options.map((o) => (
              <option key={o.value} value={o.value}>
                {o.label}
              </option>
            ))}
          </select>
        </div>
      );
    }
    default:
      return null;
  }
});

function TextWidget({
  docId,
  f,
  w,
  size,
  className,
  label,
}: {
  docId: DocId;
  f: FormField;
  w: FieldWidget;
  size: PageSize;
  className: string;
  label: string;
}) {
  const value = f.value.type === "text" ? f.value.value : "";
  const [text, setText] = useState(value);
  // 편집 중: 창이 비활성이 되어 :focus가 풀려도 쓰던 글이 보이도록 상태로 둔다.
  const [editing, setEditing] = useState(false);
  useEffect(() => setText(value), [value]);
  if (f.kind.kind !== "text") return null;
  const { multiline, password, maxLen } = f.kind;

  const commit = () => {
    if (text !== value) void useForm.getState().set(docId, f.id, { type: "text", value: text });
  };
  const onKeyDown = (e: React.KeyboardEvent<HTMLInputElement | HTMLTextAreaElement>) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      setText(value);
      // 되돌린 값으로 blur(커밋할 것이 없음)
      requestAnimationFrame(() => (e.target as HTMLElement).blur());
    } else if (e.key === "Enter" && !e.nativeEvent.isComposing && (!multiline || e.metaKey)) {
      e.preventDefault();
      commit();
    }
  };
  const common = {
    className: `${className} form-text ${editing ? "editing" : ""}`,
    style: {
      ...pct(w.bounds),
      fontSize: fontSize(f, w, size, multiline),
      textAlign: (["left", "center", "right"] as const)[f.align] ?? "left",
    } as React.CSSProperties,
    value: text,
    spellCheck: false,
    maxLength: maxLen ?? undefined,
    "aria-label": label,
    "aria-required": f.required,
    title: label,
    onChange: (e: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => setText(e.target.value),
    onFocus: () => setEditing(true),
    onBlur: () => {
      setEditing(false);
      commit();
    },
    onKeyDown,
    onMouseDown: stop,
  };
  return multiline ? <textarea {...common} /> : <input {...common} type={password ? "password" : "text"} />;
}
