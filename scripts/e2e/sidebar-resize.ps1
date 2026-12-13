# Drag the sidebar's right border to change its width (v0.1.68) - check on the real binary.
# Starts throw-away ccnest processes in a conhost with no window at all (CREATE_NO_WINDOW) and
# writes the mouse straight into that console with WriteConsoleInputW (the -Inner run of
# dblclick-rename-tab.ps1: press = Buttons 1 / Flags 0, pull = Buttons 1 / Flags 1, release =
# Buttons 0 / Flags 0; no SendInput = never collides with the user's keyboard and mouse). The
# fake claude (sidebar-resize-shim.ps1) turns on mouse reporting and logs what it receives.
# The user's own ccnest windows are not touched; only the processes started here are stopped
# (by pid). ui.json / names / holds / groups go to a temp folder (CCNEST_UI_PREFS etc.),
# CCNEST_AUTO_GROUP=off, CCNEST_WINDOW_STATE=off.
#
# Four tabs: 1 alpha (yellow) / 2 bravo-xxx... (long name, yellow) / 3 cc (green) / 4 delta
# (green); alpha goes into a new group 'spike' (right-click menu).
#  A. start: the sidebar's top-right corner is at column 27 (0-based), the pane starts at 28
#  B. press column 27 and pull to 39 (button still down): the guide line is at column 39 on
#     every row, the corner is still at 27, ui.json is not written
#  C. release: the corner is at 39, the pane starts at 40, ui.json sidebar_width = 40, the long
#     tab row shows 12 more characters, the pane size was sent exactly once (pane_resize in the
#     input trace) and sidebar_width from=28 to=40 was traced once
#  D. none of the presses / drags / releases reached the mouse-mode child
#  E. start again: it starts at 40 (corner at 39)
#  F. pull far to the left (column 3): stops at 16 (corner at 15), ui.json 16
#  G. pull to the right edge of the window: stops at window - 40, ui.json the same
#  H. press and release without moving: width and ui.json unchanged (file not rewritten)
#  I. still nothing reached the child; control: a click inside the pane does reach it
# -Wt: the same A-C in a Windows Terminal window, with screenshots before / during / after
# (PrintWindow(PW_RENDERFULLCONTENT), the window is not brought to the front) in -ShotDir
# (ccnest_sidebar_resize_before.png / _during.png / _after.png). The before shot shows the
# list with the 'spike' group and yellow and green tabs (no yellow count on the header).
# ASCII only (no BOM needed).
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [switch]$Wt,
  [string]$ShotDir = (Join-Path $env:TEMP 'ccnest-e2e-sidebar-resize-shots')
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '_nowindow.ps1')

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$shimPs = Join-Path $PSScriptRoot 'sidebar-resize-shim.ps1'
$tag = 'ccnest-e2e-sidebar-resize-' + (Get-Date -Format 'HHmmss')
$work = Join-Path $env:TEMP $tag
New-Item -ItemType Directory -Force $work | Out-Null
$counter = Join-Path $work 'n.txt'
$prefs = Join-Path $work 'ui.json'
$trace = Join-Path $env:APPDATA 'ccnest\input-trace.log'
$LONG = 'bravo-' + ('x' * 50)

# Fake claude: counts its launches, names the tab, the 3rd and 4th are working (green).
$shim = Join-Path $work 'claude-shim.cmd'
Set-Content $shim @(
  '@echo off',
  'setlocal',
  'set N=0',
  "if exist `"$counter`" set /p N=<`"$counter`"",
  'set /a N=N+1',
  ">`"$counter`" echo %N%",
  'set T=g%N%',
  'if %N%==1 set T=alpha',
  "if %N%==2 set T=$LONG",
  'if %N%==3 set T=cc',
  'if %N%==4 set T=delta',
  'set B=',
  'if %N%==3 set B=-Busy',
  'if %N%==4 set B=-Busy',
  'title %T%',
  "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$shimPs`" -Log `"$work\log-%N%.txt`" -Title %T% -N %N% %B%"
) -Encoding ASCII
# The environment is set inside the .bat (Windows Terminal may not pass ours on).
$run = Join-Path $work 'run.cmd'
Set-Content $run @(
  '@echo off', 'set CCNEST_PID=', 'set CCNEST_JP_TITLE=off', 'set CCNEST_AUTO_GROUP=off', 'set CCNEST_WINDOW_STATE=off', 'set CCNEST_USAGE=off', 'set CCNEST_INPUT_TRACE=1',
  "set CCNEST_UI_PREFS=$prefs",
  "set CCNEST_TAB_PARENT=$(Join-Path $work 'tab-parent.json')",
  "set CCNEST_TAB_NAMES=$(Join-Path $work 'tab-names.json')", "set CCNEST_TAB_HOLDS=$(Join-Path $work 'tab-holds.json')", "set CCNEST_TAB_GROUPS=$(Join-Path $work 'tab-groups.json')",
  "set CCNEST_CLAUDE_BIN=$shim",
  "`"$exe`""
) -Encoding ASCII

