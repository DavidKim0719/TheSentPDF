//! 페이지 구성: 순서 바꾸기·회전·삭제·빈 페이지·다른 PDF에서 가져오기.
//!
//! 편집 중에는 페이지를 "자리(slot)" 목록으로만 다룬다. 실제 PDF 객체는 저장(빌드)할 때 한 번에 만든다.
//! - 회전은 `/Rotate`만 바꾼다(화질 손실 없음).
//! - 가져온 페이지는 원본 문서에서 필요한 객체만 깊은 복사한다. 이름 있는 목적지는 명시적 목적지로 바꾸고,
//!   가져오지 않은 페이지를 가리키는 참조는 null로 끊는다(딸려 오지 않게).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use lopdf::{Dictionary, Document, Object, ObjectId};
use serde::{Deserialize, Serialize};
use tsp_edit::ContentEdits;

use crate::history::Layout;
use crate::ocr::OcrText;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PageSource {
    /// 열린 파일의 `index`번째 페이지.
    Original { index: u32 },
    /// [`crate::AnnotFile::import`]로 불러온 파일의 페이지.
    Imported { file: u32, index: u32 },
    /// 빈 페이지(pt).
    Blank { width: f32, height: f32 },
}

/// 페이지 자리 하나. `rotate`는 원래 회전에 더하는 값(90의 배수).
/// `content`는 텍스트·이미지 편집(없으면 원래 콘텐츠 그대로). 편집 내용은 크므로 공유한다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageSlot {
    pub source: PageSource,
    pub rotate: i32,
    #[serde(skip)]
    pub content: Option<Arc<ContentEdits>>,
    /// 글자 인식으로 더한 보이지 않는 글자 층.
    #[serde(skip)]
    pub ocr: Option<Arc<Vec<OcrText>>>,
}

impl PartialEq for PageSlot {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
            && self.rotate == other.rotate
            && match (&self.content, &other.content) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
            && match (&self.ocr, &other.ocr) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
    }
}

impl PageSlot {
    pub fn original(index: u32) -> Self {
        Self::new(PageSource::Original { index })
    }

    pub fn new(source: PageSource) -> Self {
        PageSlot {
            source,
            rotate: 0,
            content: None,
            ocr: None,
        }
    }

    /// 콘텐츠 편집이 있는지.
    pub fn has_content_edits(&self) -> bool {
        self.content.as_ref().is_some_and(|c| !c.is_empty())
    }
}

/// 원래 페이지가 순서대로 모두 있고 회전도 없는지.
pub fn is_identity(pages: &[PageSlot], original_count: u32) -> bool {
    pages.len() == original_count as usize
        && pages.iter().enumerate().all(|(i, s)| {
            s.rotate.rem_euclid(360) == 0 && s.source == PageSource::Original { index: i as u32 }
        })
}

// ───────────────────────── 배치 계산(순수) ─────────────────────────

fn remap(layout: &Layout, pages: Vec<PageSlot>, old_to_new: impl Fn(u32) -> Option<u32>) -> Layout {
    let annotations = layout
        .annotations
        .iter()
        .filter_map(|a| {
            old_to_new(a.page).map(|p| {
                let mut a = a.clone();
                a.page = p;
                a
            })
        })
        .collect();
    Layout { pages, annotations }
}

fn selection(indices: &[u32], len: usize) -> Vec<u32> {
    let mut v: Vec<u32> = indices
        .iter()
        .copied()
        .filter(|&i| (i as usize) < len)
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// 고른 페이지들을 `to` 자리(옮기기 전 번호 기준, 그 페이지 앞) 로 옮긴다. 고른 순서는 유지한다.
pub fn move_pages(layout: &Layout, indices: &[u32], to: u32) -> Layout {
    let sel = selection(indices, layout.pages.len());
    let chosen: HashSet<u32> = sel.iter().copied().collect();
    let rest: Vec<u32> = (0..layout.pages.len() as u32)
        .filter(|i| !chosen.contains(i))
        .collect();
    let k = rest.iter().filter(|&&i| i < to).count();
    let order: Vec<u32> = rest[..k]
        .iter()
        .chain(&sel)
        .chain(&rest[k..])
        .copied()
        .collect();
    let mut old_to_new = vec![0u32; order.len()];
    for (new, &old) in order.iter().enumerate() {
        old_to_new[old as usize] = new as u32;
    }
    let pages = order
        .iter()
        .map(|&i| layout.pages[i as usize].clone())
        .collect();
    remap(layout, pages, |p| old_to_new.get(p as usize).copied())
}

/// 회전(`delta`는 90의 배수, 시계 방향이 양수).
pub fn rotate_pages(layout: &Layout, indices: &[u32], delta: i32) -> Layout {
    let sel: HashSet<u32> = selection(indices, layout.pages.len()).into_iter().collect();
    let pages = layout
        .pages
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut s = s.clone();
            if sel.contains(&(i as u32)) {
                s.rotate = (s.rotate + delta).rem_euclid(360);
            }
            s
        })
        .collect();
    Layout {
        pages,
        annotations: layout.annotations.clone(),
    }
}

