# The Orchestrator tab cannot be closed (v0.1.81): middle-click, Ctrl+W on its last pane and
# `ccnest --close` are refused (a notice on the status line; --close exits 1 and closes
# nothing). After the mark is taken off (right-click "take Orchestrator off" / `--parent
# --off`) the tab closes as before. Ctrl+W on one pane of a split Orchestrator tab still closes
# that pane. Real check with disposable ccnest windows started without a console window
# (CREATE_NO_WINDOW); keys and the mouse go in with WriteConsoleInputW (the inner mode of
# dblclick-rename-tab.ps1), the screen is read back the same way.
#
# The user's ccnest and the real %APPDATA%\ccnest files are not touched: CCNEST_PID is removed
# (--list / --parent name the disposable window with --to; --close has no --to, so its
# CCNEST_PID / CCNEST_PANE are set to the disposable window only for that one command), names /
# holds / groups / the parent mark / sends.log / ui.json are temp files, CCNEST_WINDOW_STATE=off,
# CCNEST_JP_TITLE=off, CCNEST_AUTO_GROUP=off, WORKLOG_OFF=1. The panes run a fake claude.
#
# Window W (sidebar on): alpha (Orchestrator mark seeded), bravo, cc, delta
#  1. middle-click the alpha row -> still 4 tabs, alpha is the parent, its fake claude is alive,
#     the last row says "Orchestrator ... not closed"
#  2. alpha in front, Ctrl+W -> the same
#  3. `--close --after 0 --session <alpha>` -> exit 1, stderr names Orchestrator; 5 s later still
#     4 tabs
#  4. (passes) middle-click bravo -> 3 tabs
#  5. right-click alpha -> "take Orchestrator off" -> alpha in front, Ctrl+W -> alpha is gone
#  6. `--parent --session <delta>` -> `--close` exit 1 -> `--parent --off` -> `--close --after 0`
#     exit 0 and delta is gone within 7 s
# Window T (CCNEST_SIDEBAR=off = the tab bar): xray (mark seeded), yankee
#  7. middle-click "1:xray" on the tab bar -> still 2 tabs
#  8. xray in front, Ctrl+D (split) -> Ctrl+W: 2 panes -> 1, the tab stays; Ctrl+W again -> the
#     tab stays (1 pane)
#  9. `--close --after 6 --session <yankee>` then at once `--parent --session <yankee>` -> 10 s
#     later yankee is still there
# ASCII only: Japanese is written as code points.
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe')
)
$ErrorActionPreference = 'Stop'

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$env:WORKLOG_OFF = '1'
$exe = (Resolve-Path $Exe).Path
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$tag = 'ccnest-e2e-orch-noclose-' + (Get-Date -Format 'HHmmss')
$work = Join-Path $env:TEMP $tag
New-Item -ItemType Directory -Force $work | Out-Null
if ($work -match ' ') { throw "TEMP must not contain spaces for this script" }
$parentFile = Join-Path $work 'tab-parent.json'
$screenFile = Join-Path $work 'screen.txt'
$utf8 = New-Object Text.UTF8Encoding $false
function U($codes) { -join ($codes | ForEach-Object { [char]$_ }) }
$PARENT = 'Orchestrator'                                     # the parent header
$KEEP = U 0x9589, 0x3058, 0x307E, 0x305B, 0x3093             # (is) not closed
$TAKEOFF = 'Orchestrator ' + (U 0x3092, 0x5916, 0x3059)      # take Orchestrator off

# Fake claude for the panes: just waits (the tab name comes from the session log).
$shim = Join-Path $work 'claude-shim.cmd'
Set-Content $shim @('@echo off', 'title claude', 'echo SHIM idle', 'powershell.exe -NoProfile -Command Start-Sleep -Seconds 600') -Encoding ASCII
# A fake `claude` first on PATH in case anything asks `claude -p` (the AI groups are off).
$binDir = Join-Path $work 'bin'
New-Item -ItemType Directory -Force $binDir | Out-Null
Set-Content (Join-Path $binDir 'claude.cmd') @('@echo off', 'echo Spike') -Encoding ASCII

