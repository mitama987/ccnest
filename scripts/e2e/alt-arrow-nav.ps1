# Alt+Up/Down and Alt+Left/Right (v0.1.67) - check on the real binary.
#   Alt+Up / Alt+Down    = previous / next tab, every tab in the order of the sessions list
#   Alt+Left / Alt+Right = previous / next tab that needs you (yellow); green ones are skipped
# Starts throw-away ccnest processes in a conhost with no window at all (CREATE_NO_WINDOW;
# fake claude = a cmd that sets a title per tab and waits; the 2nd and 4th tab print the
# "esc to interrupt" line, so they are working = green) and writes keys / mouse straight into
# that console with WriteConsoleInputW (the -Inner run of dblclick-rename-tab.ps1, also
# started with no window; no SendInput = never collides with the user's keyboard and mouse).
# The user's own ccnest windows are not touched; only the processes started here are stopped
# (by pid). Names / holds / groups go to a temp folder. CCNEST_AUTO_GROUP=off (no real Haiku).
#
# Five tabs: 1 alpha (yellow) / 2 bravo (green) / 3 cc (yellow) / 4 delta (green) / 5 echo
# (yellow). No group -> the list is alpha, cc, echo, bravo, delta (green ones below).
#  A. start: the 5 rows in that order, echo is the front tab, the status bar hint starts with
#     the older hints (the Alt ones are at its end since v0.1.68)
#  B. Alt+Down x5 from echo: bravo, delta, alpha (wraps to the top), cc, echo
#  C. Alt+Up x5 from echo: cc, alpha, delta (wraps to the bottom), bravo, echo
#  D. Alt+Right x3 from echo: alpha (bravo and delta skipped, wraps), cc, echo
#  E. Alt+Left x3 from echo: cc, alpha, echo (wraps, delta and bravo skipped)
#  F. from a green tab (click bravo) Alt+Right -> the next yellow tab (alpha, wraps)
#  G. cc into a new group 'spike' (right-click menu), front back on echo, fold spike ->
#     Alt+Right from echo jumps to cc in the folded group -> spike opens, cc is in front
# Second ccnest: 1 alpha (yellow), 2 and 3 green.
#  H. on alpha (the only yellow tab) Alt+Right / Alt+Left -> it does not move and the status
#     bar says "hoka ni taiou ga hitsuyou na tabu wa arimasen"; Alt+Down still moves
# The Japanese text is written as code points so this file stays ASCII.
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe')
)
$ErrorActionPreference = 'Stop'

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$tag = 'ccnest-e2e-alt-arrow-nav-' + (Get-Date -Format 'HHmmss')
$work = Join-Path $env:TEMP $tag
New-Item -ItemType Directory -Force $work | Out-Null
$counter = Join-Path $work 'n.txt'
$groupsFile = Join-Path $work 'tab-groups.json'