/// 삭제. 모든 페이지를 지우려 하면 None(PDF에는 페이지가 하나 이상 있어야 한다).
pub fn delete_pages(layout: &Layout, indices: &[u32]) -> Option<Layout> {
    let sel: HashSet<u32> = selection(indices, layout.pages.len()).into_iter().collect();
    if sel.is_empty() || sel.len() >= layout.pages.len() {
        return None;
    }
    let mut old_to_new = vec![None; layout.pages.len()];
    let mut pages = Vec::with_capacity(layout.pages.len() - sel.len());
    for (i, s) in layout.pages.iter().enumerate() {
        if !sel.contains(&(i as u32)) {
            old_to_new[i] = Some(pages.len() as u32);
            pages.push(s.clone());
        }
    }
    Some(remap(layout, pages, |p| {
        old_to_new.get(p as usize).copied().flatten()
    }))
}

/// `at` 자리에 페이지들을 넣는다.
pub fn insert_pages(layout: &Layout, at: u32, new: &[PageSlot]) -> Layout {
    let at = (at as usize).min(layout.pages.len());
    let mut pages = layout.pages.clone();
    pages.splice(at..at, new.iter().cloned());
    let n = new.len() as u32;
    remap(layout, pages, |p| {
        Some(if p as usize >= at { p + n } else { p })
    })
}

/// 고른 페이지만 남긴 배치(추출·분할용).
pub fn subset(layout: &Layout, indices: &[u32]) -> Layout {
    let sel = selection(indices, layout.pages.len());
    let mut old_to_new = vec![None; layout.pages.len()];
    for (new, &old) in sel.iter().enumerate() {
        old_to_new[old as usize] = Some(new as u32);
    }
    let pages = sel
        .iter()
        .map(|&i| layout.pages[i as usize].clone())
        .collect();
    remap(layout, pages, |p| {
        old_to_new.get(p as usize).copied().flatten()
    })
}

// ───────────────────────── PDF 객체 ─────────────────────────

/// 페이지 트리에서 물려받는 속성(ISO 32000-1 표 30).
const INHERITABLE: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// 페이지 딕셔너리에 물려받은 속성을 채워 넣은 복사본. 페이지를 트리의 다른 자리로 옮길 때 쓴다.
pub(crate) fn flattened_page(doc: &Document, page_id: ObjectId) -> lopdf::Result<Dictionary> {
    let mut dict = doc.get_dictionary(page_id)?.clone();
    let mut parent = dict.get(b"Parent").and_then(Object::as_reference).ok();
    let mut depth = 0;
    while let Some(id) = parent {
        depth += 1;
        if depth > 64 {
            break;
        }
        let Ok(node) = doc.get_dictionary(id) else {
            break;
        };
        for key in INHERITABLE {
            if !dict.has(key)
                && let Ok(v) = node.get(key)
            {
                dict.set(key, v.clone());
            }
        }
        parent = node.get(b"Parent").and_then(Object::as_reference).ok();
    }
    Ok(dict)
}

pub(crate) fn rotation_of(dict: &Dictionary) -> i32 {
    dict.get(b"Rotate")
        .ok()
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0) as i32
}

fn is_type(o: &Object, ty: &[u8]) -> bool {
    o.as_dict()
        .ok()
        .and_then(|d| d.get(b"Type").ok())
        .and_then(|t| t.as_name().ok())
        .is_some_and(|n| n == ty)
}

/// 다른 문서의 객체를 대상 문서로 복사한다. 같은 원본 객체는 한 번만 복사한다.
pub(crate) struct Copier<'a> {
    src: &'a Document,
    map: HashMap<ObjectId, ObjectId>,
    /// 원본의 페이지·페이지 트리 노드. 예약되지 않은 것을 가리키면 null로 끊는다.
    tree: HashSet<ObjectId>,
    queue: VecDeque<ObjectId>,
}

impl<'a> Copier<'a> {
    pub(crate) fn new(src: &'a Document) -> Self {
        let tree = src
            .objects
            .iter()
            .filter(|(_, o)| is_type(o, b"Page") || is_type(o, b"Pages"))
            .map(|(id, _)| *id)
            .collect();
        Copier {
            src,
            map: HashMap::new(),
            tree,
            queue: VecDeque::new(),
        }
    }

