<#
.SYNOPSIS
  Checks the Windows packages of dist\windows for real: portable version, installation, removal.

  The programs run with their own data folder under target\essai-paquets: the data of the user is never opened.
  It stops if VibeFlow is already installed, so that nothing of the user is replaced or removed.

.EXAMPLE
  scripts\test_packages.ps1 -Log target\test-packages.log
#>
param([string]$Log = 'target\test-packages.log')
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$script:bad = 0
Set-Content $Log "Packages checked on $(Get-Date -Format s), $([Environment]::OSVersion.VersionString)"
function Say([string]$Text) { Write-Host $Text; Add-Content $Log $Text }
function Check([string]$Title, [bool]$Ok) { if (-not $Ok) { $script:bad++ }; Say ("{0}  {1}" -f $(if ($Ok) { 'OK  ' } else { 'FAIL' }), $Title) }
function Listing([string]$Dir) {
    if (-not (Test-Path $Dir)) { return 'absent' }
    (Get-ChildItem $Dir -Recurse -Force -File | Sort-Object FullName | ForEach-Object { "$($_.FullName)|$($_.Length)|$($_.LastWriteTimeUtc.Ticks)" }) -join "`n"
}

# Starts the desktop application, asks its server, takes a picture of the window, stops it.
function Test-Desktop([string]$Exe, [string]$Data, [string[]]$Arguments, [string]$Picture) {
    $start = @{ FilePath = $Exe; PassThru = $true }
    if ($Arguments) { $start.ArgumentList = $Arguments }
    $p = Start-Process @start
    try {
        $port = Join-Path $Data 'desktop-port'
        $address = $null
        foreach ($i in 1..60) {
            Start-Sleep 1
            if ($p.HasExited) { break }
            if (-not (Test-Path $port)) { continue }
            $address = "http://127.0.0.1:$((Get-Content $port -Raw).Trim())"
            try { if ((Invoke-WebRequest "$address/api/v1/ping" -UseBasicParsing -TimeoutSec 5).StatusCode -eq 200) { break } } catch { $address = $null }
        }
        Check 'the application starts and its server answers' ([bool]$address)
        if (-not $address) { return }
        $page = (Invoke-WebRequest "$address/" -UseBasicParsing -TimeoutSec 10).Content
        Check 'the interface is inside the program' ($page -match 'vibeflow-ui-[0-9a-f]+\.js')
        $listen = Get-NetTCPConnection -State Listen -OwningProcess $p.Id | Select-Object -ExpandProperty LocalAddress -Unique
        Check 'it listens on this computer only' (($listen -join ',') -eq '127.0.0.1')
        Check 'the database is in the expected folder' (@(Get-ChildItem $Data -Filter '*.sqlite').Count -gt 0)
        Start-Sleep 6
        & "$PSScriptRoot\capture_window.ps1" -ProcessId $p.Id -Out $Picture
        Check "picture of the window: $Picture" (Test-Path $Picture)
    } finally {
        if (-not $p.HasExited) { Stop-Process -Id $p.Id; $p.WaitForExit(10000) | Out-Null }
    }
}

# The packages of older versions can stay in the folder: the last ones are checked.
$setup = Get-ChildItem dist\windows\*-setup.exe | Sort-Object LastWriteTime | Select-Object -Last 1
$zip = Get-ChildItem dist\windows\*-portable.zip | Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $setup -or -not $zip) { throw 'Run scripts\build.ps1 first' }
$work = Join-Path $root 'target\essai-paquets'
if (Test-Path $work) { Remove-Item -Recurse -Force $work }
New-Item -ItemType Directory $work | Out-Null

foreach ($line in Get-Content dist\windows\SHA256SUMS.txt) {
    $sum, $name = $line -split '  ', 2
    Check "checksum of $name" ((Get-FileHash "dist\windows\$name").Hash -eq $sum)
}

Say '--- Portable version'
Expand-Archive $zip.FullName $work
$portable = (Get-ChildItem $work -Directory | Select-Object -First 1).FullName
Test-Desktop "$portable\vibeflow-desktop.exe" "$portable\data" @() "$work\portable.png"

Say '--- Installer'
$dir = Join-Path $env:LOCALAPPDATA 'Programs\VibeFlow'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\VibeFlow'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'VibeFlow\VibeFlow.lnk'
$desktop = Join-Path ([Environment]::GetFolderPath('Desktop')) 'VibeFlow.lnk'
if ((Test-Path $dir) -or (Test-Path $key) -or (Test-Path $desktop)) { throw 'VibeFlow is already installed: the installer is not tested' }
$user = Join-Path $env:APPDATA 'VibeFlow'
$before = Listing $user
$i = Start-Process $setup.FullName '/S' -PassThru -Wait
Check "silent installation (code $($i.ExitCode))" ($i.ExitCode -eq 0)
Check 'programs, licence and notice' (@('vibeflow.exe', 'vibeflow-desktop.exe', 'LICENSE', 'NOTICE', 'README.txt', 'uninstall.exe' | Where-Object { -not (Test-Path "$dir\$_") }).Count -eq 0)
Check 'Start menu and desktop shortcuts' ((Test-Path $menu) -and (Test-Path $desktop))
Check 'listed in the Windows applications' ((Get-ItemProperty $key -ErrorAction SilentlyContinue).DisplayName -eq 'VibeFlow')
if (Test-Path "$dir\vibeflow-desktop.exe") {
    Test-Desktop "$dir\vibeflow-desktop.exe" "$work\installed" @('--data-dir', "`"$work\installed`"") "$work\installed.png"
    Check 'the server program runs' ((& "$dir\vibeflow.exe" --version) -match '^vibeflow \d')
    # The uninstaller copies itself to a temporary folder unless _? is given: -Wait needs it.
    $u = Start-Process "$dir\uninstall.exe" '/S' -PassThru -Wait
    foreach ($n in 1..30) { if (-not (Test-Path $dir)) { break }; Start-Sleep 1 }
    Check "silent removal (code $($u.ExitCode))" (-not (Test-Path $dir))
    Check 'shortcuts and registry entry removed' (-not ((Test-Path $menu) -or (Test-Path $desktop) -or (Test-Path $key)))
}
Check 'the data folder of the user did not change' ((Listing $user) -eq $before)
Say "RESULT: $($script:bad) failure(s)"
exit $script:bad
