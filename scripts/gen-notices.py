#!/usr/bin/env python3
"""앱에 함께 배포하는 오픈소스의 고지문 모으기 → src/legal/notices.json

- Rust: 앱 크레이트(thesentpdf)가 macOS에서 실제로 링크하는 의존성(빌드·개발 의존성 제외).
- npm: 운영 의존성(pnpm licenses list --prod).
- PDFium: vendor/pdfium의 LICENSE(pdfium-binaries)와 PDFium 자체 라이선스.
각 패키지 소스의 LICENSE/COPYING/NOTICE 파일 원문을 넣고, 같은 원문은 한 번만 저장한다.

사용: python3 scripts/gen-notices.py   (릴리스 빌드 전에 실행)
"""
import hashlib
import json
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "src", "legal", "notices.json")
LICENSE_NAMES = ("license", "licence", "copying", "notice", "unlicense")



MIT_TEMPLATE = """Copyright (c) {holders}

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""

BSD3_TEMPLATE = """Copyright (c) {holders}

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.
3. Neither the name of the copyright holder nor the names of its contributors
   may be used to endorse or promote products derived from this software
   without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE."""


def fallback_text(p, collected):
    """소스에 라이선스 파일이 없을 때: 저작자 정보로 표준 원문을 채운다(여러 개 중 고를 수 있으면 MIT)."""
    holders = ", ".join(p.get("authors") or []) or f'the {p["name"]} authors'
    lic = p["license"]
    if "MIT" in lic:
        return MIT_TEMPLATE.format(holders=holders)
    if "BSD-3-Clause" in lic:
        return BSD3_TEMPLATE.format(holders=holders)
    if "MPL-2.0" in lic:
        return next((t for t in collected if t.lstrip().startswith("Mozilla Public License Version 2.0")), None)
    return None


def license_texts(directory):
    """디렉터리 바로 아래의 라이선스 파일 원문들(이름순)."""
    out = []
    try:
        names = sorted(os.listdir(directory))
    except OSError:
        return out
    for n in names:
        if n.lower().startswith(LICENSE_NAMES):
            p = os.path.join(directory, n)
            if os.path.isfile(p):
                with open(p, encoding="utf-8", errors="replace") as f:
                    out.append(f.read().strip())
    return out


def cargo_packages():
    meta = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", "aarch64-apple-darwin"],
            cwd=ROOT,
        )
    )
    pkgs = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    workspace = set(meta["workspace_members"])
    app = next(i for i in workspace if pkgs[i]["name"] == "thesentpdf")
    # 운영 의존성만 따라간다(build·dev 제외).
    seen, stack = set(), [app]
    while stack:
        i = stack.pop()
        if i in seen:
            continue
        seen.add(i)
        for d in nodes[i]["deps"]:
            if any(k["kind"] is None for k in d["dep_kinds"]):
                stack.append(d["pkg"])
    for i in sorted(seen - workspace, key=lambda i: (pkgs[i]["name"], pkgs[i]["version"])):
        p = pkgs[i]
        yield {
            "name": p["name"],
            "version": p["version"],
            "license": p.get("license") or "(파일 참조)",
            "url": p.get("repository") or p.get("homepage") or "",
            "authors": p.get("authors") or [],
            "texts": license_texts(os.path.dirname(p["manifest_path"])),
        }


def npm_packages():
    raw = subprocess.check_output(["pnpm", "licenses", "list", "--prod", "--json"], cwd=ROOT)
    for lic, items in json.loads(raw).items():
        for it in items:
            for version, path in zip(it.get("versions", []), it.get("paths", [])):
                yield {
                    "name": it["name"],
                    "version": version,
                    "license": lic,
                    "url": it.get("homepage") or "",
                    "texts": license_texts(path),
                }


def main():
    tag_file = os.path.join(ROOT, "vendor/pdfium/TAG")
    tag = open(tag_file).read().strip() if os.path.exists(tag_file) else ""
    packages = [
        {
            "name": "pdfium-binaries",
            "version": tag,
            "license": "MIT",
            "url": "https://github.com/bblanchon/pdfium-binaries",
            "texts": license_texts(os.path.join(ROOT, "vendor/pdfium")),
        },
    ]
    # PDFium과 그 안에 든 서드파티: vendor/pdfium/licenses/<이름>.txt (scripts/fetch-pdfium.sh가 받는다)
    lic_dir = os.path.join(ROOT, "vendor/pdfium/licenses")
    if not os.path.isdir(lic_dir):
        sys.exit("vendor/pdfium/licenses가 없음: scripts/fetch-pdfium.sh를 다시 실행하세요")
    for n in sorted(os.listdir(lic_dir)):
        with open(os.path.join(lic_dir, n), encoding="utf-8", errors="replace") as f:
            text = f.read().strip()
        name = os.path.splitext(n)[0]
        packages.append({
            "name": "PDFium" if name == "pdfium" else f"{name} (PDFium)",
            "version": tag if name == "pdfium" else "",
            "license": "",
            "url": "https://pdfium.googlesource.com/pdfium/" if name == "pdfium" else "",
            "texts": [text],
        })
    packages += list(cargo_packages())
    packages += list(npm_packages())

    collected = [t for p in packages for t in p["texts"]]
    for p in packages:
        if not p["texts"]:
            t = fallback_text(p, collected)
            if t:
                p["texts"] = [t.strip()]
        p.pop("authors", None)

    texts, index = [], {}
    missing = []
    for p in packages:
        ids = []
        for t in p.pop("texts"):
            h = hashlib.sha256(t.encode()).hexdigest()
            if h not in index:
                index[h] = len(texts)
                texts.append(t)
            ids.append(index[h])
        p["texts"] = ids
        if not ids:
            missing.append(f'{p["name"]} {p["version"]} ({p["license"]})')

    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "w", encoding="utf-8") as f:
        json.dump({"packages": packages, "texts": texts}, f, ensure_ascii=False, separators=(",", ":"))
    print(f"{len(packages)}개 패키지, 원문 {len(texts)}개 → {os.path.relpath(OUT, ROOT)} ({os.path.getsize(OUT) // 1024} KB)")
    if missing:
        print(f"라이선스 파일이 없는 패키지 {len(missing)}개(라이선스 식별자만 표시):", file=sys.stderr)
        for m in missing:
            print("  " + m, file=sys.stderr)


if __name__ == "__main__":
    main()
