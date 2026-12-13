# v0.1.62: items of the "waiting for the user's decision" section that start with a
# conditional clause ("... -tara," = "once Reina has finished X") are not counted.
# Up to v0.1.61 any item kept the tab yellow while a background agent was still running.
# Now the tab turns yellow only if at least one item can be answered right now.
# (ASCII only: PowerShell 5.1 reads a BOM-less script as ANSI. The screens are in
# fixtures/decision-later-items-step*.txt, UTF-8.)
#
# A disposable ccnest with no console window (CREATE_NO_WINDOW) runs a fake claude
# (idle-compaction-shim.ps1) that draws the screens, so the text goes through the real
# path: ConPTY -> vt100 -> Screen::rows -> status::screen_text -> detect_status.
# The verdict is read from CCNEST_STATUS_TRACE. The user's own ccnest is not touched.
#  1. the section has a "later" item and a "now" item, 1 agent running -> NeedsAttention
#  2. the section has only the "later" item, 1 agent running -> Background
#     (was NeedsAttention up to v0.1.61)
# The screens are transcribed from the user's 2026-12-07 screenshot (shortened).
# -Expect red: run against an exe older than v0.1.62 and expect step 2 to be
# NeedsAttention (shows the test catches the bug).
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [ValidateSet('green', 'red')][string]$Expect = 'green'
)
$ErrorActionPreference = 'Stop'

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$shimPs = Join-Path $PSScriptRoot 'idle-compaction-shim.ps1'
$fixtures = Join-Path $PSScriptRoot 'fixtures'
$work = Join-Path $env:TEMP ('ccnest-e2e-decision-later-' + (Get-Date -Format 'HHmmss'))
New-Item -ItemType Directory -Force $work | Out-Null
$trace = Join-Path $work 'status-trace.txt'
$flag = Join-Path $work 'next.flag'
$shim = Join-Path $work 'claude-shim.cmd'
# `title claude` = the generic title a real claude shows first (not taken as a task name).
Set-Content $shim @(
  '@echo off',
  'title claude',
  "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$shimPs`" -Dir `"$fixtures`" -Flag `"$flag`" -Step1 decision-later-items-step1.txt -Step2 decision-later-items-step2.txt"
) -Encoding ASCII
$run = Join-Path $work 'run.cmd'
Set-Content $run @(
  '@echo off', 'set CCNEST_PID=', 'set CCNEST_JP_TITLE=off', 'set CCNEST_AUTO_GROUP=off', 'set CCNEST_WINDOW_STATE=off', 'set CCNEST_UI_PREFS=%TEMP%\ccnest-e2e-ui-%RANDOM%.json', 'set CCNEST_TAB_PARENT=%TEMP%\ccnest-e2e-parent-%RANDOM%.json', 'set CCNEST_SIDEBAR=off', 'set CCNEST_USAGE=off',
  "set CCNEST_TAB_NAMES=$(Join-Path $work 'tab-names.json')", "set CCNEST_TAB_HOLDS=$(Join-Path $work 'tab-holds.json')",
  "set CCNEST_STATUS_TRACE=$trace", "set CCNEST_CLAUDE_BIN=$shim",
  "`"$exe`""
) -Encoding ASCII

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
function Trace { if (Test-Path $trace) { try { [IO.File]::ReadAllText($trace, [Text.Encoding]::UTF8) } catch { '' } } else { '' } }
function Field($t, $name) { if ($t -match "$name=(\w+)") { $Matches[1] } else { '' } }
function Wait-Trace([scriptblock]$cond, [int]$sec) {
  $until = (Get-Date).AddSeconds($sec)
  while ((Get-Date) -lt $until) { $t = Trace; if ($t -and (& $cond $t)) { return $t }; Start-Sleep -Milliseconds 500 }
  return (Trace)
}
function Show-Trace($t) { foreach ($line in ($t -split "`r?`n")) { "    | $line" } }
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }

$beforePids = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$proc = $null; $cc = $null
try {
  "exe: $exe (expect $Expect)"
  $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$run`""
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
  $proc = [Diagnostics.Process]::Start($si)
  $deadline = (Get-Date).AddSeconds(20)
  do {
    Start-Sleep -Milliseconds 500
    $cc = (Get-Process ccnest -ErrorAction SilentlyContinue | Where-Object { $beforePids -notcontains $_.Id } | Select-Object -First 1).Id
  } while (-not $cc -and (Get-Date) -lt $deadline)
  if (-not $cc) { throw "no new ccnest.exe" }

  "1. the decision section has a 'later' item and a 'now' item; 1 agent running"
  $t = Wait-Trace { param($t) $t.Contains('123.1k tokens') -and $t.Contains('to manage') } 40
  Start-Sleep -Seconds 3
  $t = Trace
  Show-Trace $t
  Check ($t -match '(?m)^\S Waiting for 1 background agent to finish$') "the turn ended with the waiting line"
  Check ($t -match '(?m)^  \S general-purpose\s.*\s6m 18s \S \S 123\.1k tokens$') "an agent row is below the footer"
  Check ($t -match 'Slack') "the 'now' item is on the screen"
  Check ((Field $t 'detected') -eq 'NeedsAttention') "detected=NeedsAttention (a 'now' item is left): $(Field $t 'detected')"
  Check ((Field $t 'status') -eq 'NeedsAttention') "status=NeedsAttention (the tab shows yellow): $(Field $t 'status')"

  "2. only the 'later' item is left; 1 agent running"
  Set-Content $flag 'go' -Encoding ASCII
  $t = Wait-Trace { param($t) $t.Contains('140.4k tokens') } 30
  Start-Sleep -Seconds 3
  $t = Trace
  Show-Trace $t
  Check ($t -notmatch 'Slack') "the 'now' item is gone"
  Check ($t -match '(?m)^\S Waiting for 1 background agent to finish$') "the turn ended with the waiting line"
  Check ($t -match '(?m)^  \S general-purpose\s.*\s7m 2s \S \S 140\.4k tokens$') "an agent row is below the footer"
  if ($Expect -eq 'green') {
    Check ((Field $t 'detected') -eq 'Background') "detected=Background (was NeedsAttention up to v0.1.61): $(Field $t 'detected')"
    Check ((Field $t 'status') -eq 'Background') "status=Background (the tab shows green): $(Field $t 'status')"
  } else {
    Check ((Field $t 'detected') -eq 'NeedsAttention') "RED as expected on an old exe: detected=$(Field $t 'detected')"
  }

  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  if ($cc) { Kill-Tree $cc }
  if ($proc) { Kill-Tree $proc.Id }
  Start-Sleep -Milliseconds 800
  Remove-Item "${work}" -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$($beforePids.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}
