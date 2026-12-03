//! 양식 채우기 커맨드(편집 세션의 일부).
//!
//! - 필드 목록은 파일에서 읽은 구조에 **현재 값**(실행 취소 기록)을 얹어 보낸다.
//!   위젯 자리는 지금 페이지 배치 기준 번호와 화면 비율 경계로 바꾼다. 지운 페이지·가져온 페이지의 필드는 뺀다.
//! - 값 바꾸기는 [`Op::Form`]으로 기록되어 실행 취소되고, 저장하면 `/V`·`/AS`·외관 스트림이 증분으로 쓰인다.

use serde::Serialize;
use tsp_annot::forms::value_fits;
use tsp_annot::{ChoiceOption, FieldKind, FormValue, Op, PageSource, Point};
use tsp_core::AppError;
use tsp_render::RenderService;

use super::{EditState, Session, to_view};

/// 화면 비율 경계 `[x0, y0, x1, y1]`(왼쪽 위 원점).
pub type ViewRect = [f32; 4];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetView {
    /// 지금 배치의 페이지 번호.
    pub page: u32,
    pub bounds: ViewRect,
    pub on: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldView {
    pub id: String,
    pub name: String,
    pub kind: FieldKind,
    pub value: FormValue,
    pub read_only: bool,
    pub required: bool,
    pub options: Vec<ChoiceOption>,
    pub widgets: Vec<WidgetView>,
    /// pt. 0이면 자동.
    pub font_size: f32,
    pub align: u8,
}

fn err(msg: &str) -> AppError {
    AppError::Engine(msg.into())
}

impl Session {
    /// 원래 페이지 번호 → 지금 배치의 페이지 번호(처음 자리).
    fn current_page(&mut self, original: u32) -> Result<Option<u32>, AppError> {
        let l = self.load()?;
        Ok(l.history
            .pages()
            .iter()
            .position(|s| matches!(s.source, PageSource::Original { index } if index == original))
            .map(|i| i as u32))
    }

    /// 필드 위젯이 있는 지금 페이지들.
    pub(super) fn form_pages(&mut self, id: &str) -> Result<Vec<u32>, AppError> {
        let widgets: Vec<u32> = self
            .load()?
            .file
            .fields()
            .iter()
            .find(|f| f.id == id)
            .map(|f| f.widgets.iter().map(|w| w.page).collect())
            .unwrap_or_default();
        let mut out = Vec::new();
        for p in widgets {
            if let Some(c) = self.current_page(p)? {
                out.push(c);
            }
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }

    pub(super) fn form_fields(
        &mut self,
        render: &RenderService,
    ) -> Result<Vec<FieldView>, AppError> {
        let l = self.load()?;
        let fields = l.file.fields().to_vec();
        let values = l.history.form().clone();
        let mut out = Vec::with_capacity(fields.len());
        for f in fields {
            let mut widgets = Vec::new();
            for w in &f.widgets {
                let Some(page) = self.current_page(w.page)? else {
                    continue;
                };
                let t = self.transform(render, page)?;
                let r = w.rect;
                let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                for (x, y) in [(r.x0, r.y0), (r.x1, r.y0), (r.x0, r.y1), (r.x1, r.y1)] {
                    let p = to_view(&t, Point::new(x, y));
                    b = [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)];
                }
                widgets.push(WidgetView {
                    page,
                    bounds: b,
                    on: w.on.clone(),
                });
            }
            if widgets.is_empty() {
                continue;
            }
            out.push(FieldView {
                value: values.get(&f.id).cloned().unwrap_or(f.value),
                id: f.id,
                name: f.name,
                kind: f.kind,
                read_only: f.read_only,
                required: f.required,
                options: f.options,
                widgets,
                font_size: f.style.size,
                align: f.style.align,
            });
        }
        Ok(out)
    }

    pub(super) fn set_field(
        &mut self,
        render: &RenderService,
        id: &str,
        value: FormValue,
    ) -> Result<EditState, AppError> {
        let l = self.load()?;
        let field = l
            .file
            .fields()
            .iter()
            .find(|f| f.id == id)
            .ok_or_else(|| err("양식 필드를 찾을 수 없음"))?;
        if field.read_only || matches!(field.kind, FieldKind::Button | FieldKind::Signature) {
            return Err(err("읽기 전용 필드"));
        }
        if !value_fits(field, &value) {
            return Err(err("필드에 맞지 않는 값"));
        }
        let before = l
            .history
            .form()
            .get(id)
            .cloned()
            .ok_or_else(|| err("양식 필드를 찾을 수 없음"))?;
        if before == value {
            return self.state(render, Vec::new());
        }
        let pages = self.form_pages(id)?;
        let op = Op::Form {
            id: id.to_owned(),
            before,
            after: value,
        };
        if !self.load()?.history.apply(op) {
            return Err(err("양식 필드를 찾을 수 없음"));
        }
        self.refresh(render, Some(&pages))?;
        self.state(render, pages)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Edits;
    use super::super::tests_support::*;
    use super::*;

    #[test]
    fn fill_undo_save_reopen() {
        let r = render();
        let dir = scratch("form");
        let path = copy_corpus("form-basic.pdf", &dir);
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);

        let fields = edits.form_fields(r, info.id).unwrap();
        let f = |n: &str| fields.iter().find(|x| x.name == n).unwrap().clone();
        let name = f("name");
        assert_eq!(name.widgets[0].page, 0);
        let [x0, y0, x1, y1] = name.widgets[0].bounds;
        assert!(
            x0 < x1 && y0 < y1 && x1 <= 1.0 && y1 <= 1.0,
            "{:?}",
            name.widgets[0].bounds
        );
        assert!(y0 < 0.1, "위쪽 필드는 화면 위쪽");

        let st = edits
            .set_field(r, info.id, &name.id, FormValue::Text("이영희".into()))
            .unwrap();
        assert!(st.dirty && st.can_undo);
        assert_eq!(st.pages, vec![0]);
        assert!(
            edits
                .set_field(r, info.id, &f("id").id, FormValue::Text("x".into()))
                .is_err(),
            "읽기 전용"
        );
        assert!(
            edits
                .set_field(
                    r,
                    info.id,
                    &f("addr.zip").id,
                    FormValue::Text("1234567".into())
                )
                .is_err(),
            "최대 길이"
        );
        edits
            .set_field(r, info.id, &f("agree").id, FormValue::State("Yes".into()))
            .unwrap();

        // 실행 취소: 다시 그릴 페이지를 알려 준다
        let st = edits.undo(r, info.id, false).unwrap();
        assert_eq!(st.pages, vec![0]);
        let now = edits.form_fields(r, info.id).unwrap();
        let agree = now.iter().find(|x| x.name == "agree").unwrap();
        assert_eq!(agree.value, FormValue::State("Off".into()));

        // 페이지 순서를 바꾸면 위젯 페이지도 따라간다
        edits
            .pages(
                r,
                info.id,
                super::super::PageCommand::Move {
                    pages: vec![1],
                    to: 0,
                },
            )
            .unwrap();
        let moved = edits.form_fields(r, info.id).unwrap();
        assert_eq!(
            moved.iter().find(|x| x.name == "page2").unwrap().widgets[0].page,
            0
        );
        assert_eq!(
            moved.iter().find(|x| x.name == "name").unwrap().widgets[0].page,
            1
        );
        assert_eq!(
            moved.iter().find(|x| x.name == "name").unwrap().value,
            FormValue::Text("이영희".into())
        );

        edits.save(r, info.id, None).unwrap();
        r.close(info.id);
        let file = tsp_annot::AnnotFile::load(std::fs::read(&path).unwrap(), None).unwrap();
        let saved = file.fields().iter().find(|x| x.name == "name").unwrap();
        assert_eq!(saved.value, FormValue::Text("이영희".into()));
        assert_eq!(saved.widgets[0].page, 1, "저장한 파일에서 이름 필드는 2쪽");
    }
}
