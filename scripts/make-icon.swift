// 앱 아이콘(1024×1024): 진한 둥근 사각형 바탕 + "the Sent" 붓글씨 로고(붉은 십자가 t) + "PDF".
//
// 로고 원본(assets/brand/thesent-logo.png)에서 "the Sent"만 쓴다:
// - 흰 붓글씨는 x ≤ 330(그 오른쪽은 "와싱톤중앙장로교회" 글자라 뺀다)
// - 붉은 십자가는 x ≤ 400
// 로고는 원래 어두운 바탕용(흰 글씨)이므로 진한 바탕 위에 그대로 얹는다.
//
// 사용: swift scripts/make-icon.swift assets/brand/thesent-logo.png src-tauri/icons/source/app-icon.png
//       pnpm tauri icon src-tauri/icons/source/app-icon.png   (그 뒤 icons/android·ios 폴더는 지운다)
import AppKit
import CoreGraphics

let args = CommandLine.arguments
let logo = NSBitmapImageRep(data: NSImage(contentsOfFile: args[1])!.tiffRepresentation!)!
let outPath = args[2]

// ── 1) "the Sent"만 골라 RGBA로(미리 곱한 알파) ──
let lw = logo.pixelsWide, lh = logo.pixelsHigh
var rgba = [UInt8](repeating: 0, count: lw * lh * 4)
var (bx0, by0, bx1, by1) = (lw, lh, 0, 0)
for y in 0..<lh {
    for x in 0..<lw {
        guard let c = logo.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
        let isRed = c.redComponent > c.greenComponent + 0.15
        let keep = isRed ? x <= 400 : x <= 330
        guard keep, c.alphaComponent > 0.01 else { continue }
        let a = c.alphaComponent
        let i = (y * lw + x) * 4
        rgba[i] = UInt8(c.redComponent * a * 255)
        rgba[i + 1] = UInt8(c.greenComponent * a * 255)
        rgba[i + 2] = UInt8(c.blueComponent * a * 255)
        rgba[i + 3] = UInt8(a * 255)
        if a > 0.1 { bx0 = min(bx0, x); by0 = min(by0, y); bx1 = max(bx1, x); by1 = max(by1, y) }
    }
}
let cs = CGColorSpace(name: CGColorSpace.sRGB)!
let full = CGImage(width: lw, height: lh, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: lw * 4, space: cs,
                   bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                   provider: CGDataProvider(data: Data(rgba) as CFData)!, decode: nil,
                   shouldInterpolate: true, intent: .defaultIntent)!
let mark = full.cropping(to: CGRect(x: bx0, y: by0, width: bx1 - bx0 + 1, height: by1 - by0 + 1))!

// ── 2) 캔버스와 바탕 ──
let S = 1024
let ctx = CGContext(data: nil, width: S, height: S, bitsPerComponent: 8, bytesPerRow: S * 4, space: cs,
                    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
func rgb(_ r: Double, _ g: Double, _ b: Double, _ a: Double = 1) -> CGColor {
    CGColor(colorSpace: cs, components: [r, g, b, a])!
}
// macOS 아이콘 격자: 824×824 둥근 사각형(반지름 185), 아래 그림자
let tile = CGRect(x: 100, y: 100, width: 824, height: 824)
let tilePath = CGPath(roundedRect: tile, cornerWidth: 185, cornerHeight: 185, transform: nil)
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -12), blur: 28, color: rgb(0, 0, 0, 0.4))
ctx.addPath(tilePath)
ctx.setFillColor(rgb(0.07, 0.07, 0.09))
ctx.fillPath()
ctx.restoreGState()
ctx.saveGState()
ctx.addPath(tilePath)
ctx.clip()
// 진한 남색 기운의 검정: 위가 아주 조금 밝게
let bg = CGGradient(colorsSpace: cs, colors: [rgb(0.13, 0.13, 0.16), rgb(0.04, 0.04, 0.06)] as CFArray, locations: [0, 1])!
ctx.drawLinearGradient(bg, start: CGPoint(x: 0, y: tile.maxY), end: CGPoint(x: 0, y: tile.minY), options: [])
// 십자가 뒤로 은은한 붉은 빛
let glow = CGGradient(colorsSpace: cs, colors: [rgb(0.85, 0.25, 0.12, 0.22), rgb(0.85, 0.25, 0.12, 0)] as CFArray, locations: [0, 1])!
ctx.drawRadialGradient(glow, startCenter: CGPoint(x: 640, y: 640), startRadius: 0,
                       endCenter: CGPoint(x: 640, y: 640), endRadius: 320, options: [])
// 가장자리 얇은 빛 테두리(어두운 Dock에서도 모양이 보이게)
ctx.addPath(CGPath(roundedRect: tile.insetBy(dx: 1.5, dy: 1.5), cornerWidth: 184, cornerHeight: 184, transform: nil))
ctx.setStrokeColor(rgb(1, 1, 1, 0.08))
ctx.setLineWidth(3)
ctx.strokePath()
ctx.restoreGState()

// ── 3) "the Sent" 로고 ──
let markW = 680.0
let markH = markW * Double(mark.height) / Double(mark.width)
let markRect = CGRect(x: (Double(S) - markW) / 2 + 6, y: 470, width: markW, height: markH)
ctx.interpolationQuality = .high
ctx.draw(mark, in: markRect)

// ── 4) "PDF" ──
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(cgContext: ctx, flipped: false)
let font = NSFont.systemFont(ofSize: 230, weight: .heavy)
let attrs: [NSAttributedString.Key: Any] = [
    .font: font,
    .foregroundColor: NSColor(srgbRed: 0.97, green: 0.97, blue: 0.97, alpha: 1),
    .kern: 18,
]
let pdf = NSAttributedString(string: "PDF", attributes: attrs)
let size = pdf.size()
pdf.draw(at: NSPoint(x: (CGFloat(S) - size.width) / 2 + 9, y: 175))
NSGraphicsContext.restoreGraphicsState()
// "PDF" 위 붉은 가는 줄(로고와 글자를 잇는 마디)
let line = CGRect(x: 342, y: 432, width: 340, height: 10)
ctx.saveGState()
ctx.addPath(CGPath(roundedRect: line, cornerWidth: 5, cornerHeight: 5, transform: nil))
ctx.clip()
let red = CGGradient(colorsSpace: cs, colors: [rgb(0.96, 0.42, 0.18), rgb(0.76, 0.14, 0.14)] as CFArray, locations: [0, 1])!
ctx.drawLinearGradient(red, start: CGPoint(x: line.minX, y: 0), end: CGPoint(x: line.maxX, y: 0), options: [])
ctx.restoreGState()

// ── 5) 저장 ──
let rep = NSBitmapImageRep(cgImage: ctx.makeImage()!)
try! FileManager.default.createDirectory(atPath: (outPath as NSString).deletingLastPathComponent,
                                         withIntermediateDirectories: true)
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: outPath))
print("wrote \(outPath)")
