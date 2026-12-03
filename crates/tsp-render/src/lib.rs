//! PDFium 서비스.
//!
//! PDFium은 스레드 안전하지 않으므로, 전용 스레드 하나(액터)가 모든 PDFium 호출을 맡는다.
//! 다른 스레드는 [`RenderService`] 핸들로 작업(클로저)을 넣고 응답을 기다린다.
//!
//! 작업 우선순위:
//! 1. [`Priority::Control`] — 열기·닫기·목차 등. 들어온 순서대로(FIFO), 항상 먼저.
//! 2. [`Priority::Visible`] — 화면에 보이는 페이지 렌더·텍스트. **최신 것부터**(LIFO):
//!    빠르게 스크롤할 때 지금 보이는 페이지가 먼저 그려진다.
//! 3. [`Priority::Background`] — 썸네일, 검색 색인. 위 두 큐가 비었을 때만(FIFO).
//!
//! 액터는 RGBA 비트맵만 만들고 PNG 인코딩은 호출한 스레드에서 한다. 결과는 LRU 캐시에 둔다.

mod cache;
mod objects;
mod text;

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use image::ImageEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use pdfium_render::prelude::*;
use tsp_core::{AppError, DocId, DocInfo, OutlineItem, PageSize, Result};
use tsp_text::PageText;

pub use cache::ByteLru;
pub use objects::{FontStyle, ImageObject, PageObjects, TextObject};

/// 한 번에 렌더할 수 있는 최대 폭(px). 이보다 큰 확대는 타일 렌더로 처리한다(남은 작업).
pub const MAX_RENDER_WIDTH: u32 = 8192;
/// 렌더 캐시 기본 상한(바이트).
pub const DEFAULT_CACHE_BYTES: usize = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    Control,
    Visible,
    Background,
}

/// 렌더된 페이지 한 장(PNG).
#[derive(Debug, Clone)]
pub struct RenderedPage {
    pub png: Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
}

struct RawBitmap {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
}

/// 액터 스레드 안에서만 존재하는 상태. 작업 클로저가 이것을 받는다.
pub(crate) struct Docs<'a> {
    pdfium: &'a Pdfium,
    map: HashMap<DocId, PdfDocument<'a>>,
    next_id: u64,
}

impl<'a> Docs<'a> {
    fn get(&self, id: DocId) -> Result<&PdfDocument<'a>> {
        self.map.get(&id).ok_or(AppError::NoSuchDocument)
    }

    fn page(&self, id: DocId, page: u32) -> Result<PdfPage<'a>> {
        let pages = self.get(id)?.pages();
        if page >= pages.len() as u32 {
            return Err(AppError::PageOutOfRange(page));
        }
        pages
            .get(page as PdfPageIndex)
            .map_err(|e| AppError::Pdf(format!("페이지 {}: {e:?}", page + 1)))
    }
}

type Task = Box<dyn for<'a> FnOnce(&mut Docs<'a>) + Send>;

enum Job {
    Task(Task),
    Shutdown,
}

#[derive(Default)]
struct Queue {
    control: VecDeque<Job>,
    visible: Vec<Job>,
    background: VecDeque<Job>,
}

struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
}

impl Shared {
    fn push(&self, prio: Priority, job: Job) {
        let mut q = self.queue.lock().expect("queue poisoned");
        match prio {
            Priority::Control => q.control.push_back(job),
            Priority::Visible => q.visible.push(job),
            Priority::Background => q.background.push_back(job),
        }
        self.ready.notify_one();
    }

    fn pop(&self) -> Job {
        let mut q = self.queue.lock().expect("queue poisoned");
        loop {
            if let Some(job) = q.control.pop_front() {
                return job;
            }
            if let Some(job) = q.visible.pop() {
                return job;
            }
            if let Some(job) = q.background.pop_front() {
                return job;
            }
            q = self.ready.wait(q).expect("queue poisoned");
        }
    }
}

