# Regenerates the bundled Noto Sans SC subsets — fonts/noto-sc-{400,500,700}.ttf
# plus packaging/font_chars.txt.
#
# Why: egui's default fonts (Ubuntu-Light / Hack / NotoEmoji) contain no CJK
# glyphs, so the Chinese UI labels would render as tofu boxes. We bundle
# *subsets* of Noto Sans SC (SIL Open Font License 1.1 — redistributable,
# unlike the proprietary Microsoft YaHei / SimHei) covering every non-ASCII
# character that appears in src/main.rs (ideographs AND UI punctuation such
# as the em-dash the card shows for unknown rates). Subsetting keeps the
# addition to ~36 KB per weight instead of shipping a multi-megabyte CJK font.
#
# Requirements:
#   - Python 3 with fonttools:   python -m pip install fonttools
#   - The three static source fonts NotoSansSC-{Regular,Medium,Bold}.otf
#     (~8 MB each, not bundled). From the notofonts/noto-cjk repo:
#     Sans/OTF/SimplifiedChinese/. Point -SourceDir at the directory that
#     holds them.
#
# Usage:
#   pwsh packaging/make-font.ps1 -SourceDir <dir-with-the-three-otf-files>
#
# After running, rebuild the app (cargo build --release) to embed the fonts.

param(
    [Parameter(Mandatory = $true)]
    [string]$SourceDir
)

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$subset = Join-Path $root "scripts/make_font_subset.py"

$weights = @(
    @{ Tag = "400"; Source = "NotoSansSC-Regular.otf" },
    @{ Tag = "500"; Source = "NotoSansSC-Medium.otf" },
    @{ Tag = "700"; Source = "NotoSansSC-Bold.otf" }
)

foreach ($w in $weights) {
    $src = Join-Path $SourceDir $w.Source
    if (-not (Test-Path $src)) {
        throw "Source font not found: $src"
    }
    python $subset $src $w.Tag
    if ($LASTEXITCODE -ne 0) { throw "subset failed for weight $($w.Tag)" }
}

# Regenerate the chars file (the subset input contract) from the source.
python $subset --chars-only
if ($LASTEXITCODE -ne 0) { throw "chars file generation failed" }

# Verify every bundled weight covers every required character.
python (Join-Path $PSScriptRoot "verify_font.py")
if ($LASTEXITCODE -ne 0) { throw "font verification failed" }

foreach ($w in $weights) {
    $f = Get-Item (Join-Path $root "fonts/noto-sc-$($w.Tag).ttf")
    Write-Host ("fonts/noto-sc-{0}.ttf: {1} KB" -f $w.Tag, [math]::Round($f.Length / 1KB, 1))
}
Write-Host "Rebuild with: cargo build --release"