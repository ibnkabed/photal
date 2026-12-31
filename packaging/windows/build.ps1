# Builds Photal for Windows: photal.exe, photal-cli.exe and dist\Photal-Setup.exe.
#   pwsh packaging\windows\build.ps1
# Needs Rust and Inno Setup 6.
$ErrorActionPreference = 'Stop'
$root = Resolve-Path "$PSScriptRoot\..\.."
Set-Location $root
$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?ms)^\[workspace\.package\].*?^version = "([^"]+)"').Groups[1].Value
if (-not $version) { throw 'no version in Cargo.toml' }

cargo build --release --locked -p photal -p photal-cli
if ($LASTEXITCODE) { throw 'the build failed' }

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target" }
$stage = "$root\dist\stage"
Remove-Item $stage -Recurse -Force -ErrorAction Ignore
New-Item -ItemType Directory -Force $stage, "$stage\licenses" | Out-Null
Copy-Item "$target\release\photal.exe", "$target\release\photal-cli.exe" $stage
# The AI runtime's own library, when the build brings one.
Get-ChildItem "$target\release" -Filter DirectML.dll | Copy-Item -Destination $stage
Copy-Item free-fonts, library -Destination $stage -Recurse
Copy-Item LICENSE-MIT, LICENSE-APACHE, NOTICE, ATTRIBUTION.md -Destination "$stage\licenses"
Copy-Item assets\fonts\OFL-*.txt, assets\icons\LICENSE-*.txt, assets\dict\LICENSE-*.txt, crates\algo\data\LICENSE-*.txt, crates\ui-egui\src\i18n\LICENSE-translations.txt "$stage\licenses"

$iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 is not installed' }
& $iscc /Qp "/DAppVersion=$version" "/DSourceDir=$stage" "/DOutputDir=$root\dist" packaging\windows\photal.iss
if ($LASTEXITCODE) { throw 'the installer failed' }
$hash = (Get-FileHash dist\Photal-Setup.exe -Algorithm SHA256).Hash.ToLower()
"$hash  Photal-Setup.exe" | Set-Content dist\Photal-Setup.exe.sha256
"Photal $version  $hash"