/// 캐시 키: (문서, 페이지, 렌더 폭 px).
type CacheKey = (DocId, u32, u32);
type PageCache = Arc<Mutex<ByteLru<CacheKey, RenderedPage>>>;
type TextCache = Arc<Mutex<HashMap<(DocId, u32), Arc<PageText>>>>;

/// 서비스 핸들. 복제해서 여러 스레드에서 쓸 수 있다.
#[derive(Clone)]
pub struct RenderService {
    shared: Arc<Shared>,
    cache: PageCache,
    texts: TextCache,
}

impl RenderService {
    /// `lib_dir`의 libpdfium을 불러 액터 스레드를 시작한다.
    pub fn start(lib_dir: &Path, cache_bytes: usize) -> Result<Self> {
        let lib_path = Pdfium::pdfium_platform_library_name_at_path(lib_dir);
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            ready: Condvar::new(),
        });

        let (init_tx, init_rx) = mpsc::sync_channel::<Result<()>>(1);
        let actor_shared = Arc::clone(&shared);
        thread::Builder::new()
            .name("pdfium-actor".into())
            .spawn(move || {
                let pdfium = match Pdfium::bind_to_library(&lib_path) {
                    Ok(b) => Pdfium::new(b),
                    Err(e) => {
                        let _ = init_tx.send(Err(AppError::Engine(format!(
                            "{}: {e}",
                            lib_path.display()
                        ))));
                        return;
                    }
                };
                let _ = init_tx.send(Ok(()));
                let mut docs = Docs {
                    pdfium: &pdfium,
                    map: HashMap::new(),
                    next_id: 1,
                };
                while let Job::Task(task) = actor_shared.pop() {
                    task(&mut docs);
                }
            })
            .map_err(|e| AppError::Engine(e.to_string()))?;

        init_rx
            .recv()
            .map_err(|_| AppError::Engine("PDFium 스레드가 시작되지 않음".into()))??;

        Ok(Self {
            shared,
            cache: Arc::new(Mutex::new(ByteLru::new(cache_bytes))),
            texts: Arc::default(),
        })
    }

    /// 액터에서 `f`를 실행하고 결과를 기다린다.
    fn call<T, F>(&self, prio: Priority, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'a> FnOnce(&mut Docs<'a>) -> Result<T> + Send + 'static,
    {
        let (tx, rx): (SyncSender<Result<T>>, _) = mpsc::sync_channel(1);
        self.shared.push(
            prio,
            Job::Task(Box::new(move |docs| {
                let _ = tx.send(f(docs));
            })),
        );
        rx.recv()
            .map_err(|_| AppError::Engine("PDFium 스레드가 종료됨".into()))?
    }

    pub fn open(&self, path: &Path, password: Option<&str>) -> Result<DocInfo> {
        let path = path.to_path_buf();
        let password = password.map(str::to_owned);
        self.call(Priority::Control, move |docs| {
            if !path.is_file() {
                return Err(AppError::Io(format!("{}: 파일이 없음", path.display())));
            }
            let doc = docs
                .pdfium
                .load_pdf_from_file(&path, password.as_deref())
                .map_err(|e| map_open_error(e, password.is_some()))?;
            let id = DocId(docs.next_id);
            let info = doc_info(id, &path, &doc)?;
            docs.next_id += 1;
            tracing::info!(doc = %id, pages = info.page_count, path = %path.display(), "opened");
            docs.map.insert(id, doc);
            Ok(info)
        })
    }

    pub fn close(&self, doc: DocId) {
        self.cache
            .lock()
            .expect("cache poisoned")
            .retain(|(d, _, _)| *d != doc);
        self.texts
            .lock()
            .expect("cache poisoned")
            .retain(|(d, _), _| *d != doc);
        self.shared.push(
            Priority::Control,
            Job::Task(Box::new(move |docs| {
                docs.map.remove(&doc);
                tracing::info!(doc = %doc, "closed");
            })),
        );
    }

    /// 보이는 페이지를 `width_px` 폭의 PNG로 렌더한다. 캐시에 있으면 바로 돌려준다.
    pub fn render_png(&self, doc: DocId, page: u32, width_px: u32) -> Result<RenderedPage> {
        self.render_png_with(Priority::Visible, doc, page, width_px)
    }

    pub fn render_png_with(
        &self,
        prio: Priority,
        doc: DocId,
        page: u32,
        width_px: u32,
    ) -> Result<RenderedPage> {
        let width_px = width_px.clamp(1, MAX_RENDER_WIDTH);
        let key = (doc, page, width_px);
        if let Some(hit) = self.cache.lock().expect("cache poisoned").get(&key) {
            return Ok(hit);
        }

        let raw = self.call(prio, move |docs| {
            render_page(&docs.page(doc, page)?, page, width_px)
        })?;

        let rendered = RenderedPage {
            png: Arc::new(encode_png(&raw)?),
            width: raw.width,
            height: raw.height,
        };
        let size = rendered.png.len();
        self.cache
            .lock()
            .expect("cache poisoned")
            .put(key, rendered.clone(), size);
        Ok(rendered)
    }

    /// 페이지 텍스트와 글자 사각형. 한 번 뽑으면 문서를 닫을 때까지 보관한다.
    pub fn page_text(&self, prio: Priority, doc: DocId, page: u32) -> Result<Arc<PageText>> {
        if let Some(hit) = self.texts.lock().expect("cache poisoned").get(&(doc, page)) {
            return Ok(Arc::clone(hit));
        }
        let text = Arc::new(self.call(prio, move |docs| text::extract(&docs.page(doc, page)?))?);
        self.texts
            .lock()
            .expect("cache poisoned")
            .insert((doc, page), Arc::clone(&text));
        Ok(text)
    }

    /// 문서를 메모리의 새 바이트로 바꿔 연다(편집 후). 문서 ID는 그대로다.
    /// `pages`의 렌더 캐시를 비운다. `None`이면 페이지 구성이 바뀐 것으로 보고 렌더·텍스트 캐시를 모두 비운다.
    /// 새 문서 정보(페이지 수·크기)를 돌려준다. `path`는 문서 정보에 넣을 경로다.
    pub fn reload_from_bytes(
        &self,
        doc: DocId,
        path: &Path,
        bytes: Vec<u8>,
        password: Option<&str>,
        pages: Option<&[u32]>,
    ) -> Result<DocInfo> {
        let password = password.map(str::to_owned);
        let path = path.to_path_buf();
        let info = self.call(Priority::Control, move |docs| {
            if !docs.map.contains_key(&doc) {
                return Err(AppError::NoSuchDocument);
            }
            let new_doc = docs
                .pdfium
                .load_pdf_from_byte_vec(bytes, password.as_deref())
                .map_err(|e| map_open_error(e, password.is_some()))?;
            let info = doc_info(doc, &path, &new_doc)?;
            docs.map.insert(doc, new_doc);
            Ok(info)
        })?;
        let mut cache = self.cache.lock().expect("cache poisoned");
        match pages {
            Some(pages) => {
                cache.retain(|(d, p, _)| *d != doc || !pages.contains(p));
                // 내용 편집으로 글이 바뀌었을 수 있다(검색·선택은 다음에 다시 뽑는다).
                self.texts
                    .lock()
                    .expect("cache poisoned")
                    .retain(|(d, p), _| *d != doc || !pages.contains(p));
            }
            None => {
                cache.retain(|(d, _, _)| *d != doc);
                self.texts
                    .lock()
                    .expect("cache poisoned")
                    .retain(|(d, _), _| *d != doc);
            }
        }
        Ok(info)
    }

    /// 페이지 맨 위 수준의 텍스트·이미지 객체(내용 편집용).
    pub fn page_objects(&self, doc: DocId, page: u32) -> Result<PageObjects> {
        self.call(Priority::Control, move |docs| {
            objects::extract(&docs.page(doc, page)?)
        })
    }

    /// 페이지를 `width_px` 폭으로 그린 픽셀(내보내기용, 캐시에 넣지 않는다).
    pub fn render_rgba(&self, doc: DocId, page: u32, width_px: u32) -> Result<image::RgbaImage> {
        let width_px = width_px.clamp(1, MAX_RENDER_WIDTH);
        let raw = self.call(Priority::Control, move |docs| {
            render_page(&docs.page(doc, page)?, page, width_px)
        })?;
        image::RgbaImage::from_raw(raw.width, raw.height, raw.rgba)
            .ok_or_else(|| AppError::Engine("렌더 크기가 맞지 않음".into()))
    }

    /// 맨 위 수준 `index`번째 이미지의 픽셀(가리기용). 색 공간은 RGBA로 바꾼다.
    pub fn image_pixels(&self, doc: DocId, page: u32, index: u32) -> Result<image::RgbaImage> {
        self.call(Priority::Control, move |docs| {
            objects::image_pixels(&docs.page(doc, page)?, index)
        })
    }

    /// 페이지 좌표 → 화면 비율 좌표 아핀 변환 `[ox, oy, a, b, c, d]`.
    pub fn page_transform(&self, doc: DocId, page: u32) -> Result<[f32; 6]> {
        self.call(Priority::Control, move |docs| {
            text::page_affine(&docs.page(doc, page)?)
        })
    }

    pub fn outline(&self, doc: DocId) -> Result<Vec<OutlineItem>> {
        self.call(Priority::Control, move |docs| {
            Ok(text::outline(docs.get(doc)?))
        })
    }

    /// 액터 스레드를 멈춘다. 앱은 종료 시 그냥 끝나므로 주로 테스트에서 쓴다.
    pub fn shutdown(&self) {
        self.shared.push(Priority::Control, Job::Shutdown);
    }
}

