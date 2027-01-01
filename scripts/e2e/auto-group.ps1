# AI groups for the sessions list (v0.1.65 P3) with a FAKE Haiku (no real claude -p call).
# A disposable ccnest runs with no console window (CREATE_NO_WINDOW). Keys and the mouse go in
# through WriteConsoleInputW (the inner mode of dblclick-rename-tab.ps1). The user's ccnest
# and the real %APPDATA%\ccnest files are not touched (CCNEST_TAB_GROUPS / _NAMES / _HOLDS are
# temp files, CCNEST_JP_TITLE=off, CCNEST_WINDOW_STATE=off).
#
# The group request calls `claude -p` found on PATH (not CCNEST_CLAUDE_BIN), so a fake
# `claude.cmd` is put first on PATH: it logs every call (the tab name of the input) and answers
# by the tab name. The sessions are opened with --resume and fake session logs that carry a
# /rename name (custom-title) = the tab name is settled, plus an ai-title and a last request.
#
#  A1. right after the start: no group yet for alpha (under the ungrouped header); delta is in
#      'dance' (seeded by hand: by user)
#  A2. alpha -> 'Spike', bravo -> 'SPIKE' (another spelling of the same name) -> one 'Spike'
#      header with alpha and bravo (the existing spelling wins)
#  A3. tab-groups.json: alpha and bravo = Spike by ai; delta still dance by user; echo still
#      taken out by hand (group '', by user); cc (empty answer) has no entry and stays ungrouped
#  A4. the fake was called once each for alpha, bravo and cc; never for delta (by user) or echo
#      (taken out by hand); cc is not asked again within the wait (CCNEST_AUTO_GROUP_RETRY_SEC=600
#      here). alpha's input lists the groups of this window
#      (dance), its ai-title and its last request
#  B.  right-click delta -> "regroup" -> delta goes to the ungrouped header at once, then the
#      fake answers 'spike' -> delta under 'Spike', json delta = Spike by ai (a by-user entry is
#      asked again); one more call (delta)
#  R.  a failed (empty) answer is asked again after the wait (retry 6 s): hotel gets '' first,
#      then 'Retry' -> under 'Retry', by ai, asked exactly twice
#  C.  CCNEST_AUTO_GROUP=off: two named sessions -> no call at all, no entry, no "regroup" item
#  V.  (v0.1.77) the provider settings in settings.json's env reach the call. CLAUDE_CONFIG_DIR
#      points to a temp folder whose settings.json env has CLAUDE_CODE_USE_VERTEX = "1" (and a
#      key that is not a provider setting). For the new tabs india / juliet the fake says
#      "Not logged in" with exit code 1 unless CLAUDE_CODE_USE_VERTEX=1 reached it, else it
#      answers 'Vertex'. With the mark: india -> under 'Vertex' (by ai), the other key is not
#      passed. A settings.json without the mark: juliet is asked once, gets no entry and stays
#      ungrouped. Run with -Exe <v0.1.76> to see the bug: india stays ungrouped there.
#  P.  (v0.1.79) a /resume inside the pane is followed. The tab starts as a NEW session (no
#      --resume); its fake claude takes its --session-id and appends a line with that id as
#      the top-level session_id to kilo's existing log (what Claude Code does after /resume:
#      it goes on writing into the resumed conversation's file, not <pane id>.jsonl). ccnest
#      must read kilo's log: the row is named kilo (its custom-title) and goes under
#      'Resumed' (by ai, keyed by the pane's id). Run with -Exe <v0.1.78> to see the bug:
#      there is no kilo row and no call for kilo.
#  N.  (v0.1.85) group-aliases.json (CCNEST_GROUP_ALIASES, { "XToolsPro": "XTP" }). mike is saved as
#      'XToolsPro3' (by ai) and november as 'Spike'; the fake answers 'XToolsPro6' for lima ->
#      headers XTP3, XTP6, Spike in this order, no XToolsPro header, json lima = XTP6 by ai and
#      mike's entry is not rewritten. Without the table: the long names stay.
#      Run only this scene with -Only N.
param(
  [string]$Only = '',
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe')
)
$ErrorActionPreference = 'Stop'

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$tag = 'ccnest-e2e-auto-group-' + (Get-Date -Format 'HHmmss')
$work = Join-Path $env:TEMP $tag
New-Item -ItemType Directory -Force $work | Out-Null
$groupsFile = Join-Path $work 'tab-groups.json'
$callsFile = Join-Path $work 'haiku-calls.txt'
$inputsFile = Join-Path $work 'haiku-inputs.txt'
$envFile = Join-Path $work 'haiku-env.txt'
$screenFile = Join-Path $work 'screen.txt'

