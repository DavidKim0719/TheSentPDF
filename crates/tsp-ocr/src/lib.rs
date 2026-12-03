//! 글자 인식(OCR): macOS Vision(`VNRecognizeTextRequest`)으로 이미지 속 글을 줄·단어 단위로 찾는다.
//!
//! - 기기 안에서만 처리한다(네트워크 없음). 한국어·영어를 함께 인식한다.
//! - 좌표는 이미지 비율(0–1, **왼쪽 위 원점**)로 돌려준다. Vision은 왼쪽 아래 원점이므로 뒤집는다.
//! - 단어 위치는 Vision의 `boundingBoxForRange:error:`로 얻고, 실패하면 줄 상자를 글자 수 비율로 나눈다.

use serde::{Deserialize, Serialize};

/// 비율 사각형 `[x0, y0, x1, y1]`(왼쪽 위 원점).
pub type Box4 = [f32; 4];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrWord {
    pub text: String,
    pub bbox: Box4,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrLine {
    pub text: String,
    pub bbox: Box4,
    /// 0–1.
    pub confidence: f32,
    pub words: Vec<OcrWord>,
}

/// 줄 상자를 단어의 글자 수 비율로 나눈 단어 상자들(공백 포함 위치 기준).
pub fn split_line(text: &str, bbox: Box4) -> Vec<OcrWord> {
    let total = text.chars().count().max(1) as f32;
    let w = bbox[2] - bbox[0];
    let mut out = Vec::new();
    let mut pos = 0usize;
    for (i, part) in text.split(' ').enumerate() {
        if i > 0 {
            pos += 1;
        }
        let n = part.chars().count();
        if n > 0 {
            let x0 = bbox[0] + w * pos as f32 / total;
            let x1 = bbox[0] + w * (pos + n) as f32 / total;
            out.push(OcrWord {
                text: part.to_owned(),
                bbox: [x0, bbox[1], x1, bbox[3]],
            });
        }
        pos += n;
    }
    out
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::{AnyThread, msg_send};
    use objc2_core_foundation::CGRect;
    use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSRange, NSString};
    use objc2_vision::{
        VNImageRequestHandler, VNRecognizeTextRequest, VNRecognizedText, VNRequest,
        VNRequestTextRecognitionLevel,
    };

    use super::{Box4, OcrLine, OcrWord, split_line};

    /// Vision 비율 사각형(왼쪽 아래 원점) → 왼쪽 위 원점.
    fn flip(r: CGRect) -> Box4 {
        let (x, y, w, h) = (
            r.origin.x as f32,
            r.origin.y as f32,
            r.size.width as f32,
            r.size.height as f32,
        );
        [x, 1.0 - (y + h), x + w, 1.0 - y]
    }

    /// 후보 글의 `range`(UTF-16 단위) 부분 상자.
    fn range_box(text: &VNRecognizedText, location: usize, length: usize) -> Option<Box4> {
        let range = NSRange::new(location, length);
        let mut error: *mut NSError = std::ptr::null_mut();
        let obs: Option<Retained<AnyObject>> =
            unsafe { msg_send![text, boundingBoxForRange: range, error: &mut error] };
        let obs = obs?;
        let r: CGRect = unsafe { msg_send![&*obs, boundingBox] };
        let b = flip(r);
        (b[2] > b[0] && b[3] > b[1]).then_some(b)
    }

    fn words_of(text: &VNRecognizedText, s: &str, line: Box4) -> Vec<OcrWord> {
        let mut out = Vec::new();
        let mut utf16_pos = 0usize;
        for (i, part) in s.split(' ').enumerate() {
            if i > 0 {
                utf16_pos += 1;
            }
            let len = part.encode_utf16().count();
            if len > 0 {
                match range_box(text, utf16_pos, len) {
                    Some(b) => out.push(OcrWord {
                        text: part.to_owned(),
                        // 세로는 줄 상자에 맞춰 고르게(단어마다 들쭉날쭉하지 않게)
                        bbox: [b[0], line[1], b[2], line[3]],
                    }),
                    None => return split_line(s, line),
                }
            }
            utf16_pos += len;
        }
        out
    }

    pub fn recognize(image: &[u8], languages: &[&str]) -> Result<Vec<OcrLine>, String> {
        autoreleasepool(|_| {
            let data = NSData::with_bytes(image);
            let options = NSDictionary::new();
            let handler = VNImageRequestHandler::initWithData_options(
                VNImageRequestHandler::alloc(),
                &data,
                &options,
            );
            let request = VNRecognizeTextRequest::new();
            request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
            request.setUsesLanguageCorrection(true);
            let langs: Vec<Retained<NSString>> =
                languages.iter().map(|l| NSString::from_str(l)).collect();
            request.setRecognitionLanguages(&NSArray::from_retained_slice(&langs));
            let as_request: &VNRequest = &request;
            let requests = NSArray::from_slice(&[as_request]);
            handler
                .performRequests_error(&requests)
                .map_err(|e| format!("Vision: {}", e.localizedDescription()))?;
            let mut out = Vec::new();
            let Some(results) = request.results() else {
                return Ok(out);
            };
            for obs in results.iter() {
                let cands = obs.topCandidates(1);
                let Some(best) = cands.firstObject() else {
                    continue;
                };
                let s = best.string().to_string();
                if s.trim().is_empty() {
                    continue;
                }
                let line = flip(unsafe { obs.boundingBox() });
                out.push(OcrLine {
                    words: words_of(&best, &s, line),
                    text: s,
                    bbox: line,
                    confidence: best.confidence(),
                });
            }
            Ok(out)
        })
    }
}

