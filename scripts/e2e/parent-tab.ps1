# The parent tab (v0.1.71 P2): mark one tab as the parent (the tab that hands out work to the
# others). It sits at the top of the sessions list under its own header, is never sent to the
# AI grouping, and is set / taken off with `ccnest --parent [--off] [--session <uuid>]` or the
# right-click menu of its row. Real check with disposable ccnest windows started without a
# console window (CREATE_NO_WINDOW); keys and the mouse go in with WriteConsoleInputW (the
# inner mode of dblclick-rename-tab.ps1), the screen is read back the same way.
#
# The user's ccnest and the real %APPDATA%\ccnest files are not touched: CCNEST_PID is removed
# (every command names the disposable window with --to), names / holds / groups / the parent
# mark / sends.log / ui.json are temp files, CCNEST_WINDOW_STATE=off, CCNEST_JP_TITLE=off.
# The group request calls `claude -p` found on PATH, so a fake `claude.cmd` (Haiku) is put
# first on PATH and logs every call. The sessions are opened with --resume and fake session
# logs that carry a /rename name (custom-title) = the tab name is settled, so every tab that
# has no group entry would be asked for one.
#
# Window W (sidebar on, AI groups on): alpha (parent mark seeded, no group entry), bravo / cc
# (Spike by user), delta (dance by user), echo (no entry -> the fake answers Spike).
#  1. alpha opens as the parent: the parent header is the first row, alpha right under it,
#     then Spike, dance (echo under ungrouped until its answer)
#  2. the AI grouping: echo is asked and goes to Spike; alpha (the parent) is never asked and
#     has no tab-groups.json entry
#  3. --list: alpha is number 1 and the only tab with parent true
#  4. `--parent` typed "inside" delta (the session found in the parent command line, no
#     --session): exit 0, one line naming delta and the previous parent alpha; delta is under
#     the parent header, alpha is not; tab-parent.json holds delta only; --list: delta is the
#     only parent and keeps its number (the list does not move tabs: only the tab bar does)
#  5. `--parent --off --session <delta>`: delta is back under dance (its group was kept), no
#     parent header, the group order is the one before (Spike, dance), tab-parent.json empty
#  6. right-click cc -> "make parent": cc under the parent header on top; tab-parent.json = cc
#  7. right-click cc -> "take parent off": cc back under Spike, no parent header
#  8. refused / no change: no session at all (no --session, nothing in the parent command
#     line) -> exit 1 at once; an unknown session -> exit 1; --off on a tab that is not the
#     parent -> exit 0 "is not the parent"; a pid that is not running -> exit 1; the mark file
#     is still empty
# Window T (CCNEST_SIDEBAR=off = the tab bar, AI groups off): xray, yankee, zulu
#  9. `--parent --session <zulu>`: the tab bar starts with "1:zulu" (moved to the front)
# 9b. (v0.1.72) foxtrot has no name: the last user text starts with the Orchestrator's mark
#     line -> the tab is named after the next line; a text with only the mark (new or old)
#     keeps the name; the old mark is skipped too; a text without the mark is as before
# 10. (-OldExe <exe> ..., e.g. the v0.1.70 ccnest.exe) a window of an older version answers
#     `--parent` with "old version, reopen the window" (exit 1) and nothing changes
# ASCII only (no BOM needed): Japanese is written as code points.
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [string[]]$OldExe
)
$ErrorActionPreference = 'Stop'
# `powershell -File` passes "a,b" as one string: split it here.
$OldExe = @($OldExe | ForEach-Object { $_ -split ',' } | Where-Object { $_ })

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$tag = 'ccnest-e2e-parent-tab-' + (Get-Date -Format 'HHmmss')
$work = Join-Path $env:TEMP $tag
New-Item -ItemType Directory -Force $work | Out-Null
if ($work -match ' ') { throw "TEMP must not contain spaces for this script" }
$groupsFile = Join-Path $work 'tab-groups.json'
$parentFile = Join-Path $work 'tab-parent.json'
$callsFile = Join-Path $work 'haiku-calls.txt'
$screenFile = Join-Path $work 'screen.txt'
$utf8 = New-Object Text.UTF8Encoding $false
function U($codes) { -join ($codes | ForEach-Object { [char]$_ }) }
# v0.1.72: the on-screen name of the parent is "Orchestrator" (the old header was U+89AA).
$PARENT = 'Orchestrator'                                   # the parent header
$OLDPARENT = U 0x89AA                                      # the v0.1.71 word (must not be on screen)
$UNGROUPED = U 0x672A, 0x5206, 0x985E                      # ungrouped
$MAKE = 'Orchestrator ' + (U 0x306B, 0x3059, 0x308B)       # make parent
$TAKEOFF = 'Orchestrator ' + (U 0x3092, 0x5916, 0x3059)    # take parent off
$OLDVER = U 0x53E4, 0x3044, 0x7248                            # old version
$PREV = (U 0x524D, 0x306E) + ' Orchestrator'               # previous parent
$NOTAB = U 0x3042, 0x308A, 0x307E, 0x305B, 0x3093          # (there) is not
$UNKNOWN = U 0x5206, 0x304B, 0x308A, 0x307E, 0x305B, 0x3093 # cannot tell
$NOTPARENT = U 0x3067, 0x306F, 0x3042, 0x308A, 0x307E, 0x305B, 0x3093 # is not (the parent)

