<#
.SYNOPSIS
  Saves the picture of the main window of one process (used to check the desktop application).
.EXAMPLE
  scripts\capture_window.ps1 -ProcessId 1234 -Out target\window.png
#>
param([Parameter(Mandatory)][int]$ProcessId, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Win {
  public struct Rect { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, string title);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out int pid);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
}
'@
$h = [Win]::FindWindow('Tauri Window', 'VibeFlow')
$owner = 0
[void][Win]::GetWindowThreadProcessId($h, [ref]$owner)
if ($h -eq 0 -or $owner -ne $ProcessId) { throw 'This process has no VibeFlow window' }
$r = New-Object Win+Rect
[void][Win]::GetWindowRect($h, [ref]$r)
$b = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
$g = [System.Drawing.Graphics]::FromImage($b)
$dc = $g.GetHdc()
# 2 = PW_RENDERFULLCONTENT, needed by WebView2
$ok = [Win]::PrintWindow($h, $dc, 2)
$g.ReleaseHdc($dc)
$path = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
$b.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
"$ok $($b.Width)x$($b.Height) $path"
