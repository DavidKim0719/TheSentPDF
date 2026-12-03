import { useVirtualizer } from "@tanstack/react-virtual";
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { pageImageUrl, type AnnotKind, type Annotation, type DocInfo, type PageSize, type Point, type Rect } from "../../ipc/api";
import { useAnnots, useDraft, type Tool } from "../../stores/annotStore";
import { AnnotLayer, markupSelection, usePageRev } from "../annot/AnnotLayer";
import { ContentLayer } from "../content/ContentLayer";
import { FormLayer } from "../form/FormLayer";
import { RedactLayer } from "../redact/RedactLayer";
import { useContent } from "../content/contentStore";
import { annotAt, rectFromPoints, simplify, translate } from "../annot/shapes";
import { useDocument, type Tab } from "../../stores/documentStore";
import { useSearch } from "../../stores/searchStore";
import { useSelection } from "../../stores/selectionStore";
import { hitTest, rangeRects, selectionRanges, type Caret } from "../text/geometry";
import { loadText, peekText } from "../text/textCache";

const GAP = 12; // 페이지 사이 간격(px)
const PAD = 24; // 좌우 여백(px)
const PT_TO_CSS = 96 / 72; // 100% 배율에서 1pt = 1.333 CSS px

/** 현재 배율(CSS px / pt). 폭 맞춤은 가장 넓은 페이지, 쪽 맞춤은 가장 큰 페이지 기준. */
function scaleFor(tab: Tab, viewport: { w: number; h: number }): number {
  if (tab.zoom.kind === "scale") return tab.zoom.value * PT_TO_CSS;
  const maxWidth = Math.max(...tab.doc.pages.map((p) => p.width));
  const byWidth = Math.max(200, viewport.w - PAD * 2) / maxWidth;
  if (tab.zoom.kind === "fitWidth") return Math.min(byWidth, 4 * PT_TO_CSS);
  const maxHeight = Math.max(...tab.doc.pages.map((p) => p.height));
  const byHeight = Math.max(150, viewport.h - GAP * 2) / maxHeight;
  return Math.min(byWidth, byHeight, 4 * PT_TO_CSS);
}

/** 화면 좌표 → (페이지, 캐럿). 페이지 사이 빈 곳이면 null. */
function caretAt(doc: DocInfo, clientX: number, clientY: number): Caret | null {
  const el = document.elementFromPoint(clientX, clientY)?.closest<HTMLElement>("[data-page]");
  if (!el) return null;
  const page = Number(el.dataset.page);
  const box = el.getBoundingClientRect();
  const t = peekText(doc.id, page);
  if (!t) return null;
  const index = hitTest(t, (clientX - box.left) / box.width, (clientY - box.top) / box.height);
  return index === null ? null : { page, index };
}

/** 화면 좌표 → 페이지와 페이지 안의 점(0–1). */
function pageAt(clientX: number, clientY: number): { page: number; el: HTMLElement; p: Point } | null {
  const el = document.elementFromPoint(clientX, clientY)?.closest<HTMLElement>("[data-page]");
  if (!el) return null;
  return { page: Number(el.dataset.page), el, p: pointIn(el, clientX, clientY) };
}

function pointIn(el: HTMLElement, clientX: number, clientY: number): Point {
  const b = el.getBoundingClientRect();
  const clamp = (v: number) => Math.min(1, Math.max(0, v));
  return { x: clamp((clientX - b.left) / b.width), y: clamp((clientY - b.top) / b.height) };
}

/** 마우스를 놓을 때까지 움직임을 따라간다. */
function track(onMove: (ev: MouseEvent) => void, onUp: (ev: MouseEvent) => void) {
  const up = (ev: MouseEvent) => {
    window.removeEventListener("mousemove", onMove);
    window.removeEventListener("mouseup", up);
    onUp(ev);
  };
  window.addEventListener("mousemove", onMove);
  window.addEventListener("mouseup", up);
}

const MARKUP_TOOLS: Tool[] = ["highlight", "underline", "strikeOut"];
/** 클릭 판정 허용 거리(CSS px). */
const HIT_PX = 6;
/** 끌지 않고 클릭만 했을 때 텍스트 상자 크기(pt). */
const FREETEXT_DEFAULT = { w: 180, h: 40 };

function newAnnot(base: AnnotKind, page: number, tool: Tool): Annotation {
  return {
    ...base,
    id: "",
    page,
    color: useAnnots.getState().colors[tool],
    opacity: 1,
    contents: "",
    author: null,
  };
}

