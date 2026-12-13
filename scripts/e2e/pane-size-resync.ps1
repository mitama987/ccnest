# A pane's ConPTY whose size was changed behind ccnest's back is put back to the pane's size
# when its tab comes to the front again (v0.1.56) - check on the real binary.
# 2026-12-02: one pane's ConPTY was 120 columns while ccnest drew it 121 wide. ConPTY sends a
# row that fills the last column without a newline and lets the terminal autowrap, so every
# such row pulled the next one up by one column. ccnest only sent the size when the drawn
# rect changed, and ConPTY never tells ccnest that the size changed, so it never noticed.
# The fix re-sends the pane size on the first draw after the front tab changes (not on the
# 2 s tick: ConPTY repaints the whole screen even for the same size).
# Throw-away ccnest with NO console window (CREATE_NO_WINDOW) and one fake claude
# (pane-size-resync-shim.ps1) per run. Keys go in through WriteConsoleInputW (inner mode of
# dblclick-rename-tab.ps1). Each scenario is a separate ccnest:
#   modecon = the fake runs `mode con cols=100` inside the pane (ConPTY size changed from inside)
#   esc     = the fake only writes ESC[8;<rows>;100t to its output (a relayed resize request)
#             For both: wait 3 s (the size stays wrong: nothing else puts it back), Ctrl+T
#             (new tab), Alt+Up (back to the fake's tab) -> the size is back within 3 s,
#             then the fake draws its rows.
#   still   = the fake changes nothing and the tab stays in front: nothing is re-sent and the
#             raw ConPTY output does not grow over -WatchSec s; then Ctrl+T / Alt+Up: the
#             rows are still one per line (a re-send to an unchanged ConPTY is harmless).
# For each: whether ConPTY sent ESC[8;..t to ccnest (CCNEST_PTY_DUMP raw file), the console
# size the fake sees, the size read from outside (AttachConsole in a child process) at the
# end, ccnest's screen (one row marker L01..L06 per row, in order) and the `pane_resync`
# lines of the input trace.
# -Expect red : report only, no PASS/FAIL on the fix (used before the fix).
# ASCII only.
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [string[]]$Scenario = @('modecon', 'esc', 'still'),
  [ValidateSet('green', 'red')][string]$Expect = 'green',
  # still: how long to watch the raw dump after the rows were drawn (covers several 2 s ticks)
  [int]$WatchSec = 7,
  [string]$Inner, [int]$ProcId, [string]$Out,
  # keep the temp folder (fake logs, raw ConPTY dumps) for a look afterwards
  [switch]$Keep
)
$ErrorActionPreference = 'Stop'
# -File passes "-Scenario a,b" as one string.
$Scenario = @($Scenario | ForEach-Object { $_ -split ',' } | Where-Object { $_ })