# Fake claude for the panes: just waits (the tab name comes from the session log).
$shim = Join-Path $work 'claude-shim.cmd'
Set-Content $shim @('@echo off', 'echo SHIM idle', 'powershell.exe -NoProfile -Command Start-Sleep -Seconds 600') -Encoding ASCII

# Fake `claude -p` (Haiku) first on PATH.
$binDir = Join-Path $work 'bin'
New-Item -ItemType Directory -Force $binDir | Out-Null
$fakePs = Join-Path $work 'fake-haiku.ps1'
Set-Content $fakePs @(
  '[Console]::InputEncoding = [Text.Encoding]::UTF8',
  '$in = [Console]::In.ReadToEnd()',
  '$tab = "?"',
  'foreach ($t in @("alpha", "bravo", "cc", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet", "kilo", "lima", "mike", "november")) { if ($in -match "(?m): $t\r?$") { $tab = $t } }',
  "`$seen = if (Test-Path '$callsFile') { @(Get-Content '$callsFile' -Encoding UTF8 | Where-Object { `$_ -eq `$tab }).Count } else { 0 }",
  "Add-Content -Path '$callsFile' -Value `$tab -Encoding UTF8",
  "Add-Content -Path '$inputsFile' -Value ('=== ' + `$tab + [Environment]::NewLine + `$in) -Encoding UTF8",
  "if (`$tab -in @('india', 'juliet')) { Add-Content -Path '$envFile' -Value (`$tab + ' vertex=' + `$env:CLAUDE_CODE_USE_VERTEX + ' other=' + `$env:E2E_NOT_A_PROVIDER_KEY) -Encoding UTF8; if (`$env:CLAUDE_CODE_USE_VERTEX -ne '1') { 'Not logged in - Please run /login'; exit 1 }; 'Vertex'; exit 0 }",
  'switch ($tab) { "alpha" { "Spike" } "bravo" { "SPIKE" } "cc" { "" } "delta" { "spike" } "hotel" { if ($seen -eq 0) { "" } else { "Retry" } } "kilo" { "Resumed" } "lima" { "XToolsPro6" } default { "WRONG-$tab" } }'
) -Encoding ASCII
Set-Content (Join-Path $binDir 'claude.cmd') @('@echo off', "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$fakePs`"") -Encoding ASCII

# Fake session logs (the name is settled: custom-title) under ~/.claude/projects/<cwd encoded>.
$enc = -join ($work.ToCharArray() | ForEach-Object { if ($_ -match '[A-Za-z0-9]') { $_ } else { '-' } })
$projDir = Join-Path $env:USERPROFILE ".claude\projects\$enc"
if (Test-Path $projDir) { throw "projects dir already exists: $projDir" }
New-Item -ItemType Directory -Force $projDir | Out-Null
$utf8 = New-Object Text.UTF8Encoding $false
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
foreach ($n in @('alpha', 'bravo', 'cc', 'delta', 'echo')) { $ids[$n] = New-Session $n }
# delta: moved to 'dance' by hand; echo: taken out of its group by hand.
$seed = '{"' + $ids.delta + '":{"group":"dance","by":"user","at":1},"' + $ids.echo + '":{"group":"","by":"user","at":1}}'
[IO.File]::WriteAllText($groupsFile, $seed, $utf8)

function Write-Run($file, $names, $autoOff, $retrySec = 600, $configDir = $null, $bin = $shim, $aliases = (Join-Path $work 'no-aliases.json')) {
  $lines = @('@echo off', 'set CCNEST_PID=', 'set CCNEST_JP_TITLE=off', 'set CCNEST_WINDOW_STATE=off', 'set CCNEST_UI_PREFS=%TEMP%\ccnest-e2e-ui-%RANDOM%.json', 'set CCNEST_TAB_PARENT=%TEMP%\ccnest-e2e-parent-%RANDOM%.json', 'set CCNEST_USAGE=off', "set CCNEST_AUTO_GROUP_RETRY_SEC=$retrySec")
  if ($autoOff) { $lines += 'set CCNEST_AUTO_GROUP=off' }
  if ($configDir) { $lines += "set CLAUDE_CONFIG_DIR=$configDir" }
  $resume = ($names | ForEach-Object { "--resume $($ids[$_])" }) -join ' '
  $lines += @("set CCNEST_TAB_NAMES=$(Join-Path $work 'tab-names.json')", "set CCNEST_TAB_HOLDS=$(Join-Path $work 'tab-holds.json')", "set CCNEST_TAB_GROUPS=$groupsFile", "set CCNEST_GROUP_ALIASES=$aliases", "set CCNEST_CLAUDE_BIN=$bin", "set `"PATH=$binDir;%PATH%`"", "`"$exe`" `"$work`" $resume")
  Set-Content $file $lines -Encoding ASCII
}

$OPEN = [string][char]0x25BE  # open header
$FOLD = [string][char]0x25B8  # folded header
$UNGROUPED = -join ([char]0x672A, [char]0x5206, [char]0x985E)   # ungrouped
$REGROUP = -join ([char]0x4ED8, [char]0x3051, [char]0x76F4)     # (grouping) again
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
# The header a tab row is under (the nearest header above it), or '' if none.
function GroupOfRow($rows, $r) {
  for ($k = $r - 1; $k -ge 2; $k--) {
    if ($rows[$k].Side -match "^[$OPEN$FOLD] (\S+)") { return $Matches[1] }
  }
  ''
}
function GroupOf($rows, $name) { $r = RowNamed $rows $name; if ($r -lt 0) { return '(no row)' }; GroupOfRow $rows $r }
function DumpSide($rows) { for ($r = 2; $r -lt $rows.Count; $r++) { if ($rows[$r].Side) { "   [$r] " + $rows[$r].Side } } }
function Entry($id) { if (Test-Path $groupsFile) { (Get-Content $groupsFile -Raw -Encoding UTF8 | ConvertFrom-Json).$id } else { $null } }
function Calls { if (Test-Path $callsFile) { @(Get-Content $callsFile -Encoding UTF8 | Where-Object { $_ }) } else { @() } }
# What the fake saw for tab $t (scene V): lines "<tab> vertex=<CLAUDE_CODE_USE_VERTEX> other=<...>".
function EnvSeen($t) { if (Test-Path $envFile) { @(Get-Content $envFile -Encoding UTF8 | Where-Object { $_ -like "$t *" }) } else { @() } }

function Start-Cc($runFile) {
  $before = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
  $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$runFile`""
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
  $proc = [Diagnostics.Process]::Start($si)
  $deadline = (Get-Date).AddSeconds(20); $id = $null
  do {
    Start-Sleep -Milliseconds 500
    $id = (Get-Process ccnest -ErrorAction SilentlyContinue | Where-Object { $before -notcontains $_.Id } | Select-Object -First 1).Id
  } while (-not $id -and (Get-Date) -lt $deadline)
  if (-not $id) { Kill-Tree $proc.Id; throw "no new ccnest.exe" }
  Start-Sleep -Seconds 3
  @{ Host = $proc; Cc = $id; At = Get-Date }
}
function Stop-Cc($h) { if ($h) { Kill-Tree $h.Cc; Kill-Tree $h.Host.Id } }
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
  for ($k = $r + 1; $k -lt [Math]::Min($s.Count, $r + 10); $k++) { if ($s[$k].Text.Contains($label)) { $at = $k; break } }
  # the menu text only (the part right of the sidebar frame, up to 30 cells)
  $items = @(($r + 2)..([Math]::Min($s.Count - 1, $r + 7)) | ForEach-Object { $t = $s[$_].Text; if ($t.Length -gt 8) { $t = $t.Substring(8) }; ($t.Substring(0, [Math]::Min(24, $t.Length)) -replace '[^\S ]|[\u2500-\u257F]', '').Trim() } | Where-Object { $_ })
  if ($at -lt 0) { [void](Send $ccId 'esc|sleep:200'); return @{ Found = $false; Items = $items } }
  $s2 = Send $ccId "click:12,$at|sleep:300"
  @{ Found = $true; After = $s2; Items = $items }
}

$beforePids = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$h = $null
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
try {
  if (-not $Only) {
  "A1. right after the start (before the 10 s wait): no AI group yet"
  $run = Join-Path $work 'run.cmd'; Write-Run $run @('alpha', 'bravo', 'cc', 'delta', 'echo') $false
  $h = Start-Cc $run
  "   disposable ccnest pid: $($h.Cc)"
  $s = Wait-For $h.Cc 12 { param($x) (RowNamed $x 'echo') -ge 0 }
  DumpSide $s
  Check ((GroupOf $s 'alpha') -eq $UNGROUPED) "alpha is under '$UNGROUPED' until the answer comes"
  Check ((GroupOf $s 'delta') -eq 'dance') "delta is in 'dance' (by user)"
  # (the request may already be out: it waits only 10 s after the start, so this is not checked)
  Check (@(Calls | Where-Object { $_ -in @('delta', 'echo') }).Count -eq 0) "no call for delta / echo (calls so far: $(@(Calls) -join ','))"

  "A2. the answers come: alpha -> Spike, bravo -> SPIKE (folded to Spike)"
  $s = Wait-For $h.Cc 45 { param($x) (GroupOf $x 'alpha') -eq 'Spike' -and (GroupOf $x 'bravo') -eq 'Spike' }
  DumpSide $s
  Check ((GroupOf $s 'alpha') -eq 'Spike' -and (GroupOf $s 'bravo') -eq 'Spike') "alpha and bravo are under 'Spike'"
  Check ((HeaderOf $s 'SPIKE') -lt 0 -and (HeaderOf $s 'spike') -lt 0) "no 'SPIKE' / 'spike' header (the existing spelling won)"

  "A3. tab-groups.json"
  Start-Sleep -Seconds 4
  $s = Send $h.Cc 'sleep:200'
  $ea = Entry $ids.alpha; $eb = Entry $ids.bravo; $ed = Entry $ids.delta; $ee = Entry $ids.echo; $ec = Entry $ids.cc
  Check ($ea.group -eq 'Spike' -and $ea.by -eq 'ai') "alpha: Spike by ai ($($ea.group) / $($ea.by))"
  Check ($eb.group -ceq 'Spike' -and $eb.by -eq 'ai') "bravo: Spike by ai ($($eb.group) / $($eb.by))"
  Check ($ed.group -eq 'dance' -and $ed.by -eq 'user') "delta: still dance by user"
  Check ($ee.group -eq '' -and $ee.by -eq 'user') "echo: still taken out by hand (group '', by user)"
  Check ($null -eq $ec) "cc (empty answer): no entry"
  Check ((GroupOf $s 'cc') -eq $UNGROUPED -and (GroupOf $s 'echo') -eq $UNGROUPED -and (GroupOf $s 'delta') -eq 'dance') "on screen: cc and echo under '$UNGROUPED', delta under 'dance'"

  "A4. the fake Haiku calls"
  $c = @(Calls)
  "   calls: $($c -join ',')"
  Check (@($c | Where-Object { $_ -eq 'alpha' }).Count -eq 1 -and @($c | Where-Object { $_ -eq 'bravo' }).Count -eq 1 -and @($c | Where-Object { $_ -eq 'cc' }).Count -eq 1) "alpha, bravo, cc asked once each"
  Check (@($c | Where-Object { $_ -in @('delta', 'echo', '?') }).Count -eq 0) "delta (by user) and echo (taken out) never asked"
  $in = Get-Content $inputsFile -Raw -Encoding UTF8
  $alphaIn = ($in -split '=== ' | Where-Object { $_ -like 'alpha*' } | Select-Object -First 1)
  ($alphaIn -split "`n" | ForEach-Object { "   | " + $_.TrimEnd() }) | Where-Object { $_.Trim() -ne '|' }
  Check ($alphaIn -match 'dance' -and $alphaIn -match 'alpha-work' -and $alphaIn -match 'please work on alpha') "alpha's input: the groups of this window (dance), its ai-title and its last request"

  "B. right-click delta -> regroup (by user is asked again)"
  $m = Menu-PickLabel $h.Cc (RowNamed $s 'delta') $REGROUP
  "   menu: " + ($m.Items -join ' / ')
  Check $m.Found "the menu has the regroup item"
  if ($m.Found) {
    $s = $m.After
    DumpSide $s
    Check ((GroupOf $s 'delta') -eq $UNGROUPED -and (HeaderOf $s 'dance') -lt 0) "at once: delta is under '$UNGROUPED' (the dance header is gone)"
    $s = Wait-For $h.Cc 30 { param($x) (GroupOf $x 'delta') -eq 'Spike' }
    DumpSide $s
    Check ((GroupOf $s 'delta') -eq 'Spike') "the answer 'spike' -> delta under 'Spike'"
    Start-Sleep -Seconds 1
    $ed = Entry $ids.delta
    Check ($ed.group -ceq 'Spike' -and $ed.by -eq 'ai') "delta: Spike by ai ($($ed.group) / $($ed.by))"
    $c = @(Calls)
    Check (@($c | Where-Object { $_ -eq 'delta' }).Count -eq 1 -and $c.Count -eq 4) "one more call, for delta (calls: $($c -join ','))"
  }
  Stop-Cc $h; $h = $null

  "R. a failed answer is asked again after the wait (CCNEST_AUTO_GROUP_RETRY_SEC=6)"
  $ids['hotel'] = New-Session 'hotel'
  $runRetry = Join-Path $work 'runRetry.cmd'; Write-Run $runRetry @('hotel') $false 6
  $h = Start-Cc $runRetry
  $s = Wait-For $h.Cc 60 { param($x) (GroupOf $x 'hotel') -eq 'Retry' }
  DumpSide $s
  Check ((GroupOf $s 'hotel') -eq 'Retry') "hotel: the first answer was empty, the second one put it under 'Retry'"
  Start-Sleep -Seconds 1
  $eh = Entry $ids.hotel
  Check ($eh.group -ceq 'Retry' -and $eh.by -eq 'ai') "hotel: Retry by ai ($($eh.group) / $($eh.by))"
  Start-Sleep -Seconds 10
  $hc = @(Calls | Where-Object { $_ -eq 'hotel' }).Count
  Check ($hc -eq 2) "hotel asked exactly twice (calls for hotel: $hc)"
  Stop-Cc $h; $h = $null

  "C. CCNEST_AUTO_GROUP=off -> never asked"
  foreach ($n in @('foxtrot', 'golf')) { $ids[$n] = New-Session $n }
  $before = @(Calls).Count
  $runOff = Join-Path $work 'runOff.cmd'; Write-Run $runOff @('foxtrot', 'golf') $true
  $h = Start-Cc $runOff
  Start-Sleep -Seconds 18
  $s = Send $h.Cc 'sleep:200'
  DumpSide $s
  Check (@(Calls).Count -eq $before) "no call with the switch off (calls before $before, after $(@(Calls).Count))"
  Check ($null -eq (Entry $ids.foxtrot) -and $null -eq (Entry $ids.golf)) "no entry for foxtrot / golf"
  $r = RowNamed $s 'foxtrot'
  Check ($r -ge 0) "foxtrot has a row"
  if ($r -ge 0) {
    $m = Menu-PickLabel $h.Cc $r $REGROUP
    "   menu: " + ($m.Items -join ' / ')
    Check (-not $m.Found) "no regroup item in the menu"
  }
  Stop-Cc $h; $h = $null

  "V. the provider settings in settings.json's env reach the call (CLAUDE_CONFIG_DIR = a temp folder)"
  $cfgOn = Join-Path $work 'config-vertex'; $cfgOff = Join-Path $work 'config-plain'
  New-Item -ItemType Directory -Force $cfgOn, $cfgOff | Out-Null
  [IO.File]::WriteAllText((Join-Path $cfgOn 'settings.json'), '{"env":{"CLAUDE_CODE_USE_VERTEX":"1","E2E_NOT_A_PROVIDER_KEY":"1"},"hooks":{}}', $utf8)
  [IO.File]::WriteAllText((Join-Path $cfgOff 'settings.json'), '{"env":{"E2E_NOT_A_PROVIDER_KEY":"1"},"hooks":{}}', $utf8)

  "V1. settings.json with CLAUDE_CODE_USE_VERTEX = 1 -> india under 'Vertex'"
  $ids['india'] = New-Session 'india'
  $runV = Join-Path $work 'runVertex.cmd'; Write-Run $runV @('india') $false 600 $cfgOn
  $h = Start-Cc $runV
  $s = Wait-For $h.Cc 45 { param($x) (GroupOf $x 'india') -eq 'Vertex' }
  DumpSide $s
  "   the fake saw: $((EnvSeen 'india') -join ' / ')"
  Check ((GroupOf $s 'india') -eq 'Vertex') "india is under 'Vertex' (the mark in settings.json reached the call)"
  Start-Sleep -Seconds 1
  $ei = Entry $ids.india
  Check ($ei.group -ceq 'Vertex' -and $ei.by -eq 'ai') "india: Vertex by ai ($($ei.group) / $($ei.by))"
  Check (@(EnvSeen 'india').Count -ge 1 -and @(EnvSeen 'india' | Where-Object { $_ -match ' other=\S' }).Count -eq 0) "the key that is not a provider setting was not passed"
  Stop-Cc $h; $h = $null

  "V2. settings.json without the mark -> juliet is asked once, says Not logged in, no group"
  $ids['juliet'] = New-Session 'juliet'
  $runP = Join-Path $work 'runPlain.cmd'; Write-Run $runP @('juliet') $false 600 $cfgOff
  $h = Start-Cc $runP
  $deadline = (Get-Date).AddSeconds(40)
  while (@(Calls | Where-Object { $_ -eq 'juliet' }).Count -lt 1 -and (Get-Date) -lt $deadline) { Start-Sleep -Seconds 1 }
  Start-Sleep -Seconds 3
  $s = Send $h.Cc 'sleep:200'
  DumpSide $s
  "   the fake saw: $((EnvSeen 'juliet') -join ' / ')"
  $jc = @(Calls | Where-Object { $_ -eq 'juliet' }).Count
  Check ($jc -eq 1) "juliet asked once (calls for juliet: $jc)"
  Check (@(EnvSeen 'juliet' | Where-Object { $_ -match 'vertex=1' }).Count -eq 0) "CLAUDE_CODE_USE_VERTEX did not reach the fake"
  Check ($null -eq (Entry $ids.juliet)) "juliet: no entry"
  Check ((RowNamed $s 'juliet') -ge 0 -and (GroupOf $s 'juliet') -in @('', $UNGROUPED)) "juliet has a row and no group header above it"
  Stop-Cc $h; $h = $null

  "P. a /resume inside the pane: the new tab's claude writes into kilo's log -> kilo under 'Resumed'"
  $ids['kilo'] = New-Session 'kilo'
  $kiloLog = Join-Path $projDir "$($ids.kilo).jsonl"
  # Fake claude for this scene: like Claude Code after /resume, it appends to kilo's log with its
  # own --session-id as the top-level session_id (sessionId stays kilo's), then waits.
  $resumePs = Join-Path $work 'shim-resume.ps1'
  $paneIdFile = Join-Path $work 'pane-id.txt'
  Set-Content $resumePs @(
    '$i = [array]::IndexOf($args, "--session-id"); $sid = if ($i -ge 0) { $args[$i + 1] } else { "none" }',
    "Set-Content -Path '$paneIdFile' -Value `$sid -Encoding ASCII",
    "Start-Sleep -Seconds 1",
    "`$line = '{`"type`":`"assistant`",`"message`":{`"model`":`"claude-opus-5-5`"},`"session_id`":`"' + `$sid + '`",`"sessionId`":`"$($ids.kilo)`"}' + [char]10",
    "[IO.File]::AppendAllText('$kiloLog', `$line, (New-Object Text.UTF8Encoding `$false))",
    'Start-Sleep -Seconds 600'
  ) -Encoding ASCII
  $shimResume = Join-Path $work 'claude-shim-resume.cmd'
  Set-Content $shimResume @('@echo off', 'echo SHIM resume', "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$resumePs`" %*") -Encoding ASCII
  $runR = Join-Path $work 'runResume.cmd'; Write-Run $runR @() $false 600 $null $shimResume
  $h = Start-Cc $runR
  $s = Wait-For $h.Cc 50 { param($x) (GroupOf $x 'kilo') -eq 'Resumed' }
  DumpSide $s
  $paneId = if (Test-Path $paneIdFile) { (Get-Content $paneIdFile -Raw).Trim() } else { '' }
  "   pane id: $paneId (kilo's log: $($ids.kilo))"
  Check ($paneId -match '^[0-9a-f-]{36}$' -and $paneId -ne $ids.kilo) "the tab started as a new session (its own id, not kilo's)"
  Check ((RowNamed $s 'kilo') -ge 0) "the row is named kilo (kilo's log was read)"
  Check ((GroupOf $s 'kilo') -eq 'Resumed') "kilo is under 'Resumed'"
  Start-Sleep -Seconds 1
  $ep = Entry $paneId
  Check ($ep.group -ceq 'Resumed' -and $ep.by -eq 'ai') "the pane's id: Resumed by ai ($($ep.group) / $($ep.by))"
  Check (@(Calls | Where-Object { $_ -eq 'kilo' }).Count -eq 1) "asked once for kilo"
  Stop-Cc $h; $h = $null
  }

  if (-not $Only -or $Only -eq 'N') {
  foreach ($n in @('november', 'mike', 'lima')) { $ids[$n] = New-Session $n }
  $aliasFile = Join-Path $work 'group-aliases.json'
  [IO.File]::WriteAllText($aliasFile, '{"XToolsPro":"XTP"}', $utf8)
  function Seed-N { [IO.File]::WriteAllText($groupsFile, ('{"' + $ids.mike + '":{"group":"XToolsPro3","by":"ai","at":1},"' + $ids.november + '":{"group":"Spike","by":"ai","at":1}}'), $utf8) }

  "N1. with the table: XToolsPro3 (saved) -> XTP3, XToolsPro6 (the answer) -> XTP6, next to each other"
  Seed-N
  $runN = Join-Path $work 'runAlias.cmd'; Write-Run $runN @('mike', 'november', 'lima') $false 600 $null $shim $aliasFile
  $h = Start-Cc $runN
  $s = Wait-For $h.Cc 50 { param($x) (GroupOf $x 'lima') -eq 'XTP6' }
  DumpSide $s
  Check ((GroupOf $s 'mike') -ceq 'XTP3') "mike (saved as XToolsPro3) is under 'XTP3'"
  Check ((GroupOf $s 'lima') -ceq 'XTP6') "lima (answer XToolsPro6) is under 'XTP6'"
  $r3 = HeaderOf $s 'XTP3'; $r6 = HeaderOf $s 'XTP6'; $rs = HeaderOf $s 'Spike'
  Check ($r3 -ge 0 -and $r3 -lt $r6 -and $r6 -lt $rs) "the order is XTP3, XTP6, Spike (rows $r3, $r6, $rs)"
  Check (@($s | Where-Object { $_.Side -like '*XToolsPro*' }).Count -eq 0) "no XToolsPro header"
  Start-Sleep -Seconds 1
  $el = Entry $ids.lima; $em = Entry $ids.mike
  Check ($el.group -ceq 'XTP6' -and $el.by -eq 'ai') "lima: XTP6 by ai ($($el.group) / $($el.by))"
  Check ($em.group -ceq 'XToolsPro3') "mike's entry is not rewritten ($($em.group))"
  Stop-Cc $h; $h = $null

  "N2. without the table: the long names stay as they are (still next to each other)"
  Seed-N
  $runN2 = Join-Path $work 'runNoAlias.cmd'; Write-Run $runN2 @('mike', 'november', 'lima') $false
  $h = Start-Cc $runN2
  $s = Wait-For $h.Cc 50 { param($x) (GroupOf $x 'lima') -eq 'XToolsPro6' }
  DumpSide $s
  Check ((GroupOf $s 'mike') -ceq 'XToolsPro3' -and (GroupOf $s 'lima') -ceq 'XToolsPro6') "mike under XToolsPro3, lima under XToolsPro6"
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
# ver0.1 - 2026-12-12 - New (v0.1.65 P3): automatic groups with a fake Haiku (claude.cmd
#                       first on PATH): ungrouped until the answer, Spike / SPIKE -> one
#                       Spike (by ai), by-user and taken-out sessions untouched and never
#                       asked, an empty answer stays ungrouped and is not asked again,
#                       regroup asks again (also a by-user one), CCNEST_AUTO_GROUP=off
#                       never asks and has no regroup item. A1 no longer checks "no call
#                       yet" (a race with the 10 s wait on a busy machine).
# ver0.2 - 2026-12-12 - Scene R: a failed (empty) answer is asked again after the wait
#                       (CCNEST_AUTO_GROUP_RETRY_SEC=6; hotel gets '' then 'Retry', asked
#                       exactly twice). The other scenes run with a 600 s wait, so "cc is
#                       not asked again" still holds there.
# ver0.3 - 2026-12-16 - Scene V (v0.1.77): CLAUDE_CONFIG_DIR -> a temp settings.json whose
#                       env has CLAUDE_CODE_USE_VERTEX = "1". The fake says "Not logged in"
#                       (exit 1) for india / juliet unless the mark reached it. With the
#                       mark india goes under 'Vertex' (by ai) and a non-provider key is not
#                       passed; without it juliet is asked once and gets no group. Write-Run
#                       takes an optional config dir. The other scenes are unchanged.
# ver0.4 - 2026-12-19 - Scene P (v0.1.79): a /resume inside the pane. A new tab (no --resume)
#                       whose fake claude appends a line with its --session-id as the
#                       top-level session_id to kilo's log; the row must be named kilo and go
#                       under 'Resumed' (by ai, keyed by the pane's id). Write-Run takes an
#                       optional pane claude (CCNEST_CLAUDE_BIN). The other scenes are
#                       unchanged.
# ver0.5 - 2027-01-01 - Scene N (v0.1.85): the alias table and the order of a family of groups.
#                       -Only N runs just that scene. The other scenes point
#                       CCNEST_GROUP_ALIASES at a file that does not exist, so the real table
#                       is never read.
