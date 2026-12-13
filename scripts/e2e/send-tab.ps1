# `ccnest --send` / `ccnest --list` (v0.1.70): send a text into the input box of the tab that
# holds a session (paste + Enter), and print the window's tabs as JSON. Real check with a
# disposable ccnest started without a console window and a fake claude per tab
# (send-tab-shim.ps1: draws Claude Code's screen shapes and logs every input character).
# The window starts with nine tabs (--resume, one per 2 s tick):
#   tab-idle (I)  tab-multi (M)  tab-busy (B, spinner)  tab-dialog (G, permission dialog)
#   tab-draft (R, half-written input)  tab-sleep (S, on hold -> opens without a process)
#   tab-dup1 / tab-dup2 (the same session D twice)  tab-self (T)
#  1. --list: ASCII JSON, nine tabs numbered 1..9 with their names; status / asleep /
#     sendable / not_sendable as the screen says; group null, parent false, one active tab
#  2. --send to I: exit 0, one line naming the tab; the fake claude got the text once inside
#     the bracketed-paste marks and exactly one Enter (CR) after it; the status bar says so;
#     sends.log got a line
#  3. a three-line text from a file (with Japanese) to M: arrives as one paste (LF inside,
#     no CR inside) and one Enter after it
#  4. to B (working): sent, and the reply says it will be read after the current work
#  5-9. refused with a reason and exit 1, nothing arrives: dialog (G), draft (R), sleeping (S,
#     no process is started), unknown session, the same session in two tabs (D)
# 10. to the sender's own session (T, found in the parent command line): refused before
#     anything is sent
# 11. empty text / more than 16,000 characters / a pid that is not running: refused at once
# 12. sends.log has exactly the three sends; the request folder is empty again
# 13. (only with -OldExe <exe before v0.1.70>, e.g. C:\Users\mitam\.cargo\bin\ccnest.exe =
#     v0.1.68) --send and --list to a window of the old version: exit 1, "old version",
#     nothing arrives
# Every ccnest command gets --to <the disposable window>; CCNEST_PID is removed so nothing can
# reach the user's window. ASCII only (no BOM needed): Japanese is written as code points.
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [string]$OldExe,
  [switch]$Trace,
  [string]$Inner, [int]$ProcId, [string]$Out
)
$ErrorActionPreference = 'Stop'

