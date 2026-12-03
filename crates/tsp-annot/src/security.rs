//! 문서 암호·권한(AES-256, PDF 2.0 V5/R6).
//!
//! - 암호를 바꾸면 모든 문자열·스트림을 다시 암호화해야 하므로 **증분이 아니라 파일 전체를 다시 쓴다**.
//!   (원본 뒤에 덧붙이는 방식으로는 기존 객체의 암호를 바꿀 수 없다.) 전자서명이 있으면 서명이 깨진다.
//! - 권한 암호가 비어 있으면 여는 암호와 같게 둔다. 둘 다 비었는데 제한이 있으면 아무도 모르는
//!   무작위 권한 암호를 쓴다(제한을 풀 수 없다는 뜻이다).

use std::collections::BTreeMap;
use std::sync::Arc;

use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{EncryptionState, EncryptionVersion, Object, Permissions, StringFormat};
use serde::{Deserialize, Serialize};

use crate::pdf::{Error, Result};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Security {
    /// 여는 암호. 비어 있으면 누구나 열 수 있다(권한 제한만).
    pub user_password: String,
    /// 권한 암호.
    pub owner_password: String,
    pub allow_print: bool,
    pub allow_copy: bool,
    pub allow_edit: bool,
    pub allow_annotate: bool,
}

/// 저장할 때 암호를 어떻게 할지.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SecurityChange {
    /// 파일 그대로.
    #[default]
    Keep,
    /// 암호를 없앤다.
    Remove,
    Set(Security),
}

fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Error::Edit(format!("난수: {e}")))?;
    Ok(b)
}

fn permissions(s: &Security) -> Permissions {
    let mut p = Permissions::empty();
    if s.allow_print {
        p |= Permissions::PRINTABLE | Permissions::PRINTABLE_IN_HIGH_QUALITY;
    }
    if s.allow_copy {
        p |= Permissions::COPYABLE;
    }
    if s.allow_edit {
        p |= Permissions::MODIFIABLE | Permissions::ASSEMBLABLE;
    }
    if s.allow_annotate {
        p |= Permissions::ANNOTABLE | Permissions::FILLABLE;
    }
    // 화면 읽기 프로그램용 글 꺼내기는 늘 허용한다(접근성).
    p | Permissions::COPYABLE_FOR_ACCESSIBILITY
}

