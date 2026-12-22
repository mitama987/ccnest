# v0.1.82: a turn that ends while you are on another tab stays green as long as agents /
# workflows run in the background (up to v0.1.81 it was yellow until you opened the tab).
# With only a shell left ("1 shell") it is still yellow until opened.
# Same frame as unseen-turn-end.ps1: a throw-away ccnest with no console window, the fake
# claude turn-end-shim.ps1 (3 tabs: alpha, bravo, cc; cc is the active one), the verdict is
# read from CCNEST_STATUS_TRACE. The user's own ccnest and keyboard are not touched.
#
#  A. alpha's turn ends with 2 agents running (not watched) -> stays Background
#  B. bravo's turn ends with "1 shell" only (not watched)   -> NeedsAttention
#  C. alpha's agents finish, only "1 shell" is left, still not opened -> NeedsAttention
#  D. open bravo -> Background, not unseen
#  E. cc's turn ends with an agent and "1 shell" (bravo watched) -> Background
# -Expect red: run against an exe older than v0.1.82 and expect A and E to be
# NeedsAttention (shows the test catches the old behaviour).
# ASCII only (no BOM needed).
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [ValidateSet('green', 'red')][string]$Expect = 'green'
)
$ErrorActionPreference = 'Stop'

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$shimPs = Join-Path $PSScriptRoot 'turn-end-shim.ps1'
$tag = 'ccnest-e2e-unseen-agents-' + (Get-Date -Format 'HHmmss')
$work = Join-Path $env:TEMP $tag
New-Item -ItemType Directory -Force $work | Out-Null
$trace = Join-Path $work 'status-trace.txt'
$shim = Join-Path $work 'claude-shim.cmd'
Set-Content $shim @(
  '@echo off',
  "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$shimPs`" -Work `"$work`""
) -Encoding ASCII
$run = Join-Path $work 'run.cmd'
Set-Content $run @(
  '@echo off', 'set CCNEST_PID=', 'set CCNEST_JP_TITLE=off', 'set CCNEST_AUTO_GROUP=off', 'set CCNEST_WINDOW_STATE=off', 'set CCNEST_UI_PREFS=%TEMP%\ccnest-e2e-ui-%RANDOM%.json', 'set CCNEST_TAB_PARENT=%TEMP%\ccnest-e2e-parent-%RANDOM%.json', 'set CCNEST_SIDEBAR=off', 'set CCNEST_USAGE=off', 'set CCNEST_TAB_GROUP=off', 'set WORKLOG_OFF=1',
  "set CCNEST_TAB_NAMES=$(Join-Path $work 'tab-names.json')", "set CCNEST_TAB_HOLDS=$(Join-Path $work 'tab-holds.json')",
  "set CCNEST_STATUS_TRACE=$trace", "set CCNEST_CLAUDE_BIN=$shim",
  "`"$exe`""
) -Encoding ASCII
$screenFile = Join-Path $work 'screen.txt'

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
function Send($ccId, $ops) {
  if (-not $ops) { $ops = 'sleep:1' }
  Start-Process powershell.exe -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$inner`"", '-Inner', 'run', '-ProcId', $ccId, '-Out', "`"$screenFile`"", '-Ops', "`"$ops`"") -WindowStyle Hidden -Wait
  $l = @(Get-Content $screenFile -Encoding UTF8)
  if ($l.Count -lt 2) { throw "inner failed: $($l -join ' ')" }
  ($l[0] -replace "`0", '').TrimEnd()
}
# Latest trace -> @{ 1 = @{ Status; Detected; Unseen; Scroll }; 2 = ...; 3 = ... } (key = tab N).
function Panes {
  $res = @{}
  if (-not (Test-Path $trace)) { return $res }
  $t = ''
  try { $t = [IO.File]::ReadAllText($trace, [Text.Encoding]::UTF8) } catch { return $res }
  foreach ($block in ($t -split '(?m)^=== pane ' | Where-Object { $_ })) {
    if ($block -notmatch 'status=(\w+) detected=(\w+) unseen=(\w+) scroll=(\d+)(?: agents=(\w+))?') { continue }
    $h = @{ Status = $Matches[1]; Detected = $Matches[2]; Unseen = $Matches[3]; Scroll = [int]$Matches[4]; Agents = $Matches[5] }
    if ($block -match 'tab(\d+)') { $res[[int]$Matches[1]] = $h }
  }
  $res
}
function Show($p) { (1..3 | ForEach-Object { $x = $p[$_]; if ($x) { "tab$_ $($x.Status)/$($x.Detected) unseen=$($x.Unseen) agents=$($x.Agents)" } else { "tab$_ -" } }) -join ' | ' }
# Wait (up to $sec s) until $test (taking the Panes table) is true; returns the table.
function Wait-For($sec, $test) {
  $p = @{}
  $deadline = (Get-Date).AddSeconds($sec)
  do { $p = Panes; if (& $test $p) { break }; Start-Sleep -Milliseconds 700 } while ((Get-Date) -lt $deadline)
  $p
}

