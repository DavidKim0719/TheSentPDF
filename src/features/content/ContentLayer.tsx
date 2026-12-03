// 내용 편집 모드에서 페이지 위에 겹치는 층: 텍스트 줄·이미지 상자, 선택·옮기기·크기 바꾸기, 글 편집기.
// 실제 내용은 Rust가 콘텐츠 스트림을 고쳐 PDFium이 다시 그린 페이지 이미지에 보인다.
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import type { DocId, FontStyle, ImageItem, PageSize, TextItem, ViewRect } from "../../ipc/api";
import { useAnnots } from "../../stores/annotStore";
import { usePageRev } from "../annot/AnnotLayer";
import { deleteSelectedContent, pageKey, useContent, type ContentEditing } from "./contentStore";

interface Props {
  docId: DocId;
  page: number;
  size: PageSize; // pt
}

const pct = (b: ViewRect) => ({
  left: `${b[0] * 100}%`,
  top: `${b[1] * 100}%`,
  width: `${(b[2] - b[0]) * 100}%`,
  height: `${(b[3] - b[1]) * 100}%`,
});

/** 비슷한 화면 글꼴(편집기 표시용). */
function cssFont(f: FontStyle | null): string {
  if (f?.mono) return "Menlo, 'Courier New', monospace";
  if (f?.serif) return "'Times New Roman', AppleMyungjo, serif";
  return "-apple-system, 'Helvetica Neue', 'Apple SD Gothic Neo', sans-serif";
}

/** 마우스를 끌어 옮기는 동안의 화면 비율 이동량. */
function drag(
  e: React.MouseEvent,
  layer: HTMLElement,
  onMove: (dx: number, dy: number) => void,
  onEnd: (dx: number, dy: number, moved: boolean) => void,
) {
  const r = layer.getBoundingClientRect();
  const sx = e.clientX;
  const sy = e.clientY;
  let moved = false;
  const delta = (ev: MouseEvent) => [(ev.clientX - sx) / r.width, (ev.clientY - sy) / r.height] as const;
  const mm = (ev: MouseEvent) => {
    if (Math.hypot(ev.clientX - sx, ev.clientY - sy) >= 3) moved = true;
    if (moved) onMove(...delta(ev));
  };
  const mu = (ev: MouseEvent) => {
    window.removeEventListener("mousemove", mm);
    window.removeEventListener("mouseup", mu);
    onEnd(...delta(ev), moved);
  };
  window.addEventListener("mousemove", mm);
  window.addEventListener("mouseup", mu);
}

export function ContentLayer({ docId, page, size }: Props) {
  const tool = useAnnots((s) => s.tool);
  if (tool !== "content") return null;
  return <ContentLayerInner docId={docId} page={page} size={size} />;
}

