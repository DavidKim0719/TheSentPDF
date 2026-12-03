import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { commands, pageImageUrl, type OutlineItem } from "../../ipc/api";
import { cssColor, useAnnots, useDocEdits } from "../../stores/annotStore";
import { gotoPage, useDocument, type SidebarMode, type Tab } from "../../stores/documentStore";
import { usePageRev } from "../annot/AnnotLayer";
import { annotBounds, TYPE_LABEL } from "../annot/shapes";
import { SearchPanel } from "../search/SearchPanel";

// 이름은 `sidebar.<mode>` 번역 키.
const MODES: SidebarMode[] = ["thumbs", "outline", "annots", "search"];

export function Sidebar({ tab, mode }: { tab: Tab; mode: SidebarMode }) {
  const setSidebar = useDocument((s) => s.setSidebar);
  const { t } = useTranslation();
  return (
    <aside className="sidebar">
      <div className="sidebar-tabs" role="tablist">
        {MODES.map((m) => (
          <button
            key={m}
            role="tab"
            aria-selected={mode === m}
            className={mode === m ? "active" : ""}
            onClick={() => setSidebar(m)}
          >
            {t(`sidebar.${m}`)}
          </button>
        ))}
      </div>
      <div className="sidebar-body">
        {mode === "thumbs" && <Thumbnails tab={tab} />}
        {mode === "outline" && <Outline key={tab.doc.id} tab={tab} />}
        {mode === "annots" && <AnnotList tab={tab} />}
        {mode === "search" && <SearchPanel tab={tab} />}
      </div>
    </aside>
  );
}

const THUMB_W = 120;

function Thumbnails({ tab }: { tab: Tab }) {
  const { doc, currentPage } = tab;
  const ref = useRef<HTMLDivElement>(null);
  const dpr = window.devicePixelRatio || 1;
  const { t } = useTranslation();
  const v = useVirtualizer({
    count: doc.pageCount,
    getScrollElement: () => ref.current,
    estimateSize: (i) => Math.round((THUMB_W * doc.pages[i].height) / doc.pages[i].width) + 32,
    overscan: 3,
  });

  // 현재 페이지가 목록에서 보이게 한다.
  useEffect(() => {
    const el = ref.current;
    const item = v.measurementsCache[currentPage];
    if (!el || !item) return;
    if (item.start < el.scrollTop || item.end > el.scrollTop + el.clientHeight) {
      v.scrollToIndex(currentPage, { align: "center" });
    }
  }, [currentPage, v]);

  return (
    <div ref={ref} className="thumbs">
      <div style={{ height: v.getTotalSize(), position: "relative" }}>
        {v.getVirtualItems().map((it) => {
          const size = doc.pages[it.index];
          const h = Math.round((THUMB_W * size.height) / size.width);
          return (
            <button
              key={it.key}
              className={`thumb ${it.index === currentPage ? "current" : ""}`}
              style={{ top: it.start }}
              onClick={() => gotoPage(it.index)}
              aria-label={t("sidebar.gotoPage", { page: it.index + 1 })}
            >
              <ThumbImage docId={doc.id} page={it.index} width={THUMB_W} height={h} dpr={dpr} />
              <span>{it.index + 1}</span>
            </button>
          );
        })}
      </div>
    </div>
  );
}

function ThumbImage(p: { docId: number; page: number; width: number; height: number; dpr: number }) {
  const rev = usePageRev(p.docId, p.page);
  return (
    <img
      src={pageImageUrl(p.docId, p.page, p.width * p.dpr, true, rev)}
      width={p.width}
      height={p.height}
      alt=""
      draggable={false}
      loading="lazy"
    />
  );
}

/** 문서의 주석 목록(페이지 순). 누르면 그 위치로 가서 선택한다. */
function AnnotList({ tab }: { tab: Tab }) {
  const { annotations, loaded } = useDocEdits(tab.doc.id);
  const selected = useAnnots((s) => (s.selected?.doc === tab.doc.id ? s.selected.id : null));
  const { t } = useTranslation();
  if (!loaded) return <p className="sidebar-empty">{t("common.loading")}</p>;
  if (annotations.length === 0) return <p className="sidebar-empty">{t("sidebar.noAnnots")}</p>;
  const sorted = [...annotations].sort((a, b) => {
    const ra = annotBounds(a, tab.doc.pages[a.page]);
    const rb = annotBounds(b, tab.doc.pages[b.page]);
    return a.page - b.page || ra.y0 - rb.y0 || ra.x0 - rb.x0;
  });
  let lastPage = -1;
  return (
    <ul className="annot-list">
      {sorted.map((a) => {
        const header = a.page !== lastPage;
        lastPage = a.page;
        const r = annotBounds(a, tab.doc.pages[a.page]);
        return (
          <li key={a.id}>
            {header && <div className="annot-list-page">{t("common.page", { page: a.page + 1 })}</div>}
            <button
              className={`annot-list-item ${selected === a.id ? "current" : ""}`}
              onClick={() => {
                useAnnots.getState().select(tab.doc.id, a.id);
                gotoPage(a.page, r.y0);
              }}
            >
              <span className="swatch" style={{ background: cssColor(a.color) }} />
              <span className="annot-list-type">{t(TYPE_LABEL[a.type])}</span>
              {a.contents && <span className="annot-list-text">{a.contents}</span>}
            </button>
          </li>
        );
      })}
    </ul>
  );
}

function Outline({ tab }: { tab: Tab }) {
  const [items, setItems] = useState<OutlineItem[] | null>(null);
  const [error, setError] = useState(false);
  const { t } = useTranslation();
  useEffect(() => {
    commands.outline(tab.doc.id).then(setItems, () => setError(true));
  }, [tab.doc.id]);

  if (error) return <p className="sidebar-empty">{t("sidebar.outlineError")}</p>;
  if (!items) return <p className="sidebar-empty">{t("common.loading")}</p>;
  if (items.length === 0) return <p className="sidebar-empty">{t("sidebar.noOutline")}</p>;
  return (
    <ul className="outline" role="tree">
      {items.map((it, i) => (
        <OutlineNode key={i} item={it} depth={0} />
      ))}
    </ul>
  );
}

function OutlineNode({ item, depth }: { item: OutlineItem; depth: number }) {
  const [open, setOpen] = useState(depth === 0);
  const hasChildren = item.children.length > 0;
  const { t } = useTranslation();
  return (
    <li role="treeitem" aria-expanded={hasChildren ? open : undefined}>
      <div className="outline-row" style={{ paddingLeft: depth * 14 }}>
        <button
          className="twisty"
          onClick={() => setOpen(!open)}
          disabled={!hasChildren}
          aria-label={open ? t("sidebar.collapse") : t("sidebar.expand")}
        >
          {hasChildren ? (open ? "▾" : "▸") : ""}
        </button>
        <button
          className="outline-title"
          disabled={item.page === null}
          onClick={() => item.page !== null && gotoPage(item.page)}
          title={item.title}
        >
          {item.title || t("sidebar.untitled")}
        </button>
        {item.page !== null && <span className="outline-page">{item.page + 1}</span>}
      </div>
      {hasChildren && open && (
        <ul role="group">
          {item.children.map((c, i) => (
            <OutlineNode key={i} item={c} depth={depth + 1} />
          ))}
        </ul>
      )}
    </li>
  );
}
