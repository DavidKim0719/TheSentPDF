//! PDF 파일 ↔ 주석 모델. lopdf로 읽고, 원본 바이트 뒤에 **증분 업데이트**로 쓴다.
//!
//! - 원본 바이트는 그대로 두고 바뀐 객체만 덧붙인다(ISO 32000-1 7.5.6). 저장이 빠르고,
//!   전자서명 같은 원본 구조가 깨지지 않는다.
//! - 지원하는 주석(8종)만 모델로 읽는다. 링크·양식 필드 등 나머지 주석은 그대로 보존한다.
//! - 바꾼 기존 주석은 같은 객체 번호로 다시 써서, 다른 객체의 참조(`/Popup`, `/IRT`)가 유지된다.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use lopdf::{
    Dictionary, Document, IncrementalDocument, LoadOptions, Object, ObjectId, Stream, StringFormat,
};

use tsp_edit::content;
use tsp_edit::fonts::FontBook;
use tsp_edit::rewrite::{self, LaidLine};

use crate::appearance::{self, Appearance};
use crate::decor::{self, Decor};
use crate::forms::{self, Field, FormValues};
use crate::model::{AnnotKind, Annotation, Point, Quad, Rect, Rgb};
use crate::ocr;
use crate::pages::{
    Copier, PageSlot, PageSource, append_outline, cut_dangling_page_refs, flattened_page,
    is_identity, rotation_of,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("PDF 구조: {0}")]
    Pdf(#[from] lopdf::Error),
    #[error("페이지 범위를 벗어남: {0}")]
    PageOutOfRange(u32),
    #[error("페이지 내용 편집: {0}")]
    Edit(String),
}

impl Error {
    /// 암호가 없거나 틀려서 열지 못했는지.
    pub fn is_password(&self) -> bool {
        matches!(
            self,
            Error::Pdf(lopdf::Error::InvalidPassword | lopdf::Error::Decryption(_))
        )
    }
}

pub type Result<T> = std::result::Result<T, Error>;

const PRODUCER: &str = "TheSentPDF";
const KOREAN_FONT: &str = "HYGoThic-Medium";

/// 저장할 때 문서 정보(`/Info`)에 남길 값.
#[derive(Debug, Clone, Default)]
pub struct SaveInfo {
    /// `D:YYYYMMDDHHmmSSZ`. 없으면 현재 시각.
    pub mod_date: Option<String>,
}

/// [`AnnotFile::import`]로 불러온 다른 PDF.
struct Imported {
    doc: Document,
    pages: Vec<ObjectId>,
    /// 병합할 때 목차 맨 위에 붙일 항목 제목. None이면 목차를 가져오지 않는다.
    outline_title: Option<String>,
}

/// 열린 PDF의 편집 관련 상태.
pub struct AnnotFile {
    bytes: Vec<u8>,
    doc: Document,
    password: Option<String>,
    pages: Vec<ObjectId>,
    /// 파일에 있던(지원하는) 주석, 페이지·파일 순서대로.
    original: Vec<Annotation>,
    /// 기존 주석 ID → 객체 번호.
    origin: HashMap<String, ObjectId>,
    imports: Vec<Imported>,
    /// 양식 필드(파일에 있던 값).
    fields: Vec<Field>,
}

