<#
.SYNOPSIS
  Builds VibeFlow on Windows: interface, programs, portable archive, installer.

.EXAMPLE
  scripts\build.ps1                    # release programs + packages in dist\windows
  scripts\build.ps1 -Configuration Debug -NoPackage
  scripts\build.ps1 -Test              # runs the tests first
#>
param(
    [ValidateSet('Release', 'Debug')][string]$Configuration = 'Release',
    [switch]$Test,
    [switch]$SkipUi,
    [switch]$NoDesktop,
    [switch]$NoPackage,
    # Makes the packages again from the programs already built.
    [switch]$PackageOnly
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Invoke-Step([string]$Title, [scriptblock]$Action) {
    Write-Host "==> $Title" -ForegroundColor Cyan
    $watch = [Diagnostics.Stopwatch]::StartNew()
    & $Action
    if ($LASTEXITCODE -ne 0) { throw "$Title failed (exit code $LASTEXITCODE)" }
    Write-Host ("    {0:mm\:ss}" -f $watch.Elapsed)
}

if ($PackageOnly) { $SkipUi = $true }
foreach ($tool in 'cargo', 'trunk') {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { throw "$tool is missing. See docs\BUILD_WINDOWS.md" }
}
$global:LASTEXITCODE = 0
$release = $Configuration -eq 'Release'
$flags = @(if ($release) { '--release' })
# CARGO_TARGET_DIR puts the build elsewhere, for example on a faster disk.
$base = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
$target = Join-Path $base $Configuration.ToLower()

if ($Test) { Invoke-Step 'Tests' { cargo test --workspace --exclude vibeflow-desktop } }
if (-not $SkipUi) {
    # The interface is always built with its release profile: the debug one is ten times larger.
    Invoke-Step 'Interface (WebAssembly)' { Push-Location crates\frontend\vibeflow-ui; try { trunk build --release } finally { Pop-Location } }
}
if (-not (Test-Path dist\ui\index.html)) { throw 'dist\ui is empty: run without -SkipUi' }
# rust-embed reads dist\ui at compile time, and cargo does not see its changes.
if (-not $PackageOnly) {
    (Get-Item crates\server\vibeflow-server\src\ui.rs).LastWriteTime = Get-Date
    Invoke-Step 'Server' { cargo build @flags -p vibeflow-server }
    if (-not $NoDesktop) { Invoke-Step 'Desktop application' { cargo build @flags -p vibeflow-desktop } }
}
if ($NoPackage -or -not $release -or $NoDesktop) { Write-Host "Programs: $target"; return }

$version = ((cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages | Where-Object name -eq 'vibeflow-server').version
$out = Join-Path $root 'dist\windows'
$name = "VibeFlow-$version-windows-x64"
$stage = Join-Path $out $name
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item "$target\vibeflow.exe", "$target\vibeflow-desktop.exe", LICENSE, NOTICE, packaging\windows\README.txt $stage
Copy-Item crates\apps\vibeflow-desktop\icons\icon.ico "$stage\vibeflow.ico"

$makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
if (-not $makensis) { $makensis = "${env:ProgramFiles(x86)}\NSIS\makensis.exe" }
if (Test-Path $makensis) {
    Invoke-Step 'Installer' { & $makensis /V2 /INPUTCHARSET UTF8 "/DVERSION=$version" "/DSTAGE=$stage" "/DOUTFILE=$out\$name-setup.exe" packaging\windows\installer.nsi }
} else {
    Write-Warning 'NSIS is missing: no installer. https://nsis.sourceforge.io'
}

# The "data" folder makes the copy portable.
New-Item -ItemType Directory -Force "$stage\data" | Out-Null
Set-Content "$stage\data\README.txt" 'The data of the portable version is written here.'
Compress-Archive -Path $stage -DestinationPath "$out\$name-portable.zip" -Force
$sums = Get-ChildItem "$out\$name-setup.exe", "$out\$name-portable.zip" -File -ErrorAction SilentlyContinue | ForEach-Object {
    '{0}  {1}' -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.Name
}
# Unix line endings: "sha256sum -c" refuses the others.
Set-Content "$out\SHA256SUMS.txt" (($sums -join "`n") + "`n") -NoNewline
Get-ChildItem $out -File | Select-Object Name, @{ n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } } | Format-Table
