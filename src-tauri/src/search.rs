//! 문서 검색과 배경 색인.
//!
//! - 문서를 열면 배경 우선순위로 모든 페이지 텍스트를 미리 뽑는다(색인). 보이는 페이지 렌더를 막지 않는다.
//! - 검색은 페이지 순서대로 훑으며, 결과가 있는 페이지마다 바로 이벤트로 흘려보낸다.
//! - 새 검색을 시작하면 이전 검색은 다음 페이지에서 멈춘다(세대 번호 비교).

use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use tsp_core::DocId;
use tsp_render::{Priority, RenderService};
use tsp_text::{Rect, SearchOptions, context, find_all};

/// 결과 목록 앞뒤 문맥 길이(글자).
const CONTEXT_CHARS: usize = 24;
/// 결과가 너무 많으면 여기서 멈춘다(목록·하이라이트가 감당할 수 있는 수).
pub const MAX_HITS: usize = 5_000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub start: usize,
    pub end: usize,
    pub rects: Vec<Rect>,
    pub before: String,
    pub text: String,
    pub after: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageHits {
    pub search_id: u64,
    pub page: u32,
    pub hits: Vec<Hit>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchDone {
    pub search_id: u64,
    pub total: usize,
    pub truncated: bool,
    pub cancelled: bool,
}

/// 진행 중인 검색 세대. 새 검색이 시작되면 값이 바뀐다.
#[derive(Default)]
pub struct SearchGen(AtomicU64);

impl SearchGen {
    pub fn next(&self) -> u64 {
        self.0.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn cancel(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    pub fn is_current(&self, id: u64) -> bool {
        self.0.load(Ordering::SeqCst) == id
    }
}

#[derive(Debug, Clone)]
pub struct SearchRequest {
    pub search_id: u64,
    pub doc: DocId,
    pub page_count: u32,
    pub query: String,
    pub opts: SearchOptions,
}

/// 검색을 끝까지(또는 취소될 때까지) 돌린다. 호출한 스레드를 막는다.
pub fn run(
    render: &RenderService,
    gen_: &SearchGen,
    req: &SearchRequest,
    mut emit: impl FnMut(PageHits),
) -> SearchDone {
    let SearchRequest {
        search_id,
        doc,
        page_count,
        ref query,
        opts,
    } = *req;
    let mut total = 0;
    for page in 0..page_count {
        if !gen_.is_current(search_id) {
            return SearchDone {
                search_id,
                total,
                truncated: false,
                cancelled: true,
            };
        }
        // 사용자가 기다리는 작업이므로 배경 색인보다 앞서 처리한다.
        let text = match render.page_text(Priority::Visible, doc, page) {
            Ok(t) => t,
            Err(tsp_core::AppError::NoSuchDocument) => {
                return SearchDone {
                    search_id,
                    total,
                    truncated: false,
                    cancelled: true,
                };
            }
            Err(e) => {
                tracing::warn!(doc = %doc, page, error = %e, "search page failed");
                continue;
            }
        };
        let matches = find_all(&text, query, opts);
        if matches.is_empty() {
            continue;
        }
        let room = MAX_HITS - total;
        let hits: Vec<Hit> = matches
            .into_iter()
            .take(room)
            .map(|m| {
                let (before, text_, after) = context(&text, m, CONTEXT_CHARS);
                Hit {
                    start: m.start,
                    end: m.end,
                    rects: text.range_rects(m.start, m.end),
                    before,
                    text: text_,
                    after,
                }
            })
            .collect();
        total += hits.len();
        emit(PageHits {
            search_id,
            page,
            hits,
        });
        if total >= MAX_HITS {
            return SearchDone {
                search_id,
                total,
                truncated: true,
                cancelled: false,
            };
        }
    }
    SearchDone {
        search_id,
        total,
        truncated: false,
        cancelled: false,
    }
}

/// 문서를 연 직후 배경에서 모든 페이지 텍스트를 뽑는다. 문서가 닫히면 멈춘다.
pub fn spawn_indexer(render: RenderService, doc: DocId, page_count: u32) {
    std::thread::Builder::new()
        .name(format!("indexer-{doc}"))
        .spawn(move || {
            let t = std::time::Instant::now();
            for page in 0..page_count {
                match render.page_text(Priority::Background, doc, page) {
                    Ok(_) => {}
                    Err(tsp_core::AppError::NoSuchDocument) => return,
                    Err(e) => tracing::warn!(doc = %doc, page, error = %e, "index page failed"),
                }
            }
            tracing::info!(doc = %doc, pages = page_count, elapsed = ?t.elapsed(), "indexed");
        })
        .expect("spawn indexer");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// PDFium 바인딩은 프로세스에 한 번만 초기화되므로 편집 테스트와 같은 서비스를 쓴다.
    fn render() -> &'static RenderService {
        crate::edit::tests_support::render()
    }

    fn corpus(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../tests/corpus")
            .join(name)
    }

    fn request(doc: DocId, pages: u32, q: &str, id: u64) -> SearchRequest {
        SearchRequest {
            search_id: id,
            doc,
            page_count: pages,
            query: q.into(),
            opts: SearchOptions::default(),
        }
    }

    #[test]
    fn streams_hits_in_page_order_with_context() {
        let r = render();
        let info = r.open(&corpus("pages-10.pdf"), None).unwrap();
        let gen_ = SearchGen::default();
        let id = gen_.next();
        let mut pages = Vec::new();
        let done = run(
            r,
            &gen_,
            &request(info.id, info.page_count, "페이지", id),
            |p| pages.push(p),
        );
        assert!(!done.cancelled && !done.truncated);
        assert_eq!(done.total, 10);
        assert_eq!(
            pages.iter().map(|p| p.page).collect::<Vec<_>>(),
            (0..10).collect::<Vec<_>>()
        );
        let hit = &pages[2].hits[0];
        assert_eq!(hit.text, "페이지");
        assert!(hit.before.ends_with('3'), "{hit:?}");
        assert_eq!(hit.rects.len(), 1);
        r.close(info.id);
    }

    #[test]
    fn newer_search_cancels_older_one() {
        let r = render();
        let info = r.open(&corpus("long-500.pdf"), None).unwrap();
        let gen_ = SearchGen::default();
        let old = gen_.next();
        let mut seen = 0;
        let done = run(
            r,
            &gen_,
            &request(info.id, info.page_count, "lazy dog", old),
            |_| {
                seen += 1;
                if seen == 3 {
                    gen_.next(); // 사용자가 검색어를 바꿈
                }
            },
        );
        assert!(done.cancelled);
        assert_eq!(seen, 3);
        r.close(info.id);
    }

    #[test]
    fn stops_at_hit_limit() {
        let r = render();
        let info = r.open(&corpus("long-500.pdf"), None).unwrap();
        let gen_ = SearchGen::default();
        let id = gen_.next();
        let done = run(
            r,
            &gen_,
            &request(info.id, info.page_count, "the", id),
            |_| {},
        );
        assert!(done.truncated);
        assert_eq!(done.total, MAX_HITS);
        r.close(info.id);
    }
}
