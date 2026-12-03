//! 인쇄: macOS 기본 인쇄 창(PDFKit `printOperation`)으로 지금 편집 상태의 PDF를 인쇄한다.
//!
//! - 저장하지 않은 편집(주석·양식·내용 편집·워터마크 등)도 그대로 인쇄된다(지금 바이트를 넘긴다).
//! - 인쇄 창에서 프린터·쪽 범위·매수·양면을 고르고, 프린터가 없어도 "PDF로 저장"을 쓸 수 있다.
//! - AppKit은 메인 스레드에서만 쓸 수 있으므로 호출하는 쪽이 메인 스레드에서 부른다.

/// 인쇄 창을 띄우고 닫힐 때까지 기다린다. 인쇄했으면 true, 취소했으면 false.
#[cfg(target_os = "macos")]
pub fn print_pdf(bytes: &[u8], password: Option<&str>, title: &str) -> Result<bool, String> {
    use objc2::rc::autoreleasepool;
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::NSPrintInfo;
    use objc2_foundation::{NSData, NSString};
    use objc2_pdf_kit::{PDFDocument, PDFPrintScalingMode};

    let mtm = MainThreadMarker::new().ok_or("인쇄는 메인 스레드에서만 할 수 있음")?;
    autoreleasepool(|_| {
        let data = NSData::with_bytes(bytes);
        let doc = unsafe { PDFDocument::initWithData(PDFDocument::alloc(), &data) }
            .ok_or("PDF를 인쇄용으로 열 수 없음")?;
        unsafe {
            if doc.isLocked() {
                let pw = NSString::from_str(password.unwrap_or(""));
                if !doc.unlockWithPassword(&pw) {
                    return Err("암호가 맞지 않아 인쇄할 수 없음".into());
                }
            }
            if !doc.allowsPrinting() {
                return Err("이 문서는 인쇄가 허용되지 않음(권한 암호로 제한됨)".into());
            }
        }
        let info = NSPrintInfo::sharedPrintInfo();
        let op = unsafe {
            doc.printOperationForPrintInfo_scalingMode_autoRotate(
                Some(&info),
                PDFPrintScalingMode::PageScaleDownToFit,
                true,
                mtm,
            )
        }
        .ok_or("인쇄 작업을 만들 수 없음")?;
        op.setJobTitle(Some(&NSString::from_str(title)));
        op.setShowsPrintPanel(true);
        op.setShowsProgressPanel(true);
        Ok(op.runOperation())
    })
}

#[cfg(not(target_os = "macos"))]
pub fn print_pdf(_bytes: &[u8], _password: Option<&str>, _title: &str) -> Result<bool, String> {
    Err("인쇄는 macOS에서만 된다".into())
}
