//! 워터마크·머리글/바닥글 커맨드(편집 세션의 일부).
//!
//! - 새로 넣으면 파일에 있던 같은 종류(Artifact 표시)는 지우고 바꾼다. 빼면 파일에 있던 것까지 지운다.
//! - 변경은 [`Op::Decor`]로 기록되어 실행 취소되고, 모든 페이지를 다시 그린다.

use serde::Serialize;
use tsp_annot::{Decor, HeaderFooter, Op, Watermark};
use tsp_core::AppError;
use tsp_render::RenderService;

use super::{EditState, Session, io_err};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecorInfo {
    /// 이번 편집에서 넣은 것.
    pub watermark: Option<Watermark>,
    pub header_footer: Option<HeaderFooter>,
    /// 파일에 원래 있던 것(지우지 않았으면).
    pub file_watermark: bool,
    pub file_header_footer: bool,
    /// 파일에 있던 것의 설정(이 앱으로 넣었으면). 대화상자에 채운다.
    pub file_watermark_settings: Option<Watermark>,
    pub file_header_footer_settings: Option<HeaderFooter>,
}

fn err(msg: &str) -> AppError {
    AppError::Engine(msg.into())
}

fn check_watermark(w: &Watermark) -> Result<(), AppError> {
    if w.image.is_none() && w.text.trim().is_empty() {
        return Err(err("워터마크 글이나 이미지가 필요함"));
    }
    if !(4.0..=400.0).contains(&w.size) || !(0.0..=1.0).contains(&w.opacity) {
        return Err(err("워터마크 크기·투명도가 범위를 벗어남"));
    }
    Ok(())
}

impl Session {
    fn existing_decor(&mut self) -> Result<(bool, bool), AppError> {
        if let Some(e) = self.decor_cache {
            return Ok(e);
        }
        let e = self.load()?.file.existing_decor();
        self.decor_cache = Some(e);
        Ok(e)
    }

    pub(super) fn decor_info(&mut self) -> Result<DecorInfo, AppError> {
        let (fw, fh) = self.existing_decor()?;
        let l = self.load()?;
        let d = l.history.decor().clone();
        let (sw, sh) = if fw || fh {
            l.file.decor_settings()
        } else {
            (None, None)
        };
        Ok(DecorInfo {
            file_watermark_settings: sw.filter(|_| fw && !d.strip_watermark),
            file_header_footer_settings: sh.filter(|_| fh && !d.strip_header_footer),
            file_watermark: fw && !d.strip_watermark,
            file_header_footer: fh && !d.strip_header_footer,
            watermark: d.watermark,
            header_footer: d.header_footer,
        })
    }

    fn set_decor(&mut self, render: &RenderService, after: Decor) -> Result<EditState, AppError> {
        let before = self.load()?.history.decor().clone();
        if before == after {
            return self.state(render, Vec::new());
        }
        self.apply(
            render,
            Op::Decor {
                before: Box::new(before),
                after: Box::new(after),
            },
        )
    }

    /// 워터마크 넣기·바꾸기(`Some`) 또는 빼기(`None`).
    pub(super) fn set_watermark(
        &mut self,
        render: &RenderService,
        w: Option<Watermark>,
    ) -> Result<EditState, AppError> {
        let w = match w {
            Some(mut w) => {
                if let Some(path) = w.image_path.as_deref().filter(|p| !p.is_empty()) {
                    let bytes = std::fs::read(path).map_err(io_err)?;
                    w.image =
                        Some(tsp_edit::ImageData::from_bytes(bytes).map_err(AppError::Engine)?);
                    w.text.clear();
                } else {
                    w.image = None;
                    w.image_path = None;
                }
                check_watermark(&w)?;
                Some(w)
            }
            None => None,
        };
        let (fw, _) = self.existing_decor()?;
        let mut d = self.load()?.history.decor().clone();
        d.watermark = w;
        d.strip_watermark = fw;
        self.set_decor(render, d)
    }

    /// 머리글/바닥글 넣기·바꾸기(`Some`) 또는 빼기(`None`).
    pub(super) fn set_header_footer(
        &mut self,
        render: &RenderService,
        h: Option<HeaderFooter>,
    ) -> Result<EditState, AppError> {
        if let Some(h) = &h {
            if h.slots.iter().all(|s| s.trim().is_empty()) {
                return Err(err("머리글/바닥글 글이 비어 있음"));
            }
            if !(4.0..=72.0).contains(&h.size) || !(0.0..=144.0).contains(&h.margin) {
                return Err(err("머리글/바닥글 크기·여백이 범위를 벗어남"));
            }
        }
        let (_, fh) = self.existing_decor()?;
        let mut d = self.load()?.history.decor().clone();
        d.header_footer = h;
        d.strip_header_footer = fh;
        self.set_decor(render, d)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Edits;
    use super::super::tests_support::*;
    use tsp_annot::{PageFilter, Rgb};

    fn hf() -> tsp_annot::HeaderFooter {
        tsp_annot::HeaderFooter {
            slots: Default::default(),
            size: 10.0,
            color: Rgb {
                r: 0.0,
                g: 0.0,
                b: 0.0,
            },
            margin: 20.0,
            start: 1,
            date: String::new(),
            pages: PageFilter::All,
        }
    }

    #[test]
    fn add_undo_save_replace_remove() {
        let r = render();
        let dir = scratch("decor");
        let path = copy_corpus("pages-10.pdf", &dir);
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);

        let mut h = hf();
        assert!(
            edits
                .set_header_footer(r, info.id, Some(h.clone()))
                .is_err(),
            "빈 글"
        );
        h.slots[4] = "{page}".into();
        let st = edits
            .set_header_footer(r, info.id, Some(h.clone()))
            .unwrap();
        assert!(st.dirty && st.doc.is_some(), "모든 페이지를 다시 그림");
        let d = edits.decor_info(info.id).unwrap();
        assert!(d.header_footer.is_some() && !d.file_header_footer);

        edits.undo(r, info.id, false).unwrap();
        assert!(edits.decor_info(info.id).unwrap().header_footer.is_none());
        edits.undo(r, info.id, true).unwrap();

        edits.save(r, info.id, None).unwrap();
        // 저장 뒤: 파일에 있는 것으로 보이고, 기록은 새로 시작
        let d = edits.decor_info(info.id).unwrap();
        assert!(d.header_footer.is_none() && d.file_header_footer);
        assert_eq!(
            d.file_header_footer_settings.unwrap().slots[4],
            "{page}",
            "저장한 설정을 다시 읽는다"
        );

        // 새로 넣으면 바꾸기(파일 것은 지움), 빼면 모두 지움
        h.slots[4] = "- {page} -".into();
        edits.set_header_footer(r, info.id, Some(h)).unwrap();
        assert!(!edits.decor_info(info.id).unwrap().file_header_footer);
        edits.set_header_footer(r, info.id, None).unwrap();
        edits.save(r, info.id, None).unwrap();
        r.close(info.id);
        let file = tsp_annot::AnnotFile::load(std::fs::read(&path).unwrap(), None).unwrap();
        assert_eq!(file.existing_decor(), (false, false));
    }
}