if ($Inner) {
  trap { ("inner error: " + $_) | Set-Content $Out -Encoding UTF8; exit 1 }
  Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class K {
  [DllImport("kernel32.dll")] public static extern bool FreeConsole();
  [DllImport("kernel32.dll")] public static extern bool AttachConsole(uint pid);
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr CreateFileW(string n, uint a, uint s, IntPtr sa, uint c, uint f, IntPtr t);
  [StructLayout(LayoutKind.Sequential)] public struct COORD { public short X, Y; }
  [StructLayout(LayoutKind.Sequential)] public struct SMALL_RECT { public short L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct INFO { public COORD Size; public COORD Cur; public short Attr; public SMALL_RECT Win; public COORD Max; }
  [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] public struct CHAR_INFO { public char Ch; public short Attr; }
  [DllImport("kernel32.dll")] public static extern bool GetConsoleScreenBufferInfo(IntPtr h, out INFO i);
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] public static extern bool ReadConsoleOutputW(IntPtr h, [Out] CHAR_INFO[] buf, COORD size, COORD at, ref SMALL_RECT r);
  static IntPtr outH; static INFO info;
  public static bool Attach(uint pid) {
    FreeConsole();
    if (!AttachConsole(pid)) return false;
    outH = CreateFileW("CONOUT$", 0xC0000000, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
    return GetConsoleScreenBufferInfo(outH, out info);
  }
  public static string Screen() {
    var sb = new StringBuilder();
    short w = info.Size.X;
    for (int r = info.Win.T; r <= info.Win.B; r++) {
      var buf = new CHAR_INFO[w];
      var rect = new SMALL_RECT { L = 0, T = (short)r, R = (short)(w - 1), B = (short)r };
      ReadConsoleOutputW(outH, buf, new COORD { X = w, Y = 1 }, new COORD { X = 0, Y = 0 }, ref rect);
      foreach (var c in buf) if ((c.Attr & 0x200) == 0) sb.Append(c.Ch);
      sb.Append('\n');
    }
    return sb.ToString();
  }
}
"@
  if (-not [K]::Attach([uint32]$ProcId)) { "attach failed" | Set-Content $Out -Encoding UTF8; exit 1 }
  $text = [K]::Screen()
  [void][K]::FreeConsole()
  [IO.File]::WriteAllText($Out, $text, (New-Object Text.UTF8Encoding $false))
  exit 0
}

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$work = Join-Path $env:TEMP ('ccnest-e2e-send-tab-' + (Get-Date -Format 'HHmmss'))
New-Item -ItemType Directory -Force $work | Out-Null
# The orphan cmd line is built without quotes (so the parent walk reads it as plain flags).
if ($work -match ' ') { throw "TEMP must not contain spaces for this script" }
$env:CCNEST_JP_TITLE = 'off'
$env:CCNEST_AUTO_GROUP = 'off'
$env:CCNEST_WINDOW_STATE = 'off'
$env:CCNEST_UI_PREFS = Join-Path $work 'ui.json'
$env:CCNEST_TAB_PARENT = Join-Path $work 'tab-parent.json'
$env:CCNEST_SIDEBAR = 'off'
$env:CCNEST_USAGE = 'off'
$env:CCNEST_TAB_NAMES = Join-Path $work 'tab-names.json'
$env:CCNEST_TAB_GROUPS = Join-Path $work 'tab-groups.json'
$env:CCNEST_TAB_HOLDS = Join-Path $work 'tab-holds.json'
# -Trace: the window writes each pane's judged status and screen text (CCNEST_STATUS_TRACE).
if ($Trace) { $env:CCNEST_STATUS_TRACE = Join-Path $work 'status.txt' }
$sendsLog = Join-Path $work 'sends.log'
$env:CCNEST_SENDS_LOG = $sendsLog
$shimPs = Join-Path $PSScriptRoot 'send-tab-shim.ps1'
$kinds = Join-Path $work 'kinds.txt'
$shim = Join-Path $work 'claude-shim.cmd'
Set-Content $shim @(
  '@echo off',
  'set "CCARGS=%*"',
  'title claude',
  "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$shimPs`" -LogDir `"$work`" -Kinds `"$kinds`""
) -Encoding ASCII
$env:CCNEST_CLAUDE_BIN = $shim
$screenFile = Join-Path $work 'screen.txt'
function U($codes) { -join ($codes | ForEach-Object { [char]$_ }) }
function New-Id { [guid]::NewGuid().ToString() }
$I = New-Id; $M = New-Id; $B = New-Id; $G = New-Id; $R = New-Id; $S = New-Id; $D = New-Id; $T = New-Id
Set-Content $kinds @("$B=busy", "$G=dialog", "$R=draft") -Encoding ASCII
# tab-sleep is on hold before the window starts, so it opens without a process.
[IO.File]::WriteAllText($env:CCNEST_TAB_HOLDS, ('{"' + $S + '":1765584000}'), (New-Object Text.UTF8Encoding $false))

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
function Descendants($id) {
  $all = @(Get-CimInstance Win32_Process)
  $queue = New-Object System.Collections.Queue; $queue.Enqueue([uint32]$id)
  while ($queue.Count -gt 0) {
    $cur = $queue.Dequeue()
    foreach ($q in $all) { if ($q.ParentProcessId -eq $cur -and $q.ProcessId -ne $cur) { $q; $queue.Enqueue($q.ProcessId) } }
  }
}
# Session ids of the fake claudes running under ccnest (one per running pane).
function Shims($rootId) {
  @(Descendants $rootId | Where-Object { $_.Name -eq 'cmd.exe' -and $_.CommandLine -match '(?:--session-id|--resume)\s+([0-9a-f-]{36})' } | ForEach-Object { [void]($_.CommandLine -match '(?:--session-id|--resume)\s+([0-9a-f-]{36})'); $Matches[1] })
}
function Screen($ccId) {
  Start-Process powershell.exe -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"", '-Inner', 'screen', '-ProcId', $ccId, '-Out', "`"$screenFile`"") -WindowStyle Hidden -Wait
  Get-Content $screenFile -Raw -Encoding UTF8
}
function Wait-Until($sec, $cond) { $until = (Get-Date).AddSeconds($sec); while ((Get-Date) -lt $until) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 200 }; return $false }
function InLog($sid) { $p = Join-Path $work "in-$sid.log"; if (Test-Path $p) { [IO.File]::ReadAllText($p, [Text.Encoding]::UTF8) } else { '' } }
function Chunks($sid) { $p = Join-Path $work "in-$sid.log.chunks"; if (Test-Path $p) { @(Get-Content $p -Encoding UTF8) } else { @() } }
function CrCount($s) { ([regex]::Matches($s, '<CR>')).Count }
# Run a ccnest command and return (Code, Out, Err, Sec). It runs under an orphaned
# `cmd.exe /c run.cmd <parentArgs>` (the cmd that started it has exited), so the parent walk
# of `--send` sees that cmd's command line (where <parentArgs> play the claude.exe flags) and
# then stops. CCNEST_PID is not set: every command names the window with --to.
function Run-Ccnest($argList, $parentArgs = @()) {
  $o = Join-Path $work 'cmd.out'; $e = Join-Path $work 'cmd.err'; $c = Join-Path $work 'cmd.code'; $s = Join-Path $work 'cmd.start'
  Remove-Item $o, $e, $c, $s -ErrorAction SilentlyContinue
  $bat = Join-Path $work 'run.cmd'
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
  $shown = ($argList | ForEach-Object { if ($_.Length -gt 60) { $_.Substring(0, 60) + '...' } else { $_ } }) -join ' '
  "  $ ccnest $shown$(if ($parentArgs) { "  [parent: $($parentArgs -join ' ')]" })"
  "    exit=$($r.Code) ($($r.Sec)s)"
  foreach ($line in (("$($r.Out)`n$($r.Err)") -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -First 6)) { "    | $line" }
  $script:last = $r
}
function Start-Window($exePath, $resumes) {
  $before = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
  $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', ("/c `"$exePath`" " + (($resumes | ForEach-Object { "--resume $_" }) -join ' '))
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
  $proc = [Diagnostics.Process]::Start($si)
  $id = $null; $deadline = (Get-Date).AddSeconds(20)
  do {
    Start-Sleep -Milliseconds 300
    $id = (Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $proc.Id -and $before -notcontains $_.ProcessId -and $_.Name -like '*.exe' -and $_.Name -ne 'conhost.exe' } | Select-Object -First 1).ProcessId
  } while (-not $id -and (Get-Date) -lt $deadline)
  if (-not $id) { throw "no ccnest under $($proc.Id)" }
  @{ Proc = $proc; Id = $id }
}