impl AnnotFile {
    pub fn load(bytes: Vec<u8>, password: Option<&str>) -> Result<Self> {
        let doc = load_doc(&bytes, password)?;
        let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let mut original = Vec::new();
        let mut origin = HashMap::new();
        let mut used = HashSet::new();
        for (page_idx, &page_id) in pages.iter().enumerate() {
            for annot_id in annot_refs(&doc, page_id) {
                let Ok(dict) = doc.get_dictionary(annot_id) else {
                    continue;
                };
                if let Some(mut a) = read_annotation(dict, page_idx as u32) {
                    let fallback = format!("obj{}-{}", annot_id.0, annot_id.1);
                    if a.id.is_empty() || !used.insert(a.id.clone()) {
                        a.id = fallback.clone();
                        used.insert(fallback);
                    }
                    origin.insert(a.id.clone(), annot_id);
                    original.push(a);
                }
            }
        }
        let fields = forms::read_fields(&doc, &pages);
        Ok(AnnotFile {
            fields,
            bytes,
            doc,
            password: password.map(str::to_owned),
            pages,
            original,
            origin,
            imports: Vec::new(),
        })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn page_count(&self) -> u32 {
        self.pages.len() as u32
    }

    /// 파일 그대로의 페이지 배치.
    pub fn identity_pages(&self) -> Vec<PageSlot> {
        (0..self.page_count()).map(PageSlot::original).collect()
    }

    /// 파일에 있던 주석(PDF 공간).
    pub fn annotations(&self) -> &[Annotation] {
        &self.original
    }

    /// 암호(여는 암호나 권한 암호)가 걸린 파일인가.
    pub fn is_encrypted(&self) -> bool {
        // 암호로 열면 lopdf는 풀린 상태(`encryption_state`)만 남긴다.
        self.doc.trailer.has(b"Encrypt") || self.doc.encryption_state.is_some()
    }

    /// 파일에 이미 있는 (워터마크, 머리글/바닥글).
    pub fn existing_decor(&self) -> (bool, bool) {
        existing_decor_in(&self.doc, &self.pages)
    }

    /// 이 앱으로 넣어 파일에 남은 워터마크·머리글/바닥글 설정(앞쪽 300쪽에서 찾는다).
    pub fn decor_settings(&self) -> (Option<decor::Watermark>, Option<decor::HeaderFooter>) {
        let (mut w, mut h) = (None, None);
        for &p in self.pages.iter().take(300) {
            let (a, b) = decor::settings(&self.doc, p);
            w = w.or(a);
            h = h.or(b);
            if w.is_some() && h.is_some() {
                break;
            }
        }
        (w, h)
    }

    /// 양식 필드(PDF 공간, 파일에 있던 값).
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// 파일에 있던 양식 값.
    pub fn form_values(&self) -> FormValues {
        self.fields
            .iter()
            .map(|f| (f.id.clone(), f.value.clone()))
            .collect()
    }

    /// 다른 PDF를 페이지 가져오기용으로 불러 둔다. (파일 번호, 페이지 수)를 돌려준다.
    /// `outline_title`을 주면 저장할 때 그 파일의 목차를 이 제목 아래에 붙인다(병합).
    ///
    /// 가져온 페이지에 있던 주석은 페이지와 함께 그대로 복사되며, 저장 후 다시 열면 편집할 수 있다.
    pub fn import(
        &mut self,
        bytes: &[u8],
        password: Option<&str>,
        outline_title: Option<String>,
    ) -> Result<(u32, u32)> {
        let doc = load_doc(bytes, password)?;
        let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let n = pages.len() as u32;
        self.imports.push(Imported {
            doc,
            pages,
            outline_title,
        });
        Ok((self.imports.len() as u32 - 1, n))
    }

    /// 페이지 배치는 그대로 두고 주석만 반영한다. [`AnnotFile::build_with`] 참고.
    pub fn build(&self, current: &[Annotation], info: Option<&SaveInfo>) -> Result<Vec<u8>> {
        self.build_with(&self.identity_pages(), current, info)
    }

    /// 양식 값은 그대로 두고 페이지 배치·주석을 반영한다. [`AnnotFile::build_full`] 참고.
    pub fn build_with(
        &self,
        pages: &[PageSlot],
        current: &[Annotation],
        info: Option<&SaveInfo>,
    ) -> Result<Vec<u8>> {
        self.build_full(pages, current, &FormValues::new(), &Decor::default(), info)
    }

    /// `pages` 배치, `current` 주석, `form` 양식 값, `decor` 워터마크·머리글/바닥글이 되도록
    /// 원본 뒤에 증분 업데이트를 붙인 바이트. `form`에 없는 필드는 그대로 둔다.
    /// 바뀐 것이 없고 `info`도 없으면 원본 그대로.
    pub fn build_full(
        &self,
        pages: &[PageSlot],
        current: &[Annotation],
        form: &FormValues,
        decor: &Decor,
        info: Option<&SaveInfo>,
    ) -> Result<Vec<u8>> {
        if pages.is_empty() {
            return Err(Error::PageOutOfRange(0));
        }
        for a in current {
            if a.page as usize >= pages.len() {
                return Err(Error::PageOutOfRange(a.page));
            }
        }
        for s in pages {
            match s.source {
                PageSource::Original { index } if index >= self.page_count() => {
                    return Err(Error::PageOutOfRange(index));
                }
                PageSource::Imported { file, index } => {
                    let ok = self
                        .imports
                        .get(file as usize)
                        .is_some_and(|f| (index as usize) < f.pages.len());
                    if !ok {
                        return Err(Error::PageOutOfRange(index));
                    }
                }
                _ => {}
            }
        }
        let identity = is_identity(pages, self.page_count());

        // 원래 페이지 번호 → 새 자리
        let mut new_index: HashMap<u32, u32> = HashMap::new();
        for (i, s) in pages.iter().enumerate() {
            if let PageSource::Original { index } = s.source {
                new_index.entry(index).or_insert(i as u32);
            }
        }
        let placed = |o: &Annotation| new_index.get(&o.page).copied();

        let orig_by_id: HashMap<&str, &Annotation> =
            self.original.iter().map(|a| (a.id.as_str(), a)).collect();
        let cur_by_id: HashMap<&str, &Annotation> =
            current.iter().map(|a| (a.id.as_str(), a)).collect();

        // 같은 페이지(옮겨진 자리 포함)에 그대로 있는지
        let same_place = |o: &Annotation, a: &Annotation| placed(o) == Some(a.page);
        let changed: Vec<&Annotation> = current
            .iter()
            .filter(|a| {
                orig_by_id.get(a.id.as_str()).is_some_and(|o| {
                    same_place(o, a) && {
                        let mut o = (*o).clone();
                        o.page = a.page;
                        o != **a
                    }
                })
            })
            .collect();
        let added: Vec<&Annotation> = current
            .iter()
            .filter(|a| match orig_by_id.get(a.id.as_str()) {
                None => true,
                Some(o) => !same_place(o, a), // 다른 페이지로 옮김 = 지우고 새로
            })
            .collect();
        // 지운 주석: 페이지가 남아 있는데 주석이 없어졌거나 다른 페이지로 간 것
        let removed: HashSet<&str> = self
            .original
            .iter()
            .filter(|o| {
                placed(o).is_some()
                    && cur_by_id
                        .get(o.id.as_str())
                        .is_none_or(|c| !same_place(o, c))
            })
            .map(|o| o.id.as_str())
            .collect();

        let content_edited = pages.iter().any(PageSlot::has_content_edits);
        let form_changed = self.fields.iter().any(|f| {
            form.get(&f.id)
                .is_some_and(|v| *v != f.value && forms::value_fits(f, v))
        });
        let decor_active = !decor.is_empty();
        let has_ocr = |s: &PageSlot| s.ocr.as_ref().is_some_and(|o| !o.is_empty());
        let ocr_added = pages.iter().any(has_ocr);
        if identity
            && !ocr_added
            && !content_edited
            && !decor_active
            && !form_changed
            && changed.is_empty()
            && added.is_empty()
            && removed.is_empty()
            && info.is_none()
        {
            return Ok(self.bytes.clone());
        }

        let mut inc = IncrementalDocument::create_from(self.bytes.clone(), self.doc.clone());
        let mut font_id = None;
        let now = pdf_date_now();

        // 0) 새 페이지 객체 번호를 먼저 정한다(주석의 /P, 페이지 사이 참조에 필요).
        let mut copiers: Vec<Copier<'_>> =
            self.imports.iter().map(|f| Copier::new(&f.doc)).collect();
        let page_ids: Vec<ObjectId> = pages
            .iter()
            .map(|s| match s.source {
                PageSource::Original { index } => self.pages[index as usize],
                PageSource::Imported { file, index } => {
                    let src = self.imports[file as usize].pages[index as usize];
                    copiers[file as usize].reserve(src, &mut inc.new_document)
                }
                PageSource::Blank { .. } => {
                    inc.new_document.max_id += 1;
                    (inc.new_document.max_id, 0)
                }
            })
            .collect();

        // 1) 글꼴: 이번 저장에 쓸 모든 글(내용 편집·워터마크·OCR·자유 텍스트 주석·양식 값)의
        //    글리프를 모아 서브셋으로 한 번에 넣는다. 주석·양식 외관이 이 글꼴을 쓰므로 먼저 한다.
        let mut book = FontBook::default();
        let laid: Vec<Option<Vec<Vec<LaidLine>>>> = pages
            .iter()
            .map(|s| {
                s.content
                    .as_ref()
                    .filter(|c| !c.is_empty())
                    .map(|c| rewrite::prepare(c, &mut book))
            })
            .collect();
        let prepared = decor_active.then(|| decor::prepare(decor, pages.len() as u32, &mut book));
        let ocr_runs: Vec<Option<Vec<Vec<tsp_edit::fonts::Run>>>> = pages
            .iter()
            .map(|s| {
                s.ocr
                    .as_ref()
                    .filter(|o| !o.is_empty())
                    .map(|o| ocr::prepare(o, &mut book))
            })
            .collect();
        for a in changed.iter().chain(&added) {
            if let Some(t) = appearance::build(a).text {
                crate::textout::prepare(&t, &mut book);
            }
        }
        if form_changed {
            forms::prepare_fonts(&self.doc, &self.fields, form, &mut book);
        }
        book.embed(&mut inc.new_document).map_err(Error::Edit)?;

        // 1.1) 바뀐 기존 주석: 같은 객체 번호로 다시 쓴다(원래 딕셔너리의 다른 키는 유지).
        for a in &changed {
            let id = self.origin[&a.id];
            let base = self.doc.get_dictionary(id)?.clone();
            let dict = write_annotation(
                &mut inc.new_document,
                a,
                Some(base),
                page_ids[a.page as usize],
                &now,
                &book,
                &mut font_id,
            );
            inc.new_document.set_object(id, dict);
        }

        // 1.2) 양식 값
        if form_changed {
            let mut kf = |d: &mut Document| *font_id.get_or_insert_with(|| korean_font(d));
            forms::write_changes(
                &self.doc,
                &mut inc.new_document,
                &self.fields,
                form,
                &book,
                &mut kf,
            );
        }
        let mut decor_image = None;
        let mut qq: Option<(ObjectId, ObjectId)> = None;

        // 2) 페이지 딕셔너리. 배치가 그대로면 주석이 추가·삭제된 페이지만, 아니면 모든 페이지를 다시 쓴다.
        let removed_ids: HashSet<ObjectId> = removed.iter().map(|id| self.origin[*id]).collect();
        let mut added_by_page: BTreeMap<u32, Vec<&Annotation>> = BTreeMap::new();
        for a in &added {
            added_by_page.entry(a.page).or_default().push(a);
        }
        let touched: Vec<u32> = if identity {
            let mut t: Vec<u32> = added_by_page.keys().copied().collect();
            for id in &removed {
                t.push(placed(orig_by_id[id]).expect("removed only from live pages"));
            }
            for (i, s) in pages.iter().enumerate() {
                if s.has_content_edits() || has_ocr(s) || (decor_active && decor.touches(i as u32))
                {
                    t.push(i as u32);
                }
            }
            t.sort_unstable();
            t.dedup();
            t
        } else {
            (0..pages.len() as u32).collect()
        };
        let root_pages = self
            .doc
            .catalog()?
            .get(b"Pages")
            .and_then(Object::as_reference)?;

        for i in touched {
            let slot = &pages[i as usize];
            let edits = slot.content.as_deref().filter(|c| !c.is_empty());
            let decorate = decor_active && decor.touches(i);
            let ocr_here = ocr_runs[i as usize].is_some();
            let page_id = page_ids[i as usize];
            let (mut page_dict, mut refs) = match slot.source {
                PageSource::Original { index } => {
                    let orig_id = self.pages[index as usize];
                    // 내용을 고치는 페이지는 물려받은 리소스를 직접 가져야 이름을 더할 수 있다.
                    let dict = if identity && edits.is_none() && !decorate && !ocr_here {
                        self.doc.get_dictionary(orig_id)?.clone()
                    } else {
                        flattened_page(&self.doc, orig_id)?
                    };
                    let refs: Vec<Object> = annot_refs(&self.doc, orig_id)
                        .into_iter()
                        .filter(|r| !removed_ids.contains(r))
                        // 지운 주석에 딸린 팝업도 뺀다.
                        .filter(|r| {
                            let parent = self
                                .doc
                                .get_dictionary(*r)
                                .ok()
                                .and_then(|d| d.get(b"Parent").ok())
                                .and_then(|p| p.as_reference().ok());
                            parent.is_none_or(|p| !removed_ids.contains(&p))
                        })
                        .map(Object::Reference)
                        .collect();
                    (dict, refs)
                }
                PageSource::Imported { file, index } => {
                    let f = &self.imports[file as usize];
                    let src_id = f.pages[index as usize];
                    let mut flat = flattened_page(&f.doc, src_id)?;
                    flat.remove(b"Parent");
                    let annots = flat.remove(b"Annots");
                    let c = &mut copiers[file as usize];
                    let dict = c.dict(&flat, &mut inc.new_document);
                    let refs = match annots.map(|a| c.value(&a, &mut inc.new_document)) {
                        Some(Object::Array(a)) => a,
                        Some(Object::Reference(r)) => {
                            c.finish(&mut inc.new_document);
                            inc.new_document
                                .objects
                                .get(&r)
                                .and_then(|o| o.as_array().ok().cloned())
                                .unwrap_or_default()
                        }
                        _ => Vec::new(),
                    };
                    (dict, refs)
                }
                PageSource::Blank { width, height } => {
                    let mut d = Dictionary::new();
                    d.set("Type", Object::Name(b"Page".to_vec()));
                    d.set("MediaBox", rect_obj(&Rect::new(0.0, 0.0, width, height)));
                    d.set("Resources", Dictionary::new());
                    (d, Vec::new())
                }
            };
            if let (Some(edits), Some(laid)) = (edits, &laid[i as usize]) {
                let (src, src_id) = match slot.source {
                    PageSource::Original { index } => (&self.doc, Some(self.pages[index as usize])),
                    PageSource::Imported { file, index } => {
                        let f = &self.imports[file as usize];
                        (&f.doc, Some(f.pages[index as usize]))
                    }
                    PageSource::Blank { .. } => (&self.doc, None),
                };
                let (ops, mut res) = match src_id {
                    Some(id) => {
                        let flat = flattened_page(src, id)?;
                        let ops = content::decode_page(src, id)
                            .map_err(|e| Error::Edit(e.to_string()))?;
                        let res = rewrite::owned_resources(flat.get(b"Resources").ok(), |r| {
                            src.get_dictionary(r).ok().cloned()
                        });
                        (ops, res)
                    }
                    None => (Vec::new(), Dictionary::new()),
                };
                let out = rewrite::rewrite(
                    src,
                    src_id.unwrap_or((0, 0)),
                    ops,
                    edits,
                    laid,
                    &book,
                    &mut inc.new_document,
                    &res,
                )
                .map_err(|e| Error::Edit(e.to_string()))?;
                if let PageSource::Imported { file, .. } = slot.source {
                    // 원본 문서의 참조를 새 문서 번호로 옮긴다.
                    let c = &mut copiers[file as usize];
                    res = c.dict(&res, &mut inc.new_document);
                }
                for (key, added) in [(&b"Font"[..], &out.fonts), (b"XObject", &out.xobjects)] {
                    if added.is_empty() {
                        continue;
                    }
                    let mut sub = match res.get(key) {
                        Ok(Object::Dictionary(d)) => d.clone(),
                        _ => Dictionary::new(),
                    };
                    for (name, id) in added {
                        sub.set(name.clone(), Object::Reference(*id));
                    }
                    res.set(key, sub);
                }
                page_dict.set("Resources", res);
                let mut stream = Stream::new(Dictionary::new(), out.content);
                let _ = stream.compress();
                let cid = inc.new_document.add_object(stream);
                page_dict.set("Contents", Object::Reference(cid));
            }
            if decorate && let Some(prepared) = &prepared {
                if let PageSource::Imported { file, .. } = slot.source {
                    // 리소스가 가리키는 복사본이 문서에 있어야 읽을 수 있다.
                    copiers[file as usize].finish(&mut inc.new_document);
                }
                let src_doc = match slot.source {
                    PageSource::Imported { file, .. } => &self.imports[file as usize].doc,
                    _ => &self.doc,
                };
                let new_doc = &inc.new_document;
                let resolve = |id: ObjectId| {
                    new_doc
                        .objects
                        .get(&id)
                        .and_then(|o| o.as_dict().ok().cloned())
                        .or_else(|| self.doc.get_dictionary(id).ok().cloned())
                };
                let mut res = rewrite::owned_resources(page_dict.get(b"Resources").ok(), resolve);

                // 기존 워터마크·머리글/바닥글 지우기
                if decor.strip_watermark || decor.strip_header_footer {
                    let current: Option<Vec<u8>> = match page_dict.get(b"Contents") {
                        Ok(Object::Reference(r)) if new_doc.objects.contains_key(r) => new_doc
                            .objects
                            .get(r)
                            .and_then(|o| o.as_stream().ok())
                            .map(|st| {
                                st.decompressed_content()
                                    .unwrap_or_else(|_| st.content.clone())
                            }),
                        _ => match slot.source {
                            PageSource::Original { index } => {
                                Some(self.doc.get_page_content(self.pages[index as usize]))
                            }
                            PageSource::Imported { file, index } => {
                                let f = &self.imports[file as usize];
                                Some(f.doc.get_page_content(f.pages[index as usize]))
                            }
                            PageSource::Blank { .. } => None,
                        },
                    };
                    let props = decor::properties_of(&res, |id| {
                        resolve(id).or_else(|| src_doc.get_dictionary(id).ok().cloned())
                    });
                    if let Some(bytes) = current
                        && let Some(stripped) =
                            decor::strip_content(&bytes, decor, props.as_ref(), src_doc)
                    {
                        let mut st = Stream::new(Dictionary::new(), stripped);
                        let _ = st.compress();
                        let cid = inc.new_document.add_object(st);
                        page_dict.set("Contents", Object::Reference(cid));
                    }
                }

                // 새로 그리기
                let media = page_box(&page_dict, |id| {
                    inc.new_document
                        .objects
                        .get(&id)
                        .cloned()
                        .or_else(|| src_doc.get_object(id).ok().cloned())
                });
                let rotate = (rotation_of(&page_dict) + if identity { 0 } else { slot.rotate })
                    .rem_euclid(360);
                let (under, over, xobjects) = decor::page_streams(
                    &mut inc.new_document,
                    decor,
                    prepared,
                    &book,
                    i,
                    media,
                    rotate,
                    &mut decor_image,
                );
                if under.is_some() || over.is_some() {
                    let mut sub = match res.get(b"XObject") {
                        Ok(Object::Dictionary(d)) => d.clone(),
                        _ => Dictionary::new(),
                    };
                    for (name, id) in xobjects {
                        sub.set(name, Object::Reference(id));
                    }
                    res.set("XObject", sub);
                    let (q, big_q) = *qq.get_or_insert_with(|| {
                        let d = &mut inc.new_document;
                        (
                            d.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec())),
                            d.add_object(Stream::new(Dictionary::new(), b"\nQ\n".to_vec())),
                        )
                    });
                    let mut list: Vec<Object> = Vec::new();
                    if let Some(u) = under {
                        list.push(Object::Reference(
                            inc.new_document
                                .add_object(Stream::new(Dictionary::new(), u.into_bytes())),
                        ));
                    }
                    list.push(Object::Reference(q));
                    match page_dict.get(b"Contents") {
                        Ok(Object::Reference(r)) => list.push(Object::Reference(*r)),
                        Ok(Object::Array(a)) => list.extend(a.iter().cloned()),
                        _ => {}
                    }
                    list.push(Object::Reference(big_q));
                    if let Some(o) = over {
                        list.push(Object::Reference(
                            inc.new_document
                                .add_object(Stream::new(Dictionary::new(), o.into_bytes())),
                        ));
                    }
                    page_dict.set("Contents", Object::Array(list));
                }
                page_dict.set("Resources", res);
            }
            // 글자 인식 층(보이지 않는 글자)
            if let (Some(words), Some(runs)) = (slot.ocr.as_deref(), &ocr_runs[i as usize]) {
                if let PageSource::Imported { file, .. } = slot.source {
                    copiers[file as usize].finish(&mut inc.new_document);
                }
                let (bytes, fonts) = ocr::content(words, runs, &book);
                let new_doc = &inc.new_document;
                let mut res = rewrite::owned_resources(page_dict.get(b"Resources").ok(), |id| {
                    new_doc
                        .objects
                        .get(&id)
                        .and_then(|o| o.as_dict().ok().cloned())
                        .or_else(|| self.doc.get_dictionary(id).ok().cloned())
                });
                let mut sub = match res.get(b"Font") {
                    Ok(Object::Dictionary(d)) => d.clone(),
                    _ => Dictionary::new(),
                };
                for (name, id) in fonts {
                    sub.set(name, Object::Reference(id));
                }
                res.set("Font", sub);
                page_dict.set("Resources", res);
                let (q, big_q) = *qq.get_or_insert_with(|| {
                    let d = &mut inc.new_document;
                    (
                        d.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec())),
                        d.add_object(Stream::new(Dictionary::new(), b"\nQ\n".to_vec())),
                    )
                });
                let mut layer = Stream::new(Dictionary::new(), bytes);
                let _ = layer.compress();
                let layer_id = inc.new_document.add_object(layer);
                let mut list = vec![Object::Reference(q)];
                match page_dict.get(b"Contents") {
                    Ok(Object::Reference(r)) => list.push(Object::Reference(*r)),
                    Ok(Object::Array(a)) => list.extend(a.iter().cloned()),
                    _ => {}
                }
                list.push(Object::Reference(big_q));
                list.push(Object::Reference(layer_id));
                page_dict.set("Contents", Object::Array(list));
            }
            for a in added_by_page.get(&i).into_iter().flatten() {
                let dict = write_annotation(
                    &mut inc.new_document,
                    a,
                    None,
                    page_id,
                    &now,
                    &book,
                    &mut font_id,
                );
                refs.push(Object::Reference(inc.new_document.add_object(dict)));
            }
            if refs.is_empty() {
                page_dict.remove(b"Annots");
            } else {
                page_dict.set("Annots", Object::Array(refs));
            }
            if !identity {
                page_dict.set("Parent", Object::Reference(root_pages));
                let rotate = (rotation_of(&page_dict) + slot.rotate).rem_euclid(360);
                if rotate == 0 {
                    page_dict.remove(b"Rotate");
                } else {
                    page_dict.set("Rotate", rotate as i64);
                }
            }
            inc.new_document.set_object(page_id, page_dict);
        }

        if !identity {
            // 3) 페이지 트리: 루트 아래에 모든 페이지를 한 줄로 단다(중간 노드는 버린다).
            let mut root = self.doc.get_dictionary(root_pages)?.clone();
            root.set(
                "Kids",
                Object::Array(page_ids.iter().map(|id| Object::Reference(*id)).collect()),
            );
            root.set("Count", pages.len() as i64);
            inc.new_document.set_object(root_pages, root);

            // 4) 병합한 파일의 목차
            for (file, f) in self.imports.iter().enumerate() {
                let c = &mut copiers[file];
                c.finish(&mut inc.new_document);
                let Some(title) = &f.outline_title else {
                    continue;
                };
                let first = f.pages.iter().find_map(|p| c.mapped(*p));
                if first.is_none() {
                    continue; // 이 파일의 페이지를 하나도 쓰지 않았다
                }
                append_outline(
                    c,
                    &mut inc.new_document,
                    &self.doc,
                    text_string(title),
                    first,
                )?;
            }
        }

        // 5) 문서 정보
        if let Some(info) = info {
            let date = info.mod_date.clone().unwrap_or_else(|| now.clone());
            let info_ref = self
                .doc
                .trailer
                .get(b"Info")
                .ok()
                .and_then(|o| o.as_reference().ok());
            let mut dict = info_ref
                .and_then(|r| self.doc.get_dictionary(r).ok().cloned())
                .unwrap_or_default();
            dict.set("ModDate", text_string(&date));
            dict.set("Producer", text_string(PRODUCER));
            match info_ref {
                Some(r) => inc.new_document.set_object(r, dict),
                None => {
                    let r = inc.new_document.add_object(dict);
                    inc.new_document.trailer.set("Info", Object::Reference(r));
                }
            }
        }

        let mut out = Vec::with_capacity(self.bytes.len() + 16 * 1024);
        if self.doc.xref_start == 0 {
            // 교차 참조를 복구해서 연 손상 파일: 덧붙일 기준점이 없으므로 전체를 다시 쓴다.
            let mut full = self.doc.clone();
            for (id, obj) in std::mem::take(&mut inc.new_document.objects) {
                full.objects.insert(id, obj);
            }
            full.max_id = full.max_id.max(inc.new_document.max_id);
            if let Ok(info) = inc.new_document.trailer.get(b"Info") {
                full.trailer.set("Info", info.clone());
            }
            full.save_to(&mut out).map_err(lopdf::Error::from)?;
        } else {
            inc.save_to(&mut out).map_err(lopdf::Error::from)?;
        }
        Ok(out)
    }

    /// 페이지 자리의 콘텐츠 연산자(텍스트·이미지) 수가 화면 쪽 객체 수와 맞는지.
    /// 맞지 않으면 객체 번호로 연산자를 찾을 수 없으므로 그 페이지는 내용 편집을 막는다.
    pub fn content_matches(&self, slot: &PageSlot, texts: usize, images: usize) -> bool {
        let (src, id) = match slot.source {
            PageSource::Original { index } => match self.pages.get(index as usize) {
                Some(id) => (&self.doc, *id),
                None => return false,
            },
            PageSource::Imported { file, index } => {
                match self
                    .imports
                    .get(file as usize)
                    .and_then(|f| Some((&f.doc, *f.pages.get(index as usize)?)))
                {
                    Some(x) => x,
                    None => return false,
                }
            }
            PageSource::Blank { .. } => return texts == 0 && images == 0,
        };
        let Ok(ops) = content::decode_page(src, id) else {
            return false;
        };
        content::counts(&content::marks(src, id, &ops)) == (texts, images)
    }

    /// 새 파일로 내보낼 바이트(추출·분할). 쓰지 않는 객체를 지우고 전체를 다시 쓴다.
    /// 암호는 풀린 채로 나간다.
    pub fn export(
        &self,
        pages: &[PageSlot],
        current: &[Annotation],
        form: &FormValues,
        decor: &Decor,
    ) -> Result<Vec<u8>> {
        let built = self.build_full(pages, current, form, decor, Some(&SaveInfo::default()))?;
        let mut doc = load_doc(&built, self.password.as_deref())?;
        doc.encryption_state = None;
        for k in [&b"Encrypt"[..], b"Prev", b"XRefStm"] {
            doc.trailer.remove(k);
        }
        cut_dangling_page_refs(&mut doc);
        doc.prune_objects();
        doc.renumber_objects();
        let mut out = Vec::new();
        doc.save_to(&mut out).map_err(lopdf::Error::from)?;
        Ok(out)
    }
}