fn map_open_error(e: PdfiumError, had_password: bool) -> AppError {
    match e {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
            if had_password {
                AppError::WrongPassword
            } else {
                AppError::PasswordRequired
            }
        }
        PdfiumError::IoError(io) => AppError::Io(io.to_string()),
        other => AppError::Pdf(format!("{other:?}")),
    }
}

fn doc_info(id: DocId, path: &Path, doc: &PdfDocument<'_>) -> Result<DocInfo> {
    let pages = doc.pages();
    let count = pages.len() as u32;
    let mut sizes = Vec::with_capacity(count as usize);
    for i in 0..pages.len() {
        // 페이지를 불러오지 않고 크기만 읽는다(수천 페이지도 빠르다).
        let rect = pages
            .page_size(i)
            .map_err(|e| AppError::Pdf(format!("페이지 {} 크기: {e:?}", i + 1)))?;
        sizes.push(PageSize {
            width: rect.width().value,
            height: rect.height().value,
        });
    }
    let title = doc
        .metadata()
        .get(PdfDocumentMetadataTagType::Title)
        .map(|t| t.value().trim().to_owned())
        .filter(|t| !t.is_empty());

    Ok(DocInfo {
        id,
        path: path.display().to_string(),
        title,
        page_count: count,
        pages: sizes,
    })
}

fn render_page(p: &PdfPage<'_>, page: u32, width_px: u32) -> Result<RawBitmap> {
    let config = PdfRenderConfig::new()
        .set_target_width(width_px as Pixels)
        .render_form_data(true)
        .render_annotations(true);
    let bitmap = p
        .render_with_config(&config)
        .map_err(|e| AppError::Pdf(format!("렌더 {}: {e:?}", page + 1)))?;
    Ok(RawBitmap {
        width: bitmap.width() as u32,
        height: bitmap.height() as u32,
        rgba: bitmap.as_rgba_bytes(),
    })
}

fn encode_png(raw: &RawBitmap) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(raw.rgba.len() / 4);
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive)
        .write_image(
            &raw.rgba,
            raw.width,
            raw.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| AppError::Engine(format!("PNG 인코딩: {e}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn service_is_send_sync() {
        fn check<T: Send + Sync>() {}
        check::<super::RenderService>();
    }
}