# Fake claude for the panes: just waits (the tab name comes from the session log).
$shim = Join-Path $work 'claude-shim.cmd'
# `title claude` = the terminal title says nothing (ccnest ignores "claude"), so a tab without
# a name falls back to the last user text.
Set-Content $shim @('@echo off', 'title claude', 'echo SHIM idle', 'powershell.exe -NoProfile -Command Start-Sleep -Seconds 600') -Encoding ASCII

# Fake `claude -p` (Haiku) first on PATH: logs the tab name of every call, answers Spike.
$binDir = Join-Path $work 'bin'
New-Item -ItemType Directory -Force $binDir | Out-Null
$fakePs = Join-Path $work 'fake-haiku.ps1'
Set-Content $fakePs @(
  '[Console]::InputEncoding = [Text.Encoding]::UTF8',
  '$in = [Console]::In.ReadToEnd()',
  '$tab = "?"',
  'foreach ($t in @("alpha", "bravo", "cc", "delta", "echo", "xray", "yankee", "zulu", "oscar")) { if ($in -match "(?m): $t\r?$") { $tab = $t } }',
  "Add-Content -Path '$callsFile' -Value `$tab -Encoding UTF8",
  '"Spike"'
) -Encoding ASCII
Set-Content (Join-Path $binDir 'claude.cmd') @('@echo off', "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$fakePs`"") -Encoding ASCII

# Fake session logs (the name is settled: custom-title) under ~/.claude/projects/<cwd encoded>.
$enc = -join ($work.ToCharArray() | ForEach-Object { if ($_ -match '[A-Za-z0-9]') { $_ } else { '-' } })
$projDir = Join-Path $env:USERPROFILE ".claude\projects\$enc"
if (Test-Path $projDir) { throw "projects dir already exists: $projDir" }
New-Item -ItemType Directory -Force $projDir | Out-Null
function New-Session($name) {
  $id = [guid]::NewGuid().ToString()
  $lines = @(
    ('{"type":"user","message":{"role":"user","content":"please work on ' + $name + '"},"sessionId":"' + $id + '"}'),
    ('{"type":"ai-title","aiTitle":"' + $name + '-work","sessionId":"' + $id + '"}'),
    ('{"type":"custom-title","customTitle":"' + $name + '","sessionId":"' + $id + '"}')
  )
  [IO.File]::WriteAllText((Join-Path $projDir "$id.jsonl"), ($lines -join "`n") + "`n", $utf8)
  $id
}
$ids = [ordered]@{}
foreach ($n in @('alpha', 'bravo', 'cc', 'delta', 'echo', 'xray', 'yankee', 'zulu', 'oscar')) { $ids[$n] = New-Session $n }
# v0.1.72: the mark the Orchestrator puts on the first line of a sent text. A tab with no name
# (no custom-title, no AI title) is named after the last user text; the mark must not be it.
$MARK = (U 0xFF08) + 'Orchestrator ' + (U 0x304B, 0x3089, 0x30FB, 0x3086, 0x3046, 0x3055, 0x3093, 0x306E, 0x6307, 0x793A, 0xFF09)
$OLDMARK = (U 0xFF08, 0x89AA, 0x30BF, 0x30D6, 0x304B, 0x3089, 0x30FB, 0x3086, 0x3046, 0x3055, 0x3093, 0x306E, 0x6307, 0x793A, 0xFF09)
function User-Line($id, $text) { '{"type":"user","message":{"role":"user","content":' + ($text | ConvertTo-Json -Compress) + '},"sessionId":"' + $id + '"}' }
function Add-UserText($id, $text) { [IO.File]::AppendAllText((Join-Path $projDir "$id.jsonl"), (User-Line $id $text) + "`n", $utf8) }
$ids.foxtrot = [guid]::NewGuid().ToString()
[IO.File]::WriteAllText((Join-Path $projDir "$($ids.foxtrot).jsonl"), ((User-Line $ids.foxtrot 'please work on foxtrot') + "`n" + (User-Line $ids.foxtrot "$MARK`nfoxtrot-task`nmore words") + "`n"), $utf8)
$seed = '{"' + $ids.bravo + '":{"group":"Spike","by":"user","at":1},"' + $ids.cc + '":{"group":"Spike","by":"user","at":1},"' + $ids.delta + '":{"group":"dance","by":"user","at":1}}'
[IO.File]::WriteAllText($groupsFile, $seed, $utf8)
[IO.File]::WriteAllText($parentFile, ('{"' + $ids.alpha + '":1}'), $utf8)

function Write-Run($file, $names, $autoOff, $sidebarOff, $exePath = $exe) {
  $lines = @('@echo off', 'set CCNEST_PID=', 'set CCNEST_JP_TITLE=off', 'set CCNEST_WINDOW_STATE=off', "set CCNEST_UI_PREFS=$(Join-Path $work 'ui.json')", 'set CCNEST_USAGE=off', 'set CCNEST_AUTO_GROUP_RETRY_SEC=600')
  if ($autoOff) { $lines += 'set CCNEST_AUTO_GROUP=off' }
  if ($sidebarOff) { $lines += 'set CCNEST_SIDEBAR=off' }
  $resume = ($names | ForEach-Object { "--resume $($ids[$_])" }) -join ' '
  $lines += @("set CCNEST_TAB_NAMES=$(Join-Path $work 'tab-names.json')", "set CCNEST_TAB_HOLDS=$(Join-Path $work 'tab-holds.json')", "set CCNEST_TAB_GROUPS=$groupsFile", "set CCNEST_TAB_PARENT=$parentFile", "set CCNEST_SENDS_LOG=$(Join-Path $work 'sends.log')", "set CCNEST_CLAUDE_BIN=$shim", "set `"PATH=$binDir;%PATH%`"", "`"$exePath`" `"$work`" $resume")
  Set-Content $file $lines -Encoding ASCII
}

$OPEN = [string][char]0x25BE  # open header
$FOLD = [string][char]0x25B8  # folded header
$NROWS = 16
$ROWS = (0..($NROWS - 1)) -join ','

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
function Send($ccId, $ops) {
  if (-not $ops) { $ops = 'sleep:1' }
  $args2 = "-NoProfile -ExecutionPolicy Bypass -File `"$inner`" -Inner run -ProcId $ccId -Out `"$screenFile`" -Ops `"$ops`" -AlsoRows `"$ROWS`" -RowAttrs"
  $si = New-Object Diagnostics.ProcessStartInfo 'powershell.exe', $args2
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true
  $pr = [Diagnostics.Process]::Start($si)
  if (-not $pr.WaitForExit(60000)) { Kill-Tree $pr.Id; throw "inner timed out" }
  $l = @(Get-Content $screenFile -Encoding UTF8)
  if ($l.Count -lt 2 + 2 * $NROWS) { throw "inner failed: $($l -join ' ')" }
  $rows = @()
  for ($r = 0; $r -lt $NROWS; $r++) {
    $raw = $l[2 + 2 * $r]
    $side = if ($raw.Length -ge 27) { ($raw.Substring(1, 26) -replace "`0", '').TrimEnd() } else { '' }
    $rows += @{ Raw = $raw; Text = ($raw -replace "`0", '').TrimEnd(); Side = $side }
  }
  , $rows
}
function RowNamed($rows, $name) {
  for ($r = 2; $r -lt $rows.Count; $r++) {
    if ($rows[$r].Side -match "^\s\S{0,2}\s*\d+ $([regex]::Escape($name))$") { return $r }
  }
  -1
}
function HeaderOf($rows, $name) {
  for ($r = 2; $r -lt $rows.Count; $r++) {
    if ($rows[$r].Side -cmatch "^[$OPEN$FOLD] $([regex]::Escape($name))( |$)") { return $r }
  }
  -1
}
# The first header row (or -1).
function FirstHeader($rows) { for ($r = 2; $r -lt $rows.Count; $r++) { if ($rows[$r].Side -match "^[$OPEN$FOLD] ") { return $r } }; -1 }
function GroupOfRow($rows, $r) {
  for ($k = $r - 1; $k -ge 2; $k--) {
    if ($rows[$k].Side -match "^[$OPEN$FOLD] (\S+)") { return $Matches[1] }
  }
  ''
}
function GroupOf($rows, $name) { $r = RowNamed $rows $name; if ($r -lt 0) { return '(no row)' }; GroupOfRow $rows $r }
function DumpSide($rows) { for ($r = 2; $r -lt $rows.Count; $r++) { if ($rows[$r].Side) { "   [$r] " + $rows[$r].Side } } }
function Calls { if (Test-Path $callsFile) { @(Get-Content $callsFile -Encoding UTF8 | Where-Object { $_ }) } else { @() } }
function Marks { if (Test-Path $parentFile) { $o = Get-Content $parentFile -Raw -Encoding UTF8 | ConvertFrom-Json; @($o.PSObject.Properties | ForEach-Object { $_.Name }) } else { @() } }
function GroupEntry($id) { if (Test-Path $groupsFile) { (Get-Content $groupsFile -Raw -Encoding UTF8 | ConvertFrom-Json).$id } else { $null } }

