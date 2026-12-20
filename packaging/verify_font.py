"""Verify the bundled font subsets against the source and the chars file.

Hard failures (exit 1):
  1. packaging/font_chars.txt must equal the sorted set of non-ASCII
     characters in src/main.rs — the subset input and the source must not
     drift apart.
  2. Every bundled weight (fonts/noto-sc-400/500/700.ttf) must cover every
     character in font_chars.txt — a missing glyph renders as a tofu box
     because egui's fallback chain (Ubuntu-Light / Hack / NotoEmoji) has no
     CJK or CJK-punctuation glyphs.

Informational only (never fails):
  - glyphs present in a font but not required by the source (the subsetter
    may keep a few extra glyphs),
  - font sizes and weight classes.

Usage: python packaging/verify_font.py
"""

import pathlib
import sys

from fontTools.ttLib import TTFont

ROOT = pathlib.Path(__file__).resolve().parent.parent
SRC = ROOT / "src" / "main.rs"
CHARS = ROOT / "packaging" / "font_chars.txt"
WEIGHTS = ["400", "500", "700"]


def fail(msg: str) -> None:
    print(f"FAIL: {msg}")
    sys.exit(1)


def main() -> None:
    if not SRC.exists():
        fail(f"source not found: {SRC}")
    if not CHARS.exists():
        fail(f"chars file not found: {CHARS} (run: python scripts/make_font_subset.py --chars-only)")

    src_chars = sorted({c for c in SRC.read_text(encoding="utf-8") if ord(c) > 127})
    txt_chars = sorted(set(CHARS.read_text(encoding="utf-8").split()))

    # Hard check 1: the chars file must match the source exactly.
    if txt_chars != src_chars:
        missing = [c for c in src_chars if c not in txt_chars]
        extra = [c for c in txt_chars if c not in src_chars]
        detail = []
        if missing:
            detail.append(f"in source but not in file: {''.join(missing)!r}")
        if extra:
            detail.append(f"in file but not in source: {''.join(extra)!r}")
        fail(f"font_chars.txt drifted from src/main.rs ({'; '.join(detail)}) — "
             "regenerate with: python scripts/make_font_subset.py --chars-only")

    required = set(txt_chars)
    print(f"source non-ASCII chars: {len(src_chars)} (chars file matches)")

    # Hard check 2: every weight covers every required character.
    for tag in WEIGHTS:
        path = ROOT / "fonts" / f"noto-sc-{tag}.ttf"
        if not path.exists():
            fail(f"bundled font missing: {path}")
        font = TTFont(str(path))
        cmap = set(font.getBestCmap().keys())
        missing = sorted(c for c in required if ord(c) not in cmap)
        if missing:
            fail(f"noto-sc-{tag}.ttf is missing {len(missing)} required chars: "
                 f"{''.join(missing)!r} — regenerate with packaging/make-font.ps1")
        extra = sorted(
            ch for ch in map(chr, cmap) if ord(ch) > 127 and ch not in required
        )
        weight_class = font["OS/2"].usWeightClass
        print(
            f"noto-sc-{tag}.ttf: OK — {len(cmap)} cmap entries, "
            f"{font['maxp'].numGlyphs} glyphs, usWeightClass={weight_class}, "
            f"extra glyphs beyond the required set: {''.join(extra) if extra else 'none'}"
        )

    print("font verification passed")


if __name__ == "__main__":
    main()