/// `bytes`(지금 `password`로 열리는 파일)를 **전체를 다시 써서** 암호 변경을 적용한 새 파일.
///
/// 쓰지 않는 객체(증분 업데이트로 가려진 옛 버전 포함)는 버린다. 그래서 가리기 뒤 저장에도 쓴다:
/// 증분 저장은 옛 콘텐츠를 파일 앞부분에 남기므로 가린 글이 되살아날 수 있다.
/// `Keep`이면 암호가 있던 파일은 같은 암호(같은 키)로 다시 잠근다.
pub fn apply(bytes: &[u8], password: Option<&str>, change: &SecurityChange) -> Result<Vec<u8>> {
    let mut doc = crate::pdf::load_doc_pub(bytes, password)?;
    // 풀린 채로 읽었으므로 옛 암호 정보를 뗀다.
    let old_state = doc.encryption_state.take();
    if let Ok(Object::Reference(id)) = doc.trailer.get(b"Encrypt").cloned() {
        doc.objects.remove(&id);
    }
    doc.trailer.remove(b"Encrypt");
    for k in [&b"Prev"[..], b"XRefStm"] {
        doc.trailer.remove(k);
    }
    doc.prune_objects();
    if let (SecurityChange::Keep, Some(state)) = (change, &old_state) {
        doc.encrypt(state)?;
    }

    if let SecurityChange::Set(s) = change {
        let random_owner;
        let owner: &str = if !s.owner_password.is_empty() {
            &s.owner_password
        } else if !s.user_password.is_empty() {
            &s.user_password
        } else {
            random_owner = random_bytes::<16>()?
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            &random_owner
        };
        let key = random_bytes::<32>()?;
        let filters: BTreeMap<Vec<u8>, Arc<dyn CryptFilter>> = BTreeMap::from([(
            b"StdCF".to_vec(),
            Arc::new(Aes256CryptFilter) as Arc<dyn CryptFilter>,
        )]);
        let state = EncryptionState::try_from(EncryptionVersion::V5 {
            encrypt_metadata: true,
            crypt_filters: filters,
            file_encryption_key: &key,
            stream_filter: b"StdCF".to_vec(),
            string_filter: b"StdCF".to_vec(),
            owner_password: owner,
            user_password: &s.user_password,
            permissions: permissions(s),
        })
        .map_err(|e| Error::Edit(format!("암호화 설정: {e:?}")))?;
        if !doc.trailer.has(b"ID") {
            let id = random_bytes::<16>()?.to_vec();
            doc.trailer.set(
                "ID",
                Object::Array(vec![
                    Object::String(id.clone(), StringFormat::Hexadecimal),
                    Object::String(id, StringFormat::Hexadecimal),
                ]),
            );
        }
        doc.encrypt(&state)?;
        // AES-256(R6)은 PDF 2.0 보안 처리기다.
        if doc.version.as_str() < "2.0" {
            doc.version = "2.0".into();
        }
    }
    let mut out = Vec::with_capacity(bytes.len());
    doc.save_to(&mut out).map_err(lopdf::Error::from)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AnnotFile;

    fn corpus(name: &str) -> Vec<u8> {
        let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/corpus")
            .join(name);
        std::fs::read(p).unwrap()
    }

    fn sec(user: &str, owner: &str) -> Security {
        Security {
            user_password: user.into(),
            owner_password: owner.into(),
            allow_print: true,
            allow_copy: false,
            allow_edit: false,
            allow_annotate: true,
        }
    }

    #[test]
    fn set_change_and_remove_password() {
        let plain = corpus("basic-ko-en.pdf");
        let locked = apply(&plain, None, &SecurityChange::Set(sec("열기1234", "owner"))).unwrap();
        assert!(
            AnnotFile::load(locked.clone(), None)
                .err()
                .unwrap()
                .is_password()
        );
        assert!(
            AnnotFile::load(locked.clone(), Some("wrong"))
                .err()
                .unwrap()
                .is_password()
        );
        let f = AnnotFile::load(locked.clone(), Some("열기1234")).unwrap();
        assert_eq!(f.page_count(), 2);
        // 권한 암호로도 열린다
        assert!(AnnotFile::load(locked.clone(), Some("owner")).is_ok());
        assert!(locked.starts_with(b"%PDF-2.0"), "R6은 PDF 2.0");

        // 다른 암호로 바꾸기
        let changed = apply(
            &locked,
            Some("열기1234"),
            &SecurityChange::Set(sec("new", "")),
        )
        .unwrap();
        assert!(AnnotFile::load(changed.clone(), Some("열기1234")).is_err());
        assert!(AnnotFile::load(changed.clone(), Some("new")).is_ok());

        // 없애기
        let open = apply(&changed, Some("new"), &SecurityChange::Remove).unwrap();
        let f = AnnotFile::load(open.clone(), None).unwrap();
        assert_eq!(f.page_count(), 2);
        assert!(!String::from_utf8_lossy(&open).contains("/Encrypt"));
    }

    #[test]
    fn owner_only_opens_without_password() {
        let plain = corpus("basic-ko-en.pdf");
        let locked = apply(&plain, None, &SecurityChange::Set(sec("", ""))).unwrap();
        assert!(String::from_utf8_lossy(&locked).contains("/Encrypt"));
        let f = AnnotFile::load(locked, None).unwrap();
        assert_eq!(f.page_count(), 2);
    }

    #[test]
    fn keep_rewrites_whole_file_with_same_password() {
        let enc = corpus("encrypted-aes256.pdf");
        let again = apply(&enc, Some("test1234"), &SecurityChange::Keep).unwrap();
        assert!(
            AnnotFile::load(again.clone(), None)
                .err()
                .unwrap()
                .is_password()
        );
        let orig = AnnotFile::load(enc.clone(), Some("test1234"))
            .unwrap()
            .page_count();
        assert_eq!(
            AnnotFile::load(again, Some("test1234"))
                .unwrap()
                .page_count(),
            orig
        );

        // 증분 업데이트로 가려진 옛 객체는 사라진다
        let plain = corpus("basic-ko-en.pdf");
        let f = AnnotFile::load(plain.clone(), None).unwrap();
        let rewritten = apply(&plain, None, &SecurityChange::Keep).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&rewritten).matches("%%EOF").count(),
            1
        );
        assert_eq!(
            AnnotFile::load(rewritten, None).unwrap().page_count(),
            f.page_count()
        );
    }

    #[test]
    fn existing_encrypted_file_can_be_unlocked() {
        let enc = corpus("encrypted-aes256.pdf");
        let open = apply(&enc, Some("test1234"), &SecurityChange::Remove).unwrap();
        assert!(AnnotFile::load(open, None).is_ok());
    }
}