function Start-Cc($runFile) {
  $before = @(Get-Process ccnest*, old* -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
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
    if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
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
  for ($k = $r + 1; $k -lt [Math]::Min($s.Count, $r + 12); $k++) { if ($s[$k].Text.Contains($label)) { $at = $k; break } }
  $items = @(($r + 2)..([Math]::Min($s.Count - 1, $r + 9)) | ForEach-Object { $t = $s[$_].Text; if ($t.Length -gt 8) { $t = $t.Substring(8) }; ($t.Substring(0, [Math]::Min(24, $t.Length)) -replace '[^\S ]|[─-╿]', '').Trim() } | Where-Object { $_ })
  if ($at -lt 0) { [void](Send $ccId 'esc|sleep:200'); return @{ Found = $false; Items = $items } }
  $s2 = Send $ccId "click:12,$at|sleep:400"
  @{ Found = $true; After = $s2; Items = $items }
}
# Run a ccnest command and keep (Code, Out, Err, Sec) in $last. It runs under an orphaned
# `cmd.exe /c run.cmd <parentArgs>` so the parent walk of `--parent` sees that cmd's command
# line (where <parentArgs> play the claude.exe flags) and then stops.
function Run-Ccnest($argList, $parentArgs = @()) {
  $o = Join-Path $work 'cmd.out'; $e = Join-Path $work 'cmd.err'; $c = Join-Path $work 'cmd.code'; $s = Join-Path $work 'cmd.start'
  Remove-Item $o, $e, $c, $s -ErrorAction SilentlyContinue
  $bat = Join-Path $work 'run-cmd.cmd'
  Set-Content $bat @(
    '@echo off',
    'ping -n 2 127.0.0.1 >nul',
    "echo.>$s",
    "`"$exe`" $($argList -join ' ') >$o 2>$e",
    ">$c echo %errorlevel%"
  ) -Encoding ASCII
  Start-Process cmd.exe -ArgumentList "/c start `"`" /b cmd.exe /c $bat $($parentArgs -join ' ')" -WindowStyle Hidden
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
  "  $ ccnest $($argList -join ' ')$(if ($parentArgs) { "  [parent: $($parentArgs -join ' ')]" })"
  "    exit=$($r.Code) ($($r.Sec)s)"
  foreach ($line in (("$($r.Out)`n$($r.Err)") -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -First 4)) { "    | $line" }
  $script:last = $r
}
function ListTabs($ccId) {
  Run-Ccnest @('--list', '--to', $ccId) | Out-Null
  @($last.Out | ConvertFrom-Json) | ForEach-Object { $_ }
}

$beforePids = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$h = $null
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
try {
  "1. alpha opens as the parent (seeded mark): the '$PARENT' header on top, alpha under it"
  $run = Join-Path $work 'runW.cmd'; Write-Run $run @('alpha', 'bravo', 'cc', 'delta', 'echo') $false $false
  $h = Start-Cc $run
  "   disposable ccnest pid: $($h.Cc)"
  $s = Wait-For $h.Cc 20 { param($x) (RowNamed $x 'echo') -ge 0 }
  DumpSide $s
  Check ((FirstHeader $s) -eq 2 -and (HeaderOf $s $PARENT) -eq 2) "the first row is the '$PARENT' header"
  Check ((RowNamed $s 'alpha') -eq 3 -and (GroupOf $s 'alpha') -eq $PARENT) "alpha is right under it"
  $hs = HeaderOf $s 'Spike'; $hd = HeaderOf $s 'dance'
  Check ($hs -gt 3 -and $hd -gt $hs) "then Spike, then dance (rows $hs, $hd)"
  Check ((GroupOf $s 'bravo') -eq 'Spike' -and (GroupOf $s 'cc') -eq 'Spike' -and (GroupOf $s 'delta') -eq 'dance') "bravo, cc under Spike; delta under dance"
  Check ($s[2].Side -ceq "$OPEN $PARENT") "the header reads '$OPEN $PARENT' in full (not cut): '$($s[2].Side)'"
  Check (@($s | Where-Object { $_.Text.Contains($OLDPARENT) }).Count -eq 0) "the old word is nowhere on the screen"

  "2. AI groups: echo is asked and goes to Spike; alpha (the parent) is never asked"
  $s = Wait-For $h.Cc 45 { param($x) (GroupOf $x 'echo') -eq 'Spike' }
  DumpSide $s
  Check ((GroupOf $s 'echo') -eq 'Spike') "echo went to Spike (the grouping works in this window)"
  Start-Sleep -Seconds 5
  $c = @(Calls)
  "   calls: $($c -join ',')"
  Check (@($c | Where-Object { $_ -eq 'echo' }).Count -eq 1) "echo asked once"
  Check (@($c | Where-Object { $_ -eq 'alpha' }).Count -eq 0) "alpha (the parent) never asked"
  Check ($null -eq (GroupEntry $ids.alpha)) "alpha has no tab-groups.json entry"
  Check ((GroupOf (Send $h.Cc 'sleep:200') 'alpha') -eq $PARENT) "alpha is still under the '$PARENT' header"

  "3. --list: alpha is number 1 and the only parent"
  $tabs = @(ListTabs $h.Cc)
  Check ($last.Code -eq 0 -and $tabs.Count -eq 5) "exit 0, five tabs"
  Check ($tabs[0].title -eq 'alpha' -and $tabs[0].number -eq 1 -and $tabs[0].parent -eq $true) "tab 1 = alpha, parent true"
  Check (@($tabs | Where-Object { $_.parent }).Count -eq 1) "one tab with parent true"

  "4. --parent typed inside delta (the session from the parent command line, no --session)"
  Run-Ccnest @('--parent', '--to', $h.Cc) @('--resume', $ids.delta)
  Check ($last.Code -eq 0) "exit 0"
  Check (@("$($last.Out)".Trim() -split "`n").Count -eq 1 -and $last.Out -match 'delta' -and $last.Out.Contains("$PREV") -and $last.Out -match 'alpha') "one line naming delta and the previous parent alpha"
  $s = Wait-For $h.Cc 6 { param($x) (GroupOf $x 'delta') -eq $PARENT }
  DumpSide $s
  Check ((HeaderOf $s $PARENT) -eq 2 -and (RowNamed $s 'delta') -eq 3) "delta is right under the '$PARENT' header on top"
  Check ((GroupOf $s 'alpha') -ne $PARENT -and (RowNamed $s 'alpha') -gt 3) "alpha left the '$PARENT' header ($(GroupOf $s 'alpha'))"
  $m = @(Marks)
  Check ($m.Count -eq 1 -and $m[0] -eq $ids.delta) "tab-parent.json holds delta only"
  $tabs = @(ListTabs $h.Cc)
  $pt = @($tabs | Where-Object { $_.parent })
  Check ($pt.Count -eq 1 -and $pt[0].title -eq 'delta' -and $pt[0].number -eq 4) "--list: delta is the only parent and is still number 4 (the list does not move tabs)"
  Check ((RowNamed $s 'delta') -eq 3 -and $s[3].Side -match '\b4 delta$') "the row reads '4 delta' (the number is kept)"

  "5. --parent --off --session <delta>: back under dance (the group was kept)"
  Run-Ccnest @('--parent', '--off', '--to', $h.Cc, '--session', $ids.delta)
  Check ($last.Code -eq 0 -and $last.Out -match 'delta') "exit 0, names delta"
  $s = Wait-For $h.Cc 6 { param($x) (GroupOf $x 'delta') -eq 'dance' }
  DumpSide $s
  Check ((GroupOf $s 'delta') -eq 'dance' -and (HeaderOf $s $PARENT) -lt 0) "delta under dance, no '$PARENT' header"
  Check ((HeaderOf $s 'Spike') -lt (HeaderOf $s 'dance')) "the group order is as before (Spike, then dance)"
  Check (@(Marks).Count -eq 0) "tab-parent.json is empty"
  Check (@(ListTabs $h.Cc | Where-Object { $_.parent }).Count -eq 0) "--list: no parent"

  "6. right-click cc -> make it the parent"
  $m = Menu-PickLabel $h.Cc (RowNamed $s 'cc') $MAKE
  "   menu: " + ($m.Items -join ' / ')
  Check $m.Found "the menu has the '$MAKE' item"
  if ($m.Found) {
    $s = Wait-For $h.Cc 4 { param($x) (GroupOf $x 'cc') -eq $PARENT }
    DumpSide $s
    Check ((HeaderOf $s $PARENT) -eq 2 -and (RowNamed $s 'cc') -eq 3) "cc right under the '$PARENT' header on top"
    $mk = @(Marks)
    Check ($mk.Count -eq 1 -and $mk[0] -eq $ids.cc) "tab-parent.json holds cc only"
    $pt = @(ListTabs $h.Cc | Where-Object { $_.parent })
    Check ($pt.Count -eq 1 -and $pt[0].title -eq 'cc') "--list: cc is the only parent"
  }

  "7. right-click cc -> take the parent mark off"
  $m = Menu-PickLabel $h.Cc (RowNamed $s 'cc') $TAKEOFF
  "   menu: " + ($m.Items -join ' / ')
  Check ($m.Found -and -not ($m.Items -join ' ').Contains($MAKE)) "the menu has '$TAKEOFF' (and not '$MAKE')"
  if ($m.Found) {
    $s = Wait-For $h.Cc 4 { param($x) (GroupOf $x 'cc') -eq 'Spike' }
    DumpSide $s
    Check ((GroupOf $s 'cc') -eq 'Spike' -and (HeaderOf $s $PARENT) -lt 0) "cc back under Spike, no '$PARENT' header"
    Check (@(Marks).Count -eq 0) "tab-parent.json is empty"
  }

  "8. refused / no change"
  Run-Ccnest @('--parent', '--to', $h.Cc)
  Check ($last.Code -eq 1 -and $last.Err.Contains($UNKNOWN) -and $last.Sec -lt 3) "no session at all: exit 1 at once ($($last.Sec) s)"
  $nobody = [guid]::NewGuid().ToString()
  Run-Ccnest @('--parent', '--to', $h.Cc, '--session', $nobody)
  Check ($last.Code -eq 1 -and $last.Err.Contains($NOTAB) -and $last.Err -match $nobody.Substring(0, 8)) "an unknown session: exit 1, names it"
  Run-Ccnest @('--parent', '--off', '--to', $h.Cc, '--session', $ids.bravo)
  Check ($last.Code -eq 0 -and $last.Out.Contains("Orchestrator $NOTPARENT")) "--off on bravo (not the parent): exit 0, says it is not the Orchestrator"
  $dead = (Start-Process cmd.exe -ArgumentList '/c', 'exit' -WindowStyle Hidden -PassThru -Wait).Id
  Run-Ccnest @('--parent', '--to', $dead, '--session', $ids.bravo)
  Check ($last.Code -eq 1 -and $last.Err -match "pid $dead") "a pid that is not running: exit 1"
  $s = Send $h.Cc 'sleep:300'
  Check (@(Marks).Count -eq 0 -and (HeaderOf $s $PARENT) -lt 0) "still no parent anywhere"
  Stop-Cc $h; $h = $null

  "9. the tab bar (CCNEST_SIDEBAR=off): --parent moves the tab to the front (number 1)"
  $runT = Join-Path $work 'runT.cmd'; Write-Run $runT @('xray', 'yankee', 'zulu', 'foxtrot') $true $true
  $h = Start-Cc $runT
  $s = Wait-For $h.Cc 15 { param($x) $x[0].Text -match '\b3:zulu' }
  "   [0] " + $s[0].Text
  Check ($s[0].Text -match '\b1:xray' -and $s[0].Text -match '\b3:zulu') "before: 1:xray ... 3:zulu"
  Run-Ccnest @('--parent', '--to', $h.Cc, '--session', $ids.zulu)
  Check ($last.Code -eq 0) "exit 0"
  $s = Wait-For $h.Cc 6 { param($x) $x[0].Text -match '\b1:zulu' }
  "   [0] " + $s[0].Text
  $t = $s[0].Text
  Check ($t -match '\b1:zulu' -and $t -match '\b2:xray' -and $t -match '\b3:yankee' -and $t.IndexOf('1:zulu') -lt $t.IndexOf('2:xray')) "after: 1:zulu 2:xray 3:yankee (zulu first)"

  "9b. a tab without a name (foxtrot): the mark on the first line of a sent text is not its name"
  $s = Wait-For $h.Cc 10 { param($x) $x[0].Text -match '4:foxtrot-task' }
  "   [0] " + $s[0].Text
  Check ($s[0].Text -match '\b4:foxtrot-task' -and -not $s[0].Text.Contains('Orchestrator')) "the mark line is skipped: the tab is named after the next line (foxtrot-task)"
  Add-UserText $ids.foxtrot $MARK
  Add-UserText $ids.foxtrot "$OLDMARK`n`n"
  Start-Sleep -Seconds 5
  $s = Send $h.Cc 'sleep:200'
  "   [0] " + $s[0].Text
  Check ($s[0].Text -match '\b4:foxtrot-task' -and -not $s[0].Text.Contains('Orchestrator') -and -not $s[0].Text.Contains($OLDPARENT)) "a text with only the mark (new and old) keeps the name"
  Add-UserText $ids.foxtrot "$OLDMARK`ngolf-task"
  $s = Wait-For $h.Cc 10 { param($x) $x[0].Text -match '4:golf-task' }
  "   [0] " + $s[0].Text
  Check ($s[0].Text -match '\b4:golf-task') "the old mark is skipped too (golf-task)"
  Add-UserText $ids.foxtrot "plain-task`nsecond line"
  $s = Wait-For $h.Cc 10 { param($x) $x[0].Text -match '4:plain-task' }
  "   [0] " + $s[0].Text
  Check ($s[0].Text -match '\b4:plain-task') "a text without the mark: the first line as before (plain-task)"
  Stop-Cc $h; $h = $null

  $k = 0
  foreach ($oldPath in @($OldExe | Where-Object { $_ })) {
    $k++
    "10.$k a window of an older version ($oldPath)"
    $copy = Join-Path $work "old$k.exe"
    Copy-Item -LiteralPath $oldPath -Destination $copy
    [IO.File]::WriteAllText($parentFile, '{}', $utf8)
    $runO = Join-Path $work "runO$k.cmd"; Write-Run $runO @('oscar') $true $false $copy
    $h = Start-Cc $runO
    Start-Sleep -Seconds 3
    Run-Ccnest @('--parent', '--to', $h.Cc, '--session', $ids.oscar)
    Check ($last.Code -eq 1 -and "$($last.Out)$($last.Err)".Contains($OLDVER)) "--parent: exit 1, says the window is an old version"
    Check (@(Marks).Count -eq 0) "tab-parent.json unchanged (empty)"
    Stop-Cc $h; $h = $null
  }

  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  Stop-Cc $h
  Start-Sleep -Milliseconds 800
  Remove-Item $projDir -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$($beforePids.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.1 - 2026-12-13 - New (v0.1.71 親タブ P2): the parent tab — on top of the sessions list
#                       under its own header, never asked for an AI group, set / taken off with
#                       `--parent [--off]` (also from the parent command line) and the
#                       right-click menu, one parent per window, the group kept, --list parent,
#                       the tab bar puts it first, refusals, -OldExe answers "old version".
# ver0.2 - 2026-12-13 - v0.1.72: the on-screen name is "Orchestrator" (header, menu items, the
#                       --parent reply); checks the header is not cut and the old word is gone.
#                       9b: a tab without a name (foxtrot) is not named after the Orchestrator's
#                       mark line (new / old mark skipped, mark only keeps the name, plain text as before).