# Fake session logs (the name is settled: custom-title) under ~/.claude/projects/<cwd encoded>.
$enc = -join ($work.ToCharArray() | ForEach-Object { if ($_ -match '[A-Za-z0-9]') { $_ } else { '-' } })
$projDir = Join-Path $env:USERPROFILE ".claude\projects\$enc"
if (Test-Path $projDir) { throw "projects dir already exists: $projDir" }
New-Item -ItemType Directory -Force $projDir | Out-Null
function New-Session($name) {
  $id = [guid]::NewGuid().ToString()
  $lines = @(
    ('{"type":"user","message":{"role":"user","content":"please work on ' + $name + '"},"sessionId":"' + $id + '"}'),
    ('{"type":"custom-title","customTitle":"' + $name + '","sessionId":"' + $id + '"}')
  )
  [IO.File]::WriteAllText((Join-Path $projDir "$id.jsonl"), ($lines -join "`n") + "`n", $utf8)
  $id
}
$ids = [ordered]@{}
foreach ($n in @('alpha', 'bravo', 'cc', 'delta', 'xray', 'yankee')) { $ids[$n] = New-Session $n }

function Write-Run($file, $names, $sidebarOff) {
  $lines = @('@echo off', 'set CCNEST_PID=', 'set WORKLOG_OFF=1', 'set CCNEST_JP_TITLE=off', 'set CCNEST_WINDOW_STATE=off', 'set CCNEST_AUTO_GROUP=off', "set CCNEST_UI_PREFS=$(Join-Path $work 'ui.json')", 'set CCNEST_USAGE=off')
  if ($sidebarOff) { $lines += 'set CCNEST_SIDEBAR=off' }
  $resume = ($names | ForEach-Object { "--resume $($ids[$_])" }) -join ' '
  $lines += @("set CCNEST_TAB_NAMES=$(Join-Path $work 'tab-names.json')", "set CCNEST_TAB_HOLDS=$(Join-Path $work 'tab-holds.json')", "set CCNEST_TAB_GROUPS=$(Join-Path $work 'tab-groups.json')", "set CCNEST_TAB_PARENT=$parentFile", "set CCNEST_SENDS_LOG=$(Join-Path $work 'sends.log')", "set CCNEST_CLAUDE_BIN=$shim", "set `"PATH=$binDir;%PATH%`"", "`"$exe`" `"$work`" $resume")
  Set-Content $file $lines -Encoding ASCII
}

$OPEN = [string][char]0x25BE  # open header
$FOLD = [string][char]0x25B8  # folded header
$NROWS = 16
# Rows 0..15, then the last row (the status line with the notice).
$ROWS = ((0..($NROWS - 1)) + @(-1)) -join ','

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
# Runs the inner mode; returns the 16 rows (Raw / Text / Side) and the last row as .Last.
function Send($ccId, $ops) {
  if (-not $ops) { $ops = 'sleep:1' }
  $args2 = "-NoProfile -ExecutionPolicy Bypass -File `"$inner`" -Inner run -ProcId $ccId -Out `"$screenFile`" -Ops `"$ops`" -AlsoRows `"$ROWS`" -RowAttrs"
  $si = New-Object Diagnostics.ProcessStartInfo 'powershell.exe', $args2
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true
  $pr = [Diagnostics.Process]::Start($si)
  if (-not $pr.WaitForExit(60000)) { Kill-Tree $pr.Id; throw "inner timed out" }
  $l = @(Get-Content $screenFile -Encoding UTF8)
  if ($l.Count -lt 2 + 2 * ($NROWS + 1)) { throw "inner failed: $($l -join ' ')" }
  $rows = @()
  for ($r = 0; $r -le $NROWS; $r++) {
    $raw = $l[2 + 2 * $r]
    $side = if ($raw.Length -ge 27) { ($raw.Substring(1, 26) -replace "`0", '').TrimEnd() } else { '' }
    $rows += @{ Raw = $raw; Text = ($raw -replace "`0", '').TrimEnd(); Side = $side }
  }
  , $rows
}
# The status line (the last screen row) of a Send result.
function LastRow($rows) { $rows[$NROWS].Text }
function RowNamed($rows, $name) {
  for ($r = 2; $r -lt $NROWS; $r++) {
    if ($rows[$r].Side -match "^\s\S{0,2}\s*\d+ $([regex]::Escape($name))$") { return $r }
  }
  -1
}
function GroupOf($rows, $name) {
  $r = RowNamed $rows $name; if ($r -lt 0) { return '(no row)' }
  for ($k = $r - 1; $k -ge 2; $k--) { if ($rows[$k].Side -match "^[$OPEN$FOLD] (\S+)") { return $Matches[1] } }
  ''
}
function DumpSide($rows) { for ($r = 2; $r -lt $NROWS; $r++) { if ($rows[$r].Side) { "   [$r] " + $rows[$r].Side } } }

