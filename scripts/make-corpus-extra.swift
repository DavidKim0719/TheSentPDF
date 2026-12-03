// 추가 테스트 PDF: 목차가 있는 문서. 기본 코퍼스(make-corpus.swift) 다음에 실행한다.
//   swift scripts/make-corpus-extra.swift tests/corpus
import Foundation
import PDFKit

let dir = URL(fileURLWithPath: CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "tests/corpus")
guard let doc = PDFDocument(url: dir.appendingPathComponent("pages-10.pdf")) else { fatalError("pages-10.pdf 필요") }

let root = PDFOutline()
func item(_ title: String, _ page: Int) -> PDFOutline {
    let o = PDFOutline()
    o.label = title
    o.destination = PDFDestination(page: doc.page(at: page)!, at: CGPoint(x: 0, y: 842))
    return o
}
let part1 = item("1부: 시작", 0)
part1.insertChild(item("1장 개요", 1), at: 0)
part1.insertChild(item("2장 Details", 3), at: 1)
let part2 = item("2부: 끝", 6)
part2.insertChild(item("부록", 9), at: 0)
root.insertChild(part1, at: 0)
root.insertChild(part2, at: 1)
doc.outlineRoot = root

let out = dir.appendingPathComponent("outline-10.pdf")
guard doc.write(to: out) else { fatalError("쓰기 실패") }
print("wrote \(out.path)")
// 이어서 셸에서:
//   qpdf tests/corpus/basic-ko-en.pdf --rotate=+90:1 tests/corpus/rotated-90.pdf
//   qpdf --empty --pages tests/corpus/long-500.pdf tests/corpus/long-500.pdf -- tests/corpus/long-1000.pdf