    /// 원본 객체 `src_id`에 대상 객체 번호를 미리 정한다(복사는 하지 않는다).
    pub(crate) fn reserve(&mut self, src_id: ObjectId, dst: &mut Document) -> ObjectId {
        *self.map.entry(src_id).or_insert_with(|| {
            dst.max_id += 1;
            (dst.max_id, 0)
        })
    }

    pub(crate) fn mapped(&self, src_id: ObjectId) -> Option<ObjectId> {
        self.map.get(&src_id).copied()
    }

    fn reference(&mut self, id: ObjectId, dst: &mut Document) -> Object {
        if let Some(n) = self.map.get(&id) {
            return Object::Reference(*n);
        }
        if self.tree.contains(&id) || self.src.get_object(id).is_err() {
            return Object::Null;
        }
        let n = self.reserve(id, dst);
        self.queue.push_back(id);
        Object::Reference(n)
    }

    /// 값 하나를 복사한다. 참조는 새 번호로 바꾸고 대상 객체는 나중에(`finish`) 복사한다.
    pub(crate) fn value(&mut self, o: &Object, dst: &mut Document) -> Object {
        match o {
            Object::Reference(id) => self.reference(*id, dst),
            Object::Array(a) => Object::Array(a.iter().map(|x| self.value(x, dst)).collect()),
            Object::Dictionary(d) => Object::Dictionary(self.dict(d, dst)),
            Object::Stream(s) => {
                let mut s = s.clone();
                s.dict = self.dict(&s.dict, dst);
                Object::Stream(s)
            }
            other => other.clone(),
        }
    }

    pub(crate) fn dict(&mut self, d: &Dictionary, dst: &mut Document) -> Dictionary {
        let goto = d
            .get(b"S")
            .and_then(Object::as_name)
            .is_ok_and(|n| n == b"GoTo");
        let mut out = Dictionary::new();
        for (k, v) in d.iter() {
            // 이름 있는 목적지는 원본 문서의 이름표가 없으므로 명시적 목적지로 바꾼다.
            let named = k == b"Dest" || (goto && k == b"D");
            let v = match (named, v) {
                (true, Object::String(..) | Object::Name(_)) => {
                    named_dest(self.src, v).unwrap_or(Object::Null)
                }
                _ => v.clone(),
            };
            out.set(k.clone(), self.value(&v, dst));
        }
        out
    }

    /// 대기 중인 객체를 모두 복사한다.
    pub(crate) fn finish(&mut self, dst: &mut Document) {
        while let Some(id) = self.queue.pop_front() {
            let new = self.map[&id];
            let obj = self.src.get_object(id).cloned().unwrap_or(Object::Null);
            let copied = self.value(&obj, dst);
            dst.objects.insert(new, copied);
        }
    }
}

/// 이름 있는 목적지 → 명시적 목적지 배열(`/Root /Dests` 또는 `/Root /Names /Dests` 이름 트리).
fn named_dest(doc: &Document, name: &Object) -> Option<Object> {
    let key: &[u8] = match name {
        Object::String(s, _) => s,
        Object::Name(n) => n,
        _ => return None,
    };
    let catalog = doc.catalog().ok()?;
    let found = catalog
        .get(b"Dests")
        .ok()
        .and_then(|d| deref(doc, d).as_dict().ok().cloned())
        .and_then(|d| d.get(key).ok().cloned())
        .or_else(|| {
            let names = deref(doc, catalog.get(b"Names").ok()?)
                .as_dict()
                .ok()?
                .clone();
            let tree = deref(doc, names.get(b"Dests").ok()?).clone();
            name_tree_lookup(doc, &tree, key, 0)
        })?;
    match deref(doc, &found) {
        Object::Array(a) => Some(Object::Array(a.clone())),
        Object::Dictionary(d) => d.get(b"D").ok().map(|x| deref(doc, x).clone()),
        _ => None,
    }
}

fn deref<'d>(doc: &'d Document, o: &'d Object) -> &'d Object {
    match o {
        Object::Reference(id) => doc.get_object(*id).unwrap_or(o),
        _ => o,
    }
}

