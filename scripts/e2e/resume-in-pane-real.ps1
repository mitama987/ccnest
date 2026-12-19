# A /resume inside a pane (v0.1.79) with the REAL claude, once. Two disposable ccnest windows
# with no console window at all (CREATE_NO_WINDOW); keys go in through WriteConsoleInputW (the
# inner mode of dblclick-rename-tab.ps1), nothing goes through SendInput.
#  1. seed: ccnest #1 (names and groups off) opens a new tab of the real claude (-Model) and has
#     one short turn -> a conversation log <seed id>.jsonl with an ai-title. ccnest #1 quits.
#  2. ccnest #2 (the exe under test, names and groups ON = real Haiku calls) opens a NEW tab (no
#     --resume: its claude gets --session-id <pane id>). In that tab: /resume, Enter on the
#     first conversation of the list (= the seed, the only one in the folder), one short turn.
#  3. checks (up to -WaitSec after the reply):
#     (a) the premise of the fix: there is no <pane id>.jsonl, and the seed's log gained lines
#         whose top-level session_id is the pane id (sessionId stays the seed's id) - Claude
#         Code goes on writing into the resumed conversation's file
#     (b) the temp CCNEST_TAB_GROUPS has an entry keyed by the pane id, by "ai"
#     (c) the temp CCNEST_JP_TITLES has a Japanese name for the pane id
#     (d) the input trace has group_ask and then group_set for the pane id
#  Run with -Exe <v0.1.78 copied as ccnest.exe> to see the bug: (a) holds, (b)-(d) do not.
# The user's ccnest and the real %APPDATA%\ccnest files are not touched (groups / names / holds
# / name cache / ui prefs / parent mark are temp files, CCNEST_WINDOW_STATE=off). The input
# trace has no setting for its place, so it is the real %APPDATA%\ccnest\input-trace.log (a
# debug log): only the bytes added during the run are read.
# -Work must be a folder claude already trusts (a new folder stops at the trust dialog; this
# script stops there instead of accepting it), e.g. <main checkout>\target\e2e-...; its project
# folder must hold no conversation yet (the /resume list must show only the seed). Only the two
# logs this run makes are removed, then the project folder if it is left empty.
# Cost: 2 short turns of -Model + about 2 Haiku calls (1 name, 1 group).
# ASCII only (PS 5.1, no BOM).
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [string]$Work = (Join-Path $PSScriptRoot '..\..\target\e2e-resume-in-pane-real'),
  [string]$Model = 'sonnet',
  [int]$WaitSec = 90
)
$ErrorActionPreference = 'Stop'

# Run from inside a Claude Code session, its env would switch transcript saving off in the child.
foreach ($k in @([Environment]::GetEnvironmentVariables('Process').Keys)) {
  if (($k -like 'CLAUDE*' -or $k -like 'AI_AGENT*' -or $k -like 'CCNEST_*') -and $k -ne 'CLAUDE_CONFIG_DIR' -and $k -ne 'CCNEST_CLAUDE_BIN') {
    [Environment]::SetEnvironmentVariable($k, $null, 'Process')
  }
}
$exe = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Work | Out-Null
$work = (Resolve-Path $Work).Path
$enc = -join ($work.ToCharArray() | ForEach-Object { if ($_ -match '[A-Za-z0-9]') { $_ } else { '-' } })
$projDir = Join-Path $env:USERPROFILE ".claude\projects\$enc"
if (Test-Path $projDir) {
  $left = @(Get-ChildItem $projDir -Filter *.jsonl)
  if ($left.Count -gt 0) { throw "$projDir already holds $($left.Count) conversation log(s); the /resume list must show only the seed" }
}
$tmp = Join-Path $env:TEMP ('ccnest-e2e-resume-in-pane-real-' + (Get-Date -Format 'HHmmss'))
New-Item -ItemType Directory -Force $tmp | Out-Null
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$screenFile = Join-Path $tmp 'screen.txt'
$groupsFile = Join-Path $tmp 'tab-groups.json'
$namesCache = Join-Path $tmp 'jp-titles.json'
$traceLog = Join-Path $env:APPDATA 'ccnest\input-trace.log'
# v0.1.72: the real claude's hooks must not log these throw-away tabs to the real Trello /
# Google Calendar (~/.claude/scripts/worklog-hook.cmd does nothing while WORKLOG_OFF is set).
$env:WORKLOG_OFF = '1'
$env:CCNEST_WINDOW_STATE = 'off'
$env:CCNEST_UI_PREFS = Join-Path $tmp 'ui.json'
$env:CCNEST_TAB_PARENT = Join-Path $tmp 'tab-parent.json'
$env:CCNEST_USAGE = 'off'
$env:CCNEST_TAB_NAMES = Join-Path $tmp 'tab-names.json'
$env:CCNEST_TAB_HOLDS = Join-Path $tmp 'tab-holds.json'
$env:ANTHROPIC_MODEL = $Model