pub(crate) fn load_doc_pub(bytes: &[u8], password: Option<&str>) -> Result<Document> {
    load_doc(bytes, password)
}

fn load_doc(bytes: &[u8], password: Option<&str>) -> Result<Document> {
    let options = match password {
        Some(pw) => LoadOptions::with_password(pw),
        None => LoadOptions::default(),
    };
    let doc = Document::load_mem_with_options(bytes, options)?;
    // 암호 없이 열면 lopdf는 오류 없이 암호화된 채로 둔다(페이지를 읽을 수 없다).
    if doc.trailer.has(b"Encrypt") && doc.encryption_state.is_none() {
        return Err(Error::Pdf(lopdf::Error::InvalidPassword));
    }
    Ok(doc)
}

/// 페이지에서 보이는 상자(`/CropBox`, 없으면 `/MediaBox`). 읽을 수 없으면 Letter.
fn page_box(page: &Dictionary, resolve: impl Fn(ObjectId) -> Option<Object>) -> [f32; 4] {
    for key in [&b"CropBox"[..], b"MediaBox"] {
        let v = match page.get(key) {
            Ok(Object::Reference(r)) => resolve(*r).map(|o| nums(&o)),
            Ok(o) => Some(nums(o)),
            Err(_) => None,
        };
        if let Some(v) = v
            && v.len() == 4
        {
            let r = Rect::new(v[0], v[1], v[2], v[3]);
            if r.width() > 1.0 && r.height() > 1.0 {
                return [r.x0, r.y0, r.x1, r.y1];
            }
        }
    }
    [0.0, 0.0, 612.0, 792.0]
}