function ContentLayerInner({ docId, page, size }: Props) {
  const rev = usePageRev(docId, page);
  const content = useContent((s) => s.pages[pageKey(docId, page)]);
  const selected = useContent((s) => (s.selected?.doc === docId && s.selected.page === page ? s.selected : null));
  const editing = useContent((s) => (s.editing?.doc === docId && s.editing.page === page ? s.editing : null));
  const layerRef = useRef<HTMLDivElement>(null);
  // 끄는 중인 미리보기: 옮김(dx, dy) 또는 새 경계
  const [preview, setPreview] = useState<{ id: string; bounds: ViewRect } | null>(null);
  const { t } = useTranslation();

  useEffect(() => {
    void useContent.getState().load(docId, page);
  }, [docId, page, rev]);

  if (!content) return null;
  if (!content.editable) {
    return (
      <div className="content-layer readonly" onMouseDown={(e) => e.stopPropagation()}>
        <div className="content-banner">{t("content.readonly")}</div>
      </div>
    );
  }

  const st = useContent.getState;
  const ptToPx = () => (layerRef.current?.getBoundingClientRect().width ?? size.width) / size.width;

  const startEdit = (t: TextItem, block: boolean) => {
    const b = block && t.block ? content.blocks.find((x) => x.id === t.block) : undefined;
    st().select(null);
    st().setEditing({
      doc: docId,
      page,
      target: b ? { kind: "block", id: b.id } : { kind: "text", id: t.id },
      original: b ? b.text : t.text,
      bounds: b ? b.bounds : t.bounds,
      size: t.size,
      color: t.color,
      font: t.font,
      multiline: !!b || t.multiline,
    });
  };

  const onLayerDown = (e: React.MouseEvent) => {
    e.stopPropagation();
    if (e.button !== 0 || e.target !== layerRef.current) return;
    if (st().editing) return; // 편집기의 blur가 먼저 처리한다
    st().select(null);
    // 빈 곳 클릭: 새 텍스트
    const r = layerRef.current.getBoundingClientRect();
    const x = (e.clientX - r.left) / r.width;
    const y = (e.clientY - r.top) / r.height;
    const a = useAnnots.getState();
    const c = a.colors.content;
    const sizePt = a.fontSize;
    e.preventDefault();
    st().setEditing({
      doc: docId,
      page,
      target: { kind: "add", x, y },
      original: "",
      bounds: [x, y, Math.min(1, x + 0.3), y + (sizePt * 1.3) / size.height],
      size: sizePt,
      color: [c.r, c.g, c.b],
      font: null,
      multiline: true,
    });
  };

  const onTextDown = (e: React.MouseEvent, t: TextItem) => {
    e.stopPropagation();
    if (e.button !== 0 || st().editing) return;
    e.preventDefault();
    st().select({ doc: docId, page, id: t.id, kind: "text" });
    const layer = layerRef.current!;
    drag(
      e,
      layer,
      (dx, dy) => setPreview({ id: t.id, bounds: [t.bounds[0] + dx, t.bounds[1] + dy, t.bounds[2] + dx, t.bounds[3] + dy] }),
      (dx, dy, moved) => {
        setPreview(null);
        if (moved) void st().run(docId, page, { type: "moveText", id: t.id, dx, dy });
        else startEdit(t, e.altKey);
      },
    );
  };

  const onImageDown = (e: React.MouseEvent, im: ImageItem, handle: boolean) => {
    e.stopPropagation();
    if (e.button !== 0 || st().editing) return;
    e.preventDefault();
    st().select({ doc: docId, page, id: im.id, kind: "image" });
    const layer = layerRef.current!;
    const [x0, y0, x1, y1] = im.bounds;
    const aspect = ((x1 - x0) * size.width) / ((y1 - y0) * size.height);
    const next = (dx: number, dy: number): ViewRect => {
      if (!handle) return [x0 + dx, y0 + dy, x1 + dx, y1 + dy];
      // 오른쪽 아래 손잡이: 가로세로 비율을 유지(⇧를 누르면 자유롭게)
      const w = Math.max(0.01, x1 - x0 + dx);
      let h = Math.max(0.01, y1 - y0 + dy);
      if (!e.shiftKey) h = (w * size.width) / aspect / size.height;
      return [x0, y0, x0 + w, y0 + h];
    };
    drag(
      e,
      layer,
      (dx, dy) => setPreview({ id: im.id, bounds: next(dx, dy) }),
      (dx, dy, moved) => {
        setPreview(null);
        if (moved) void st().run(docId, page, { type: "placeImage", id: im.id, bounds: next(dx, dy) });
      },
    );
  };

  const boundsOf = (id: string, b: ViewRect) => (preview?.id === id ? preview.bounds : b);

  return (
    <div ref={layerRef} className="content-layer" onMouseDown={onLayerDown}>
      {content.images.map((im) => {
        const on = selected?.id === im.id;
        return (
          <div
            key={im.id}
            className={`content-image ${on ? "selected" : ""}`}
            style={pct(boundsOf(im.id, im.bounds))}
            onMouseDown={(e) => onImageDown(e, im, false)}
            title={t("content.imageTitle")}
          >
            {on && (
              <div
                className="content-handle"
                onMouseDown={(e) => onImageDown(e, im, true)}
                title={t("content.resizeTitle")}
              />
            )}
          </div>
        );
      })}
      {content.texts.map((tx) =>
        editing && "id" in editing.target && (editing.target.id === tx.id || editing.target.id === tx.block) ? null : (
          <div
            key={tx.id}
            className={`content-text ${selected?.id === tx.id ? "selected" : ""} ${tx.added ? "added" : ""}`}
            style={pct(boundsOf(tx.id, tx.bounds))}
            onMouseDown={(e) => onTextDown(e, tx)}
            title={tx.block ? t("content.textBlockTitle") : t("content.textTitle")}
          />
        ),
      )}
      {editing && <Editor key={JSON.stringify(editing.target)} e={editing} pxPerPt={ptToPx()} size={size} />}
    </div>
  );
}