$seedPrompt = 'Without using any tools, suggest one name for a small bakery that sells only melon bread. One short line.'
$turnPrompt = 'Without using any tools, reply with the single word OK.'
$listNeedle = '(?i)melon|bakery'

$NROWS = 40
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
  if ($l.Count -lt 2 + $NROWS) { throw "inner failed: $($l -join ' ')" }
  , @(for ($r = 0; $r -lt $NROWS; $r++) { ($l[2 + $r] -replace "`0", '').TrimEnd() })
}
function Dump($label, $rows) {
  "   --- $label ---"
  $last = -1; for ($r = 0; $r -lt $rows.Count; $r++) { if ($rows[$r]) { $last = $r } }
  for ($r = 0; $r -le $last; $r++) { "   |$($rows[$r])" }
}
function Side($rows) { $rows | ForEach-Object { if ($_.Length -ge 27) { $_.Substring(0, 27).TrimEnd() } else { $_ } } }
function Start-Cc {
  $before = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
  $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$exe`""
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
  $p = [Diagnostics.Process]::Start($si)
  $deadline = (Get-Date).AddSeconds(20); $id = $null
  do { Start-Sleep -Milliseconds 500; $id = (Get-Process ccnest -ErrorAction SilentlyContinue | Where-Object { $before -notcontains $_.Id } | Select-Object -First 1).Id } while (-not $id -and (Get-Date) -lt $deadline)
  if (-not $id) { Kill-Tree $p.Id; throw "no new ccnest.exe" }
  @{ Host = $p; Cc = $id }
}
function Stop-Cc($h) { if ($h) { Kill-Tree $h.Cc; Kill-Tree $h.Host.Id } }
# The --session-id ccnest gave the claude of its first tab.
function Pane-Id($h) {
  $deadline = (Get-Date).AddSeconds(20)
  do {
    Start-Sleep -Milliseconds 700
    $ids = @(Descendants $h.Host.Id | Where-Object { $_.CommandLine -match '--session-id\s+([0-9a-f-]{36})' } | ForEach-Object { [void]($_.CommandLine -match '--session-id\s+([0-9a-f-]{36})'); $Matches[1] } | Select-Object -Unique)
  } while ($ids.Count -eq 0 -and (Get-Date) -lt $deadline)
  if ($ids.Count -ne 1) { throw "expected one claude with --session-id, found $($ids.Count)" }
  $ids[0]
}
function Ready($h, $label) {
  Start-Sleep -Seconds 12
  $s = Send $h.Cc 'sleep:200'
  if (($s -join "`n") -match '(?i)trust') { Dump $label $s; throw "the trust dialog is shown in $work (not accepted by this script)" }
  $s
}
Add-Type -AssemblyName System.Web.Extensions
$json = New-Object System.Web.Script.Serialization.JavaScriptSerializer
$json.MaxJsonLength = [int]::MaxValue
# Top-level fields of each line of a conversation log (keys are case-sensitive, unlike
# ConvertFrom-Json): type, session_id, sessionId, and whether it is a text reply.
function Log-Lines($path) {
  if (-not (Test-Path $path)) { return @() }
  $fs = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite')
  $txt = (New-Object IO.StreamReader($fs, [Text.Encoding]::UTF8)).ReadToEnd(); $fs.Close()
  @($txt -split "`n" | Where-Object { $_.Trim() } | ForEach-Object {
      $o = $null; try { $o = $json.DeserializeObject($_) } catch { }
      if ($o -is [Collections.IDictionary]) {
        [pscustomobject]@{
          Type = $o['type']; SnakeId = $o['session_id']; CamelId = $o['sessionId']
          Text = ($o['type'] -eq 'assistant' -and $_ -match '"type":"text"'); Raw = $_
        }
      }
    })
}
function Entries { if (Test-Path $groupsFile) { $o = Get-Content $groupsFile -Raw -Encoding UTF8 | ConvertFrom-Json; @($o.PSObject.Properties | ForEach-Object { @{ Id = $_.Name; Group = $_.Value.group; By = $_.Value.by } }) } else { @() } }
function Names { if (Test-Path $namesCache) { @((Get-Content $namesCache -Raw -Encoding UTF8 | ConvertFrom-Json).PSObject.Properties | ForEach-Object { $p = $_.Name -split [char]0x1f; @{ Id = $p[0]; Ai = $p[1]; Name = $_.Value } }) } else { @() } }
function Trace-Since($from) {
  if (-not (Test-Path $traceLog)) { return @() }
  $fs = [IO.File]::Open($traceLog, 'Open', 'Read', 'ReadWrite'); [void]$fs.Seek($from, 'Begin')
  $txt = (New-Object IO.StreamReader($fs, [Text.Encoding]::UTF8)).ReadToEnd(); $fs.Close()
  @($txt -split "`n" | ForEach-Object { $_.TrimEnd() } | Where-Object { $_ })
}