$screenFile = Join-Path $work 'screen.txt'
$CORNER = [char]0x2510   # top-right corner
$TOPLEFT = [char]0x250C  # top-left corner
$VBAR = [char]0x2502     # vertical line (the guide)
$NROWS = 16
$ROWS = ((0..($NROWS - 1)) -join ',') + ',-1'

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
# Mouse / keys in, screen out: rows 0..$NROWS-1 and the last row, each as the raw row (one
# char per cell, '\0' for the 2nd cell of a wide char).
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
  for ($r = 0; $r -le $NROWS; $r++) { $rows += , $l[2 + 2 * $r] }
  , $rows
}
function Corner($rows) { $rows[0].IndexOf($CORNER) }
function PaneLeft($rows) { $c = Corner $rows; if ($c -lt 0) { -1 } else { $rows[0].IndexOf($TOPLEFT, $c + 1) } }
function TermW($rows) { $rows[0].LastIndexOf($CORNER) + 1 }
# Rows (of the ones read) where column $col is not the guide.
function NoGuide($rows, $col) { @(for ($r = 0; $r -lt $rows.Count; $r++) { if ($rows[$r].Length -le $col -or $rows[$r][$col] -ne $VBAR) { $r } }) }
# The sidebar part of row $r (between the left and right border).
function Side($rows, $r) { $c = Corner $rows; if ($c -lt 1 -or $rows[$r].Length -le $c) { '' } else { ($rows[$r].Substring(1, $c - 1) -replace "`0", '').TrimEnd() } }
function RowMatching($rows, $pattern) { for ($r = 2; $r -lt $NROWS; $r++) { if ((Side $rows $r) -match $pattern) { return $r } }; -1 }
# Visible characters of the long tab name in the list.
function LongShown($rows) {
  $r = RowMatching $rows '\d+ bravo-x'
  if ($r -lt 0) { return -1 }
  $s = Side $rows $r
  ($s.Substring($s.IndexOf('bravo-'))).Length
}
function DumpSide($rows) { for ($r = 0; $r -lt $NROWS; $r++) { $s = Side $rows $r; if ($s) { "   [$r] $s" } } }
function Saved { if (Test-Path $prefs) { (Get-Content $prefs -Raw | ConvertFrom-Json).sidebar_width } else { $null } }
function TraceLen { if (Test-Path $trace) { @(Get-Content $trace -Encoding UTF8).Count } else { 0 } }
function TraceSince($from, $pattern) { @(Get-Content $trace -Encoding UTF8 | Select-Object -Skip $from | Where-Object { $_ -match $pattern }) }
# Mouse reports the fake claudes have received so far (SGR: ESC [ < b ; x ; y M/m).
function Reports { $n = 0; foreach ($f in @(Get-ChildItem $work -Filter 'log-*.txt' -ErrorAction SilentlyContinue)) { $n += ([regex]::Matches((Get-Content $f.FullName -Raw -Encoding UTF8) + '', '<ESC>\[<\d+;\d+;\d+[Mm]')).Count }; $n }
function Wait-For($ccId, $sec, $test) {
  $s = $null
  $deadline = (Get-Date).AddSeconds($sec)
  do { $s = Send $ccId 'sleep:200'; if (& $test $s) { break }; Start-Sleep -Milliseconds 600 } while ((Get-Date) -lt $deadline)
  , $s
}
function AllTabs($rows) { (RowMatching $rows '\d+ alpha$') -ge 0 -and (RowMatching $rows '\d+ bravo-x') -ge 0 -and (RowMatching $rows '\d+ cc$') -ge 0 -and (RowMatching $rows '\d+ delta$') -ge 0 }

