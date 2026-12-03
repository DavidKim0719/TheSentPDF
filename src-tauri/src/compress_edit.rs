//! 압축 커맨드(편집 세션의 일부). 지금 편집 상태를 줄여 **다른 파일로** 저장한다(열린 문서는 그대로).

use std::path::Path;

use tsp_annot::compress::{CompressLevel, CompressReport, compress};
use tsp_annot::{SaveInfo, SecurityChange};
use tsp_core::AppError;

use super::{Session, annot_err, io_err, write_atomic};

impl Session {
    /// 지금 상태를 줄인 바이트. 같은 리비전·단계면 앞서 만든 것을 쓴다.
    fn compressed(&mut self, level: CompressLevel) -> Result<(Vec<u8>, CompressReport), AppError> {
        if let Some((rev, lv, bytes, report)) = &self.compress_cache
            && *rev == self.revision
            && *lv == level
        {
            return Ok((bytes.clone(), report.clone()));
        }
        let bytes = self.current_bytes(Some(&SaveInfo::default()))?;
        let (mut out, mut report) =
            compress(&bytes, self.password.as_deref(), level).map_err(annot_err)?;
        // 저장할 때 적용하기로 한 암호 변경도 반영한다.
        let change = self.load()?.history.security().clone();
        if change != SecurityChange::Keep {
            out = tsp_annot::security::apply(&out, self.password.as_deref(), &change)
                .map_err(annot_err)?;
            report.compressed = out.len() as u64;
        }
        self.compress_cache = Some((self.revision, level, out.clone(), report.clone()));
        Ok((out, report))
    }

    pub(super) fn compress_preview(
        &mut self,
        level: CompressLevel,
    ) -> Result<CompressReport, AppError> {
        Ok(self.compressed(level)?.1)
    }

    pub(super) fn compress_save(
        &mut self,
        level: CompressLevel,
        to: &Path,
    ) -> Result<CompressReport, AppError> {
        if !to.is_absolute() {
            return Err(AppError::Io("절대 경로가 아님".into()));
        }
        if to == self.path {
            return Err(AppError::Engine(
                "열린 파일과 다른 이름으로 저장하세요".into(),
            ));
        }
        let (bytes, report) = self.compressed(level)?;
        write_atomic(to, &bytes).map_err(io_err)?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Edits;
    use super::super::tests_support::*;
    use tsp_annot::compress::CompressLevel;

    #[test]
    fn preview_then_save_copy_with_edits() {
        let r = render();
        let dir = scratch("compress");
        let path = copy_corpus("scan-ko-en.pdf", &dir);
        let info = r.open(&path, None).unwrap();
        let edits = Edits::default();
        edits.register(info.id, path.clone(), None);
        edits.add(r, info.id, square(0)).unwrap();

        let rep = edits
            .compress_preview(info.id, CompressLevel::High)
            .unwrap();
        assert!(rep.compressed < rep.original / 2, "{rep:?}");
        assert!(
            edits
                .compress_save(info.id, CompressLevel::High, &path)
                .is_err(),
            "열린 파일에 덮어쓰지 않음"
        );
        let out = dir.join("small.pdf");
        let saved = edits
            .compress_save(info.id, CompressLevel::High, &out)
            .unwrap();
        assert_eq!(saved.compressed, std::fs::metadata(&out).unwrap().len());
        // 편집(주석)도 들어 있고, 열린 문서는 그대로 바뀌지 않은 상태
        let f = tsp_annot::AnnotFile::load(std::fs::read(&out).unwrap(), None).unwrap();
        assert_eq!(f.annotations().len(), 1);
        assert!(edits.state(r, info.id).unwrap().dirty);
        r.close(info.id);
    }
}