# Fake claude. $busy = the launch numbers that print the working line (green).
function Write-Shim($file, [int[]]$busy) {
  $lines = @(
    '@echo off',
    'setlocal',
    'set N=0',
    "if exist `"$counter`" set /p N=<`"$counter`"",
    'set /a N=N+1',
    ">`"$counter`" echo %N%",
    'set T=g%N%',
    'if %N%==1 set T=alpha',
    'if %N%==2 set T=bravo',
    'if %N%==3 set T=cc',
    'if %N%==4 set T=delta',
    'if %N%==5 set T=echo',
    'title %T%'
  )
  foreach ($b in $busy) { $lines += "if %N%==$b goto busy" }
  $lines += @(
    'echo SHIM %N% idle',
    'goto wait',
    ':busy',
    'echo SHIM %N% working - esc to interrupt',
    ':wait',
    'powershell.exe -NoProfile -Command Start-Sleep -Seconds 600'
  )
  Set-Content $file $lines -Encoding ASCII
}
function Write-Run($file, $shimFile) {
  $lines = @('@echo off', 'set CCNEST_PID=', 'set CCNEST_JP_TITLE=off', 'set CCNEST_AUTO_GROUP=off', 'set CCNEST_WINDOW_STATE=off', 'set CCNEST_UI_PREFS=%TEMP%\ccnest-e2e-ui-%RANDOM%.json', 'set CCNEST_TAB_PARENT=%TEMP%\ccnest-e2e-parent-%RANDOM%.json', 'set CCNEST_USAGE=off')
  $lines += @("set CCNEST_TAB_NAMES=$(Join-Path $work 'tab-names.json')", "set CCNEST_TAB_HOLDS=$(Join-Path $work 'tab-holds.json')", "set CCNEST_TAB_GROUPS=$groupsFile", "set CCNEST_CLAUDE_BIN=$shimFile", "`"$exe`"")
  Set-Content $file $lines -Encoding ASCII
}

$screenFile = Join-Path $work 'screen.txt'
$OPEN = [string][char]0x25BE  # open header
$FOLD = [string][char]0x25B8  # folded header
$UP = [string][char]0x2191; $DOWN = [string][char]0x2193
$NOTICE = -join ([char]0x5BFE, [char]0x5FDC, [char]0x304C, [char]0x5FC5, [char]0x8981)  # part of the notice
$NROWS = 16
$ROWS = ((0..($NROWS - 1)) -join ',') + ',-1'

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
# Keys / mouse in, screen out (rows 0..$NROWS-1 and the last row = the status bar hint line).
# Returns @{ Rows = @( @{ Raw; Text; Side; Attrs } ...); Bottom = text of the last row }.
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
  for ($r = 0; $r -lt $NROWS; $r++) {
    $raw = $l[2 + 2 * $r]
    $side = if ($raw.Length -ge 27) { ($raw.Substring(1, 26) -replace "`0", '').TrimEnd() } else { '' }
    $rows += @{ Raw = $raw; Text = ($raw -replace "`0", '').TrimEnd(); Side = $side; Attrs = @($l[3 + 2 * $r] -split ' ') }
  }
  @{ Rows = $rows; Bottom = ($l[2 + 2 * $NROWS] -replace "`0", '').TrimEnd() }
}
$names = @('alpha', 'bravo', 'cc', 'delta', 'echo')
# Row of the tab named $name in the list (-1 when it is not there).
function RowNamed($rows, $name) {
  for ($r = 2; $r -lt $rows.Count; $r++) {
    if ($rows[$r].Side -match "^\s\S{0,2}\s*\d+ $([regex]::Escape($name))$") { return $r }
  }
  -1
}
function HeaderOf($rows, $name) {
  for ($r = 2; $r -lt $rows.Count; $r++) {
    if ($rows[$r].Side -match "^[$OPEN$FOLD] $([regex]::Escape($name))( |$)") { return $r }
  }
  -1
}
# Background colour of the name's cells (0 = no band = not the front tab).
function Bg($rows, $r, $name) {
  $c = $rows[$r].Raw.IndexOf($name)
  if ($c -lt 0) { return -1 }
  [Convert]::ToInt32($rows[$r].Attrs[$c], 16) -band 0xF0
}
# Name of the front tab (the row with the band), or '' when none is found.
function Front($rows) {
  foreach ($n in $names) {
    $r = RowNamed $rows $n
    if ($r -ge 0 -and (Bg $rows $r $n) -gt 0) { return $n }
  }
  ''
}
# The tab names in list order (top to bottom).
function Order($rows) { @($names | ForEach-Object { @{ N = $_; R = (RowNamed $rows $_) } } | Where-Object { $_.R -ge 0 } | Sort-Object { $_.R } | ForEach-Object { $_.N }) -join ',' }
function DumpSide($rows) { for ($r = 2; $r -lt $rows.Count; $r++) { if ($rows[$r].Side) { "   [$r] " + $rows[$r].Side } } }