/// 파일에 이미 있는 워터마크·머리글/바닥글(앞쪽 300쪽까지 살핀다).
pub fn existing_decor_in(doc: &Document, pages: &[ObjectId]) -> (bool, bool) {
    let (mut w, mut h) = (false, false);
    for &p in pages.iter().take(300) {
        let (a, b) = decor::existing(doc, p);
        w |= a;
        h |= b;
        if w && h {
            break;
        }
    }
    (w, h)
}

/// 페이지의 `/Annots` 참조 목록(배열이 간접 객체여도 따라간다).
pub(crate) fn annot_refs(doc: &Document, page_id: ObjectId) -> Vec<ObjectId> {
    let Ok(page) = doc.get_dictionary(page_id) else {
        return Vec::new();
    };
    let arr = match page.get(b"Annots") {
        Ok(Object::Array(a)) => a.clone(),
        Ok(Object::Reference(r)) => match doc.get_object(*r) {
            Ok(Object::Array(a)) => a.clone(),
            _ => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    arr.iter().filter_map(|o| o.as_reference().ok()).collect()
}

// ───────────────────────── 읽기 ─────────────────────────

fn num(o: &Object) -> Option<f32> {
    match o {
        Object::Integer(i) => Some(*i as f32),
        Object::Real(r) => Some(*r),
        _ => None,
    }
}

fn nums(o: &Object) -> Vec<f32> {
    o.as_array()
        .map(|a| a.iter().filter_map(num).collect())
        .unwrap_or_default()
}

pub(crate) fn rect_of(d: &Dictionary) -> Option<Rect> {
    let v = nums(d.get(b"Rect").ok()?);
    (v.len() == 4).then(|| Rect::new(v[0], v[1], v[2], v[3]))
}

fn color_of(v: &[f32]) -> Option<Rgb> {
    match v.len() {
        1 => Some(Rgb {
            r: v[0],
            g: v[0],
            b: v[0],
        }),
        3 => Some(Rgb {
            r: v[0],
            g: v[1],
            b: v[2],
        }),
        4 => Some(Rgb {
            r: (1.0 - v[0]) * (1.0 - v[3]),
            g: (1.0 - v[1]) * (1.0 - v[3]),
            b: (1.0 - v[2]) * (1.0 - v[3]),
        }),
        _ => None,
    }
}

/// PDF 텍스트 문자열 → Rust 문자열(UTF-16BE BOM 또는 PDFDocEncoding≈Latin-1).
pub fn decode_text(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(&bytes[3..]).into_owned()
    } else {
        bytes.iter().map(|&b| b as char).collect()
    }
}

fn string_of(d: &Dictionary, key: &[u8]) -> Option<String> {
    match d.get(key).ok()? {
        Object::String(b, _) => Some(decode_text(b)),
        _ => None,
    }
}

fn border_width(d: &Dictionary) -> f32 {
    d.get(b"BS")
        .ok()
        .and_then(|o| o.as_dict().ok())
        .and_then(|bs| bs.get(b"W").ok())
        .and_then(num)
        .unwrap_or(1.0)
}

fn quads_of(d: &Dictionary) -> Vec<Quad> {
    let v = d.get(b"QuadPoints").map(nums).unwrap_or_default();
    v.as_chunks::<8>()
        .0
        .iter()
        .map(|c| {
            Quad([
                Point::new(c[0], c[1]),
                Point::new(c[2], c[3]),
                Point::new(c[4], c[5]),
                Point::new(c[6], c[7]),
            ])
        })
        .collect()
}

/// `/DA` 문자열에서 글자 크기(`Tf`)와 글자색(`rg`/`g`).
fn parse_da(da: &str) -> (Option<f32>, Option<Rgb>) {
    let toks: Vec<&str> = da.split_whitespace().collect();
    let mut size = None;
    let mut color = None;
    for (i, t) in toks.iter().enumerate() {
        match *t {
            "Tf" if i >= 1 => size = toks[i - 1].parse().ok(),
            "rg" if i >= 3 => {
                let v: Vec<f32> = toks[i - 3..i]
                    .iter()
                    .filter_map(|s| s.parse().ok())
                    .collect();
                color = color_of(&v);
            }
            "g" if i >= 1 => {
                color = toks[i - 1].parse().ok().and_then(|g: f32| color_of(&[g]));
            }
            _ => {}
        }
    }
    (size, color)
}

fn read_annotation(d: &Dictionary, page: u32) -> Option<Annotation> {
    let subtype = d.get(b"Subtype").ok()?.as_name().ok()?;
    let rect = rect_of(d)?;
    let c = d.get(b"C").map(nums).unwrap_or_default();
    let color = color_of(&c);
    let kind = match subtype {
        b"Highlight" => AnnotKind::Highlight {
            quads: quads_or_rect(d, &rect),
        },
        b"Underline" => AnnotKind::Underline {
            quads: quads_or_rect(d, &rect),
        },
        b"StrikeOut" => AnnotKind::StrikeOut {
            quads: quads_or_rect(d, &rect),
        },
        b"Ink" => AnnotKind::Ink {
            strokes: d
                .get(b"InkList")
                .ok()?
                .as_array()
                .ok()?
                .iter()
                .map(|s| {
                    nums(s)
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|p| Point::new(p[0], p[1]))
                        .collect()
                })
                .collect(),
            width: border_width(d),
        },
        b"Square" | b"Circle" => {
            let fill = d.get(b"IC").ok().map(nums).and_then(|v| color_of(&v));
            let width = border_width(d);
            if subtype == b"Square" {
                AnnotKind::Square { rect, width, fill }
            } else {
                AnnotKind::Circle { rect, width, fill }
            }
        }
        b"FreeText" => {
            let (size, _) = string_of(d, b"DA")
                .map(|s| parse_da(&s))
                .unwrap_or_default();
            AnnotKind::FreeText {
                rect,
                font_size: size.filter(|s| *s > 0.0).unwrap_or(12.0),
            }
        }
        b"Text" => AnnotKind::Note {
            at: Point::new(rect.x0, rect.y1),
        },
        _ => return None,
    };
    // FreeText의 /C는 배경색이다. 글자색은 /DA에서 읽는다.
    let color = if let AnnotKind::FreeText { .. } = kind {
        string_of(d, b"DA")
            .and_then(|s| parse_da(&s).1)
            .unwrap_or(Rgb::BLACK)
    } else {
        color.unwrap_or(match kind {
            AnnotKind::Highlight { .. } => Rgb::YELLOW,
            AnnotKind::Note { .. } => Rgb::YELLOW,
            _ => Rgb::BLACK,
        })
    };
    Some(Annotation {
        id: string_of(d, b"NM").unwrap_or_default(),
        page,
        kind,
        color,
        opacity: d
            .get(b"CA")
            .ok()
            .and_then(num)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0),
        contents: string_of(d, b"Contents").unwrap_or_default(),
        author: string_of(d, b"T"),
    })
}

