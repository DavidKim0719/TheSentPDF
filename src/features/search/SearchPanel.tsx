import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import type { Tab } from "../../stores/documentStore";
import { useSearch, type FlatHit } from "../../stores/searchStore";

const DEBOUNCE_MS = 250;

export function SearchPanel({ tab }: { tab: Tab }) {
  const {
    query,
    options,
    hits,
    current,
    running,
    truncated,
    firstHitMs,
    setQuery,
    setOptions,
    run,
    select,
    step,
  } = useSearch();
  const inputRef = useRef<HTMLInputElement>(null);
  const { t } = useTranslation();
  const { id, pageCount } = { id: tab.doc.id, pageCount: tab.doc.pageCount };

  // ⌘F 로 열리면 입력칸에 초점.
  useEffect(() => {
    const focus = () => {
      inputRef.current?.focus();
      inputRef.current?.select();
    };
    focus();
    window.addEventListener("tsp:focus-search", focus);
    return () => window.removeEventListener("tsp:focus-search", focus);
  }, []);

  // 입력이 멈추면 검색. 문서·옵션이 바뀌어도 다시 검색한다.
  useEffect(() => {
    const timer = setTimeout(() => void run(id, pageCount), DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [query, options, id, pageCount, run]);

  // 결과를 페이지별로 묶는다.
  const groups: { page: number; items: { hit: FlatHit; index: number }[] }[] =
    [];
  hits.forEach((hit, index) => {
    const last = groups[groups.length - 1];
    if (last && last.page === hit.page) last.items.push({ hit, index });
    else groups.push({ page: hit.page, items: [{ hit, index }] });
  });

  const status = !query.trim()
    ? ""
    : running
      ? t("search.searching", { count: hits.length })
      : t(truncated ? "search.truncated" : "search.count", {
          count: hits.length,
        });

  return (
    <div className="search-panel">
      <form
        className="search-form"
        onSubmit={(e) => {
          e.preventDefault();
          step(1);
        }}
      >
        <input
          ref={inputRef}
          type="search"
          placeholder={t("search.placeholder")}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && e.shiftKey) {
              e.preventDefault();
              step(-1);
            }
          }}
          aria-label={t("search.label")}
        />
        <div className="search-options">
          <label>
            <input
              type="checkbox"
              checked={options.caseSensitive}
              onChange={(e) => setOptions({ caseSensitive: e.target.checked })}
            />
            {t("search.caseSensitive")}
          </label>
          <label>
            <input
              type="checkbox"
              checked={options.wholeWord}
              onChange={(e) => setOptions({ wholeWord: e.target.checked })}
            />
            {t("search.wholeWord")}
          </label>
        </div>
        <div className="search-status" aria-live="polite">
          <span>{status}</span>
          {hits.length > 0 && (
            <span className="search-nav">
              <button
                type="button"
                onClick={() => step(-1)}
                title={t("search.prev")}
                aria-label={t("search.prev")}
              >
                ↑
              </button>
              <span>
                {current + 1}/{hits.length}
              </span>
              <button
                type="button"
                onClick={() => step(1)}
                title={t("search.next")}
                aria-label={t("search.next")}
              >
                ↓
              </button>
            </span>
          )}
        </div>
        {firstHitMs !== null && (
          <div className="search-timing">
            {t("search.firstResult", { ms: firstHitMs })}
          </div>
        )}
      </form>
      <ol className="search-results">
        {groups.map((g) => (
          <li key={g.page}>
            <div className="search-page">
              {t("common.page", { page: g.page + 1 })}{" "}
              <span>{t("search.count", { count: g.items.length })}</span>
            </div>
            <ul>
              {g.items.map(({ hit, index }) => (
                <li key={index}>
                  <button
                    className={index === current ? "current" : ""}
                    onClick={() => select(index)}
                  >
                    {hit.before}
                    <mark>{hit.text}</mark>
                    {hit.after}
                  </button>
                </li>
              ))}
            </ul>
          </li>
        ))}
      </ol>
    </div>
  );
}