fn name_tree_lookup(doc: &Document, node: &Object, key: &[u8], depth: u32) -> Option<Object> {
    if depth > 32 {
        return None;
    }
    let node = deref(doc, node).as_dict().ok()?;
    if let Ok(names) = node.get(b"Names").and_then(Object::as_array) {
        for pair in names.chunks(2) {
            if let [Object::String(k, _), v] = pair
                && k.as_slice() == key
            {
                return Some(v.clone());
            }
        }
    }
    for kid in node.get(b"Kids").and_then(Object::as_array).ok()? {
        let kid_dict = deref(doc, kid).as_dict().ok()?;
        if let Ok(limits) = kid_dict.get(b"Limits").and_then(Object::as_array)
            && let [Object::String(lo, _), Object::String(hi, _)] = limits.as_slice()
            && (key < lo.as_slice() || key > hi.as_slice())
        {
            continue;
        }
        if let Some(v) = name_tree_lookup(doc, kid, key, depth + 1) {
            return Some(v);
        }
    }
    None
}

/// 목차 맨 위 항목 수.
fn top_level_count(doc: &Document, first: Option<ObjectId>) -> i64 {
    let mut n = 0;
    let mut seen = HashSet::new();
    let mut cur = first;
    while let Some(id) = cur {
        if !seen.insert(id) {
            break;
        }
        n += 1;
        cur = doc
            .get_dictionary(id)
            .ok()
            .and_then(|d| d.get(b"Next").ok())
            .and_then(|o| o.as_reference().ok());
    }
    n
}

/// 가져온 파일의 목차를 `title` 항목 아래에 붙여 대상 문서 목차 끝에 단다.
///
/// `get` / `put`은 증분 업데이트에서 바뀐 객체를 먼저 보고, 없으면 원래 문서를 보도록 호출자가 넘긴다.
pub(crate) fn append_outline(
    copier: &mut Copier<'_>,
    dst: &mut Document,
    base: &Document,
    title: Object,
    first_page: Option<ObjectId>,
) -> lopdf::Result<()> {
    let src = copier.src;
    let Ok(src_root_id) = src
        .catalog()
        .and_then(|c| c.get(b"Outlines"))
        .and_then(Object::as_reference)
    else {
        return Ok(());
    };
    let src_root = src.get_dictionary(src_root_id)?;
    let src_first = src_root.get(b"First").and_then(Object::as_reference).ok();
    let Some(src_first) = src_first else {
        return Ok(());
    };
    let src_last = src_root
        .get(b"Last")
        .and_then(Object::as_reference)
        .unwrap_or(src_first);
    let count = top_level_count(src, Some(src_first));

    // 감싸는 항목: 원본 목차 루트 자리를 대신한다(자식의 /Parent가 여기로 이어진다).
    let wrapper = copier.reserve(src_root_id, dst);
    let first = copier.value(&Object::Reference(src_first), dst);
    let last = copier.value(&Object::Reference(src_last), dst);
    copier.finish(dst);

    // 대상 문서의 목차 루트(없으면 만든다)
    let get = |dst: &Document, id: ObjectId| -> Option<Dictionary> {
        dst.objects
            .get(&id)
            .or_else(|| base.objects.get(&id))
            .and_then(|o| o.as_dict().ok().cloned())
    };
    let catalog_id = base.trailer.get(b"Root").and_then(Object::as_reference)?;
    let mut catalog = get(dst, catalog_id).ok_or(lopdf::Error::DictKey("Root".into()))?;
    let root_id = match catalog.get(b"Outlines").and_then(Object::as_reference) {
        Ok(id) => id,
        Err(_) => {
            dst.max_id += 1;
            let id = (dst.max_id, 0);
            let mut d = Dictionary::new();
            d.set("Type", Object::Name(b"Outlines".to_vec()));
            d.set("Count", 0);
            dst.objects.insert(id, Object::Dictionary(d));
            catalog.set("Outlines", Object::Reference(id));
            dst.objects.insert(catalog_id, Object::Dictionary(catalog));
            id
        }
    };
    let mut root = get(dst, root_id).unwrap_or_default();

    let mut w = Dictionary::new();
    w.set("Title", title);
    w.set("Parent", Object::Reference(root_id));
    w.set("First", first);
    w.set("Last", last);
    w.set("Count", -count); // 접힌 상태
    if let Some(p) = first_page {
        w.set(
            "Dest",
            Object::Array(vec![Object::Reference(p), Object::Name(b"Fit".to_vec())]),
        );
    }
    match root.get(b"Last").and_then(Object::as_reference) {
        Ok(prev_id) => {
            if let Some(mut prev) = get(dst, prev_id) {
                prev.set("Next", Object::Reference(wrapper));
                dst.objects.insert(prev_id, Object::Dictionary(prev));
            }
            w.set("Prev", Object::Reference(prev_id));
        }
        Err(_) => root.set("First", Object::Reference(wrapper)),
    }
    root.set("Last", Object::Reference(wrapper));
    let old = root.get(b"Count").and_then(|c| c.as_i64()).unwrap_or(0);
    root.set("Count", old.abs() + 1);
    dst.objects.insert(wrapper, Object::Dictionary(w));
    dst.objects.insert(root_id, Object::Dictionary(root));
    Ok(())
}

