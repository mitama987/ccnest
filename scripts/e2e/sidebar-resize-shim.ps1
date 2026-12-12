# Fake claude for sidebar-resize.ps1: sets the tab title, prints one line (-Busy prints the
# "esc to interrupt" line, so the tab is working = green), turns on mouse reporting
# (DECSET 1002 = press / drag / release + SGR 1006) and logs every input character it gets
# to -Log (ESC written as "<ESC>"), so the E2E can tell whether ccnest forwarded a mouse
# report ("<ESC>[<...M" / "m") to the child.
# ASCII only (no BOM needed).
param([string]$Log, [string]$Title, [int]$N, [switch]$Busy)
[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false
$Host.UI.RawUI.WindowTitle = $Title
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class V {
  [DllImport("kernel32.dll")] public static extern IntPtr GetStdHandle(int n);
  [DllImport("kernel32.dll")] public static extern bool GetConsoleMode(IntPtr h, out uint m);
  [DllImport("kernel32.dll")] public static extern bool SetConsoleMode(IntPtr h, uint m);
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] public static extern bool ReadConsoleW(IntPtr h, [Out] char[] buf, uint n, out uint read, IntPtr ctl);
}
"@
$out = [Console]::Out
if ($Busy) { $out.Write("SHIM $N working - esc to interrupt`r`n") } else { $out.Write("SHIM $N idle`r`n") }
# ConPTY passes a mouse-mode request on to ccnest only when the app reads VT input
# (ENABLE_VIRTUAL_TERMINAL_INPUT = 0x200), as Claude Code does. Line / echo / processed input
# off (0x7) so each character arrives as it comes.
$h = [V]::GetStdHandle(-10); $m = [uint32]0
[void][V]::GetConsoleMode($h, [ref]$m)
[void][V]::SetConsoleMode($h, (($m -bor 0x200) -band (-bnot [uint32]0x7)))
$esc = [char]27
$out.Write("$esc[?1002h$esc[?1006h")
$out.Flush()
New-Item -ItemType File -Force $Log | Out-Null
$buf = New-Object char[] 256
while ($true) {
  $read = [uint32]0
  if (-not [V]::ReadConsoleW($h, $buf, 256, [ref]$read, [IntPtr]::Zero)) { Start-Sleep -Milliseconds 200; continue }
  if ($read -gt 0) {
    $text = (New-Object string ($buf, 0, [int]$read)).Replace([string]$esc, '<ESC>')
    [IO.File]::AppendAllText($Log, $text)
  }
}

# Version History
# ver0.1 - 2026-12-13 - New (v0.1.68): mouse-mode fake claude that logs its input for
#                       sidebar-resize.ps1 (press / drag / release on the sidebar border must
#                       not reach the child).