# The ccnest.exe whose parent is a cmd running our run.cmd (never another ccnest).
function Find-OurCc {
  foreach ($c in @(Get-CimInstance Win32_Process -Filter "Name = 'ccnest.exe'")) {
    $parent = Get-CimInstance Win32_Process -Filter "ProcessId = $($c.ParentProcessId)" -ErrorAction SilentlyContinue
    if ($parent -and $parent.CommandLine -and $parent.CommandLine.Contains($run)) { return @{ Cc = $c.ProcessId; Host = $c.ParentProcessId } }
  }
  $null
}
function Start-Cc {
  if (Test-Path $counter) { Remove-Item $counter -Force }
  if ($Wt) {
    Start-Process wt.exe -ArgumentList @('-w', 'new', '--size', '120,32', '-d', "`"$work`"", 'cmd.exe', '/c', "`"$run`"")
  } else {
    $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$run`""
    $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
    [void][Diagnostics.Process]::Start($si)
  }
  $deadline = (Get-Date).AddSeconds(20); $h = $null
  do { Start-Sleep -Milliseconds 500; $h = Find-OurCc } while (-not $h -and (Get-Date) -lt $deadline)
  if (-not $h) { throw "no ccnest.exe under our run.cmd" }
  Start-Sleep -Seconds 4
  $h
}
function Stop-Cc($h) { if ($h) { Kill-Tree $h.Cc; Kill-Tree $h.Host } }

$hwnd = [IntPtr]::Zero
if ($Wt) {
  Add-Type @"
using System; using System.Text; using System.Runtime.InteropServices;
public static class W {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  public static IntPtr Find(string title) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => { if (!IsWindowVisible(h)) return true; var sb = new StringBuilder(512); GetWindowText(h, sb, 512); if (sb.ToString() == title) { found = h; return false; } return true; }, IntPtr.Zero);
    return found;
  }
}
"@
  Add-Type -AssemblyName System.Drawing
  [void][W]::SetProcessDPIAware()
  New-Item -ItemType Directory -Force $ShotDir | Out-Null
}
# PrintWindow(PW_RENDERFULLCONTENT) = works while other windows cover it (not brought to the
# front). A minimized window prints black, so it is restored (without activating) first.
function Shot($name) {
  if ([W]::IsIconic($hwnd)) { [void][W]::ShowWindow($hwnd, 4); Start-Sleep -Milliseconds 500 }
  $r = New-Object W+RECT
  [void][W]::GetWindowRect($hwnd, [ref]$r)
  $bmp = New-Object Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
  $g = [Drawing.Graphics]::FromImage($bmp)
  $hdc = $g.GetHdc()
  [void][W]::PrintWindow($hwnd, $hdc, 2)
  $g.ReleaseHdc($hdc); $g.Dispose()
  $p = Join-Path $ShotDir $name
  $bmp.Save($p, [Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
  "   shot: $p ($((Get-Item $p).Length) bytes)"
}

$h = $null
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
try {
  "A. start: 4 tabs, alpha into the group 'spike'"
  $h = Start-Cc
  "   disposable ccnest pid: $($h.Cc)"
  if ($Wt) {
    $deadline = (Get-Date).AddSeconds(15)
    do { Start-Sleep -Milliseconds 500; $hwnd = [W]::Find($tag) } while ($hwnd -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline)
    if ($hwnd -eq [IntPtr]::Zero) { throw "window '$tag' not found" }
  }
  foreach ($k in 2..4) { [void](Send $h.Cc 'ctrl:t'); Start-Sleep -Seconds 2 }
  $s = Wait-For $h.Cc 25 { param($r) AllTabs $r }
  $r = RowMatching $s '\d+ alpha$'
  [void](Send $h.Cc "rclick:8,$r|sleep:300")
  $s = Send $h.Cc "click:12,$($r + 2)|sleep:300|type:spike|sleep:200|enter|sleep:600"
  $s = Wait-For $h.Cc 10 { param($r) (RowMatching $r 'spike') -ge 0 -and (AllTabs $r) }
  DumpSide $s
  $W = TermW $s
  "   window width: $W"
  Check ((RowMatching $s 'spike') -ge 0) "the list has the group 'spike'"
  Check ((Corner $s) -eq 27) "the sidebar's top-right corner is at column 27 - got $(Corner $s)"
  Check ((PaneLeft $s) -eq 28) "the pane starts at column 28 - got $(PaneLeft $s)"
  $long0 = LongShown $s
  "   long tab name: $long0 characters shown"
  if ($Wt) { Shot 'ccnest_sidebar_resize_before.png' }

  "B. press column 27, pull to 39 (button still down)"
  $n0 = TraceLen
  $rep0 = Reports
  $s = Send $h.Cc 'press:27,5|sleep:150|pull:27,39,5|sleep:300'
  $miss = NoGuide $s 39
  Check ($miss.Count -eq 0) "the guide line is at column 39 on every row read ($($s.Count) rows; missing on: $($miss -join ','))"
  Check ((Corner $s) -eq 27) "the sidebar did not move (corner still at 27) - got $(Corner $s)"
  Check ($null -eq (Saved)) "ui.json is not written while dragging"
  Check ((TraceSince $n0 'pane_resize').Count -eq 0) "no pane resize while dragging"
  if ($Wt) { Shot 'ccnest_sidebar_resize_during.png' }

  "C. release at 39"
  $s = Send $h.Cc 'release:39,5|sleep:1000'
  DumpSide $s
  $long1 = LongShown $s
  Check ((Corner $s) -eq 39) "the corner is at column 39 - got $(Corner $s)"
  Check ((PaneLeft $s) -eq 40) "the pane starts at column 40 - got $(PaneLeft $s)"
  Check ((Saved) -eq 40) "ui.json sidebar_width = 40 - got '$(Saved)'"
  Check ($long1 - $long0 -eq 12) "the long tab row shows 12 more characters ($long0 -> $long1)"
  $rs = @(TraceSince $n0 'pane_resize')
  "   pane_resize lines: " + (($rs | ForEach-Object { ($_ -split ' ', 2)[1] }) -join ' / ')
  Check ($rs.Count -eq 1) "the pane size was sent once from press to release - got $($rs.Count)"
  $ws = @(TraceSince $n0 'sidebar_width ')
  Check ($ws.Count -eq 1 -and $ws[0] -match 'from=28 to=40') "traced sidebar_width from=28 to=40 once"
  if ($Wt) { Shot 'ccnest_sidebar_resize_after.png' }

  if (-not $Wt) {
    "D. nothing reached the mouse-mode child"
    Start-Sleep -Milliseconds 500
    Check ((Reports) -eq $rep0) "no mouse report in the fake claude's input ($rep0 -> $(Reports))"
    Stop-Cc $h; $h = $null

    "E. start again"
    $h = Start-Cc
    "   disposable ccnest pid: $($h.Cc)"
    $s = Wait-For $h.Cc 15 { param($r) (Corner $r) -ge 0 }
    Check ((Corner $s) -eq 39) "starts at the saved width (corner at 39) - got $(Corner $s)"
    $W = TermW $s
    $rep0 = Reports

    "F. pull far to the left (column 3)"
    $s = Send $h.Cc 'press:39,5|sleep:150|pull:39,3,5|sleep:150|release:3,5|sleep:800'
    Check ((Corner $s) -eq 15) "stops at 16 (corner at 15) - got $(Corner $s)"
    Check ((Saved) -eq 16) "ui.json 16 - got '$(Saved)'"

    "G. pull to the right edge (column $($W - 1))"
    $s = Send $h.Cc "press:15,5|sleep:150|pull:15,$($W - 1),5|sleep:150|release:$($W - 1),5|sleep:800"
    Check ((Corner $s) -eq $W - 41) "stops at window - 40 = $($W - 40) (corner at $($W - 41)) - got $(Corner $s)"
    Check ((Saved) -eq $W - 40) "ui.json $($W - 40) - got '$(Saved)'"

    "H. press and release without moving"
    $c = Corner $s
    $t0 = (Get-Item $prefs).LastWriteTimeUtc; $text0 = Get-Content $prefs -Raw
    $s = Send $h.Cc "press:$c,5|sleep:300|release:$c,5|sleep:800"
    Check ((Corner $s) -eq $c) "the width did not change (corner at $c) - got $(Corner $s)"
    Check ((Get-Content $prefs -Raw) -eq $text0 -and (Get-Item $prefs).LastWriteTimeUtc -eq $t0) "ui.json was not rewritten"

    "I. the child still got nothing; control: a click inside the pane reaches it"
    Start-Sleep -Milliseconds 500
    $rep1 = Reports
    Check ($rep1 -eq $rep0) "no mouse report from E-H ($rep0 -> $rep1)"
    $s = Send $h.Cc "click:$($c + 10),6|sleep:800"
    Start-Sleep -Milliseconds 500
    $rep2 = Reports
    Check ($rep2 -gt $rep1) "control: a click in the pane is forwarded to the child ($rep1 -> $rep2 reports)"
  }

  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  Stop-Cc $h
  if ($hwnd -ne [IntPtr]::Zero) { Start-Sleep -Milliseconds 500; if ([W]::IsWindowVisible($hwnd)) { [void][W]::PostMessage($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) } }
  Start-Sleep -Milliseconds 800
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}

# Version History
# ver0.1 - 2026-12-13 - New (v0.1.68): drag the sidebar's right border (guide while dragging,
#                       width on release, ui.json, one pane resize, limits 16 / window - 40,
#                       no change without a move, nothing forwarded to a mouse-mode child),
#                       -Wt screenshots before / during / after.
