//! 주석 목록·페이지 배치와 실행 취소/다시 실행 기록.

use std::sync::Arc;

use tsp_edit::ContentEdits;

use crate::decor::Decor;
use crate::forms::{FormValue, FormValues};
use crate::model::Annotation;
use crate::ocr::OcrText;
use crate::pages::PageSlot;
use crate::security::SecurityChange;

/// 페이지 작업 전후 상태. 페이지가 옮겨지면 주석의 페이지 번호도 바뀌므로 주석 목록까지 함께 둔다.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub pages: Vec<PageSlot>,
    pub annotations: Vec<Annotation>,
}

/// 되돌릴 수 있는 변경 하나.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Add(Annotation),
    Remove(Annotation),
    Update {
        before: Annotation,
        after: Annotation,
    },
    /// 페이지 순서·회전·삭제·삽입·가져오기.
    Pages {
        before: Layout,
        after: Layout,
    },
    /// 한 페이지의 텍스트·이미지 편집.
    Content {
        page: u32,
        before: Option<Arc<ContentEdits>>,
        after: Option<Arc<ContentEdits>>,
    },
    /// 워터마크·머리글/바닥글(문서 전체).
    Decor {
        before: Box<Decor>,
        after: Box<Decor>,
    },
    /// 글자 인식 층(여러 페이지를 한 번에).
    Ocr {
        before: Vec<(u32, Option<Arc<Vec<OcrText>>>)>,
        after: Vec<(u32, Option<Arc<Vec<OcrText>>>)>,
    },
    /// 저장할 때의 암호 변경.
    Security {
        before: Box<SecurityChange>,
        after: Box<SecurityChange>,
    },
    /// 여러 변경을 한 번에(실행 취소 한 번으로 모두 되돌린다).
    Batch(Vec<Op>),
    /// 양식 필드 값 하나.
    Form {
        id: String,
        before: FormValue,
        after: FormValue,
    },
}

impl Op {
    fn inverse(&self) -> Op {
        match self {
            Op::Add(a) => Op::Remove(a.clone()),
            Op::Remove(a) => Op::Add(a.clone()),
            Op::Update { before, after } => Op::Update {
                before: after.clone(),
                after: before.clone(),
            },
            Op::Pages { before, after } => Op::Pages {
                before: after.clone(),
                after: before.clone(),
            },
            Op::Content {
                page,
                before,
                after,
            } => Op::Content {
                page: *page,
                before: after.clone(),
                after: before.clone(),
            },
            Op::Decor { before, after } => Op::Decor {
                before: after.clone(),
                after: before.clone(),
            },
            Op::Ocr { before, after } => Op::Ocr {
                before: after.clone(),
                after: before.clone(),
            },
            Op::Security { before, after } => Op::Security {
                before: after.clone(),
                after: before.clone(),
            },
            Op::Batch(ops) => Op::Batch(ops.iter().rev().map(Op::inverse).collect()),
            Op::Form { id, before, after } => Op::Form {
                id: id.clone(),
                before: after.clone(),
                after: before.clone(),
            },
        }
    }

    /// 모든 페이지를 다시 그려야 하는 변경인지(페이지 구성, 워터마크·머리글/바닥글).
    pub fn is_structural(&self) -> bool {
        match self {
            Op::Batch(ops) => ops.iter().any(Op::is_structural),
            _ => matches!(self, Op::Pages { .. } | Op::Decor { .. }),
        }
    }

    /// 영향을 받는 페이지들. 페이지 작업이면 비어 있다([`Op::is_structural`] 참고).
    /// 양식 값은 필드가 놓인 페이지를 모르므로 비어 있다(호출하는 쪽이 필드 위젯으로 찾는다).
    pub fn pages(&self) -> Vec<u32> {
        match self {
            Op::Pages { .. } | Op::Decor { .. } | Op::Security { .. } | Op::Form { .. } => {
                Vec::new()
            }
            Op::Content { page, .. } => vec![*page],
            Op::Ocr { after, .. } => after.iter().map(|(p, _)| *p).collect(),
            Op::Batch(ops) => {
                let mut p: Vec<u32> = ops.iter().flat_map(Op::pages).collect();
                p.sort_unstable();
                p.dedup();
                p
            }
            Op::Add(a) | Op::Remove(a) => vec![a.page],
            Op::Update { before, after } if before.page != after.page => {
                vec![before.page, after.page]
            }
            Op::Update { after, .. } => vec![after.page],
        }
    }
}