function Start-Cc($runFile) {
  if (Test-Path $counter) { Remove-Item $counter -Force }
  $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$runFile`""
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
  $proc = [Diagnostics.Process]::Start($si)
  # The ccnest.exe started by this cmd (its child), never another ccnest on the machine.
  $deadline = (Get-Date).AddSeconds(20); $id = $null
  do {
    Start-Sleep -Milliseconds 500
    $id = (Get-CimInstance Win32_Process -Filter "ParentProcessId = $($proc.Id) AND Name = 'ccnest.exe'" | Select-Object -First 1).ProcessId
  } while (-not $id -and (Get-Date) -lt $deadline)
  if (-not $id) { Kill-Tree $proc.Id; throw "no ccnest.exe under cmd $($proc.Id)" }
  Start-Sleep -Seconds 4
  @{ Host = $proc; Cc = $id }
}
function Stop-Cc($h) { if ($h) { Kill-Tree $h.Cc; Kill-Tree $h.Host.Id } }
function Add-Tabs($ccId, $n) { foreach ($k in 2..$n) { [void](Send $ccId 'ctrl:t'); Start-Sleep -Seconds 2 } }
function Wait-For($ccId, $sec, $test) {
  $s = $null
  $deadline = (Get-Date).AddSeconds($sec)
  do { $s = Send $ccId 'sleep:200'; if (& $test $s.Rows) { break }; Start-Sleep -Milliseconds 600 } while ((Get-Date) -lt $deadline)
  $s
}
# Press $key $count times; after each press read which tab is in front.
function Walk($ccId, $key, $count) {
  $seen = @()
  foreach ($k in 1..$count) {
    $s = Send $ccId "$key|sleep:200"
    $seen += (Front $s.Rows)
  }
  $seen -join ','
}

$h = $null
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
try {
  $shim = Join-Path $work 'claude-shim.cmd'; Write-Shim $shim @(2, 4)
  $run = Join-Path $work 'run.cmd'; Write-Run $run $shim

  "A. start: 5 tabs, green ones at the bottom, echo in front"
  $h = Start-Cc $run
  "   disposable ccnest pid: $($h.Cc)"
  Add-Tabs $h.Cc 5
  $s = Wait-For $h.Cc 20 { param($r) (Order $r) -eq 'alpha,cc,echo,bravo,delta' }
  DumpSide $s.Rows
  "   status bar: " + $s.Bottom
  Check ((Order $s.Rows) -eq 'alpha,cc,echo,bravo,delta') "list order alpha, cc, echo (yellow), bravo, delta (green) - got '$(Order $s.Rows)'"
  Check ((Front $s.Rows) -eq 'echo') "echo (the last opened) is in front - got '$(Front $s.Rows)'"
  # v0.1.68: Alt+(arrows) moved to the end of the hint, so a narrow status bar (here 92 cells)
  # still shows the older hints and cuts the Alt ones.
  Check ($s.Bottom.Contains('Ctrl+F:files  Alt+F:rename  Alt+C:hold')) "the status bar hint keeps the older hints in front ('Alt+F:rename  Alt+C:hold')"

  "B. Alt+Down x5 from echo"
  $w = Walk $h.Cc 'altdown' 5
  Check ($w -eq 'bravo,delta,alpha,cc,echo') "every tab in list order, wrapping to the top - got '$w'"

  "C. Alt+Up x5 from echo"
  $w = Walk $h.Cc 'altup' 5
  Check ($w -eq 'cc,alpha,delta,bravo,echo') "every tab backwards, wrapping to the bottom - got '$w'"

  "D. Alt+Right x3 from echo"
  $w = Walk $h.Cc 'altright' 3
  Check ($w -eq 'alpha,cc,echo') "only the yellow tabs (bravo, delta skipped), wrapping - got '$w'"

  "E. Alt+Left x3 from echo"
  $w = Walk $h.Cc 'altleft' 3
  Check ($w -eq 'cc,alpha,echo') "only the yellow tabs backwards - got '$w'"

  "F. from a green tab: click bravo, Alt+Right"
  $s = Send $h.Cc "click:10,$(RowNamed $s.Rows 'bravo')|sleep:200"
  Check ((Front $s.Rows) -eq 'bravo') "bravo (green) is in front after the click - got '$(Front $s.Rows)'"
  $s = Send $h.Cc 'altright|sleep:200'
  Check ((Front $s.Rows) -eq 'alpha') "Alt+Right from bravo -> alpha (next yellow, wraps past delta) - got '$(Front $s.Rows)'"

  "G. a folded group: cc into 'spike', fold it, Alt+Right from echo"
  $r = RowNamed $s.Rows 'cc'
  $m = Send $h.Cc "rclick:8,$r|sleep:300"
  "   menu item: " + $m.Rows[$r + 2].Text
  $s = Send $h.Cc "click:12,$($r + 2)|sleep:300|type:spike|sleep:200|enter|sleep:400"
  DumpSide $s.Rows
  $hs = HeaderOf $s.Rows 'spike'
  Check ($hs -ge 0 -and (RowNamed $s.Rows 'cc') -eq $hs + 1) "cc is under the 'spike' header"
  $s = Send $h.Cc "click:10,$(RowNamed $s.Rows 'echo')|sleep:300"
  Check ((Front $s.Rows) -eq 'echo') "echo is in front again - got '$(Front $s.Rows)'"
  # v0.1.74: only the mark (col 1) folds a group; the name does nothing.
  $s = Send $h.Cc "click:1,$hs|sleep:300"
  DumpSide $s.Rows
  Check ($s.Rows[$hs].Side -eq "$FOLD spike (1)" -and (RowNamed $s.Rows 'cc') -lt 0) "spike is folded ('$($s.Rows[$hs].Side)'), cc's row is hidden"
  $s = Send $h.Cc 'altright|sleep:300'
  DumpSide $s.Rows
  Check ($s.Rows[$hs].Side -eq "$OPEN spike" -and (Front $s.Rows) -eq 'cc') "Alt+Right -> cc (in the folded group) is in front and spike is open again - front '$(Front $s.Rows)'"
  Stop-Cc $h; $h = $null

  "H. only one yellow tab"
  $shim2 = Join-Path $work 'claude-shim-2.cmd'; Write-Shim $shim2 @(2, 3)
  $run2 = Join-Path $work 'run2.cmd'; Write-Run $run2 $shim2
  $h = Start-Cc $run2
  "   disposable ccnest pid: $($h.Cc)"
  Add-Tabs $h.Cc 3
  $s = Wait-For $h.Cc 20 { param($r) (Order $r) -eq 'alpha,bravo,cc' }
  DumpSide $s.Rows
  $s = Send $h.Cc 'altright|sleep:200'
  Check ((Front $s.Rows) -eq 'alpha') "Alt+Right from cc (green) -> alpha, the only yellow tab - got '$(Front $s.Rows)'"
  $s = Send $h.Cc 'altright'
  "   status bar: " + $s.Bottom
  Check ((Front $s.Rows) -eq 'alpha') "Alt+Right on alpha does not move - got '$(Front $s.Rows)'"
  Check ($s.Bottom.Contains($NOTICE)) "the status bar shows the 'no other tab needs you' notice"
  $s = Send $h.Cc 'altleft'
  Check ((Front $s.Rows) -eq 'alpha' -and $s.Bottom.Contains($NOTICE)) "Alt+Left on alpha does not move either, same notice"
  $s = Send $h.Cc 'sleep:2500'
  Check (-not $s.Bottom.Contains($NOTICE) -and $s.Bottom.Contains('Ctrl+D:')) "after 2 s the hint is back: '$($s.Bottom)'"
  $s = Send $h.Cc 'altdown|sleep:200'
  Check ((Front $s.Rows) -eq 'bravo') "Alt+Down still moves (to bravo) - got '$(Front $s.Rows)'"

  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  Stop-Cc $h
}

# Version History
# ver0.1 - 2026-12-13 - New (v0.1.67): Alt+Up/Down walk every tab in list order, Alt+Left/Right
#                       only the yellow ones (green skipped, wrapping, folded group opens), and
#                       the notice when no other tab needs you.
# ver0.2 - 2026-12-13 - v0.1.68: the Alt hints moved to the end of the status bar hint (cut in
#                       this 92-cell status bar), so A / H check the older hints instead.
# ver0.3 - 2026-12-16 - v0.1.74: G folds spike by clicking the header's mark (col 1), not its
#                       name (only the mark and the space after it fold a group now).
