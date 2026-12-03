// 테스트 코퍼스 생성기 (Phase 1 블랙박스 시나리오와 회귀 테스트용)
// 사용: swift scripts/make-corpus.swift tests/corpus
// 외부 의존성 없이 macOS CoreGraphics·CoreText만 사용한다.

import CoreGraphics
import CoreText
import Foundation

let outDir = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "tests/corpus"
try? FileManager.default.createDirectory(atPath: outDir, withIntermediateDirectories: true)

let a4 = CGRect(x: 0, y: 0, width: 595.28, height: 841.89)

func font(_ name: String, _ size: CGFloat) -> CTFont { CTFontCreateWithName(name as CFString, size, nil) }

/// 위에서부터 줄 단위로 텍스트를 그린다. lines: (텍스트, 글꼴, 크기)
func drawLines(_ ctx: CGContext, _ lines: [(String, String, CGFloat)], top: CGFloat = 780, left: CGFloat = 60) {
    var y = top
    for (text, fontName, size) in lines {
        let attrs: [NSAttributedString.Key: Any] = [
            NSAttributedString.Key(kCTFontAttributeName as String): font(fontName, size),
        ]
        let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: attrs))
        ctx.textPosition = CGPoint(x: left, y: y)
        CTLineDraw(line, ctx)
        y -= size * 1.8
    }
}

func makePDF(_ name: String, pages: Int, _ draw: (CGContext, Int) -> Void) {
    let url = URL(fileURLWithPath: outDir).appendingPathComponent(name) as CFURL
    var box = a4
    let info: [CFString: Any] = [kCGPDFContextTitle: name, kCGPDFContextCreator: "TheSentPDF make-corpus"]
    guard let ctx = CGContext(url, mediaBox: &box, info as CFDictionary) else { fatalError("cannot create \(name)") }
    for i in 0..<pages {
        ctx.beginPDFPage(nil)
        draw(ctx, i)
        ctx.endPDFPage()
    }
    ctx.closePDF()
    print("wrote \(outDir)/\(name) (\(pages) pages)")
}

let ko = "AppleSDGothicNeo-Regular"
let koBold = "AppleSDGothicNeo-Bold"
let en = "Helvetica"

// 1. 기본 문서: 한글·영문 혼합 2페이지 (주석·텍스트 편집·검색 시나리오 공통 입력)
makePDF("basic-ko-en.pdf", pages: 2) { ctx, i in
    if i == 0 {
        drawLines(ctx, [
            ("TheSentPDF 테스트 문서", koBold, 22),
            ("첫 번째 문단입니다. 한글과 English가 섞인 문장입니다.", ko, 13),
            ("두 번째 줄: 이 줄을 수정한 뒤 저장 결과를 비교합니다.", ko, 13),
            ("Third line in English for highlight and search tests.", en, 13),
            ("검색어 후보: 사과, 바나나, apple, banana", ko, 13),
        ])
        ctx.setStrokeColor(CGColor(gray: 0.3, alpha: 1))
        ctx.stroke(CGRect(x: 60, y: 420, width: 200, height: 120))
    } else {
        drawLines(ctx, [
            ("2페이지", koBold, 22),
            ("페이지 삭제·회전·재정렬 시나리오에서 쓰는 페이지입니다.", ko, 13),
            ("Page two, used for page organize scenarios.", en, 13),
        ])
    }
}

// 2. 페이지 관리용: 번호가 큰 글씨로 찍힌 10페이지
makePDF("pages-10.pdf", pages: 10) { ctx, i in
    drawLines(ctx, [("Page \(i + 1)", en, 72), ("\(i + 1)페이지", ko, 36)], top: 600, left: 150)
}

// 3. 성능용: 500페이지 (Phase 2 렌더 목표 검증)
makePDF("long-500.pdf", pages: 500) { ctx, i in
    var lines: [(String, String, CGFloat)] = [("\(i + 1) / 500", koBold, 18)]
    for n in 0..<30 {
        lines.append(("\(i + 1)-\(n + 1) 성능 측정용 본문 줄입니다. The quick brown fox jumps over the lazy dog.", ko, 10))
    }
    drawLines(ctx, lines, top: 800, left: 40)
}