$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
$beforeCount = @(Get-Process ccnest -ErrorAction SilentlyContinue).Count
$h1 = $null; $h2 = $null; $seed = $null; $paneId = $null
$t0 = Get-Date
function Sec { [int]((Get-Date) - $script:t0).TotalSeconds }
try {
  "exe: $exe ($((Get-Item $exe).Length) bytes)  work: $work  model: $Model"

  "1. seed: one short turn in a new tab of ccnest #1 (names and groups off)"
  $env:CCNEST_JP_TITLE = 'off'; $env:CCNEST_AUTO_GROUP = 'off'
  $env:CCNEST_TAB_GROUPS = Join-Path $tmp 'seed-tab-groups.json'
  $env:CCNEST_JP_TITLES = Join-Path $tmp 'seed-jp-titles.json'
  $h1 = Start-Cc
  $seed = Pane-Id $h1
  [void](Ready $h1 'ccnest #1')
  [void](Send $h1.Cc "burstu:$(Hex $seedPrompt)|sleep:800|enter")
  $seedLog = Join-Path $projDir "$seed.jsonl"
  $deadline = (Get-Date).AddSeconds(120)
  do { Start-Sleep -Seconds 3; $L = Log-Lines $seedLog } while (-not (@($L | Where-Object { $_.Text }).Count -gt 0 -and @($L | Where-Object { $_.Type -eq 'ai-title' }).Count -gt 0) -and (Get-Date) -lt $deadline)
  $seedLines = $L.Count
  "   seed log: $seedLines lines, a reply: $(@($L | Where-Object { $_.Text }).Count -gt 0), an ai-title: $(@($L | Where-Object { $_.Type -eq 'ai-title' }).Count -gt 0)  (t+$(Sec) s)"
  Stop-Cc $h1; $h1 = $null
  Start-Sleep -Seconds 1
  if ($seedLines -eq 0) { throw "the seed has no conversation log" }

  "2. ccnest #2 (under test): a new tab, /resume, Enter on the first conversation, one short turn"
  Remove-Item env:CCNEST_JP_TITLE, env:CCNEST_AUTO_GROUP
  $env:CCNEST_TAB_GROUPS = $groupsFile
  $env:CCNEST_JP_TITLES = $namesCache
  $env:CCNEST_INPUT_TRACE = '1'
  $traceFrom = if (Test-Path $traceLog) { (Get-Item $traceLog).Length } else { 0 }
  $h2 = Start-Cc
  $paneId = Pane-Id $h2
  Remove-Item env:CCNEST_INPUT_TRACE
  "   disposable ccnest pid: $($h2.Cc)  pane id: $paneId  seed id: $seed"
  [void](Ready $h2 'ccnest #2')
  $s = Send $h2.Cc "typeu:$(Hex '/resume')|sleep:1500"
  Dump 'after typing /resume' $s
  $s = Send $h2.Cc 'enter|sleep:2500'
  $deadline = (Get-Date).AddSeconds(15)
  while (-not (($s -join "`n") -match $listNeedle) -and (Get-Date) -lt $deadline) { Start-Sleep -Seconds 1; $s = Send $h2.Cc 'sleep:200' }
  Dump 'the /resume list' $s
  if (-not (($s -join "`n") -match $listNeedle)) { throw "the /resume list did not show the seed" }
  $s = Send $h2.Cc 'enter|sleep:4000'
  Dump 'after Enter on the first conversation' $s
  $pickedAt = Get-Date
  [void](Send $h2.Cc "burstu:$(Hex $turnPrompt)|sleep:800|enter")
  "   turn sent (t+$(Sec) s)"
  $paneLog = Join-Path $projDir "$paneId.jsonl"
  $deadline = (Get-Date).AddSeconds(90)
  do {
    Start-Sleep -Seconds 3
    $new = @(Log-Lines $seedLog | Select-Object -Skip $seedLines)
    $replied = @($new | Where-Object { $_.Text -and $_.SnakeId -eq $paneId }).Count -gt 0
    # The reply went to <pane id>.jsonl instead = the resume did not happen: stop waiting.
    $elsewhere = @(Log-Lines $paneLog | Where-Object { $_.Text }).Count -gt 0
  } while (-not $replied -and -not $elsewhere -and (Get-Date) -lt $deadline)
  if ($elsewhere) { "   the reply went to <pane id>.jsonl (the resume did not happen)" }
  $repliedAt = Get-Date
  "   reply in the seed's log: $replied  (t+$(Sec) s, $([int]($repliedAt - $pickedAt).TotalSeconds) s after the pick)"

  "3. wait (up to $WaitSec s) for the pane id: a Japanese name, a group by ai"
  $nameAt = $null; $groupAt = $null
  $deadline = $repliedAt.AddSeconds($WaitSec)
  do {
    Start-Sleep -Seconds 3
    if (-not $nameAt -and @(Names | Where-Object { $_.Id -eq $paneId -and $_.Name }).Count -gt 0) { $nameAt = Get-Date }
    if (-not $groupAt -and @(Entries | Where-Object { $_.Id -eq $paneId -and $_.By -eq 'ai' }).Count -gt 0) { $groupAt = Get-Date }
  } while (-not ($nameAt -and $groupAt) -and (Get-Date) -lt $deadline)
  Start-Sleep -Seconds 3
  $s = Send $h2.Cc 'sleep:200'
  "   sessions list:"; (Side $s) | Where-Object { $_ } | ForEach-Object { "   |$_" }
  Dump 'screen at the end' $s

  "4. results"
  $new = @(Log-Lines $seedLog | Select-Object -Skip $seedLines)
  $mine = @($new | Where-Object { $_.SnakeId -eq $paneId })
  "   project folder: $(@(Get-ChildItem $projDir -Filter *.jsonl | ForEach-Object { if ($_.BaseName -eq $seed) { 'seed.jsonl' } elseif ($_.BaseName -eq $paneId) { 'PANE.jsonl' } else { 'other.jsonl' } }) -join ', ')"
  "   seed log: $seedLines lines before the resume, $($new.Count) after"
  "   new lines by type (top-level session_id / sessionId):"
  $new | Group-Object { "$($_.Type) session_id=$(if ($_.SnakeId -eq $paneId) { 'PANE' } elseif ($_.SnakeId -eq $seed) { 'SEED' } elseif ($_.SnakeId) { 'other' } else { '-' }) sessionId=$(if ($_.CamelId -eq $seed) { 'SEED' } elseif ($_.CamelId -eq $paneId) { 'PANE' } elseif ($_.CamelId) { 'other' } else { '-' })" } | ForEach-Object { "     $($_.Count) x $($_.Name)" }
  "   lines before the resume by top-level session_id: $(@(Log-Lines $seedLog | Select-Object -First $seedLines | Group-Object { if ($_.SnakeId -eq $seed) { 'SEED' } elseif ($_.SnakeId) { 'other' } else { '-' } } | ForEach-Object { "$($_.Count) x $($_.Name)" }) -join ', ')"
  "   tab-groups.json:"; Entries | ForEach-Object { "     $(if ($_.Id -eq $paneId) { 'PANE' } elseif ($_.Id -eq $seed) { 'SEED' } else { $_.Id.Substring(0, 8) }) group=$($_.Group) by=$($_.By)" }
  "   names cache:"; Names | ForEach-Object { "     $(if ($_.Id -eq $paneId) { 'PANE' } elseif ($_.Id -eq $seed) { 'SEED' } else { 'other' }) $($_.Ai) -> $($_.Name)" }
  $tr = @(Trace-Since $traceFrom | Where-Object { $_ -match "group_\w+ sid=$paneId" })
  "   group trace (pane id):"; $tr | ForEach-Object { "     " + ($_ -replace [regex]::Escape($paneId), 'PANE') }
  $iAsk = -1; $iSet = -1
  for ($i = 0; $i -lt $tr.Count; $i++) { if ($iAsk -lt 0 -and $tr[$i] -match 'group_ask ') { $iAsk = $i }; if ($iSet -lt 0 -and $tr[$i] -match 'group_set ') { $iSet = $i } }
  if ($nameAt) { "   name for the pane id: t+$([int]($nameAt - $repliedAt).TotalSeconds) s after the reply" }
  if ($groupAt) { "   group for the pane id: t+$([int]($groupAt - $repliedAt).TotalSeconds) s after the reply" }

  Check ($paneId -match '^[0-9a-f-]{36}$' -and $paneId -ne $seed) "the tab started as a new session (its own id, not the seed's)"
  Check $replied "the turn after /resume was answered in the seed's log"
  Check (-not (Test-Path $paneLog)) "(a) there is no <pane id>.jsonl"
  Check ($mine.Count -gt 0 -and @($mine | Where-Object { $_.CamelId -ne $seed }).Count -eq 0) "(a) the seed's log gained $($mine.Count) lines whose top-level session_id is the pane id (sessionId = the seed's id)"
  Check ([bool]$groupAt) "(b) tab-groups.json: the pane id by ai within $WaitSec s"
  Check ([bool]$nameAt) "(c) jp-titles.json: a Japanese name for the pane id within $WaitSec s"
  Check ($iAsk -ge 0 -and $iSet -gt $iAsk) "(d) trace: group_ask then group_set for the pane id"
  Check (-not (Test-Path (Join-Path $env:APPDATA 'ccnest\tab-groups.json')) -or ((Get-Item (Join-Path $env:APPDATA 'ccnest\tab-groups.json')).LastWriteTime -lt $t0)) "the real tab-groups.json was not written"
  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  Stop-Cc $h1; Stop-Cc $h2
  Start-Sleep -Milliseconds 800
  foreach ($sid in @($seed, $paneId)) {
    if ($sid -match '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$') {
      foreach ($x in @((Join-Path $projDir "$sid.jsonl"), (Join-Path $projDir $sid))) {
        if (Test-Path $x) { "removing $x"; Remove-Item $x -Recurse -Force -ErrorAction SilentlyContinue }
      }
    }
  }
  if ((Test-Path $projDir) -and @(Get-ChildItem $projDir -Force).Count -eq 0) { "removing $projDir (empty)"; Remove-Item $projDir -Force -ErrorAction SilentlyContinue }
  if (Test-Path $tmp) { Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue }
  "ccnest processes before=$beforeCount after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.1 - 2026-12-19 - New (v0.1.79): a /resume inside a pane with the real claude. A seed
#                       conversation from ccnest #1, then a new tab of ccnest #2 that resumes it
#                       with /resume and has one turn. Checks the premise (no <pane id>.jsonl,
#                       the seed's log gains lines whose top-level session_id is the pane id)
#                       and that the pane id gets a Japanese name and a group by ai.