function Start-Cc($runFile) {
  $before = @(Get-Process ccnest* -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
  $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$runFile`""
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
  $proc = [Diagnostics.Process]::Start($si)
  $deadline = (Get-Date).AddSeconds(20); $id = $null
  do {
    Start-Sleep -Milliseconds 500
    $id = (Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $proc.Id -and $before -notcontains $_.ProcessId -and $_.Name -like '*.exe' -and $_.Name -ne 'conhost.exe' } | Select-Object -First 1).ProcessId
  } while (-not $id -and (Get-Date) -lt $deadline)
  if (-not $id) { Kill-Tree $proc.Id; throw "no ccnest under $($proc.Id)" }
  Start-Sleep -Seconds 3
  @{ Host = $proc; Cc = $id }
}
function Stop-Cc($h) {
  if ($h) {
    Kill-Tree $h.Cc; Kill-Tree $h.Host.Id
    # A forced kill skips Drop, so the request folder is removed here.
    $dir = Join-Path $env:APPDATA "ccnest\requests\$($h.Cc)"
    if ($h.Cc -and (Test-Path $dir)) { Remove-Item $dir -Recurse -Force }
  }
}
function Wait-For($ccId, $sec, $test) {
  $s = $null
  $deadline = (Get-Date).AddSeconds($sec)
  do { $s = Send $ccId 'sleep:200'; if (& $test $s) { break }; Start-Sleep -Milliseconds 800 } while ((Get-Date) -lt $deadline)
  , $s
}
# Right-click the row $r, then click the menu item whose text contains $label.
function Menu-PickLabel($ccId, $r, $label) {
  $s = Send $ccId "rclick:8,$r|sleep:300"
  $at = -1
  for ($k = $r + 1; $k -lt [Math]::Min($NROWS, $r + 12); $k++) { if ($s[$k].Text.Contains($label)) { $at = $k; break } }
  if ($at -lt 0) { [void](Send $ccId 'esc|sleep:200'); return $false }
  [void](Send $ccId "click:12,$at|sleep:400")
  $true
}
# Run a ccnest command under an orphaned cmd.exe and keep (Code, Out, Err, Sec) in $last.
# $closePid: for --close only (it has no --to) - CCNEST_PID / CCNEST_PANE of the disposable
# window for that one command.
function Run-Ccnest($argList, $closePid = $null) {
  $o = Join-Path $work 'cmd.out'; $e = Join-Path $work 'cmd.err'; $c = Join-Path $work 'cmd.code'; $s = Join-Path $work 'cmd.start'
  Remove-Item $o, $e, $c, $s -ErrorAction SilentlyContinue
  $bat = Join-Path $work 'run-cmd.cmd'
  $lines = @('@echo off', 'set CCNEST_PID=', 'set CCNEST_PANE=')
  if ($closePid) { $lines += @("set CCNEST_PID=$closePid", 'set CCNEST_PANE=1') }
  $lines += @(
    'ping -n 2 127.0.0.1 >nul',
    "echo.>$s",
    "`"$exe`" $($argList -join ' ') >$o 2>$e",
    ">$c echo %errorlevel%"
  )
  Set-Content $bat $lines -Encoding ASCII
  Start-Process cmd.exe -ArgumentList "/c start `"`" /b cmd.exe /c $bat" -WindowStyle Hidden
  $started = $null; $until = (Get-Date).AddSeconds(25)
  while ((Get-Date) -lt $until -and -not (Test-Path $c)) {
    if (-not $started -and (Test-Path $s)) { $started = Get-Date }
    Start-Sleep -Milliseconds 50
  }
  if (-not $started) { $started = Get-Date }
  $sec = [math]::Round(((Get-Date) - $started).TotalSeconds, 1)
  Start-Sleep -Milliseconds 100
  $code = if (Test-Path $c) { [int]((Get-Content $c -Raw).Trim()) } else { -1 }
  $r = [pscustomobject]@{ Code = $code; Out = (Get-Content $o -Raw -Encoding UTF8 -ErrorAction SilentlyContinue); Err = (Get-Content $e -Raw -Encoding UTF8 -ErrorAction SilentlyContinue); Sec = $sec }
  "  $ ccnest $($argList -join ' ')$(if ($closePid) { "  [CCNEST_PID=$closePid]" })"
  "    exit=$($r.Code) ($($r.Sec)s)"
  foreach ($line in (("$($r.Out)`n$($r.Err)") -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -First 4)) { "    | $line" }
  $script:last = $r
}
function ListTabs($ccId) {
  Run-Ccnest @('--list', '--to', $ccId) | Out-Null
  @($last.Out | ConvertFrom-Json) | ForEach-Object { $_ }
}
function Titles($tabs) { (@($tabs) | ForEach-Object { $_.title }) -join ',' }
function TabOf($tabs, $name) { @($tabs | Where-Object { $_.title -eq $name }) | Select-Object -First 1 }
# The tab that has a pane of session $sid (a split tab is named after its focused pane).
function TabWithSid($tabs, $sid) { @($tabs | Where-Object { @($_.panes | Where-Object { $_.session_id -eq $sid }).Count -gt 0 }) | Select-Object -First 1 }
# The fake claude of a session is running (its command line carries the session id).
function Alive($sid) { @(Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne $h.Cc -and $_.Name -ne 'ccnest.exe' -and $_.CommandLine -and $_.CommandLine.Contains($sid) }).Count -gt 0 }
function Wait-Tabs($ccId, $sec, $test) {
  $t = $null
  $deadline = (Get-Date).AddSeconds($sec)
  do { $t = @(ListTabs $ccId); if (& $test $t) { break }; Start-Sleep -Milliseconds 700 } while ((Get-Date) -lt $deadline)
  , $t
}

