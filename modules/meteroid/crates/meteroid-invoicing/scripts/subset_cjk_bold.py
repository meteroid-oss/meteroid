#!/usr/bin/env python3
"""Builds assets/fonts/NotoSansCJK-Bold-Subset.otf: GB 2312, JIS X 0208, Big5 level 1, kana,
punctuation and the bundles' characters, with `locl`; typst sets the rest in Regular. fonttools 4.68.
"""

import hashlib
import subprocess
import sys
import tempfile
import urllib.request
from pathlib import Path

SOURCE = (
    "https://raw.githubusercontent.com/notofonts/noto-cjk/Sans2.004/"
    "Sans/OTF/SimplifiedChinese/NotoSansCJKsc-Bold.otf"
)
SOURCE_SHA256 = "b5f0d1a190a7f9b43c310a8850630af12553df32c4c050543f9059732d9b4c0a"
CRATE = Path(__file__).resolve().parent.parent
OUTPUT = CRATE / "assets" / "fonts" / "NotoSansCJK-Bold-Subset.otf"
RANGES = [(0x3000, 0x30FF), (0x31F0, 0x31FF), (0xFF00, 0xFFEF), (0x2000, 0x206F)]


def decoded(codec: str, leads: range, trails) -> set:
    chars = set()
    for lead in leads:
        for trail in trails:
            try:
                chars.update(bytes([lead, trail]).decode(codec))
            except UnicodeDecodeError:
                pass
    return chars


def characters() -> str:
    chars = decoded("gb2312", range(0xA1, 0xF8), range(0xA1, 0xFF))
    chars |= decoded("euc_jp", range(0xA1, 0xF5), range(0xA1, 0xFF))
    chars |= decoded("big5", range(0xA4, 0xC7), [*range(0x40, 0x7F), *range(0xA1, 0xFF)])
    for low, high in RANGES:
        chars.update(map(chr, range(low, high + 1)))
    for bundle in CRATE.glob("l10n/*/*.ftl"):
        chars.update(c for c in bundle.read_text() if ord(c) > 0x2E7F)
    return "".join(sorted(chars))


def main() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        source = Path(tmp) / "bold.otf"
        text = Path(tmp) / "chars.txt"
        urllib.request.urlretrieve(SOURCE, source)
        digest = hashlib.sha256(source.read_bytes()).hexdigest()
        if digest != SOURCE_SHA256:
            sys.exit(f"{SOURCE}: sha256 {digest}, expected {SOURCE_SHA256}")
        text.write_text(characters())
        subprocess.run(
            [
                sys.executable, "-m", "fontTools.subset", str(source),
                f"--text-file={text}",
                f"--output-file={OUTPUT}",
                "--layout-features=locl,ccmp",
                "--no-hinting",
                "--name-IDs=*",
            ],
            check=True,
        )
    print(f"{OUTPUT.relative_to(CRATE)}: {OUTPUT.stat().st_size:,} bytes")


if __name__ == "__main__":
    main()
