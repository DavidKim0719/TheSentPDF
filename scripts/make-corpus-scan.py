#!/usr/bin/env python3
"""스캔 문서 흉내: tests/corpus/basic-ko-en.pdf 1쪽을 150dpi JPEG로 만들고(macOS sips),
그 이미지 한 장만 든 PDF를 쓴다(글자 층 없음). OCR 테스트용.

결과: tests/corpus/scan-ko-en.jpg, tests/corpus/scan-ko-en.pdf
사용: python3 scripts/make-corpus-scan.py
"""
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "tests/corpus/basic-ko-en.pdf"
JPG = ROOT / "tests/corpus/scan-ko-en.jpg"
PDF = ROOT / "tests/corpus/scan-ko-en.pdf"

# 원본 페이지 크기(pt)
PW, PH = (float(v) for v in re.search(rb"MediaBox *\[0 0 ([\d.]+) ([\d.]+)\]", SRC.read_bytes()).groups())

with tempfile.TemporaryDirectory() as d:
    png = Path(d) / "p.png"
    # sips는 PDF 첫 쪽을 72dpi 기준 크기로 그린다 → 150dpi에 맞게 키운다
    subprocess.run(["sips", "-s", "format", "png", "-s", "dpiWidth", "150", "-s", "dpiHeight", "150",
                    str(SRC), "--out", str(png)], check=True, capture_output=True)
    subprocess.run(["sips", "--resampleWidth", str(round(PW * 150 / 72)), str(png)], check=True, capture_output=True)
    subprocess.run(["sips", "-s", "format", "jpeg", "-s", "formatOptions", "80", str(png), "--out", str(JPG)],
                   check=True, capture_output=True)

jpg = JPG.read_bytes()
# JPEG 크기(SOF0/SOF2)
i, w, h = 2, 0, 0
while i < len(jpg):
    if jpg[i] != 0xFF:
        i += 1
        continue
    marker = jpg[i + 1]
    seglen = int.from_bytes(jpg[i + 2:i + 4], "big")
    if marker in (0xC0, 0xC2):
        h = int.from_bytes(jpg[i + 5:i + 7], "big")
        w = int.from_bytes(jpg[i + 7:i + 9], "big")
        break
    i += 2 + seglen

content = b"q %.2f 0 0 %.2f 0 0 cm /Im0 Do Q\n" % (PW, PH)
objs = {
    1: b"<< /Type /Catalog /Pages 2 0 R >>",
    2: b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    3: b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 %.2f %.2f] /Contents 4 0 R /Resources << /XObject << /Im0 5 0 R >> >> >>" % (PW, PH),
    4: b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
    5: b"<< /Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length %d >>\nstream\n"
    % (w, h, len(jpg)) + jpg + b"\nendstream",
}
out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
offsets = {}
for n in sorted(objs):
    offsets[n] = len(out)
    out += b"%d 0 obj\n" % n + objs[n] + b"\nendobj\n"
xref = len(out)
out += b"xref\n0 6\n0000000000 65535 f \n" + b"".join(b"%010d 00000 n \n" % offsets[n] for n in range(1, 6))
out += b"trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % xref
PDF.write_bytes(out)
print(f"{PDF} ({len(out)} bytes, image {w}x{h})")
