from fontTools.ttLib import TTFont

font_path = r"D:\Document\Project\BasaltMonitor\target\noto_sc.ttf"
chars_path = r"D:\Document\Project\BasaltMonitor\packaging\font_chars.txt"

f = TTFont(font_path)
cmap = f.getBestCmap()
with open(chars_path, encoding="utf-8") as fh:
    chars = fh.read()

missing = [c for c in chars if ord(c) not in cmap]
print("glyphs in font:", f["maxp"].numGlyphs)
print("cmap entries:", len(cmap))
print("required chars:", len(chars))
print("missing chars:", missing if missing else "NONE")
print("has fvar:", "fvar" in f)
print("has glyf:", "glyf" in f)
print("OS/2 usWeightClass:", f["OS/2"].usWeightClass)
print("tables:", sorted(f.keys()))