export function Viewer({ tab }: { tab: Tab }) {
  const { t } = useTranslation();
  const doc = tab.doc;
  const scrollRef = useRef<HTMLDivElement>(null);
  const [viewport, setViewport] = useState({ w: 0, h: 0 });
  const setCurrentPage = useDocument((s) => s.setCurrentPage);
  const scale = scaleFor(tab, viewport);
  const dpr = window.devicePixelRatio || 1;

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const measure = () => setViewport({ w: el.clientWidth, h: el.clientHeight });
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    measure();
    return () => ro.disconnect();
  }, []);

  const virtualizer = useVirtualizer({
    count: doc.pageCount,
    getScrollElement: () => scrollRef.current,
    estimateSize: (i) => Math.round(doc.pages[i].height * scale) + GAP,
    overscan: 2, // 보이는 페이지 위아래 2페이지를 미리 그린다.
    paddingStart: GAP,
  });

  // 배율이 바뀌거나 탭으로 돌아오면 보던 페이지를 유지한다.
  const anchorPage = useRef(tab.currentPage);
  useLayoutEffect(() => {
    virtualizer.measure();
    virtualizer.scrollToIndex(anchorPage.current, { align: "start" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scale]);

  const items = virtualizer.getVirtualItems();
  useEffect(() => {
    const el = scrollRef.current;
    if (!el || items.length === 0) return;
    const mid = el.scrollTop + el.clientHeight / 2;
    const hit = items.find((it) => it.start <= mid && mid < it.end) ?? items[0];
    anchorPage.current = hit.index;
    setCurrentPage(hit.index);
  }, [items, setCurrentPage]);

  // 페이지 이동 요청(툴바·사이드바·검색).
  useEffect(() => {
    const onGoto = (e: Event) => {
      const { page, y } = (e as CustomEvent<{ page: number; y?: number }>).detail;
      if (y === undefined) {
        virtualizer.scrollToIndex(page, { align: "start" });
        return;
      }
      const el = scrollRef.current;
      const item = virtualizer.measurementsCache[page];
      if (!el || !item) return;
      const target = item.start + y * doc.pages[page].height * scale - el.clientHeight / 3;
      virtualizer.scrollToOffset(Math.max(0, target));
    };
    window.addEventListener("tsp:goto-page", onGoto);
    return () => window.removeEventListener("tsp:goto-page", onGoto);
  }, [virtualizer, doc, scale]);

  const tool = useAnnots((s) => s.tool);
  useEffect(() => {
    void useAnnots.getState().load(doc.id);
  }, [doc.id]);

  /** 그리기 도구: 사각형·원·텍스트 상자는 끌어서, 메모는 클릭, 펜은 자유 곡선. */
  const startDrawing = (e: React.MouseEvent, tool: Tool, at: { page: number; el: HTMLElement; p: Point }) => {
    e.preventDefault();
    const { page, el, p: start } = at;
    const size: PageSize = doc.pages[page];
    const draft = useDraft.setState;
    const annots = useAnnots.getState();

    if (tool === "note") {
      annots.setEditing({ doc: doc.id, draft: newAnnot({ type: "note", at: start }, page, tool) });
      return;
    }
    if (tool === "ink") {
      const pts: Point[] = [start];
      const show = () =>
        draft({ draft: { doc: doc.id, a: newAnnot({ type: "ink", strokes: [pts], width: annots.strokeWidth }, page, tool) } });
      show();
      track(
        (ev) => {
          pts.push(pointIn(el, ev.clientX, ev.clientY));
          show();
        },
        () => {
          draft({ draft: null });
          const stroke = simplify(pts, 0.4 / size.width);
          void annots.add(doc.id, newAnnot({ type: "ink", strokes: [stroke], width: annots.strokeWidth }, page, tool));
        },
      );
      return;
    }
    // 사각형·원·텍스트 상자
    const shape = (rect: Rect): Annotation =>
      tool === "freeText"
        ? newAnnot({ type: "freeText", rect, fontSize: annots.fontSize }, page, tool)
        : newAnnot({ type: tool as "square" | "circle", rect, width: annots.strokeWidth, fill: null }, page, tool);
    let end = start;
    track(
      (ev) => {
        end = pointIn(el, ev.clientX, ev.clientY);
        draft({ draft: { doc: doc.id, a: shape(rectFromPoints(start, end)) } });
      },
      () => {
        draft({ draft: null });
        let rect = rectFromPoints(start, end);
        const tiny = (rect.x1 - rect.x0) * size.width < 4 && (rect.y1 - rect.y0) * size.height < 4;
        if (tool === "freeText") {
          if (tiny) {
            rect = {
              x0: start.x,
              y0: start.y,
              x1: Math.min(1, start.x + FREETEXT_DEFAULT.w / size.width),
              y1: Math.min(1, start.y + FREETEXT_DEFAULT.h / size.height),
            };
          }
          useAnnots.getState().setEditing({ doc: doc.id, draft: shape(rect) });
        } else if (!tiny) {
          void annots.add(doc.id, shape(rect));
        }
      },
    );
  };

  /** 선택 도구에서 주석을 누르면 선택하고, 끌면 옮긴다. */
  const startMoving = (e: React.MouseEvent, a: Annotation, el: HTMLElement, start: Point) => {
    e.preventDefault();
    useSelection.getState().clear();
    useAnnots.getState().select(doc.id, a.id);
    let moved: Annotation | null = null;
    track(
      (ev) => {
        const p = pointIn(el, ev.clientX, ev.clientY);
        moved = translate(a, p.x - start.x, p.y - start.y);
        useDraft.setState({ draft: { doc: doc.id, a: moved } });
      },
      () => {
        useDraft.setState({ draft: null });
        const size = doc.pages[a.page];
        const b: Annotation | null = moved;
        if (!b) return;
        // 1pt 미만은 클릭으로 본다(선택만).
        const dx = (anyPoint(b).x - anyPoint(a).x) * size.width;
        const dy = (anyPoint(b).y - anyPoint(a).y) * size.height;
        if (Math.hypot(dx, dy) >= 1) void useAnnots.getState().update(doc.id, b);
      },
    );
  };

  const onDoubleClick = (e: React.MouseEvent) => {
    if (useAnnots.getState().tool !== "select") return;
    const at = pageAt(e.clientX, e.clientY);
    if (!at) return;
    const a = hitAnnotation(at.page, at.p, at.el);
    if (a && (a.type === "note" || a.type === "freeText")) {
      useAnnots.getState().setEditing({ doc: doc.id, draft: a });
    }
  };

  const hitAnnotation = (page: number, p: Point, el: HTMLElement): Annotation | null => {
    const list = useAnnots.getState().docs[doc.id]?.annotations ?? [];
    return annotAt(list, page, p, doc.pages[page], HIT_PX / el.getBoundingClientRect().width);
  };

  // 텍스트 드래그 선택. 페이지를 넘어가도 이어진다.
  const onMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return;
    const annots = useAnnots.getState();
    if (annots.editing) return; // 편집기 바깥 클릭은 편집기의 blur가 처리한다.
    // 내용 편집: 페이지 위는 내용 층이 처리한다. 페이지 바깥을 누르면 선택만 푼다.
    if (annots.tool === "redact") return; // 가리기 층이 처리한다.
    if (annots.tool === "content") {
      useContent.getState().select(null);
      return;
    }
    const target = pageAt(e.clientX, e.clientY);
    const tool = annots.tool;
    if (target && tool !== "select" && !MARKUP_TOOLS.includes(tool)) {
      startDrawing(e, tool, target);
      return;
    }
    if (target && tool === "select") {
      const hit = hitAnnotation(target.page, target.p, target.el);
      if (hit) {
        startMoving(e, hit, target.el, target.p);
        return;
      }
    }
    annots.select(doc.id, null);
    const sel = useSelection.getState();
    const at = caretAt(doc, e.clientX, e.clientY);
    if (!at) {
      sel.clear();
      return;
    }
    e.preventDefault();
    sel.begin(doc.id, at);
    const onMove = (ev: MouseEvent) => {
      const c = caretAt(doc, ev.clientX, ev.clientY);
      if (c) useSelection.getState().extend(c);
      // 가장자리로 끌면 자동 스크롤
      const el = scrollRef.current;
      if (el) {
        const r = el.getBoundingClientRect();
        if (ev.clientY < r.top + 24) el.scrollBy(0, -24);
        else if (ev.clientY > r.bottom - 24) el.scrollBy(0, 24);
      }
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      const s = useSelection.getState();
      s.end();
      if (s.sel && s.sel.anchor.page === s.sel.focus.page && s.sel.anchor.index === s.sel.focus.index) s.clear();
      // 마크업 도구: 선택하자마자 주석으로 만든다.
      const t = useAnnots.getState().tool;
      if (useSelection.getState().sel && MARKUP_TOOLS.includes(t)) {
        void markupSelection(t as "highlight" | "underline" | "strikeOut");
      }
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  return (
    <div
      ref={scrollRef}
      className={`viewer-scroll tool-${tool}`}
      // 키보드로 스크롤(화살표·PageUp/Down·Space·Home/End)하려면 초점을 받을 수 있어야 한다.
      tabIndex={0}
      role="region"
      aria-label={t("viewer.region")}
      onMouseDown={onMouseDown}
      onDoubleClick={onDoubleClick}
    >
      <div style={{ height: virtualizer.getTotalSize(), position: "relative", width: "100%" }}>
        {items.map((it) => {
          const size = doc.pages[it.index];
          return (
            <div
              key={it.key}
              style={{
                position: "absolute",
                top: it.start,
                left: 0,
                width: "100%",
                display: "flex",
                justifyContent: "center",
              }}
            >
              <PageView
                docId={doc.id}
                index={it.index}
                size={size}
                width={Math.round(size.width * scale)}
                height={Math.round(size.height * scale)}
                dpr={dpr}
              />
            </div>
          );
        })}
      </div>
    </div>
  );
}

interface PageViewProps {
  docId: number;
  index: number;
  size: PageSize;
  width: number;
  height: number;
  dpr: number;
}

const PageView = memo(function PageView({ docId, index, size, width, height, dpr }: PageViewProps) {
  const rev = usePageRev(docId, index);
  const src = pageImageUrl(docId, index, width * dpr, false, rev);
  const [failed, setFailed] = useState(false);
  const [, setTextReady] = useState(false);
  const { t } = useTranslation();
  useEffect(() => setFailed(false), [src]);
  // 보이는 페이지의 텍스트를 받아 둔다(선택용).
  useEffect(() => {
    let alive = true;
    loadText(docId, index)
      .then(() => alive && setTextReady(true))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [docId, index]);

  return (
    <div
      className="page"
      data-page={index}
      style={{ width, height, ["--page-w" as string]: `${width}px` }}
      aria-label={t("common.page", { page: index + 1 })}
    >
      {failed ? (
        <div className="page-error">{t("viewer.renderError")}</div>
      ) : (
        <img src={src} width={width} height={height} alt="" draggable={false} decoding="async" onError={() => setFailed(true)} />
      )}
      <SearchHighlights docId={docId} page={index} />
      <SelectionHighlights docId={docId} page={index} />
      <FormLayer docId={docId} page={index} size={size} />
      <AnnotLayer docId={docId} page={index} size={size} />
      <ContentLayer docId={docId} page={index} size={size} />
      <RedactLayer docId={docId} page={index} />
    </div>
  );
});

function Rects({ rects, className }: { rects: Rect[]; className: string }) {
  return (
    <>
      {rects.map((r, i) => (
        <div
          key={i}
          className={className}
          style={{
            left: `${r.x0 * 100}%`,
            top: `${r.y0 * 100}%`,
            width: `${(r.x1 - r.x0) * 100}%`,
            height: `${(r.y1 - r.y0) * 100}%`,
          }}
        />
      ))}
    </>
  );
}

function SearchHighlights({ docId, page }: { docId: number; page: number }) {
  const pageHits = useSearch((s) => (s.doc === docId ? s.byPage.get(page) : undefined));
  const current = useSearch((s) => {
    const h = s.hits[s.current];
    return s.doc === docId && h && h.page === page ? h : null;
  });
  if (!pageHits) return null;
  return (
    <>
      <Rects rects={pageHits.flatMap((h) => h.rects)} className="hl-search" />
      {current && <Rects rects={current.rects} className="hl-search-current" />}
    </>
  );
}

function SelectionHighlights({ docId, page }: { docId: number; page: number }) {
  const sel = useSelection((s) => s.sel);
  const rects = useMemo(() => {
    if (!sel || sel.doc !== docId) return [];
    const lo = Math.min(sel.anchor.page, sel.focus.page);
    const hi = Math.max(sel.anchor.page, sel.focus.page);
    if (page < lo || page > hi) return [];
    const t = peekText(docId, page);
    if (!t) return [];
    const r = selectionRanges(sel.anchor, sel.focus, (p) => (p === page ? t.chars.length : Infinity)).find(
      (x) => x.page === page,
    );
    return r ? rangeRects(t, r.start, r.end) : [];
  }, [sel, docId, page]);
  return <Rects rects={rects} className="hl-selection" />;
}

/** 옮긴 거리를 재기 위한 주석의 대표 점. */
function anyPoint(a: Annotation): Point {
  switch (a.type) {
    case "highlight":
    case "underline":
    case "strikeOut":
      return a.quads[0]?.[0] ?? { x: 0, y: 0 };
    case "ink":
      return a.strokes[0]?.[0] ?? { x: 0, y: 0 };
    case "note":
      return a.at;
    default:
      return { x: a.rect.x0, y: a.rect.y0 };
  }
}
