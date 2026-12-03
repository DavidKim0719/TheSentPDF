//! `pdfpage://localhost/{doc}/{page}?w={px}` → PNG.
//!
//! 페이지 비트맵을 JSON/base64 IPC 대신 바이너리 응답으로 넘겨 직렬화 비용을 없앤다.

use tauri::http::{Request, Response, StatusCode, header};
use tsp_core::{AppError, DocId};
use tsp_render::{Priority, RenderService};

#[derive(Debug, PartialEq, Eq)]
pub struct PageRequest {
    pub doc: DocId,
    pub page: u32,
    pub width: u32,
    /// `p=bg`: 썸네일처럼 급하지 않은 렌더.
    pub background: bool,
}

/// 경로와 쿼리에서 요청을 읽는다. 형식이 틀리면 None.
pub fn parse(path: &str, query: Option<&str>) -> Option<PageRequest> {
    let mut parts = path.trim_matches('/').split('/');
    let doc = parts.next()?.parse().ok()?;
    let page = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let query = query?;
    let width = query
        .split('&')
        .find_map(|kv| kv.strip_prefix("w="))?
        .parse()
        .ok()?;
    let background = query.split('&').any(|kv| kv == "p=bg");
    Some(PageRequest {
        doc: DocId(doc),
        page,
        width,
        background,
    })
}

pub fn handle(render: &RenderService, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let uri = request.uri();
    let Some(req) = parse(uri.path(), uri.query()) else {
        return text(StatusCode::BAD_REQUEST, "bad page request");
    };
    let prio = if req.background {
        Priority::Background
    } else {
        Priority::Visible
    };
    match render.render_png_with(prio, req.doc, req.page, req.width) {
        Ok(page) => {
            tracing::debug!(doc = %req.doc, page = req.page, w = page.width, h = page.height, bytes = page.png.len(), "served");
            png_response(&page.png)
        }
        Err(e @ (AppError::NoSuchDocument | AppError::PageOutOfRange(_))) => {
            text(StatusCode::NOT_FOUND, &e.to_string())
        }
        Err(e) => {
            tracing::warn!(error = %e, ?req, "render failed");
            text(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string())
        }
    }
}

fn png_response(png: &[u8]) -> Response<Vec<u8>> {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "image/png")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(png.to_vec())
        .expect("valid response")
}

fn text(status: StatusCode, msg: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(msg.as_bytes().to_vec())
        .expect("valid response")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_requests() {
        assert_eq!(
            parse("/3/12", Some("w=1280")),
            Some(PageRequest {
                doc: DocId(3),
                page: 12,
                width: 1280,
                background: false,
            })
        );
        assert_eq!(
            parse("3/0/", Some("p=bg&w=512")),
            Some(PageRequest {
                doc: DocId(3),
                page: 0,
                width: 512,
                background: true,
            })
        );
    }

    #[test]
    fn rejects_malformed_requests() {
        assert_eq!(parse("/3", Some("w=10")), None);
        assert_eq!(parse("/3/1/x", Some("w=10")), None);
        assert_eq!(parse("/a/1", Some("w=10")), None);
        assert_eq!(parse("/3/1", None), None);
        assert_eq!(parse("/3/-1", Some("w=10")), None);
        assert_eq!(parse("/../etc/passwd", Some("w=10")), None);
    }
}
