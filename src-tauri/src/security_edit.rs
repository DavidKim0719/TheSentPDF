//! 문서 암호 커맨드(편집 세션의 일부). 정한 암호는 **저장할 때** 적용된다.

use serde::Serialize;
use tsp_annot::{Op, SecurityChange};
use tsp_core::AppError;
use tsp_render::RenderService;

use super::{EditState, Session};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityInfo {
    /// 지금 파일에 암호가 걸려 있는가(여는 암호 또는 권한 암호).
    pub encrypted: bool,
    /// 저장할 때 적용할 변경.
    pub pending: SecurityChange,
}

impl Session {
    pub(super) fn security_info(&mut self) -> Result<SecurityInfo, AppError> {
        let l = self.load()?;
        Ok(SecurityInfo {
            encrypted: l.file.is_encrypted(),
            pending: l.history.security().clone(),
        })
    }

    pub(super) fn set_security(
        &mut self,
        render: &RenderService,
        change: SecurityChange,
    ) -> Result<EditState, AppError> {
        if let SecurityChange::Set(s) = &change
            && (s.user_password.chars().count() > 127 || s.owner_password.chars().count() > 127)
        {
            return Err(AppError::Engine("암호는 127자까지".into()));
        }
        let before = self.load()?.history.security().clone();
        if before == change {
            return self.state(render, Vec::new());
        }
        // 그림은 바뀌지 않으므로 다시 그릴 페이지는 없다.
        let op = Op::Security {
            before: Box::new(before),
            after: Box::new(change),
        };
        if !self.load()?.history.apply(op) {
            return Err(AppError::Engine("암호를 바꿀 수 없음".into()));
        }
        self.state(render, Vec::new())
    }
}