fn quads_or_rect(d: &Dictionary, rect: &Rect) -> Vec<Quad> {
    let q = quads_of(d);
    if q.is_empty() {
        vec![Quad::from_pdf_rect(rect)]
    } else {
        q
    }
}

// ───────────────────────── 쓰기 ─────────────────────────

/// PDF 텍스트 문자열: ASCII면 그대로, 아니면 UTF-16BE(BOM).
pub fn text_string(s: &str) -> Object {
    if s.is_ascii() {
        Object::String(s.as_bytes().to_vec(), StringFormat::Literal)
    } else {
        let mut b = vec![0xFE, 0xFF];
        for u in s.encode_utf16() {
            b.extend_from_slice(&u.to_be_bytes());
        }
        Object::String(b, StringFormat::Hexadecimal)
    }
}

fn real(v: f32) -> Object {
    Object::Real((v * 1000.0).round() / 1000.0)
}

fn reals(v: impl IntoIterator<Item = f32>) -> Object {
    Object::Array(v.into_iter().map(real).collect())
}

fn rect_obj(r: &Rect) -> Object {
    reals([r.x0, r.y0, r.x1, r.y1])
}

fn rgb_obj(c: Rgb) -> Object {
    reals([c.r, c.g, c.b])
}

/// 비내장 한국어 CID 글꼴(Adobe-Korea1). 뷰어가 시스템 글꼴로 대체해 그린다.
/// 글꼴 내장(서브셋)은 Phase 6 텍스트 편집에서 함께 다룬다.
fn korean_font(doc: &mut Document) -> ObjectId {
    let descriptor = Dictionary::from_iter([
        ("Type", Object::Name(b"FontDescriptor".to_vec())),
        ("FontName", Object::Name(KOREAN_FONT.into())),
        ("Flags", Object::Integer(6)),
        ("FontBBox", reals([-6.0, -145.0, 1003.0, 880.0])),
        ("ItalicAngle", Object::Integer(0)),
        ("Ascent", Object::Integer(880)),
        ("Descent", Object::Integer(-120)),
        ("CapHeight", Object::Integer(880)),
        ("StemV", Object::Integer(93)),
    ]);
    let cid_font = Dictionary::from_iter([
        ("Type", Object::Name(b"Font".to_vec())),
        ("Subtype", Object::Name(b"CIDFontType0".to_vec())),
        ("BaseFont", Object::Name(KOREAN_FONT.into())),
        (
            "CIDSystemInfo",
            Object::Dictionary(Dictionary::from_iter([
                ("Registry", Object::string_literal("Adobe")),
                ("Ordering", Object::string_literal("Korea1")),
                ("Supplement", Object::Integer(1)),
            ])),
        ),
        ("FontDescriptor", Object::Dictionary(descriptor)),
        ("DW", Object::Integer(1000)),
        // 비례 라틴(CID 1–95): 폭이 없으면 영문이 전각 간격으로 벌어진다.
        (
            "W",
            Object::Array(vec![
                Object::Integer(1),
                Object::Array(
                    appearance::LATIN_WIDTHS
                        .iter()
                        .map(|&w| Object::Integer(w as i64))
                        .collect(),
                ),
            ]),
        ),
    ]);
    doc.add_object(Dictionary::from_iter([
        ("Type", Object::Name(b"Font".to_vec())),
        ("Subtype", Object::Name(b"Type0".to_vec())),
        ("BaseFont", Object::Name(KOREAN_FONT.into())),
        ("Encoding", Object::Name(b"UniKS-UCS2-H".to_vec())),
        (
            "DescendantFonts",
            Object::Array(vec![Object::Dictionary(cid_font)]),
        ),
    ]))
}