$beforePids = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$proc = $null; $cc = $null
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
function Flag($names) { foreach ($k in $names) { New-Item -ItemType File (Join-Path $work $k) | Out-Null } }
# Agents running and the turn ended unseen: green now, yellow up to v0.1.81.
function Check-Agents($x, $who) {
  Check ($x.Detected -eq 'Background' -and $x.Unseen -eq 'true') "${who}: detected Background, unseen"
  if ($Expect -eq 'green') { Check ($x.Status -eq 'Background' -and $x.Agents -eq 'true') "${who}: shown Background (green) without opening it" }
  else { Check ($x.Status -eq 'NeedsAttention') "${who}: RED as expected on an old exe (shown $($x.Status))" }
}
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
  Start-Sleep -Seconds 5
  foreach ($i in 1..2) { [void](Send $cc 'ctrl:t'); Start-Sleep -Seconds 4 }
  $p = Wait-For 20 { param($x) $x[1] -and $x[2] -and $x[3] -and $x[1].Status -eq 'Busy' -and $x[2].Status -eq 'Busy' -and $x[3].Status -eq 'Busy' }
  "   start: " + (Show $p)
  Check ($p[3] -and $p[3].Status -eq 'Busy' -and $p[1] -and $p[2]) "three tabs, all busy"

  "A. alpha's turn ends with 2 agents running (cc is watched)"
  Flag 'agent1', 'done1'
  $p = Wait-For 10 { param($x) $x[1].Detected -eq 'Background' }
  "   " + (Show $p)
  Check-Agents $p[1] 'alpha'
  Start-Sleep -Seconds 6
  $p = Panes
  "   " + (Show $p)
  Check-Agents $p[1] 'alpha, 3 ticks later'

  "B. bravo's turn ends with '1 shell' only"
  Flag 'bg2', 'done2'
  $p = Wait-For 10 { param($x) $x[2].Detected -eq 'Background' }
  "   " + (Show $p)
  Check ($p[2].Detected -eq 'Background' -and $p[2].Status -eq 'NeedsAttention' -and $p[2].Agents -ne 'true') "bravo: shown NeedsAttention (yellow until opened)"

  "C. alpha's agents finish, only '1 shell' is left"
  Flag 'agentdone1'
  $p = Wait-For 10 { param($x) $x[1].Detected -eq 'Background' -and $x[1].Agents -ne 'true' -and $x[1].Status -eq 'NeedsAttention' }
  Start-Sleep -Seconds 3
  $p = Panes
  "   " + (Show $p)
  Check ([IO.File]::ReadAllText($trace, [Text.Encoding]::UTF8).Contains('tab1 report line 60')) "alpha shows the reply after the agents"
  Check ($p[1].Detected -eq 'Background' -and $p[1].Status -eq 'NeedsAttention' -and $p[1].Agents -ne 'true') "alpha: turns NeedsAttention without being opened"

  "D. open bravo"
  [void](Send $cc 'altup')
  $p = Wait-For 8 { param($x) $x[2].Status -eq 'Background' }
  "   " + (Show $p)
  Check ($p[2].Status -eq 'Background' -and $p[2].Unseen -eq 'false') "bravo: Background, not unseen"

  "E. cc's turn ends with an agent and '1 shell' (bravo is watched)"
  Flag 'agent3', 'bg3', 'done3'
  $p = Wait-For 10 { param($x) $x[3].Detected -eq 'Background' }
  "   " + (Show $p)
  Check-Agents $p[3] 'cc'

  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  if ($cc) { Kill-Tree $cc }
  if ($proc) { Kill-Tree $proc.Id }
  Start-Sleep -Milliseconds 800
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$($beforePids.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}
# Version History
# ver0.1 - 2026-12-22 - new (v0.1.82)
