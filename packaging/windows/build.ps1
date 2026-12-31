# Builds Photal for Windows: photal.exe, photal-cli.exe and dist\Photal-Setup.exe.
#   pwsh packaging\windows\build.ps1
# Needs Rust, Git and Inno Setup 6.
$ErrorActionPreference = 'Stop'
$root = Resolve-Path "$PSScriptRoot\..\.."
Set-Location $root
$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?ms)^\[workspace\.package\].*?^version = "([^"]+)"').Groups[1].Value
if (-not $version) { throw 'no version in Cargo.toml' }

# Fonts for the languages the interface's own fonts lack, built into the program (ATTRIBUTION.md, craft-fonts).
$fonts = "$root\target\craft-fonts"
$pin = (Get-Content packaging\craft-fonts.commit -Raw).Trim()
if (-not (Test-Path "$fonts\fonts\manifest.txt")) {
    git init -q $fonts
    git -C $fonts fetch -q --depth 1 https://github.com/storytold/craft-fonts $pin
    git -C $fonts checkout -q FETCH_HEAD
    if ($LASTEXITCODE) { throw 'craft-fonts could not be downloaded' }
}
$env:CRAFT_FONTS_DIR = $fonts
$env:CRAFT_FONTS_REQUIRED = '1'
$env:PHOTAL_REQUIRE_WINRES = '1'

# The commit and the date that About and --version show.
$env:PHOTAL_BUILD_SHA = git rev-parse HEAD
$env:PHOTAL_BUILD_DATE = Get-Date -Format yyyy-MM-dd
cargo build --release --locked -p photal -p photal-cli
if ($LASTEXITCODE) { throw 'the build failed' }

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target" }
$stage = "$root\dist\stage"
Remove-Item $stage -Recurse -Force -ErrorAction Ignore
New-Item -ItemType Directory -Force $stage, "$stage\licenses", "$stage\assets" | Out-Null
Copy-Item "$target\release\photal.exe", "$target\release\photal-cli.exe" $stage
# The AI runtime's own library, when the build brings one.
Get-ChildItem "$target\release" -Filter DirectML.dll | Copy-Item -Destination $stage
Copy-Item free-fonts, library -Destination $stage -Recurse
Copy-Item assets\templates, assets\textures -Destination "$stage\assets" -Recurse
Copy-Item LICENSE-MIT, LICENSE-APACHE, NOTICE, ATTRIBUTION.md -Destination "$stage\licenses"
Copy-Item assets\fonts\OFL-*.txt, assets\icons\LICENSE-*.txt, assets\dict\LICENSE-*.txt, crates\algo\data\LICENSE-*.txt, crates\ui-egui\src\i18n\LICENSE-translations.txt "$stage\licenses"

Get-ChildItem "$fonts\fonts" -Recurse -Filter OFL.txt | ForEach-Object { Copy-Item $_ "$stage\licenses\OFL-$($_.Directory.Name).txt" }

$iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 is not installed' }
& $iscc /Qp "/DAppVersion=$version" "/DSourceDir=$stage" "/DOutputDir=$root\dist" packaging\windows\photal.iss
if ($LASTEXITCODE) { throw 'the installer failed' }
$hash = (Get-FileHash dist\Photal-Setup.exe -Algorithm SHA256).Hash.ToLower()
"$hash  Photal-Setup.exe" | Set-Content dist\Photal-Setup.exe.sha256
"Photal $version  $hash"