/// 현재 주석 목록 + 실행 취소 스택.
#[derive(Debug, Default)]
pub struct History {
    items: Vec<Annotation>,
    pages: Vec<PageSlot>,
    form: FormValues,
    decor: Decor,
    security: SecurityChange,
    undo: Vec<Op>,
    redo: Vec<Op>,
    /// 마지막 저장 시점의 실행 취소 깊이. 같으면 저장할 것이 없다.
    saved_depth: Option<usize>,
}

impl History {
    /// 페이지 구성 없이(주석만) 쓸 때.
    pub fn new(items: Vec<Annotation>) -> Self {
        Self::with_pages(items, Vec::new())
    }

    pub fn with_pages(items: Vec<Annotation>, pages: Vec<PageSlot>) -> Self {
        History {
            items,
            pages,
            form: FormValues::new(),
            decor: Decor::default(),
            security: SecurityChange::Keep,
            undo: Vec::new(),
            redo: Vec::new(),
            saved_depth: Some(0),
        }
    }

    /// 양식 값으로 시작한다(파일에 있던 값).
    pub fn with_form(mut self, form: FormValues) -> Self {
        self.form = form;
        self
    }

    /// 저장할 때 적용할 암호 변경.
    pub fn security(&self) -> &SecurityChange {
        &self.security
    }

    /// 현재 워터마크·머리글/바닥글.
    pub fn decor(&self) -> &Decor {
        &self.decor
    }

    /// 현재 양식 값.
    pub fn form(&self) -> &FormValues {
        &self.form
    }

    pub fn items(&self) -> &[Annotation] {
        &self.items
    }

    pub fn pages(&self) -> &[PageSlot] {
        &self.pages
    }

    /// 지금 상태(페이지 작업의 `before`로 쓴다).
    pub fn layout(&self) -> Layout {
        Layout {
            pages: self.pages.clone(),
            annotations: self.items.clone(),
        }
    }

    pub fn get(&self, id: &str) -> Option<&Annotation> {
        self.items.iter().find(|a| a.id == id)
    }

    fn apply_raw(&mut self, op: &Op) -> bool {
        match op {
            Op::Add(a) => {
                if self.get(&a.id).is_some() {
                    return false;
                }
                self.items.push(a.clone());
            }
            Op::Remove(a) => {
                let Some(i) = self.items.iter().position(|x| x.id == a.id) else {
                    return false;
                };
                self.items.remove(i);
            }
            Op::Update { after, .. } => {
                let Some(x) = self.items.iter_mut().find(|x| x.id == after.id) else {
                    return false;
                };
                *x = after.clone();
            }
            Op::Pages { after, .. } => {
                if after
                    .annotations
                    .iter()
                    .any(|a| a.page as usize >= after.pages.len())
                {
                    return false;
                }
                self.pages = after.pages.clone();
                self.items = after.annotations.clone();
            }
            Op::Content { page, after, .. } => {
                let Some(slot) = self.pages.get_mut(*page as usize) else {
                    return false;
                };
                slot.content = after.clone();
            }
            Op::Decor { after, .. } => {
                self.decor = (**after).clone();
            }
            Op::Security { after, .. } => {
                self.security = (**after).clone();
            }
            Op::Batch(ops) => {
                // 하나라도 못 하면 앞서 한 것을 되돌린다.
                for (i, op) in ops.iter().enumerate() {
                    if !self.apply_raw(op) {
                        for done in ops[..i].iter().rev() {
                            self.apply_raw(&done.inverse());
                        }
                        return false;
                    }
                }
            }
            Op::Ocr { after, .. } => {
                if after.iter().any(|(p, _)| *p as usize >= self.pages.len()) {
                    return false;
                }
                for (p, o) in after {
                    self.pages[*p as usize].ocr = o.clone();
                }
            }
            Op::Form { id, after, .. } => {
                let Some(v) = self.form.get_mut(id) else {
                    return false;
                };
                *v = after.clone();
            }
        }
        true
    }

    /// 변경을 적용하고 기록한다. 적용할 수 없으면(없는 ID 등) false.
    pub fn apply(&mut self, op: Op) -> bool {
        if !self.apply_raw(&op) {
            return false;
        }
        // 저장 시점이 다시 실행 쪽에 있었다면 더는 돌아갈 수 없다.
        if self.saved_depth.is_some_and(|d| d > self.undo.len()) {
            self.saved_depth = None;
        }
        self.undo.push(op);
        self.redo.clear();
        true
    }