/** 글 편집기. Enter(한 줄) 또는 ⌘Enter(여러 줄)로 적용, Esc로 취소, 바깥을 누르면 적용. */
function Editor({ e, pxPerPt, size }: { e: ContentEditing; pxPerPt: number; size: PageSize }) {
  const [text, setText] = useState(e.original);
  const ref = useRef<HTMLTextAreaElement & HTMLInputElement>(null);
  const done = useRef(false);
  const { t } = useTranslation();

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.focus();
    el.select();
  }, []);

  const finish = (apply: boolean) => {
    if (done.current) return;
    done.current = true;
    const st = useContent.getState();
    st.setEditing(null);
    if (!apply || text === e.original) return;
    const target = e.target;
    if (target.kind === "add") {
      void st.run(e.doc, e.page, {
        type: "addText",
        x: target.x,
        y: target.y,
        text,
        size: e.size,
        color: e.color,
        width: null,
        font: e.font,
      });
    } else if (target.kind === "block") {
      void st.run(e.doc, e.page, { type: "setBlockText", id: target.id, text });
    } else {
      void st.run(e.doc, e.page, { type: "setText", id: target.id, text });
    }
  };

  const onKeyDown = (ev: React.KeyboardEvent) => {
    ev.stopPropagation();
    if (ev.key === "Escape") {
      ev.preventDefault();
      finish(false);
    } else if (ev.key === "Enter" && !ev.nativeEvent.isComposing && (!e.multiline || ev.metaKey)) {
      ev.preventDefault();
      finish(true);
    }
  };

  const [x0, y0, x1, y1] = e.bounds;
  const fontPx = e.size * pxPerPt;
  const style: React.CSSProperties = {
    left: `${x0 * 100}%`,
    top: `${y0 * 100}%`,
    minWidth: `${(x1 - x0) * 100}%`,
    fontSize: `${fontPx}px`,
    lineHeight: 1.2,
    fontFamily: cssFont(e.font),
    fontWeight: e.font?.bold ? 700 : 400,
    fontStyle: e.font?.italic ? "italic" : "normal",
    color: `rgb(${e.color.map((c) => Math.round(c * 255)).join(",")})`,
  };
  const common = {
    ref,
    className: "content-editor",
    value: text,
    spellCheck: false,
    onChange: (ev: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => setText(ev.target.value),
    onKeyDown,
    onBlur: () => finish(true),
    onMouseDown: (ev: React.MouseEvent) => ev.stopPropagation(),
    "aria-label": t("content.editorLabel"),
  };
  if (!e.multiline) {
    return <input {...common} style={{ ...style, width: `${Math.max(x1 - x0, 0.1) * 100 + 4}%` }} />;
  }
  const rows = Math.max(1, Math.round(((y1 - y0) * size.height) / (e.size * 1.2)), text.split("\n").length);
  return (
    <textarea
      {...common}
      rows={rows}
      style={{ ...style, width: `${Math.max(x1 - x0, 0.2) * 100 + 4}%`, maxWidth: `${(1 - x0) * 100}%` }}
    />
  );
}

/** 내용 편집 도구 막대: 이미지 넣기·바꾸기·지우기. */
export function ContentTools({ doc, page }: { doc: DocId; page: number }) {
  const selected = useContent((s) => (s.selected?.doc === doc ? s.selected : null));
  const { t } = useTranslation();
  const pickImage = async () => {
    const p = await openDialog({
      multiple: false,
      filters: [{ name: t("content.imageFilter"), extensions: ["png", "jpg", "jpeg"] }],
    });
    return typeof p === "string" ? p : null;
  };
  return (
    <>
      <button
        title={t("content.insertImageTitle")}
        onClick={async () => {
          const path = await pickImage();
          if (path) void useContent.getState().run(doc, page, { type: "insertImage", path, x: 0.5, y: 0.5 });
        }}
      >
        {t("content.insertImage")}
      </button>
      {selected?.kind === "image" && (
        <button
          title={t("content.replaceImageTitle")}
          onClick={async () => {
            const path = await pickImage();
            if (path) void useContent.getState().run(selected.doc, selected.page, { type: "replaceImage", id: selected.id, path });
          }}
        >
          {t("content.replaceImage")}
        </button>
      )}
      {selected && (
        <button title={t("content.deleteTitle")} onClick={() => deleteSelectedContent()}>
          {t("content.delete")}
        </button>
      )}
    </>
  );
}