$beforePids = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$h = $null
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
try {
  [IO.File]::WriteAllText($parentFile, ('{"' + $ids.alpha + '":1}'), $utf8)
  $run = Join-Path $work 'runW.cmd'; Write-Run $run @('alpha', 'bravo', 'cc', 'delta') $false
  $h = Start-Cc $run
  "   disposable ccnest pid: $($h.Cc)"
  $s = Wait-For $h.Cc 20 { param($x) (RowNamed $x 'delta') -ge 0 -and (GroupOf $x 'alpha') -eq $PARENT }
  DumpSide $s
  Check ((GroupOf $s 'alpha') -eq $PARENT) "alpha opens as the Orchestrator (seeded mark)"
  $tabs = @(ListTabs $h.Cc)
  Check ($tabs.Count -eq 4 -and (TabOf $tabs 'alpha').parent -eq $true) "--list: 4 tabs, alpha is the parent"
  Check (Alive $ids.alpha) "alpha's fake claude is running"

  "1. middle-click the alpha row (the Orchestrator)"
  $s = Send $h.Cc "mclick:8,$(RowNamed $s 'alpha')|sleep:300"
  $note = LastRow $s
  "   last row: $note"
  Check ($note.Contains($PARENT) -and $note.Contains($KEEP)) "the status line says the Orchestrator is not closed"
  $tabs = @(ListTabs $h.Cc)
  Check ($tabs.Count -eq 4 -and (TabOf $tabs 'alpha').parent -eq $true) "still 4 tabs, alpha is the parent ($(Titles $tabs))"
  Check (Alive $ids.alpha) "alpha's fake claude is still running"

  "2. alpha in front, Ctrl+W"
  $s = Send $h.Cc 'sleep:200'
  $s = Send $h.Cc "click:8,$(RowNamed $s 'alpha')|sleep:700"
  $tabs = @(ListTabs $h.Cc)
  Check ((TabOf $tabs 'alpha').active -eq $true) "alpha is the front tab"
  $s = Send $h.Cc 'ctrl:w|sleep:300'
  $note = LastRow $s
  "   last row: $note"
  Check ($note.Contains($PARENT) -and $note.Contains($KEEP)) "the status line says the Orchestrator is not closed"
  $tabs = @(ListTabs $h.Cc)
  Check ($tabs.Count -eq 4 -and (TabOf $tabs 'alpha').parent -eq $true) "still 4 tabs, alpha is the parent ($(Titles $tabs))"
  Check (Alive $ids.alpha) "alpha's fake claude is still running"

  "3. ccnest --close --after 0 --session <alpha>"
  Run-Ccnest @('--close', '--after', '0', '--session', $ids.alpha) $h.Cc
  Check ($last.Code -eq 1 -and "$($last.Err)".Contains($PARENT)) "exit 1, stderr names the Orchestrator"
  Start-Sleep -Seconds 5
  $tabs = @(ListTabs $h.Cc)
  Check ($tabs.Count -eq 4 -and (TabOf $tabs 'alpha')) "5 s later still 4 tabs ($(Titles $tabs))"
  Check (Alive $ids.alpha) "alpha's fake claude is still running"

  "4. (passes) middle-click bravo (no mark)"
  $s = Send $h.Cc 'sleep:200'
  [void](Send $h.Cc "mclick:8,$(RowNamed $s 'bravo')|sleep:300")
  $tabs = Wait-Tabs $h.Cc 5 { param($t) $t.Count -eq 3 }
  Check ($tabs.Count -eq 3 -and -not (TabOf $tabs 'bravo')) "bravo closed: 3 tabs ($(Titles $tabs))"

  "5. right-click alpha -> take the Orchestrator mark off -> Ctrl+W closes it"
  $s = Send $h.Cc 'sleep:200'
  Check (Menu-PickLabel $h.Cc (RowNamed $s 'alpha') $TAKEOFF) "the menu has '$TAKEOFF'"
  $s = Wait-For $h.Cc 4 { param($x) (GroupOf $x 'alpha') -ne $PARENT }
  DumpSide $s
  $tabs = @(ListTabs $h.Cc)
  Check (-not (TabOf $tabs 'alpha').parent) "alpha is no longer the parent"
  $s = Send $h.Cc "click:8,$(RowNamed $s 'alpha')|sleep:700"
  $tabs = @(ListTabs $h.Cc)
  Check ((TabOf $tabs 'alpha').active -eq $true) "alpha is the front tab"
  [void](Send $h.Cc 'ctrl:w|sleep:300')
  $tabs = Wait-Tabs $h.Cc 5 { param($t) -not (TabOf $t 'alpha') }
  Check ($tabs.Count -eq 2 -and -not (TabOf $tabs 'alpha')) "alpha closed by Ctrl+W: 2 tabs ($(Titles $tabs))"

  "6. --parent delta -> --close refused -> --parent --off -> --close closes it"
  Run-Ccnest @('--parent', '--to', $h.Cc, '--session', $ids.delta)
  Check ($last.Code -eq 0) "--parent: exit 0"
  Run-Ccnest @('--close', '--after', '0', '--session', $ids.delta) $h.Cc
  Check ($last.Code -eq 1 -and "$($last.Err)".Contains($PARENT)) "--close: exit 1, names the Orchestrator"
  Run-Ccnest @('--parent', '--off', '--to', $h.Cc, '--session', $ids.delta)
  Check ($last.Code -eq 0) "--parent --off: exit 0"
  Run-Ccnest @('--close', '--after', '0', '--session', $ids.delta) $h.Cc
  Check ($last.Code -eq 0) "--close: exit 0"
  $tabs = Wait-Tabs $h.Cc 7 { param($t) -not (TabOf $t 'delta') }
  Check ($tabs.Count -eq 1 -and -not (TabOf $tabs 'delta')) "delta closed within 7 s ($(Titles $tabs))"
  Stop-Cc $h; $h = $null

  "7. the tab bar (CCNEST_SIDEBAR=off): middle-click 1:xray (the Orchestrator)"
  [IO.File]::WriteAllText($parentFile, ('{"' + $ids.xray + '":1}'), $utf8)
  $runT = Join-Path $work 'runT.cmd'; Write-Run $runT @('xray', 'yankee') $true
  $h = Start-Cc $runT
  "   disposable ccnest pid: $($h.Cc)"
  $s = Wait-For $h.Cc 15 { param($x) $x[0].Text -match '\b1:xray' -and $x[0].Text -match '\b2:yankee' }
  "   [0] " + $s[0].Text
  $tabs = @(ListTabs $h.Cc)
  Check ($tabs.Count -eq 2 -and (TabOf $tabs 'xray').parent -eq $true) "xray is the parent"
  $col = $s[0].Text.IndexOf('1:xray') + 2
  $s = Send $h.Cc "mclick:$col,0|sleep:300"
  $note = LastRow $s
  "   last row: $note"
  Check ($note.Contains($PARENT) -and $note.Contains($KEEP)) "the status line says the Orchestrator is not closed"
  $tabs = @(ListTabs $h.Cc)
  Check ($tabs.Count -eq 2 -and (TabOf $tabs 'xray')) "still 2 tabs ($(Titles $tabs))"
  Check (Alive $ids.xray) "xray's fake claude is still running"

  "8. xray in front, Ctrl+D (split) -> Ctrl+W closes one pane -> Ctrl+W again is refused"
  $s = Send $h.Cc "click:$col,0|sleep:700"
  $tabs = @(ListTabs $h.Cc)
  Check ((TabWithSid $tabs $ids.xray).active -eq $true) "xray is the front tab"
  [void](Send $h.Cc 'ctrl:d|sleep:1500')
  $tabs = Wait-Tabs $h.Cc 6 { param($t) @((TabWithSid $t $ids.xray).panes).Count -eq 2 }
  "   panes: " + (@($tabs) | ForEach-Object { "$($_.title)=$(@($_.panes).Count)" }) -join ' '
  Check (@((TabWithSid $tabs $ids.xray).panes).Count -eq 2) "xray has 2 panes"
  [void](Send $h.Cc 'ctrl:w|sleep:500')
  $tabs = Wait-Tabs $h.Cc 5 { param($t) @((TabWithSid $t $ids.xray).panes).Count -eq 1 }
  Check ($tabs.Count -eq 2 -and @((TabWithSid $tabs $ids.xray).panes).Count -eq 1 -and (TabWithSid $tabs $ids.xray).parent -eq $true) "one pane closed: xray stays (1 pane, still the parent)"
  $s = Send $h.Cc 'ctrl:w|sleep:300'
  $note = LastRow $s
  "   last row: $note"
  Check ($note.Contains($PARENT) -and $note.Contains($KEEP)) "the status line says the Orchestrator is not closed"
  Start-Sleep -Seconds 1
  $tabs = @(ListTabs $h.Cc)
  Check ($tabs.Count -eq 2 -and @((TabWithSid $tabs $ids.xray).panes).Count -eq 1) "the last pane stays: 2 tabs ($(Titles $tabs))"
  Check (Alive $ids.xray) "xray's fake claude is still running"

  "9. --close --after 6 <yankee>, then --parent <yankee> before the time"
  Run-Ccnest @('--close', '--after', '6', '--session', $ids.yankee) $h.Cc
  Check ($last.Code -eq 0) "--close: exit 0 (scheduled)"
  Run-Ccnest @('--parent', '--to', $h.Cc, '--session', $ids.yankee)
  Check ($last.Code -eq 0) "--parent: exit 0"
  Start-Sleep -Seconds 10
  $tabs = @(ListTabs $h.Cc)
  Check ($tabs.Count -eq 2 -and (TabOf $tabs 'yankee').parent -eq $true) "10 s later yankee is still there, the parent ($(Titles $tabs))"
  $s = Send $h.Cc 'sleep:200'
  "   last row: $(LastRow $s)"
  Stop-Cc $h; $h = $null

  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  Stop-Cc $h
  Start-Sleep -Milliseconds 800
  if ($projDir -and (Test-Path $projDir)) { Remove-Item $projDir -Recurse -Force -ErrorAction SilentlyContinue }
  if ($work -and (Test-Path $work)) { Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue }
  "ccnest processes before=$($beforePids.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.1 - 2026-12-22 - New (v0.1.81): the Orchestrator tab is not closed by middle-click (the
#                       sessions list and the tab bar), Ctrl+W on its last pane or `--close`
#                       (exit 1); after the mark is taken off it closes as before; Ctrl+W on a
#                       split pane still closes that pane; a --close scheduled before the tab
#                       became the Orchestrator does not close it.