/// 페이지 트리에 없는 페이지를 가리키는 참조를 null로 바꾼다(추출한 파일에 지운 페이지가 딸려 가지 않게).
pub(crate) fn cut_dangling_page_refs(doc: &mut Document) {
    let live: HashSet<ObjectId> = doc.get_pages().into_values().collect();
    let dead: HashSet<ObjectId> = doc
        .objects
        .iter()
        .filter(|(id, o)| is_type(o, b"Page") && !live.contains(id))
        .map(|(id, _)| *id)
        .collect();
    if dead.is_empty() {
        return;
    }
    fn walk(o: &mut Object, dead: &HashSet<ObjectId>) {
        match o {
            Object::Reference(id) if dead.contains(id) => *o = Object::Null,
            Object::Array(a) => a.iter_mut().for_each(|x| walk(x, dead)),
            Object::Dictionary(d) => d.iter_mut().for_each(|(_, x)| walk(x, dead)),
            Object::Stream(s) => s.dict.iter_mut().for_each(|(_, x)| walk(x, dead)),
            _ => {}
        }
    }
    for (id, o) in doc.objects.iter_mut() {
        if !dead.contains(id) {
            walk(o, &dead);
        }
    }
    for (_, o) in doc.trailer.iter_mut() {
        walk(o, &dead);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AnnotKind, Annotation, Point, Rgb};

    fn note(id: &str, page: u32) -> Annotation {
        Annotation {
            id: id.into(),
            page,
            kind: AnnotKind::Note {
                at: Point::new(0.0, 0.0),
            },
            color: Rgb::YELLOW,
            opacity: 1.0,
            contents: String::new(),
            author: None,
        }
    }

    fn layout(n: u32) -> Layout {
        Layout {
            pages: (0..n).map(PageSlot::original).collect(),
            annotations: (0..n).map(|i| note(&format!("n{i}"), i)).collect(),
        }
    }

    fn order(l: &Layout) -> Vec<u32> {
        l.pages
            .iter()
            .map(|s| match s.source {
                PageSource::Original { index } => index,
                _ => 99,
            })
            .collect()
    }

    fn page_of(l: &Layout, id: &str) -> Option<u32> {
        l.annotations.iter().find(|a| a.id == id).map(|a| a.page)
    }

    #[test]
    fn moves_selection_keeping_order_and_annotations() {
        let l = layout(6);
        let m = move_pages(&l, &[4, 1], 0);
        assert_eq!(order(&m), vec![1, 4, 0, 2, 3, 5]);
        assert_eq!(page_of(&m, "n4"), Some(1));
        assert_eq!(page_of(&m, "n0"), Some(2));
        // 뒤로 옮기기: 5번 앞에
        let m = move_pages(&l, &[0, 1], 5);
        assert_eq!(order(&m), vec![2, 3, 4, 0, 1, 5]);
        // 맨 끝
        let m = move_pages(&l, &[2], 6);
        assert_eq!(order(&m), vec![0, 1, 3, 4, 5, 2]);
    }

    #[test]
    fn deletes_pages_and_their_annotations() {
        let l = layout(4);
        let d = delete_pages(&l, &[1, 2]).unwrap();
        assert_eq!(order(&d), vec![0, 3]);
        assert_eq!(page_of(&d, "n1"), None);
        assert_eq!(page_of(&d, "n3"), Some(1));
        assert!(delete_pages(&l, &[0, 1, 2, 3]).is_none());
    }

    #[test]
    fn inserts_and_rotates() {
        let l = layout(3);
        let blank = PageSlot::new(PageSource::Blank {
            width: 595.0,
            height: 842.0,
        });
        let i = insert_pages(&l, 1, &[blank]);
        assert_eq!(order(&i), vec![0, 99, 1, 2]);
        assert_eq!(page_of(&i, "n1"), Some(2));
        let r = rotate_pages(&i, &[0, 1], -90);
        assert_eq!(r.pages[0].rotate, 270);
        assert_eq!(r.pages[2].rotate, 0);
        assert!(is_identity(&l.pages, 3));
        assert!(!is_identity(&r.pages, 4));
    }

    #[test]
    fn subset_renumbers() {
        let s = subset(&layout(5), &[3, 1]);
        assert_eq!(order(&s), vec![1, 3]);
        assert_eq!(page_of(&s, "n3"), Some(1));
        assert_eq!(page_of(&s, "n0"), None);
    }
}