if ($Inner) {
  # Child process only: attach to another console, write "<winW> <winH> <bufW> <bufH>" then
  # every row of the window. FreeConsole here never touches the caller's console.
  trap { ("inner error: " + $_) | Set-Content $Out -Encoding UTF8; exit 1 }
  Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class R {
  [DllImport("kernel32.dll")] public static extern bool FreeConsole();
  [DllImport("kernel32.dll")] public static extern bool AttachConsole(uint pid);
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr CreateFileW(string n, uint a, uint s, IntPtr sa, uint c, uint f, IntPtr t);
  [StructLayout(LayoutKind.Sequential)] public struct COORD { public short X, Y; }
  [StructLayout(LayoutKind.Sequential)] public struct SMALL_RECT { public short L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct INFO { public COORD Size; public COORD Cur; public short Attr; public SMALL_RECT Win; public COORD Max; }
  [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] public struct CHAR_INFO { public char Ch; public short Attr; }
  [DllImport("kernel32.dll")] public static extern bool GetConsoleScreenBufferInfo(IntPtr h, out INFO i);
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] public static extern bool ReadConsoleOutputW(IntPtr h, [Out] CHAR_INFO[] buf, COORD size, COORD at, ref SMALL_RECT r);
  public static string[] Read(uint pid) {
    FreeConsole();
    if (!AttachConsole(pid)) return new string[] { "attach failed" };
    IntPtr h = CreateFileW("CONOUT$", 0xC0000000, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
    INFO i; GetConsoleScreenBufferInfo(h, out i);
    int ww = i.Win.R - i.Win.L + 1, wh = i.Win.B - i.Win.T + 1;
    var rows = new string[wh + 1];
    rows[0] = ww + " " + wh + " " + i.Size.X + " " + i.Size.Y;
    short w = i.Size.X;
    for (int r = 0; r < wh; r++) {
      var buf = new CHAR_INFO[w];
      var rect = new SMALL_RECT { L = 0, T = (short)(i.Win.T + r), R = (short)(w - 1), B = (short)(i.Win.T + r) };
      ReadConsoleOutputW(h, buf, new COORD { X = w, Y = 1 }, new COORD { X = 0, Y = 0 }, ref rect);
      var sb = new StringBuilder();
      for (int c = 0; c < w; c++) { if ((buf[c].Attr & 0x200) == 0) sb.Append(buf[c].Ch); }
      rows[r + 1] = sb.ToString().TrimEnd();
    }
    FreeConsole();
    return rows;
  }
}
"@
  [IO.File]::WriteAllLines($Out, [R]::Read([uint32]$ProcId), (New-Object Text.UTF8Encoding $false))
  exit 0
}

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$fakePs = Join-Path $PSScriptRoot 'pane-size-resync-shim.ps1'
$keys = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$tag = 'ccnest-e2e-pane-size-resync-' + (Get-Date -Format 'HHmmss')
$work = Join-Path $env:TEMP $tag
New-Item -ItemType Directory -Force $work | Out-Null
$trace = Join-Path $env:APPDATA 'ccnest\input-trace.log'

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
function Descendants($id, $all) { $all | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { $_; Descendants $_.ProcessId $all } }
function TraceLen { if (Test-Path $trace) { @(Get-Content $trace -Encoding UTF8).Count } else { 0 } }
function TraceSince($from, $pattern) { @(Get-Content $trace -Encoding UTF8 | Select-Object -Skip $from | Where-Object { $_ -match $pattern }) }
# "2026-12-02T21:49:23.123 ..." -> datetime
function TraceTime($line) { [datetime]::ParseExact(($line -split ' ', 2)[0], 'yyyy-MM-ddTHH:mm:ss.fff', $null) }
function Read-Console($procId) {
  $o = Join-Path $work ('read-' + [guid]::NewGuid().ToString('N') + '.txt')
  Start-Process powershell.exe -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"", '-Inner', 'read', '-ProcId', $procId, '-Out', "`"$o`"") -WindowStyle Hidden -Wait
  $l = @(Get-Content $o -Encoding UTF8)
  Remove-Item $o -ErrorAction SilentlyContinue
  $l
}
# Keys into ccnest's console (WriteConsoleInputW, inner mode of dblclick-rename-tab.ps1).
function Send-Keys($procId, $ops) {
  $o = Join-Path $work ('keys-' + [guid]::NewGuid().ToString('N') + '.txt')
  Start-Process powershell.exe -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$keys`"", '-Inner', 'run', '-ProcId', $procId, '-Out', "`"$o`"", '-Ops', "`"$ops`"") -WindowStyle Hidden -Wait
  $l = @(Get-Content $o -Encoding UTF8)
  Remove-Item $o -ErrorAction SilentlyContinue
  if ($l.Count -lt 2) { throw "key sender failed: $($l -join ' ')" }
}
function New-Ccnest($runFile, $before) {
  $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$runFile`""
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
  $proc = [Diagnostics.Process]::Start($si)
  $id = $null
  $deadline = (Get-Date).AddSeconds(20)
  do {
    Start-Sleep -Milliseconds 500
    $id = (Get-Process ccnest -ErrorAction SilentlyContinue | Where-Object { $before -notcontains $_.Id } | Select-Object -First 1).Id
  } while (-not $id -and (Get-Date) -lt $deadline)
  if (-not $id) { throw "no new ccnest.exe" }
  @{ Proc = $proc; Id = $id }
}
# "<time> <step> ww wh bw bh" -> objects
function Read-Log($path) {
  @(Get-Content $path -Encoding ASCII | ForEach-Object {
      $f = $_ -split ' '
      [pscustomobject]@{ T = [datetime]::ParseExact($f[0], 'HH:mm:ss.fff', $null); Step = $f[1]; W = [int]$f[2]; H = [int]$f[3]; BW = [int]$f[4]; BH = [int]$f[5] }
    })
}
function Wait-Step($path, $step, $sec) {
  $deadline = (Get-Date).AddSeconds($sec)
  do { Start-Sleep -Milliseconds 300 } while (-not ((Test-Path $path) -and (Select-String -Path $path -Pattern " $step " -Quiet)) -and (Get-Date) -lt $deadline)
  if (-not (Select-String -Path $path -Pattern " $step " -Quiet -ErrorAction SilentlyContinue)) { throw "fake claude: no '$step' within $sec s" }
}
# ccnest's screen: the rows holding a marker and whether they read L01..L06 one per line.
function Screen-Rows($procId) {
  $screen = @(Read-Console $procId)
  $rows = @($screen | Select-Object -Skip 1 | Where-Object { $_ -match 'L0[1-6]' })
  $markers = @($rows | ForEach-Object { (@([regex]::Matches($_, 'L0([1-6])') | ForEach-Object { $_.Groups[1].Value }) -join '') })
  @{ Head = $screen[0]; Rows = $rows; Aligned = (($markers -join ',') -eq '1,2,3,4,5,6') }
}
function Show-Rows($s) { $s.Rows | ForEach-Object { "     |" + $_.Substring(0, [Math]::Min(70, $_.Length)) + $(if ($_.Length -gt 70) { '...' }) } }

$beforePids = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
$live = @()
try {
  foreach ($mode in $Scenario) {
    "== $mode"
    $log = Join-Path $work "fake-$mode.log"
    $go = Join-Path $work "go-$mode"
    $dump = Join-Path $work "dump-$mode.bin"
    $shim = Join-Path $work "claude-shim-$mode.cmd"
    Set-Content $shim @('@echo off', "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$fakePs`" -Mode $mode -Log `"$log`" -Go `"$go`"") -Encoding ASCII
    $run = Join-Path $work "run-$mode.cmd"
    Set-Content $run @(
      '@echo off', 'set CCNEST_PID=', 'set CCNEST_JP_TITLE=off', 'set CCNEST_AUTO_GROUP=off', 'set CCNEST_WINDOW_STATE=off', 'set CCNEST_UI_PREFS=%TEMP%\ccnest-e2e-ui-%RANDOM%.json', 'set CCNEST_TAB_PARENT=%TEMP%\ccnest-e2e-parent-%RANDOM%.json', 'set CCNEST_SIDEBAR=off', 'set CCNEST_USAGE=off', 'set CCNEST_INPUT_TRACE=1',
      "set CCNEST_TAB_NAMES=$(Join-Path $work 'tab-names.json')", "set CCNEST_TAB_HOLDS=$(Join-Path $work 'tab-holds.json')",
      "set CCNEST_CLAUDE_BIN=$shim", "set CCNEST_PTY_DUMP=$dump", "`"$exe`""
    ) -Encoding ASCII
    $n0 = TraceLen
    $started = New-Ccnest $run ($beforePids + @($live | ForEach-Object { $_.Id }))
    $live += $started
    $cc = $started.Id
    Wait-Step $log 'start' 30
    $switchAt = $null; $leftAt = $null
    if ($mode -ne 'still') {
      Wait-Step $log 'shifted' 10
      # Longer than one 2 s tick: nothing but the tab switch may put the size back.
      Start-Sleep -Seconds 3
      $switchAt = Get-Date
      Send-Keys $cc 'ctrl:t'
      Start-Sleep -Milliseconds 1500
      $nKeys = TraceLen
      Send-Keys $cc 'altup'
      $leftLine = TraceSince $nKeys 'Key\(Up' | Select-Object -First 1
      $leftAt = if ($leftLine) { TraceTime $leftLine } else { $null }
      Start-Sleep -Seconds 3
    } else {
      Start-Sleep -Seconds 1
    }
    New-Item -ItemType File $go | Out-Null
    Wait-Step $log 'drawn' 10
    Start-Sleep -Milliseconds 800
    $steps = Read-Log $log
    $start = $steps | Where-Object { $_.Step -eq 'start' } | Select-Object -First 1
    $shifted = $steps | Where-Object { $_.Step -eq 'shifted' } | Select-Object -First 1
    $drawn = $steps | Where-Object { $_.Step -eq 'drawn' } | Select-Object -First 1
    "   pane size (fake console at start): $($start.W)x$($start.H)"
    $back = $null; $changed = $false; $stayed = $false
    if ($shifted) {
      "   right after the change           : $($shifted.W)x$($shifted.H)"
      $ticks = @($steps | Where-Object { $_.Step -eq 'tick' })
      $beforeSwitch = @($ticks | Where-Object { $_.T -lt $switchAt })
      $changed = ($shifted.W -ne $start.W)
      $stayed = $beforeSwitch.Count -gt 0 -and @($beforeSwitch | Where-Object { $_.W -eq $start.W }).Count -eq 0
      "   sizes seen before the tab switch : " + ((@($beforeSwitch | ForEach-Object { "$($_.W)x$($_.H)" }) | Select-Object -Unique) -join ', ') + " ($($beforeSwitch.Count) samples over ~3 s)"
      "   Alt+Up reached ccnest at         : " + $(if ($leftAt) { $leftAt.ToString('HH:mm:ss.fff') } else { 'not in the trace' })
      if ($leftAt) {
        $back = $ticks | Where-Object { $_.T -gt $leftAt -and $_.W -eq $start.W -and $_.H -eq $start.H } | Select-Object -First 1
      }
      "   sizes seen after Alt+Up          : " + ((@($ticks | Where-Object { $leftAt -and $_.T -gt $leftAt } | ForEach-Object { "$($_.W)x$($_.H)" }) | Select-Object -Unique) -join ', ')
      if ($back) { "   back to the pane size after      : {0:N0} ms (from Alt+Up)" -f ($back.T - $leftAt).TotalMilliseconds }
    }
    "   size when the rows were drawn    : $($drawn.W)x$($drawn.H)"
    # The fake's pid: the powershell.exe under ccnest that runs the shim script and wrote the log
    # (the first one started; the one in the Ctrl+T tab only waits).
    $all = @(Get-CimInstance Win32_Process)
    $fake = Descendants $cc $all | Where-Object { $_.Name -eq 'powershell.exe' -and $_.CommandLine -like '*pane-size-resync-shim*' } | Sort-Object CreationDate | Select-Object -First 1
    $outside = if ($fake) { (Read-Console $fake.ProcessId)[0] } else { 'no fake process' }
    "   fake console read from outside   : $outside (winW winH bufW bufH)"
    $bytes = if (Test-Path $dump) { [IO.File]::ReadAllBytes($dump) } else { @() }
    $text = [Text.Encoding]::ASCII.GetString($bytes)
    $sizeReqs = @([regex]::Matches($text, "\x1b\[8;(\d+);(\d+)t") | ForEach-Object { "ESC[8;$($_.Groups[1].Value);$($_.Groups[2].Value)t" })
    "   ESC[8;..t from ConPTY to ccnest  : " + $(if ($sizeReqs.Count) { $sizeReqs -join ' ' } else { 'none' }) + " (dump $($bytes.Count) bytes)"
    $sc = Screen-Rows $cc
    "   ccnest console $($sc.Head); rows with a marker:"
    Show-Rows $sc
    $resync = TraceSince $n0 'pane_resync'
    "   pane_resync trace lines          : $($resync.Count)" + $(if ($resync.Count) { ' -> ' + (($resync | ForEach-Object { ($_ -split ' ', 2)[1] }) -join ' / ') })

    if ($mode -eq 'still') {
      # The tab stays in front: ccnest must not re-send, ConPTY must stay quiet.
      $n1 = TraceLen
      $len0 = (Get-Item $dump).Length
      $samples = @()
      foreach ($s in 1..$WatchSec) { Start-Sleep -Seconds 1; $samples += (Get-Item $dump).Length - $len0 }
      $grew = (Get-Item $dump).Length - $len0
      $watchResync = TraceSince $n1 'pane_resync'
      "   dump growth over $WatchSec s (tab in front): $grew bytes (per second: $($samples -join ' '))"
      "   pane_resync during that watch    : $($watchResync.Count)"
      $scWatch = Screen-Rows $cc
      # Then away and back: the size is re-sent to a ConPTY that was not changed.
      $n2 = TraceLen
      $len1 = (Get-Item $dump).Length
      Send-Keys $cc 'ctrl:t'
      Start-Sleep -Milliseconds 1500
      Send-Keys $cc 'altup'
      Start-Sleep -Seconds 2
      $switchResync = TraceSince $n2 'pane_resync'
      $grewSwitch = (Get-Item $dump).Length - $len1
      "   after Ctrl+T / Alt+Up            : pane_resync $($switchResync.Count), dump grew $grewSwitch bytes (both tabs repaint)"
      $scSwitch = Screen-Rows $cc
      Show-Rows $scSwitch
    }

    if ($Expect -eq 'red') {
      "   (red run) rows aligned: $($sc.Aligned)"
    } elseif ($mode -eq 'still') {
      Check $sc.Aligned "ccnest shows one row per line, L01..L06 in order"
      Check ($drawn.W -eq $start.W -and $drawn.H -eq $start.H) "the fake console kept the pane size"
      Check ($watchResync.Count -eq 0) "nothing re-sent while the tab stays in front (pane_resync = $($watchResync.Count))"
      Check ($grew -eq 0) "the raw ConPTY output did not grow over $WatchSec s (grew $grew)"
      Check $scWatch.Aligned "rows still one per line after the watch"
      Check ($switchResync.Count -ge 1) "the size was re-sent on the tab switch (pane_resync = $($switchResync.Count))"
      Check $scSwitch.Aligned "rows still one per line after the tab switch"
    } else {
      Check ($changed -and $stayed) "the size stayed wrong for ~3 s before the tab switch (no other path puts it back)"
      Check ($back -ne $null -and ($back.T - $leftAt).TotalMilliseconds -le 3000) "the fake console is back to the pane size within 3 s of Alt+Up"
      Check ($drawn.W -eq $start.W -and $drawn.H -eq $start.H) "the rows were drawn at the pane size"
      Check ($outside -match "^$($start.W) $($start.H) ") "read from outside: $($start.W)x$($start.H)"
      Check $sc.Aligned "ccnest shows one row per line, L01..L06 in order"
      Check (@($resync | Where-Object { $_ -match "why=tab .* $($start.H)x$($start.W) ok=true" }).Count -ge 1) "the size $($start.H)x$($start.W) was re-sent on the tab switch"
    }
    Kill-Tree $cc
    Kill-Tree $started.Proc.Id
  }
  if ($Expect -eq 'red') { "RED RUN (report only)" } elseif ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  foreach ($s in $live) { Kill-Tree $s.Id; Kill-Tree $s.Proc.Id }
  Start-Sleep -Milliseconds 800
  if ($Keep) { "kept: $work" } else { Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue }
  "ccnest processes before=$($beforePids.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}