fn appearance_stream(
    doc: &mut Document,
    ap: &Appearance,
    book: &FontBook,
    font_id: &mut Option<ObjectId>,
) -> ObjectId {
    let mut resources = Dictionary::new();
    if let Some(gs) = ap.gs {
        let mut g = Dictionary::from_iter([
            ("Type", Object::Name(b"ExtGState".to_vec())),
            ("CA", real(gs.opacity)),
            ("ca", real(gs.opacity)),
        ]);
        if gs.multiply {
            g.set("BM", Object::Name(b"Multiply".to_vec()));
        }
        resources.set(
            "ExtGState",
            Object::Dictionary(Dictionary::from_iter([("GS0", Object::Dictionary(g))])),
        );
    }
    let mut content = ap.content.clone();
    if let Some(t) = &ap.text {
        let mut kf = |d: &mut Document| *font_id.get_or_insert_with(|| korean_font(d));
        let (ops, fonts) = crate::textout::emit(t, book, doc, &mut kf);
        content.push_str(&ops);
        resources.set(
            "Font",
            Object::Dictionary(Dictionary::from_iter(
                fonts
                    .iter()
                    .map(|(k, v)| (k.as_str(), Object::Reference(*v))),
            )),
        );
    }
    let dict = Dictionary::from_iter([
        ("Type", Object::Name(b"XObject".to_vec())),
        ("Subtype", Object::Name(b"Form".to_vec())),
        ("BBox", rect_obj(&ap.bbox)),
        ("Resources", Object::Dictionary(resources)),
    ]);
    doc.add_object(Stream::new(dict, content.into_bytes()))
}

