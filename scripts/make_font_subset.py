"""Regenerate fonts/noto-sc.ttf from a full Noto Sans SC source font.

The bundled font is a small subset covering every CJK string in
src/main.rs; egui renders missing glyphs as tofu/garbled text. After adding
new Chinese UI text to the source, rerun:

    python scripts/make_font_subset.py <path-to-NotoSansSC-Regular.otf>

Full source font (not bundled, ~8 MB): notofonts/noto-cjk repo,
Sans/SubsetOTF/SC/NotoSansSC-Regular.otf.
"""

import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
SRC = ROOT / "src" / "main.rs"
OUT = ROOT / "fonts" / "noto-sc.ttf"
TMP = ROOT / "fonts" / "subset_chars.txt"

if len(sys.argv) != 2:
    sys.exit(__doc__)

chars = sorted(set(re.findall(r"[一-鿿]", SRC.read_text(encoding="utf-8"))))
TMP.write_text("".join(chars), encoding="utf-8")
subprocess.check_call(
    [
        sys.executable,
        "-m",
        "fontTools.subset",
        sys.argv[1],
        f"--text-file={TMP}",
        f"--output-file={OUT}",
        "--no-layout-closure",
    ]
)
TMP.unlink()
print(f"subset {len(chars)} CJK chars -> {OUT}")