    /// 되돌린 변경(영향받은 페이지 확인용)을 돌려준다.
    pub fn undo(&mut self) -> Option<Op> {
        let op = self.undo.pop()?;
        self.apply_raw(&op.inverse());
        self.redo.push(op.clone());
        Some(op)
    }

    pub fn redo(&mut self) -> Option<Op> {
        let op = self.redo.pop()?;
        self.apply_raw(&op);
        self.undo.push(op.clone());
        Some(op)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn is_dirty(&self) -> bool {
        self.saved_depth != Some(self.undo.len())
    }

    /// 기록에 페이지 작업이나 내용 편집이 있는지. 둘 다 원래 파일의 페이지·객체 번호를 기준으로 하므로
    /// 저장해서 파일 기준이 바뀌면 이어 갈 수 없다.
    pub fn has_structural(&self) -> bool {
        fn structural(op: &Op) -> bool {
            match op {
                Op::Batch(ops) => ops.iter().any(structural),
                _ => matches!(
                    op,
                    Op::Pages { .. }
                        | Op::Content { .. }
                        | Op::Ocr { .. }
                        | Op::Decor { .. }
                        | Op::Security { .. }
                ),
            }
        }
        self.undo.iter().chain(&self.redo).any(structural)
    }

    /// 파일과 다른 상태로 시작할 때(백업 복구).
    pub fn mark_unsaved(&mut self) {
        self.saved_depth = None;
    }

    pub fn mark_saved(&mut self) {
        self.saved_depth = Some(self.undo.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AnnotKind, Point, Rgb};

    fn note(id: &str, page: u32, text: &str) -> Annotation {
        Annotation {
            id: id.into(),
            page,
            kind: AnnotKind::Note {
                at: Point::new(0.0, 0.0),
            },
            color: Rgb::YELLOW,
            opacity: 1.0,
            contents: text.into(),
            author: None,
        }
    }

    #[test]
    fn undo_redo_and_dirty_tracking() {
        let mut h = History::new(vec![note("a", 0, "원래")]);
        assert!(!h.is_dirty());
        assert!(h.apply(Op::Add(note("b", 1, "새"))));
        assert!(h.apply(Op::Update {
            before: note("a", 0, "원래"),
            after: note("a", 0, "수정"),
        }));
        assert!(h.is_dirty());
        assert_eq!(h.get("a").unwrap().contents, "수정");

        assert_eq!(h.undo().unwrap().pages(), vec![0]);
        assert_eq!(h.get("a").unwrap().contents, "원래");
        h.undo();
        assert!(h.get("b").is_none());
        assert!(!h.is_dirty());

        h.redo();
        assert!(h.get("b").is_some());
        h.mark_saved();
        assert!(!h.is_dirty());
        h.undo();
        assert!(h.is_dirty());
    }

    #[test]
    fn new_change_after_undo_drops_redo_and_unreachable_save_point() {
        let mut h = History::new(vec![]);
        h.apply(Op::Add(note("a", 0, "")));
        h.mark_saved();
        h.undo();
        h.apply(Op::Add(note("b", 0, "")));
        assert!(!h.can_redo());
        assert!(h.is_dirty());
        h.undo();
        // 저장 시점("a"가 있는 상태)에는 더 이상 갈 수 없으므로 계속 dirty
        assert!(h.is_dirty());
    }

    #[test]
    fn batch_undoes_in_one_step() {
        let mut h = History::new(vec![]);
        assert!(h.apply(Op::Batch(vec![
            Op::Add(note("a", 0, "")),
            Op::Add(note("b", 2, "")),
        ])));
        assert_eq!(h.items().len(), 2);
        let undone = h.undo().unwrap();
        assert_eq!(undone.pages(), vec![0, 2]);
        assert!(h.items().is_empty());
        h.redo();
        assert_eq!(h.items().len(), 2);
        // 중간에 실패하면 전체를 하지 않는다
        assert!(!h.apply(Op::Batch(vec![
            Op::Add(note("c", 0, "")),
            Op::Add(note("a", 0, "")),
        ])));
        assert!(h.get("c").is_none());
    }

    #[test]
    fn rejects_invalid_ops() {
        let mut h = History::new(vec![note("a", 0, "")]);
        assert!(!h.apply(Op::Add(note("a", 0, ""))));
        assert!(!h.apply(Op::Remove(note("zzz", 0, ""))));
        assert!(!h.can_undo());
    }
}
