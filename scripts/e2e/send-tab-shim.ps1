# Fake claude for send-tab.ps1 (ASCII only: PowerShell 5.1 reads a BOM-less script as ANSI).
# Started by the cmd shim with claude's arguments; the session id (--session-id / --resume)
# picks the screen from -Kinds (lines "<id>=<kind>", default idle) and the input log
# <-LogDir>\in-<id>.log. Draws a screen shaped like Claude Code's, turns on bracketed paste
# (ESC[?2004h, as Claude Code does) and reads its input in VT mode, logging every character
# (ESC -> "<ESC>", CR -> "<CR>", LF -> "<LF>") so the E2E sees exactly what ccnest wrote.
#   idle   = the reply is done, the input box is empty           -> sendable
#   busy   = spinner line with the elapsed time + empty input box -> sendable (working)
#   dialog = a permission dialog instead of the input box         -> not sendable
#   draft  = half-written text in the input box                   -> not sendable
# The screen is never redrawn after input (the E2E reads the log, not the screen).
param([string]$LogDir, [string]$Kinds)
[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false
# The cmd shim puts claude's arguments into CCARGS (PowerShell would read "--session-id" as
# a parameter name if they were passed on).
$sid = ''
if ($env:CCARGS -match '(?:--session-id|--resume)\s+([0-9a-f-]{36})') { $sid = $Matches[1] }
$kind = 'idle'
if ($Kinds -and (Test-Path $Kinds)) {
  foreach ($l in Get-Content $Kinds) { $f = $l -split '=', 2; if ($f[0] -eq $sid) { $kind = $f[1] } }
}
$log = Join-Path $LogDir "in-$sid.log"
$Host.UI.RawUI.WindowTitle = 'claude'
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
$rule = ([string][char]0x2500) * ([Console]::WindowWidth - 1)
$prompt = [string][char]0x276F
$dot = [string][char]0x25CF
$lines = switch ($kind) {
  'busy' { @("$prompt do the long thing", '', "* Working$([char]0x2026) (12s $([char]0x00B7) esc to interrupt)", '', $rule, "$prompt ", $rule, '  ? for shortcuts') }
  'dialog' { @("$dot Bash(rm -rf build)", '', $rule, ' Bash command', '', '   rm -rf build', '', ' Do you want to proceed?', " $prompt 1. Yes", '   2. No', '', ' Esc to cancel') }
  'draft' { @("$dot SHIM $kind done", '', $rule, "$prompt half written", $rule, '  ? for shortcuts') }
  default { @("$dot SHIM $kind done", '', $rule, "$prompt ", $rule, '  ? for shortcuts') }
}
$out = [Console]::Out
$esc = [char]27
$out.Write("$esc[2J$esc[H" + ($lines -join "`r`n") + "$esc[?2004h")
$out.Flush()
# VT input (ENABLE_VIRTUAL_TERMINAL_INPUT 0x200) like Claude Code; line / echo / processed
# input off (0x7) so each character arrives as it comes.
$h = [V]::GetStdHandle(-10); $m = [uint32]0
[void][V]::GetConsoleMode($h, [ref]$m)
[void][V]::SetConsoleMode($h, (($m -bor 0x200) -band (-bnot [uint32]0x7)))
New-Item -ItemType File -Force $log | Out-Null
$buf = New-Object char[] 4096
while ($true) {
  $read = [uint32]0
  if (-not [V]::ReadConsoleW($h, $buf, 4096, [ref]$read, [IntPtr]::Zero)) { Start-Sleep -Milliseconds 200; continue }
  if ($read -gt 0) {
    $text = (New-Object string ($buf, 0, [int]$read)).Replace([string]$esc, '<ESC>').Replace("`r", '<CR>').Replace("`n", '<LF>')
    [IO.File]::AppendAllText($log, $text, (New-Object Text.UTF8Encoding $false))
    # One line per read with the time, to see whether the paste and the Enter came apart.
    [IO.File]::AppendAllText("$log.chunks", ((Get-Date -Format 'HH:mm:ss.fff') + " $read $text`r`n"), (New-Object Text.UTF8Encoding $false))
  }
}

# Version History
# ver0.1 - 2026-12-13 - New (v0.1.70): fake claude for send-tab.ps1 (idle / busy / dialog /
#                       draft screens chosen by session id; logs its VT input per session).