$beforeCount = @(Get-Process ccnest -ErrorAction SilentlyContinue).Count
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
$win = $null; $old = $null; $cc = $null
$SENT = U 0x9001, 0x4FE1                                  # "sent"
try {
  $win = Start-Window $exe @("$I=tab-idle", "$M=tab-multi", "$B=tab-busy", "$G=tab-dialog", "$R=tab-draft", "$S=tab-sleep", "$D=tab-dup1", "$D=tab-dup2", "$T=tab-self")
  $cc = $win.Id
  "disposable ccnest pid: $cc  work: $work"
  $t0 = Get-Date
  # (not $r: PowerShell variables ignore case, $r would be $R = the session of tab-draft)
  $all = Wait-Until 60 { $running = @(Shims $cc); (@($I, $M, $B, $G, $R, $T) | Where-Object { $running -notcontains $_ }).Count -eq 0 -and @($running | Where-Object { $_ -eq $D }).Count -eq 2 }
  Check $all "eight fake claudes are running (tab-sleep has none) after $([int]((Get-Date) - $t0).TotalSeconds) s"
  if (-not $all) { "    running: " + ((Shims $cc | ForEach-Object { $_.Substring(0, 8) }) -join ', ') }
  Check (@(Shims $cc) -notcontains $S) "tab-sleep opened without a process (on hold)"
  # Let the shims draw and the window judge the status on its 2 s tick.
  Start-Sleep -Seconds 4
  if ($Trace) { "    --- status trace ---"; Get-Content (Join-Path $work 'status.txt') -Encoding UTF8 | ForEach-Object { "    $_" } }

  "1. --list"
  Run-Ccnest @('--list', '--to', $cc)
  Check ($last.Code -eq 0) "exit 0"
  $raw = "$($last.Out)"
  Check ($raw.Trim().Length -gt 0 -and -not ($raw.ToCharArray() | Where-Object { [int]$_ -gt 127 })) "the output is ASCII only"
  $tabs = @($raw | ConvertFrom-Json)
  $tabs = @($tabs | ForEach-Object { $_ })
  Check ($tabs.Count -eq 9) "nine tabs (got $($tabs.Count))"
  Check ((@($tabs | ForEach-Object { $_.number }) -join ',') -eq '1,2,3,4,5,6,7,8,9') "numbered 1..9"
  Check ((@($tabs | ForEach-Object { $_.title }) -join ',') -eq 'tab-idle,tab-multi,tab-busy,tab-dialog,tab-draft,tab-sleep,tab-dup1,tab-dup2,tab-self') "the tab names in order"
  Check (@($tabs | Where-Object { $_.active }).Count -eq 1 -and $tabs[0].active) "one active tab (the first)"
  Check (@($tabs | Where-Object { $null -ne $_.group -or $_.parent }).Count -eq 0) "group null and parent false everywhere"
  function P($n) { $tabs[$n - 1].panes[0] }
  foreach ($row in $tabs) { "    $($row.number) $($row.title) held=$($row.held) " + (($row.panes | ForEach-Object { "$($_.session_id.Substring(0, 8)) $($_.status) asleep=$($_.asleep) sendable=$($_.sendable) $($_.not_sendable)" }) -join '; ') }
  Check ((P 1).session_id -eq $I -and (P 1).status -eq 'attention' -and (P 1).sendable -and $null -eq (P 1).not_sendable) "tab-idle: attention, sendable, no reason"
  Check ((P 3).status -eq 'busy' -and (P 3).sendable) "tab-busy: busy, sendable"
  Check (-not (P 4).sendable -and (P 4).not_sendable -eq 'dialog_or_draft') "tab-dialog: not sendable (dialog_or_draft)"
  Check (-not (P 5).sendable -and (P 5).not_sendable -eq 'dialog_or_draft') "tab-draft: not sendable (dialog_or_draft)"
  Check ($tabs[5].held -and (P 6).asleep -and -not (P 6).sendable -and (P 6).not_sendable -eq 'asleep') "tab-sleep: held, asleep, not sendable (asleep)"
  Check ((P 7).session_id -eq $D -and (P 8).session_id -eq $D) "tab-dup1 / tab-dup2 hold the same session"

  "2. --send to tab-idle"
  $t2 = Get-Date
  Run-Ccnest @('--send', '--to', $cc, '--session', $I, '--text', '"hello from the parent tab"')
  Check ($last.Code -eq 0) "exit 0"
  Check (@("$($last.Out)".Trim() -split "`n").Count -eq 1 -and $last.Out -match 'tab-idle' -and $last.Out -match '25 ') "one line naming tab-idle and 25 characters"
  Check (Wait-Until 5 { (CrCount (InLog $I)) -ge 1 }) "the Enter arrived"
  Start-Sleep -Milliseconds 800
  $in = InLog $I
  "    received: $in"
  Check ($in -eq '<ESC>[200~hello from the parent tab<ESC>[201~<CR>') "exactly the paste (in the bracketed-paste marks) and one Enter after it"
  "    chunks: " + ((Chunks $I) -join ' | ')
  Check ((Chunks $I).Count -ge 2) "the Enter came in a later read than the paste"
  $screen = Screen $cc
  $status = (($screen -split "`n") | Where-Object { $_.Trim() } | Select-Object -Last 1)
  "    status bar: $($status.TrimEnd())"
  Check ($status -match 'tab-idle' -and $status.Contains($SENT)) "the status bar says it was sent to tab-idle"
  Check (@(Get-Content $sendsLog -Encoding UTF8 -ErrorAction SilentlyContinue).Count -eq 1) "sends.log has one line"

  "3. a three-line text from a file (with Japanese) to tab-multi"
  $jp = U 0x65E5, 0x672C, 0x8A9E
  $file = Join-Path $work 'multi.txt'
  [IO.File]::WriteAllText($file, "line one`r`nline two $jp`r`nline three`r`n", (New-Object Text.UTF8Encoding $true))
  Run-Ccnest @('--send', '--to', $cc, '--session', $M, '--text-file', $file)
  Check ($last.Code -eq 0 -and $last.Out -match 'tab-multi') "exit 0, names tab-multi"
  Check (Wait-Until 5 { (CrCount (InLog $M)) -ge 1 }) "the Enter arrived"
  Start-Sleep -Milliseconds 800
  $in = InLog $M
  "    received: $in"
  Check ($in -eq "<ESC>[200~line one<LF>line two $jp<LF>line three<ESC>[201~<CR>") "one paste with LF inside (no CR inside, BOM and the last newline dropped) and one Enter"

  "4. --send to tab-busy (working)"
  Run-Ccnest @('--send', '--to', $cc, '--session', $B, '--text', 'after-the-work')
  Check ($last.Code -eq 0) "exit 0"
  Check ($last.Out -match (U 0x5B9F, 0x884C, 0x4E2D, 0x306A, 0x306E, 0x3067)) "the reply says it is working and will be read after the current work"
  Check (Wait-Until 5 { (CrCount (InLog $B)) -ge 1 }) "the Enter arrived"
  Start-Sleep -Milliseconds 500
  Check ((InLog $B) -eq '<ESC>[200~after-the-work<ESC>[201~<CR>') "the text and one Enter arrived"

  $DIALOG = U 0x30C0, 0x30A4, 0x30A2, 0x30ED, 0x30B0     # "dialog"
  "5. tab-dialog: refused"
  Run-Ccnest @('--send', '--to', $cc, '--session', $G, '--text', 'nope')
  Check ($last.Code -eq 1 -and $last.Err.Contains($DIALOG)) "exit 1, says dialog / draft"
  "6. tab-draft: refused"
  Run-Ccnest @('--send', '--to', $cc, '--session', $R, '--text', 'nope')
  Check ($last.Code -eq 1 -and $last.Err.Contains($DIALOG)) "exit 1, says dialog / draft"
  "7. tab-sleep: refused"
  Run-Ccnest @('--send', '--to', $cc, '--session', $S, '--text', 'nope')
  Check ($last.Code -eq 1 -and $last.Err.Contains((U 0x4FDD, 0x7559))) "exit 1, says it is on hold"
  "8. a session no tab has: refused"
  $nobody = New-Id
  Run-Ccnest @('--send', '--to', $cc, '--session', $nobody, '--text', 'nope')
  Check ($last.Code -eq 1 -and $last.Err -match $nobody.Substring(0, 8)) "exit 1, names the session"
  "9. the same session in two tabs: refused"
  Run-Ccnest @('--send', '--to', $cc, '--session', $D, '--text', 'nope')
  Check ($last.Code -eq 1 -and $last.Err -match '2 ') "exit 1, says there are 2 tabs"
  "10. to the sender's own session (tab-self, in the parent command line): refused"
  Run-Ccnest @('--send', '--to', $cc, '--session', $T, '--text', 'nope') @('--session-id', $T)
  Check ($last.Code -eq 1 -and $last.Err.Contains((U 0x81EA, 0x5206))) "exit 1, says it is its own tab"
  Check ($last.Sec -lt 3) "refused before asking the window ($($last.Sec) s)"
  "11. empty / too long / a pid that is not running"
  Run-Ccnest @('--send', '--to', $cc, '--session', $I, '--text', '"   "')
  Check ($last.Code -eq 1 -and $last.Err.Contains((U 0x7A7A)) -and $last.Sec -lt 3) "empty text: exit 1 at once"
  $long = Join-Path $work 'long.txt'
  [IO.File]::WriteAllText($long, ('a' * 16001), (New-Object Text.UTF8Encoding $false))
  Run-Ccnest @('--send', '--to', $cc, '--session', $I, '--text-file', $long)
  Check ($last.Code -eq 1 -and $last.Err -match '16000' -and $last.Sec -lt 3) "16,001 characters: exit 1 at once"
  $dead = (Start-Process cmd.exe -ArgumentList '/c', 'exit' -WindowStyle Hidden -PassThru -Wait).Id
  Run-Ccnest @('--send', '--to', $dead, '--session', $I, '--text', 'x')
  Check ($last.Code -eq 1 -and $last.Err -match "pid $dead") "a pid that is not running: exit 1"
  Run-Ccnest @('--list', '--to', $dead)
  Check ($last.Code -eq 1) "--list to a pid that is not running: exit 1"

  "12. nothing arrived where it was refused"
  Start-Sleep -Seconds 3
  Check ((InLog $G) -eq '' -and (InLog $R) -eq '' -and (InLog $D) -eq '' -and (InLog $T) -eq '') "tab-dialog / tab-draft / tab-dup / tab-self got no input"
  Check ((InLog $I) -eq '<ESC>[200~hello from the parent tab<ESC>[201~<CR>') "tab-idle got nothing more (empty / too long were not sent)"
  Check ((@(Shims $cc) -notcontains $S) -and -not (Test-Path (Join-Path $work "in-$S.log"))) "tab-sleep is still asleep (no process started)"
  $lines = @(Get-Content $sendsLog -Encoding UTF8)
  $lines | ForEach-Object { "    sends.log: $_" }
  Check ($lines.Count -eq 3 -and $lines[0].Contains($I) -and $lines[1].Contains($M) -and $lines[2].Contains($B)) "sends.log has the three sends in order"
  Check (($lines[1] -split "`t")[3] -eq '32' -and ($lines[1] -split "`t")[4] -eq "line one line two $jp line three") "a line has the character count and the head folded to one line"
  Check (@(Get-ChildItem (Join-Path $env:APPDATA "ccnest\requests\$cc") -ErrorAction SilentlyContinue).Count -eq 0) "the request folder is empty again"

  if ($OldExe) {
    "13. a window of the old version ($OldExe)"
    $O = New-Id
    $old = Start-Window (Resolve-Path $OldExe).Path @("$O=old-tab")
    Check (Wait-Until 20 { @(Shims $old.Id) -contains $O }) "old window $($old.Id) is running its tab"
    Start-Sleep -Seconds 3
    Run-Ccnest @('--send', '--to', $old.Id, '--session', $O, '--text', 'x')
    Check ($last.Code -eq 1 -and $last.Err.Contains((U 0x53E4, 0x3044, 0x7248))) "--send: exit 1, says the window is an old version"
    Run-Ccnest @('--list', '--to', $old.Id)
    Check ($last.Code -eq 1 -and $last.Err.Contains((U 0x53E4, 0x3044, 0x7248))) "--list: exit 1, says the window is an old version"
    Start-Sleep -Seconds 3
    Check ((InLog $O) -eq '') "nothing arrived in the old window's tab"
  }
  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  if ($win) { Kill-Tree $win.Proc.Id }
  if ($old) { Kill-Tree $old.Proc.Id }
  Start-Sleep -Milliseconds 500
  # A forced kill skips Drop, so the request folders are removed here.
  foreach ($w in @($win, $old)) { if ($w) { $dir = Join-Path $env:APPDATA "ccnest\requests\$($w.Id)"; if (Test-Path $dir) { Remove-Item $dir -Recurse -Force } } }
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$beforeCount after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.1 - 2026-12-13 - New (v0.1.70): --send / --list against a windowless disposable ccnest
#                       with fake claudes (send-tab-shim.ps1); optional -OldExe.
