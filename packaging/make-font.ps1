# Regenerates fonts/noto-sc.ttf — the CJK fallback font bundled with the app.
#
# Why: egui's default fonts (Ubuntu-Light / Hack / NotoEmoji) contain no CJK
# glyphs, so the Chinese UI labels would render as tofu boxes. We bundle a
# *subset* of Noto Sans SC (SIL Open Font License 1.1 — redistributable, unlike
# the proprietary Microsoft YaHei / SimHei) covering exactly the non-ASCII
# characters that appear in src/main.rs. Subsetting keeps the addition to
# ~16 KB instead of shipping a multi-megabyte CJK font.
#
# Requirements:
#   - Python 3 with fonttools:   python -m pip install fonttools
#   - A Noto Sans SC variable font to subset from. Windows ships one at
#     C:\Windows\Fonts\NotoSansSC-VF.ttf. On other systems install Noto Sans SC
#     or pass -SourceFont <path>.
#
# Usage:
#   pwsh packaging/make-font.ps1 [-SourceFont <path-to-NotoSansSC-VF.ttf>]
#
# After running, rebuild the app (cargo build --release) to embed the new font.

param(
    [string]$SourceFont = "C:\Windows\Fonts\NotoSansSC-VF.ttf"
)

$ErrorActionPreference = "Stop"
$root      = Split-Path $PSScriptRoot -Parent
$srcMain   = Join-Path $root "src/main.rs"
$charsFile = Join-Path $root "target/font_chars.txt"
$tmpVf     = Join-Path $root "target/noto_sc_vf.ttf"
$outFont   = Join-Path $root "fonts/noto-sc.ttf"

if (-not (Test-Path $SourceFont)) {
    throw "Source font not found: $SourceFont  (pass -SourceFont <path>)"
}
New-Item -ItemType Directory -Path (Join-Path $root "target") -Force | Out-Null
New-Item -ItemType Directory -Path (Join-Path $root "fonts")  -Force | Out-Null

# 1. Collect every non-ASCII character used in the UI source.
$text = [System.IO.File]::ReadAllText($srcMain)
$seen = @{}
$sb   = New-Object System.Text.StringBuilder
foreach ($ch in $text.ToCharArray()) {
    $code = [int]$ch
    if ($code -gt 127 -and -not $seen.ContainsKey($code)) {
        $seen[$code] = $true
        [void]$sb.Append($ch)
    }
}
$utf8NoBom = New-Object System.Text.UTF8Encoding $false
[System.IO.File]::WriteAllText($charsFile, $sb.ToString(), $utf8NoBom)
Write-Host "Collected $($seen.Count) non-ASCII characters from src/main.rs."

# 2. Subset the variable font down to just those characters.
python -m fontTools.subset $SourceFont --text-file=$charsFile --output-file=$tmpVf
if ($LASTEXITCODE -ne 0) { throw "pyftsubset failed" }

# 3. Instance to a static Regular weight (wght=400). A static TTF is the most
#    compatible format for egui's font backend (ab_glyph).
python -m fontTools.varLib.instancer $tmpVf wght=400 -o $outFont
if ($LASTEXITCODE -ne 0) { throw "varLib.instancer failed" }

# 4. Verify every required character made it into the final font.
$verify = @"
import sys
from fontTools.ttLib import TTFont
font = TTFont(r'$($outFont -replace "'", "''")')
cmap = font.getBestCmap()
chars = open(r'$($charsFile -replace "'", "''")', encoding='utf-8').read()
missing = [c for c in chars if ord(c) not in cmap]
if missing:
    print('MISSING:', ''.join(missing)); sys.exit(1)
print(f'OK: {len(cmap)} glyphs cover all {len(chars)} required characters.')
"@
$verify | python -
if ($LASTEXITCODE -ne 0) { throw "font verification failed" }

$kb = [math]::Round((Get-Item $outFont).Length / 1KB, 1)
Write-Host "Wrote fonts/noto-sc.ttf ($kb KB). Rebuild with: cargo build --release"