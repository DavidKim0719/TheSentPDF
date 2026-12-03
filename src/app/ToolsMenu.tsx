// 툴바의 "도구 ▾": 문서 단위 기능(워터마크·보안·글자 인식·압축·변환·인쇄)을 한 메뉴로 묶는다.
// 같은 항목은 메뉴 막대(파일·도구)에도 있다. 항목은 메뉴 막대와 같은 ID로 runMenuAction에 넘긴다.
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

const ITEMS: { id: string; key: string }[] = [
  { id: "watermark", key: "decor.button" },
  { id: "security", key: "security.button" },
  { id: "ocr", key: "ocr.button" },
  { id: "-", key: "" },
  { id: "compress", key: "compress.button" },
  { id: "export_images", key: "convert.exportButton" },
  { id: "images_to_pdf", key: "convert.combineButtonLong" },
  { id: "-", key: "" },
  { id: "print", key: "toolbar.print" },
];

export function ToolsMenu({ run }: { run: (id: string) => void }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
      }
    };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey, true);
    // 열리면 첫 항목에 초점(키보드로 고를 수 있게)
    ref.current?.querySelector<HTMLElement>("[role=menuitem]")?.focus();
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey, true);
    };
  }, [open]);

  const onMenuKey = (e: React.KeyboardEvent) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const items = Array.from(ref.current?.querySelectorAll<HTMLElement>("[role=menuitem]") ?? []);
    const i = items.indexOf(document.activeElement as HTMLElement);
    const next = (i + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
    items[next]?.focus();
  };

  return (
    <span className="tools-menu" ref={ref}>
      <button
        type="button"
        className={open ? "pressed" : ""}
        aria-haspopup="menu"
        aria-expanded={open}
        title={t("toolbar.toolsTitle")}
        onClick={() => setOpen(!open)}
      >
        {t("toolbar.tools")} ▾
      </button>
      {open && (
        <div className="tools-menu-list" role="menu" aria-label={t("toolbar.tools")} onKeyDown={onMenuKey}>
          {ITEMS.map((it, i) =>
            it.id === "-" ? (
              <hr key={i} />
            ) : (
              <button
                key={it.id}
                type="button"
                role="menuitem"
                onClick={() => {
                  setOpen(false);
                  run(it.id);
                }}
              >
                {t(it.key)}
              </button>
            ),
          )}
        </div>
      )}
    </span>
  );
}
