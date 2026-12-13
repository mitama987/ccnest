# AI groups (v0.1.65 P3) with the REAL claude, once: a disposable ccnest with no console window
# (CREATE_NO_WINDOW), two tabs of the real claude (a light model), one short turn in each. Then
# the tab name (Haiku) and the group (Haiku) are made and the group lands in a temp
# CCNEST_TAB_GROUPS with by "ai". The user's ccnest and the real %APPDATA%\ccnest files are not
# touched (groups / names / holds / the name cache are temp files, CCNEST_WINDOW_STATE=off).
# Keys go in through WriteConsoleInputW (the inner mode of dblclick-rename-tab.ps1).
# -Work must be a folder claude already trusts (a new folder stops at the trust dialog; this
# script stops there instead of accepting it). The two session logs it makes are removed.
# Cost: 2 short turns of -Model + 4 Haiku calls (2 names, 2 groups).
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [string]$Work = 'C:\Users\mitam\Desktop\work\1_own\80_tools\80_ccnest\target\e2e-auto-group-real',
  [string]$Model = 'sonnet',
  [int]$WaitSec = 180
)
$ErrorActionPreference = 'Stop'

foreach ($k in @([Environment]::GetEnvironmentVariables('Process').Keys)) {
  if (($k -like 'CLAUDE*' -or $k -like 'AI_AGENT*' -or $k -like 'CCNEST_*') -and $k -ne 'CLAUDE_CONFIG_DIR' -and $k -ne 'CCNEST_CLAUDE_BIN') {
    [Environment]::SetEnvironmentVariable($k, $null, 'Process')
  }
}
$exe = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Work | Out-Null
$work = (Resolve-Path $Work).Path
$tmp = Join-Path $env:TEMP ('ccnest-e2e-auto-group-real-' + (Get-Date -Format 'HHmmss'))
New-Item -ItemType Directory -Force $tmp | Out-Null
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$screenFile = Join-Path $tmp 'screen.txt'
$groupsFile = Join-Path $tmp 'tab-groups.json'
$namesCache = Join-Path $tmp 'jp-titles.json'
$env:CCNEST_WINDOW_STATE = 'off'
# v0.1.72: the real claude's hooks must not log this throw-away tab to the real Trello /
# Google Calendar (~/.claude/scripts/worklog-hook.cmd does nothing while WORKLOG_OFF is set).
$env:WORKLOG_OFF = '1'
$env:CCNEST_UI_PREFS = Join-Path $env:TEMP "ccnest-e2e-ui-$PID.json"
$env:CCNEST_TAB_PARENT = Join-Path $env:TEMP "ccnest-e2e-parent-$PID.json"
$env:CCNEST_USAGE = 'off'
$env:CCNEST_TAB_GROUPS = $groupsFile
$env:CCNEST_TAB_NAMES = Join-Path $tmp 'tab-names.json'
$env:CCNEST_TAB_HOLDS = Join-Path $tmp 'tab-holds.json'
$env:CCNEST_JP_TITLES = $namesCache
$env:ANTHROPIC_MODEL = $Model
# group_ask / group_reply / group_set lines go to %APPDATA%\ccnest\input-trace.log (a debug log).
$env:CCNEST_INPUT_TRACE = '1'
$traceLog = Join-Path $env:APPDATA 'ccnest\input-trace.log'
$traceFrom = if (Test-Path $traceLog) { (Get-Item $traceLog).Length } else { 0 }

$NROWS = 14
$ROWS = (0..($NROWS - 1)) -join ','
function Hex($s) { ($s.ToCharArray() | ForEach-Object { '{0:X}' -f [int]$_ }) -join ',' }
function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
function Descendants($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { $_; Descendants $_.ProcessId } }
function Send($ccId, $ops) {
  $args2 = "-NoProfile -ExecutionPolicy Bypass -File `"$inner`" -Inner run -ProcId $ccId -Out `"$screenFile`" -Ops `"$ops`" -AlsoRows `"$ROWS`""
  $si = New-Object Diagnostics.ProcessStartInfo 'powershell.exe', $args2
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true
  $pr = [Diagnostics.Process]::Start($si)
  if (-not $pr.WaitForExit(60000)) { Kill-Tree $pr.Id; throw "inner timed out" }
  $l = @(Get-Content $screenFile -Encoding UTF8)
  , @(for ($r = 0; $r -lt $NROWS; $r++) { ($l[2 + $r] -replace "`0", '').TrimEnd() })
}
function Side($rows) { $rows | ForEach-Object { if ($_.Length -ge 27) { $_.Substring(0, 27).TrimEnd() } else { $_ } } }
function Entries { if (Test-Path $groupsFile) { $o = Get-Content $groupsFile -Raw -Encoding UTF8 | ConvertFrom-Json; @($o.PSObject.Properties | ForEach-Object { @{ Id = $_.Name; Group = $_.Value.group; By = $_.Value.by } }) } else { @() } }

