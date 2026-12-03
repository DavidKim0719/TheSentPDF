// 텍스트·이미지 편집(Phase 6) 시각 비교용 코퍼스: tests/corpus/edit/*.pdf 20개.
// 사용: swift scripts/make-corpus-edit.swift tests/corpus/edit
// 글꼴(세리프·산세리프·고정폭·한글 고딕·명조), 크기, 색, 굵기, 이미지 유무를 바꿔 가며 단일 열 문서를 만든다.

import CoreGraphics
import CoreText
import Foundation

let outDir = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "tests/corpus/edit"
try? FileManager.default.createDirectory(atPath: outDir, withIntermediateDirectories: true)

let a4 = CGRect(x: 0, y: 0, width: 595.28, height: 841.89)
let letter = CGRect(x: 0, y: 0, width: 612, height: 792)

func ctFont(_ name: String, _ size: CGFloat) -> CTFont { CTFontCreateWithName(name as CFString, size, nil) }

func draw(_ ctx: CGContext, _ text: String, _ fontName: String, _ size: CGFloat, x: CGFloat, y: CGFloat,
          color: CGColor = CGColor(gray: 0, alpha: 1)) {
    let attrs: [NSAttributedString.Key: Any] = [
        NSAttributedString.Key(kCTFontAttributeName as String): ctFont(fontName, size),
        NSAttributedString.Key(kCTForegroundColorAttributeName as String): color,
    ]
    let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: attrs))
    ctx.textPosition = CGPoint(x: x, y: y)
    CTLineDraw(line, ctx)
}

/// 색 띠 그림(이미지 객체로 들어간다).
func gradientImage(_ w: Int, _ h: Int, seed: Int) -> CGImage {
    let cs = CGColorSpaceCreateDeviceRGB()
    let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: cs,
                        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    for x in 0..<w {
        let t = CGFloat(x) / CGFloat(w)
        ctx.setFillColor(CGColor(red: t, green: CGFloat((seed * 37) % 100) / 100, blue: 1 - t, alpha: 1))
        ctx.fill(CGRect(x: x, y: 0, width: 1, height: h))
    }
    ctx.setFillColor(CGColor(gray: 1, alpha: 1))
    ctx.fillEllipse(in: CGRect(x: w / 4, y: h / 4, width: w / 2, height: h / 2))
    return ctx.makeImage()!
}

struct Spec {
    let name: String
    let title: String
    let titleFont: String
    let body: [String]
    let bodyFont: String
    let size: CGFloat
    let color: CGColor
    let image: Bool
    let box: CGRect
}

let black = CGColor(gray: 0, alpha: 1)
let navy = CGColor(red: 0.1, green: 0.15, blue: 0.45, alpha: 1)
let maroon = CGColor(red: 0.5, green: 0.1, blue: 0.1, alpha: 1)

let en = [
    "The quick brown fox jumps over the lazy dog.",
    "Editing one line should not move the lines around it.",
    "Numbers 0123456789 and punctuation: (a), [b], {c}; d!",
    "This paragraph is a single column of plain body text.",
    "The final line ends the paragraph without hyphenation.",
]
let ko = [
    "다람쥐 헌 쳇바퀴에 타고파. 한글 한 줄을 고쳐 봅니다.",
    "한 줄을 고쳐도 주변 줄의 위치는 바뀌지 않아야 합니다.",
    "숫자 0123456789와 문장 부호: (가), [나], {다}; 라!",
    "이 문단은 한 단으로 된 평범한 본문입니다.",
    "마지막 줄로 문단을 마칩니다. English mixed 문장.",
]

var specs: [Spec] = []
let latin: [(String, String, String)] = [
    ("times", "TimesNewRomanPS-BoldMT", "TimesNewRomanPSMT"),
    ("arial", "Arial-BoldMT", "ArialMT"),
    ("helvetica", "Helvetica-Bold", "Helvetica"),
    ("courier", "CourierNewPS-BoldMT", "CourierNewPSMT"),
    ("georgia", "Georgia-Bold", "Georgia"),
    ("verdana", "Verdana-Bold", "Verdana"),
    ("times-italic", "TimesNewRomanPS-BoldItalicMT", "TimesNewRomanPS-ItalicMT"),
    ("arial-small", "Arial-BoldMT", "ArialMT"),
    ("georgia-large", "Georgia-Bold", "Georgia"),
    ("helvetica-color", "Helvetica-Bold", "Helvetica"),
]
for (i, (n, t, b)) in latin.enumerated() {
    let size: CGFloat = n.hasSuffix("small") ? 9 : n.hasSuffix("large") ? 18 : 12
    specs.append(Spec(name: "en-\(n).pdf", title: "Sample \(n) document", titleFont: t, body: en, bodyFont: b,
                      size: size, color: n.hasSuffix("color") ? navy : black, image: i % 3 == 0,
                      box: i % 2 == 0 ? a4 : letter))
}
let korean: [(String, String, String)] = [
    ("gothic", "AppleSDGothicNeo-Bold", "AppleSDGothicNeo-Regular"),
    ("gothic-medium", "AppleSDGothicNeo-Bold", "AppleSDGothicNeo-Medium"),
    ("myungjo", "AppleMyungjo", "AppleMyungjo"),
    ("applegothic", "AppleGothic", "AppleGothic"),
    ("gothic-small", "AppleSDGothicNeo-Bold", "AppleSDGothicNeo-Regular"),
    ("gothic-large", "AppleSDGothicNeo-Bold", "AppleSDGothicNeo-Regular"),
    ("gothic-color", "AppleSDGothicNeo-Bold", "AppleSDGothicNeo-Regular"),
    ("myungjo-image", "AppleMyungjo", "AppleMyungjo"),
    ("gothic-light", "AppleSDGothicNeo-SemiBold", "AppleSDGothicNeo-Light"),
    ("mixed", "AppleSDGothicNeo-Bold", "AppleSDGothicNeo-Regular"),
]
for (i, (n, t, b)) in korean.enumerated() {
    let size: CGFloat = n.hasSuffix("small") ? 9 : n.hasSuffix("large") ? 18 : 12
    let body = n == "mixed" ? zip(ko, en).flatMap { [$0, $1] } : ko
    specs.append(Spec(name: "ko-\(n).pdf", title: "\(n) 견본 문서", titleFont: t, body: body, bodyFont: b,
                      size: size, color: n.hasSuffix("color") ? maroon : black,
                      image: n.hasSuffix("image") || i % 4 == 1, box: i % 2 == 0 ? a4 : letter))
}

for (i, s) in specs.enumerated() {
    let url = URL(fileURLWithPath: outDir).appendingPathComponent(s.name) as CFURL
    var box = s.box
    let info: [CFString: Any] = [kCGPDFContextTitle: s.name, kCGPDFContextCreator: "TheSentPDF make-corpus-edit"]
    let ctx = CGContext(url, mediaBox: &box, info as CFDictionary)!
    ctx.beginPDFPage(nil)
    var y = box.height - 72
    draw(ctx, s.title, s.titleFont, s.size * 1.8, x: 60, y: y)
    y -= s.size * 3.2
    if s.image {
        ctx.draw(gradientImage(240, 120, seed: i), in: CGRect(x: 60, y: y - 120, width: 240, height: 120))
        y -= 150
    }
    for line in s.body {
        draw(ctx, line, s.bodyFont, s.size, x: 60, y: y, color: s.color)
        y -= s.size * 1.5
    }
    ctx.endPDFPage()
    ctx.closePDF()
    print("wrote \(outDir)/\(s.name)")
}
