#!/usr/bin/env python3
"""양식(AcroForm) 테스트 PDF를 바이트 단위로 직접 만든다: tests/corpus/form-basic.pdf

외부 라이브러리 없이 만들어 구조를 정확히 통제한다. 들어 있는 것:
- 텍스트: 한 줄(name), 여러 줄(memo), 읽기 전용(id), 계층 이름(addr.city / addr.zip, 최대 5자)
- 체크박스(agree, 외관 Yes/Off), 라디오 묶음(plan: basic/pro, 위젯 두 개)
- 콤보(country), 목록(color)
- 2쪽에도 텍스트 필드 하나(page2)

사용: python3 scripts/make-corpus-form.py
"""

from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "tests/corpus/form-basic.pdf"

objs: dict[int, bytes] = {}


def put(num: int, body: str | bytes) -> None:
    objs[num] = body.encode("latin-1") if isinstance(body, str) else body


def stream(dict_extra: str, data: str) -> bytes:
    b = data.encode("latin-1")
    return f"<< {dict_extra} /Length {len(b)} >>\nstream\n".encode() + b + b"\nendstream"


# 1 Catalog, 2 Pages, 3 Page1, 4 Page1 contents, 5 Helv, 6 ZaDb, 7 Page2, 8 Page2 contents
put(1, "<< /Type /Catalog /Pages 2 0 R /AcroForm 9 0 R >>")
put(2, "<< /Type /Pages /Kids [3 0 R 7 0 R] /Count 2 >>")
put(5, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>")
put(6, "<< /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >>")

labels = [
    (720, "Name"),
    (660, "Memo"),
    (560, "ID"),
    (520, "City"),
    (480, "ZIP"),
    (440, "Agree"),
    (400, "Plan"),
    (360, "Country"),
    (300, "Color"),
]
content = "BT /F1 12 Tf\n" + "".join(f"1 0 0 1 60 {y + 4} Tm ({t}) Tj\n" for y, t in labels) + "ET\n"
put(4, stream("", content))
put(
    3,
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R "
    "/Resources << /Font << /F1 5 0 R >> >> "
    "/Annots [10 0 R 11 0 R 12 0 R 14 0 R 15 0 R 16 0 R 18 0 R 19 0 R 20 0 R 21 0 R] >>",
)
put(8, stream("", "BT /F1 12 Tf 60 704 Td (Page two) Tj ET\n"))
put(
    7,
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 8 0 R "
    "/Resources << /Font << /F1 5 0 R >> >> /Annots [22 0 R] >>",
)

DR = "<< /Font << /Helv 5 0 R /ZaDb 6 0 R >> >>"
put(
    9,
    f"<< /Fields [10 0 R 11 0 R 12 0 R 13 0 R 16 0 R 19 0 R 20 0 R 22 0 R] "
    f"/DR {DR} /DA (/Helv 0 Tf 0 g) >>",
)

WIDGET = "/Type /Annot /Subtype /Widget /F 4"


def text_ap(w: float, h: float, value: str) -> int:
    """기존 값이 있는 텍스트 필드의 외관(생성기마다 다르지만 /Tx BMC 형식이 흔하다)."""
    num = 100 + len([k for k in objs if k >= 100])
    body = f"/Tx BMC q BT /Helv 12 Tf 0 g 2 {h / 2 - 4:.1f} Td ({value}) Tj ET Q EMC\n" if value else "/Tx BMC EMC\n"
    put(num, stream(f"/Type /XObject /Subtype /Form /BBox [0 0 {w} {h}] /Resources << /Font << /Helv 5 0 R >> >>", body))
    return num


# 10 name: 한 줄 텍스트, 필드와 위젯이 합쳐진 형태, 기존 값 있음
ap = text_ap(200, 20, "Kim")
put(10, f"<< {WIDGET} /FT /Tx /T (name) /V (Kim) /DA (/Helv 12 Tf 0 g) /Rect [140 716 340 736] /P 3 0 R /AP << /N {ap} 0 R >> >>")
# 11 memo: 여러 줄(Ff bit 13 = 4096)
put(11, f"<< {WIDGET} /FT /Tx /T (memo) /Ff 4096 /DA (/Helv 10 Tf 0 0 1 rg) /Rect [140 600 400 680] /P 3 0 R >>")
# 12 id: 읽기 전용(Ff bit 1)
ap = text_ap(120, 20, "A-001")
put(12, f"<< {WIDGET} /FT /Tx /T (id) /V (A-001) /Ff 1 /DA (/Helv 12 Tf 0 g) /Rect [140 556 260 576] /P 3 0 R /AP << /N {ap} 0 R >> >>")
# 13 addr: 부모 필드(/FT 상속), 14 city·15 zip 자식
put(13, "<< /T (addr) /FT /Tx /DA (/Helv 11 Tf 0 g) /Kids [14 0 R 15 0 R] >>")
put(14, f"<< {WIDGET} /Parent 13 0 R /T (city) /Rect [140 516 300 536] /P 3 0 R >>")
put(15, f"<< {WIDGET} /Parent 13 0 R /T (zip) /MaxLen 5 /Q 1 /Rect [140 476 220 496] /P 3 0 R >>")
# 16 agree: 체크박스(외관 Yes/Off), 기존 값 Off
on = stream("/Type /XObject /Subtype /Form /BBox [0 0 16 16] /Resources << /Font << /ZaDb 6 0 R >> >>",
            "q 0 g BT /ZaDb 12 Tf 2 3 Td (4) Tj ET Q\n")
off = stream("/Type /XObject /Subtype /Form /BBox [0 0 16 16]", "")
put(30, on)
put(31, off)
put(16, f"<< {WIDGET} /FT /Btn /T (agree) /V /Off /AS /Off /MK << /CA (4) >> /DA (/ZaDb 0 Tf 0 g) "
        f"/Rect [140 436 156 452] /P 3 0 R /AP << /N << /Yes 30 0 R /Off 31 0 R >> >> >>")
# 17은 비움(빈 번호도 있어야 함: 실제 파일처럼)
put(17, "null")
# 19 plan: 라디오(Ff bit 16 = 32768, 15 NoToggleToOff = 16384), 18·21 위젯
put(19, "<< /FT /Btn /T (plan) /Ff 49152 /V /pro /Kids [18 0 R 21 0 R] >>")
for num, state, x in ((18, "basic", 140), (21, "pro", 200)):
    put(32 + (num == 21) * 2, stream("/Type /XObject /Subtype /Form /BBox [0 0 16 16]",
                                      "q 0 g 8 8 m 12 8 l 12 10.2 10.2 12 8 12 c 5.8 12 4 10.2 4 8 c 4 5.8 5.8 4 8 4 c 10.2 4 12 5.8 12 8 c f Q\n"))
    put(33 + (num == 21) * 2, stream("/Type /XObject /Subtype /Form /BBox [0 0 16 16]", ""))
    on_id = 32 + (num == 21) * 2
    as_ = state if state == "pro" else "Off"
    put(num, f"<< {WIDGET} /Parent 19 0 R /AS /{as_} /Rect [{x} 396 {x + 16} 412] /P 3 0 R "
             f"/AP << /N << /{state} {on_id} 0 R /Off {on_id + 1} 0 R >> >> >>")
# 20 country: 콤보(Ff bit 18 = 131072), 내보내기 값과 표시 이름 쌍
put(20, f"<< {WIDGET} /FT /Ch /T (country) /Ff 131072 /Opt [[(KR) (Korea)] [(US) (United States)] [(JP) (Japan)]] "
        f"/V (KR) /DA (/Helv 12 Tf 0 g) /Rect [140 356 300 376] /P 3 0 R >>")
# (country 위젯은 Annots 순서상 21 앞에 있다)
# 23 color: 목록(콤보 아님), 2쪽 필드 22
put(23, f"<< {WIDGET} /FT /Ch /T (color) /Opt [(Red) (Green) (Blue)] /DA (/Helv 12 Tf 0 g) "
        f"/Rect [140 260 260 320] /P 3 0 R >>")
put(22, f"<< {WIDGET} /FT /Tx /T (page2) /DA (/Helv 12 Tf 0 g) /Rect [140 700 340 720] /P 7 0 R >>")

# color(23)를 페이지 1 주석과 필드 목록에 넣는다
objs[3] = objs[3].replace(b"21 0 R]", b"21 0 R 23 0 R]")
objs[9] = objs[9].replace(b"22 0 R]", b"22 0 R 23 0 R]")

out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
size = max(objs) + 1
offsets = {}
for num in sorted(objs):
    offsets[num] = len(out)
    out += f"{num} 0 obj\n".encode() + objs[num] + b"\nendobj\n"
xref = len(out)
out += f"xref\n0 {size}\n".encode()
out += b"0000000000 65535 f \n"
for num in range(1, size):
    if num in offsets:
        out += f"{offsets[num]:010d} 00000 n \n".encode()
    else:
        out += b"0000000000 65535 f \n"
out += f"trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
OUT.write_bytes(out)
print(f"{OUT} ({len(out)} bytes)")