$prompts = @(
  'ccnest (a terminal multiplexer for Claude Code) has a sessions list on the left. Without using any tools, tell me in one short Japanese sentence what you think of that idea.',
  'I sell an X (Twitter) account management service on Coconala. Without using any tools, suggest one listing title in Japanese, one line only.'
)
$fails = 0
$startedAt = Get-Date
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
$before = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$proc = $null; $cc = $null; $sids = @()
try {
  $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$exe`""
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
  $proc = [Diagnostics.Process]::Start($si)
  $deadline = (Get-Date).AddSeconds(20)
  do { Start-Sleep -Milliseconds 500; $cc = (Get-Process ccnest -ErrorAction SilentlyContinue | Where-Object { $before -notcontains $_.Id } | Select-Object -First 1).Id } while (-not $cc -and (Get-Date) -lt $deadline)
  if (-not $cc) { throw "no new ccnest.exe" }
  "disposable ccnest pid: $cc  work: $work  model: $Model"
  for ($t = 0; $t -lt 2; $t++) {
    if ($t -gt 0) { [void](Send $cc 'ctrl:t'); }
    Start-Sleep -Seconds 12
    $s = Send $cc 'sleep:200'
    $all = ($s -join "`n")
    if ($all -match '(?i)trust') { (Side $s); throw "the trust dialog is shown in $work (not accepted by this script)" }
    [void](Send $cc "burstu:$(Hex $prompts[$t])|sleep:800|enter")
    "tab $($t + 1): prompt sent"
  }
  $sids = @(Descendants $proc.Id | Where-Object { $_.CommandLine -match '--session-id\s+([0-9a-f-]{36})' } | ForEach-Object { [void]($_.CommandLine -match '--session-id\s+([0-9a-f-]{36})'); $Matches[1] } | Select-Object -Unique)
  "sessions: $($sids -join ', ')"
  $deadline = (Get-Date).AddSeconds($WaitSec)
  do { Start-Sleep -Seconds 3; $e = @(Entries | Where-Object { $_.By -eq 'ai' -and $sids -contains $_.Id }) } while ($e.Count -lt 2 -and (Get-Date) -lt $deadline)
  $s = Send $cc 'sleep:200'
  "sessions list:"; (Side $s) | Where-Object { $_ } | ForEach-Object { "   $_" }
  "tab-groups.json:"; Entries | ForEach-Object { "   $($_.Id.Substring(0, 8)) group=$($_.Group) by=$($_.By)" }
  if (Test-Path $namesCache) { "names cache:"; (Get-Content $namesCache -Raw -Encoding UTF8 | ConvertFrom-Json).PSObject.Properties | ForEach-Object { "   " + ($_.Name -split [char]0x1f)[1] + " -> " + $_.Value } }
  if (Test-Path $traceLog) {
    $fs = [IO.File]::Open($traceLog, 'Open', 'Read', 'ReadWrite'); [void]$fs.Seek($traceFrom, 'Begin')
    $txt = (New-Object IO.StreamReader($fs, [Text.Encoding]::UTF8)).ReadToEnd(); $fs.Close()
    "group trace:"; $txt -split "`n" | Where-Object { $_ -match 'group_' } | ForEach-Object { "   " + $_.TrimEnd() }
  }
  Check ($sids.Count -eq 2) "2 claude sessions"
  Check ($e.Count -eq 2) "both sessions got a group by ai within $WaitSec s"
  Check (@($e | Where-Object { -not $_.Group }).Count -eq 0) "the groups are not empty"
  Check (-not (Test-Path (Join-Path $env:APPDATA 'ccnest\tab-groups.json')) -or ((Get-Item (Join-Path $env:APPDATA 'ccnest\tab-groups.json')).LastWriteTime -lt $script:startedAt)) "the real tab-groups.json was not written"
  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  if ($cc) { Kill-Tree $cc }
  if ($proc) { Kill-Tree $proc.Id }
  Start-Sleep -Milliseconds 800
  $enc = -join ($work.ToCharArray() | ForEach-Object { if ($_ -match '[A-Za-z0-9]') { $_ } else { '-' } })
  foreach ($sid in $sids) { Remove-Item (Join-Path $env:USERPROFILE ".claude\projects\$enc\$sid.jsonl") -ErrorAction SilentlyContinue; Remove-Item (Join-Path $env:USERPROFILE ".claude\projects\$enc\$sid") -Recurse -Force -ErrorAction SilentlyContinue }
  Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$($before.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.1 - 2026-12-12 - New (v0.1.65 P3): the real claude in two tabs of a windowless
#                       disposable ccnest, one turn each; both sessions get a group by ai in
#                       a temp CCNEST_TAB_GROUPS (name cache in a temp CCNEST_JP_TITLES).
#                       Prints the group_* lines of the input trace (CCNEST_INPUT_TRACE).