/// 주석 딕셔너리를 만든다. `base`가 있으면(기존 주석 수정) 그 위에 덮어쓴다.
fn write_annotation(
    doc: &mut Document,
    a: &Annotation,
    base: Option<Dictionary>,
    page_id: ObjectId,
    now: &str,
    book: &FontBook,
    font_id: &mut Option<ObjectId>,
) -> Dictionary {
    let mut d = base.unwrap_or_default();
    // 모델이 다루는 키는 지우고 새로 쓴다.
    for k in [
        "QuadPoints",
        "InkList",
        "IC",
        "DA",
        "DS",
        "RC",
        "RD",
        "AS",
        "AP",
        "C",
        "CA",
    ] {
        d.remove(k.as_bytes());
    }
    let ap = appearance::build(a);
    let ap_id = appearance_stream(doc, &ap, book, font_id);

    d.set("Type", Object::Name(b"Annot".to_vec()));
    d.set("Subtype", Object::Name(a.kind.subtype().into()));
    d.set("Rect", rect_obj(&ap.bbox));
    d.set("NM", text_string(&a.id));
    d.set("P", Object::Reference(page_id));
    d.set("M", text_string(now));
    d.set("Contents", text_string(&a.contents));
    if let Some(t) = &a.author {
        d.set("T", text_string(t));
    }
    if a.opacity < 1.0 {
        d.set("CA", real(a.opacity));
    }
    d.set(
        "AP",
        Object::Dictionary(Dictionary::from_iter([("N", Object::Reference(ap_id))])),
    );
    // 인쇄(4). 메모는 확대·회전하지 않음(8+16).
    let flags = if matches!(a.kind, AnnotKind::Note { .. }) {
        28
    } else {
        4
    };
    d.set("F", Object::Integer(flags));

    match &a.kind {
        AnnotKind::Highlight { quads }
        | AnnotKind::Underline { quads }
        | AnnotKind::StrikeOut { quads } => {
            d.set("C", rgb_obj(a.color));
            d.set(
                "QuadPoints",
                reals(
                    quads
                        .iter()
                        .flat_map(|q| q.0.iter().flat_map(|p| [p.x, p.y])),
                ),
            );
        }
        AnnotKind::Ink { strokes, width } => {
            d.set("C", rgb_obj(a.color));
            d.set(
                "InkList",
                Object::Array(
                    strokes
                        .iter()
                        .map(|s| reals(s.iter().flat_map(|p| [p.x, p.y])))
                        .collect(),
                ),
            );
            d.set("BS", border(*width));
        }
        AnnotKind::Square { width, fill, .. } | AnnotKind::Circle { width, fill, .. } => {
            d.set("C", rgb_obj(a.color));
            d.set("BS", border(*width));
            if let Some(f) = fill {
                d.set("IC", rgb_obj(*f));
            }
        }
        AnnotKind::FreeText { font_size, .. } => {
            let c = a.color;
            let da = format!(
                "{} {} {} rg /Helv {} Tf",
                fmt3(c.r),
                fmt3(c.g),
                fmt3(c.b),
                fmt3(*font_size)
            );
            d.set("DA", Object::string_literal(da));
            d.set("BS", border(0.0));
        }
        AnnotKind::Note { .. } => {
            d.set("C", rgb_obj(a.color));
            d.set("Name", Object::Name(b"Comment".to_vec()));
            d.set("Open", Object::Boolean(false));
        }
    }
    d
}