/// 이미지 파일 바이트(PNG·JPEG)에서 글을 찾는다. `languages`는 `"ko-KR"`, `"en-US"` 같은 BCP 47 코드.
pub fn recognize(image: &[u8], languages: &[&str]) -> Result<Vec<OcrLine>, String> {
    #[cfg(target_os = "macos")]
    {
        // 한국어 인식은 macOS 13부터 된다. 그보다 낮으면 영어만으로 다시 시도한다.
        match mac::recognize(image, languages) {
            Err(e) if languages.len() > 1 && languages.contains(&"en-US") => {
                mac::recognize(image, &["en-US"]).map_err(|_| e)
            }
            r => r,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (image, languages);
        Err("글자 인식은 macOS에서만 된다".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_line_by_char_share() {
        let w = split_line("ab cd", [0.0, 0.1, 0.5, 0.2]);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].text, "ab");
        assert!((w[0].bbox[2] - 0.2).abs() < 1e-6);
        assert!((w[1].bbox[0] - 0.3).abs() < 1e-6);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod vision_tests {
    use super::*;

    #[test]
    fn recognizes_korean_and_english_with_word_boxes() {
        let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/corpus/scan-ko-en.jpg");
        let img = std::fs::read(p).unwrap();
        let t = std::time::Instant::now();
        let lines = recognize(&img, &["ko-KR", "en-US"]).unwrap();
        eprintln!("{}ms, {} lines", t.elapsed().as_millis(), lines.len());
        for l in &lines {
            eprintln!("{:.2} {:?} {:?}", l.confidence, l.text, l.bbox);
        }
        let all: String = lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all.contains("Third line in English"), "{all}");
        assert!(all.contains("한글") && all.contains("문단"), "{all}");
        // 위쪽 줄이 먼저, 상자는 0–1 안
        let third = lines.iter().find(|l| l.text.contains("Third")).unwrap();
        assert!(third.bbox.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(third.words.len() >= 6);
        assert!(
            third.words.windows(2).all(|w| w[0].bbox[0] < w[1].bbox[0]),
            "단어는 왼쪽부터"
        );
    }
}
