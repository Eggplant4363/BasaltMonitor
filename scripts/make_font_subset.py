"""Regenerate the bundled Noto Sans SC subsets from full source fonts.

Why: egui's default fonts (Ubuntu-Light / Hack / NotoEmoji) contain no CJK
glyphs, so the Chinese UI labels render as tofu boxes. We bundle *subsets*
of Noto Sans SC (SIL Open Font License 1.1 — redistributable, unlike the
proprietary Microsoft YaHei / SimHei).

The app bundles three static weights — fonts/noto-sc-400.ttf (Regular),
noto-sc-500.ttf (Medium) and noto-sc-700.ttf (Bold) — so every weight the
panel can select has real glyphs.

Every non-ASCII character in src/main.rs is subset into each weight, not
just the CJK ideographs: the UI also renders punctuation and symbols that
live in UI strings (e.g. the em-dash "—" the card shows for unknown
rates). Over-including a few comment-only symbols costs almost nothing and
keeps the contract simple: "the font covers every non-ASCII character in
the source".

Usage:
    python scripts/make_font_subset.py <path-to-NotoSansSC-Weight.otf> <tag>

    <tag> names the output fonts/noto-sc-<tag>.ttf and is required — the
    bundled fonts are per-weight; an untagged single font is no longer
    produced.

    python scripts/make_font_subset.py --chars-only

    Writes packaging/font_chars.txt (the sorted non-ASCII character set
    the subsets are built from) without subsetting any font.

Full source fonts (not bundled, ~8 MB each): notofonts/noto-cjk repo,
Sans/OTF/SimplifiedChinese/NotoSansSC-<Weight>.otf, or the static
NotoSansSC-{Regular,Medium,Bold}.otf files. packaging/make-font.ps1
drives all three weights plus the chars file in one go.
"""

import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
SRC = ROOT / "src" / "main.rs"
CHARS_OUT = ROOT / "packaging" / "font_chars.txt"


def collect_chars() -> list[str]:
    """Every non-ASCII character in the source, sorted by code point."""
    text = SRC.read_text(encoding="utf-8")
    return sorted({c for c in text if ord(c) > 127})


def main() -> None:
    if len(sys.argv) == 2 and sys.argv[1] == "--chars-only":
        chars = collect_chars()
        CHARS_OUT.write_text("\n".join(chars) + "\n", encoding="utf-8")
        print(f"wrote {len(chars)} characters -> {CHARS_OUT}")
        return

    if len(sys.argv) != 3:
        sys.exit(__doc__)
    source, tag = sys.argv[1], sys.argv[2]
    out = ROOT / "fonts" / f"noto-sc-{tag}.ttf"
    tmp = ROOT / "fonts" / "subset_chars.txt"

    chars = collect_chars()
    tmp.write_text("".join(chars), encoding="utf-8")
    subprocess.check_call(
        [
            sys.executable,
            "-m",
            "fontTools.subset",
            source,
            f"--text-file={tmp}",
            f"--output-file={out}",
            "--no-layout-closure",
        ]
    )
    tmp.unlink()
    print(f"subset {len(chars)} chars -> {out}")


if __name__ == "__main__":
    main()