fn border(width: f32) -> Object {
    Object::Dictionary(Dictionary::from_iter([
        ("Type", Object::Name(b"Border".to_vec())),
        ("W", real(width)),
        ("S", Object::Name(b"S".to_vec())),
    ]))
}

fn fmt3(v: f32) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// 현재 UTC 시각을 PDF 날짜 문자열로.
pub fn pdf_date_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    pdf_date(secs)
}

/// 유닉스 초 → `D:YYYYMMDDHHmmSSZ` (그레고리력, UTC).
pub fn pdf_date(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant의 civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "D:{y:04}{m:02}{d:02}{:02}{:02}{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// 새 주석 ID. 시각과 카운터로 만든다(문서 안에서만 고유하면 된다).
pub fn new_annot_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("tsp-{t:x}-{}", N.fetch_add(1, Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NOTE_SIZE;

    #[test]
    fn formats_pdf_dates() {
        assert_eq!(pdf_date(0), "D:19700101000000Z");
        assert_eq!(pdf_date(1_764_633_600 + 3_723), "D:20251202010203Z");
        assert_eq!(pdf_date(951_782_400), "D:20000229000000Z");
    }

    #[test]
    fn text_strings_roundtrip() {
        for s in ["hello", "한글 메모", ""] {
            let Object::String(b, _) = text_string(s) else {
                unreachable!()
            };
            assert_eq!(decode_text(&b), s);
        }
    }

    #[test]
    fn parses_default_appearance() {
        assert_eq!(
            parse_da("0 0 1 rg /Helv 14 Tf"),
            (
                Some(14.0),
                Some(Rgb {
                    r: 0.0,
                    g: 0.0,
                    b: 1.0
                })
            )
        );
        assert_eq!(parse_da("/F1 9 Tf 0 g").0, Some(9.0));
    }

    #[test]
    fn note_rect_is_icon_sized() {
        let a = Annotation {
            id: "n".into(),
            page: 0,
            kind: AnnotKind::Note {
                at: Point::new(100.0, 700.0),
            },
            color: Rgb::YELLOW,
            opacity: 1.0,
            contents: "x".into(),
            author: None,
        };
        assert_eq!(
            a.pdf_rect(),
            Rect::new(100.0, 700.0 - NOTE_SIZE, 120.0, 700.0)
        );
    }
}
