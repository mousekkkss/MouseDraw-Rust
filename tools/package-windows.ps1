$ErrorActionPreference = 'Stop'
$metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) {throw 'Invalid workspace'}
$version = ($metadata.packages | Where-Object name -eq 'mousedraw-windows').version
if ($version -notmatch '^\d+\.\d+\.\d+(-[a-zA-Z0-9.-]+)?$') {throw 'Invalid version'}
$exe = 'target\release\MouseDraw-Rust.exe'
if (-not (Test-Path -LiteralPath $exe)) {throw 'Missing native executable'}
& {
    param([string]$expected)
    . (Join-Path $PSScriptRoot 'update-mousedraw.ps1')
    Assert-MdWindowsPe -File 'target/release/MouseDraw-Rust.exe' -Version $expected -Preview
} $version
New-Item -ItemType Directory -Path out -Force | Out-Null
Copy-Item -LiteralPath $exe -Destination out
Compress-Archive -LiteralPath $exe -DestinationPath 'out\MouseDraw-Rust-Windows-x64-portable.zip'
$compiler = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
if (-not (Test-Path -LiteralPath $compiler)) {
    $compiler = (Get-Command ISCC.exe -ErrorAction Stop).Source
}
& $compiler "/DAppVersion=$version" tools\preview.iss
if ($LASTEXITCODE -ne 0) {throw 'Installer failed'}
$hashes = Get-ChildItem -File -LiteralPath out | Sort-Object Name | ForEach-Object {
    $sha = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    "$sha  $($_.Name)"
}
$hashes | Set-Content -LiteralPath 'out\Windows-SHA256SUMS.txt' -Encoding ascii
