# `ccnest --close [--after <sec>] [--session <uuid>]` (v0.1.51, sessions v0.1.55): the tab the
# command was typed in closes. Real check with a disposable ccnest started without a console
# window (fake claude = a cmd that logs CCNEST_PID / CCNEST_PANE / args and waits). The close
# command runs as a separate process with CCNEST_PID / CCNEST_PANE set the way ccnest sets them
# for a pane's children. It is started under an orphaned cmd.exe (its parent has exited) whose
# command line may carry `--session-id` / `--resume` like a claude.exe would, so the parent walk
# sees exactly that cmd and nothing of the shell that runs this script.
#  1. the 6 panes got CCNEST_PID=<window pid> and a distinct CCNEST_PANE
#  2. --close --after 4 from tab A (no session in the parents -> by pane): returns at once
#     (exit 0), the tab is still there after ~1.5 s, gone within ~7 s (the window checks on a
#     2 s tick) with its whole process tree; the other tabs stay; the tab bar loses its name
#  3. --close twice for tab B (--after 20, then --after 2): the later deadline wins
#  4. stale CCNEST_PANE (tab A, already closed) + parent `--resume <C>` -> tab C closes
#  5. stale CCNEST_PANE pointing at another live tab (D) + a background-job parent
#     (`--session-id <new> --fork-session --resume <...>\<E>.jsonl`) -> only tab E closes, D stays
#  6. a session no tab has -> exit 1, nothing closes
#  7. explicit `--session <D>` (CCNEST_PANE = tab1, alive) -> tab D closes, tab1 stays
#  8. no CCNEST_PANE / no CCNEST_PID -> fails at once (exit 1) and says which variable
#  9. a pane id the window does not have -> error, the window keeps running
# 10. the last tab of the window is refused (exit 1) and stays open
# 11. a pid that is not running -> fails at once
# 12. (only with -OldExe <0.1.54 exe>) a window of the old version refuses a close by session
#     (exit 1, "old version") and closes nothing, even though CCNEST_PANE names its other tab
# This script is ASCII only on purpose (no BOM needed). It never touches the user's ccnest and
# injects no keys (the screen is only read).
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [string]$OldExe,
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

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
# Nested (typed inside a ccnest tab): the target must be the disposable window only.
Remove-Item env:CCNEST_PID -ErrorAction SilentlyContinue
Remove-Item env:CCNEST_PANE -ErrorAction SilentlyContinue
$env:CCNEST_JP_TITLE = 'off'
$env:CCNEST_AUTO_GROUP = 'off'
# v0.1.58: the throw-away window must not write the real %APPDATA%\ccnest\windows.
$env:CCNEST_WINDOW_STATE = 'off'
$env:CCNEST_UI_PREFS = Join-Path $env:TEMP "ccnest-e2e-ui-$PID.json"
$env:CCNEST_TAB_PARENT = Join-Path $env:TEMP "ccnest-e2e-parent-$PID.json"
$env:CCNEST_SIDEBAR = 'off'
$env:CCNEST_USAGE = 'off'
$exe = (Resolve-Path $Exe).Path
$work = Join-Path $env:TEMP "ccnest-e2e-close-tab"
New-Item -ItemType Directory -Force $work | Out-Null
# The orphan cmd line is built without quotes (so the parent walk reads it as plain flags).
if ($work -match ' ' -or $env:USERPROFILE -match ' ') { throw "TEMP / USERPROFILE must not contain spaces for this script" }
$shimLog = Join-Path $work 'shim.log'
Remove-Item $shimLog -ErrorAction SilentlyContinue
$shim = Join-Path $work 'claude-shim.cmd'
# Fake claude: log "<CCNEST_PID> <CCNEST_PANE> <args>", print the args, wait.
# `title claude` = the generic title a real claude sets at start (ccnest ignores it as a task
# name, so the given tab names stay on the tab bar).
Set-Content $shim @(
  '@echo off',
  'title claude',
  "echo %CCNEST_PID% %CCNEST_PANE% %*>>`"$shimLog`"",
  'echo SHIM %*',
  'powershell.exe -NoProfile -Command Start-Sleep -Seconds 600'
) -Encoding ASCII
$env:CCNEST_CLAUDE_BIN = $shim
$screenFile = Join-Path $work 'screen.txt'

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
# One process snapshot per call (a CIM query per process is too slow with six tabs: the poll
# itself would add seconds to the measured close time).
function Descendants($id) {
  $all = @(Get-CimInstance Win32_Process)
  $queue = New-Object System.Collections.Queue; $queue.Enqueue([uint32]$id)
  while ($queue.Count -gt 0) {
    $cur = $queue.Dequeue()
    foreach ($q in $all) { if ($q.ParentProcessId -eq $cur -and $q.ProcessId -ne $cur) { $q; $queue.Enqueue($q.ProcessId) } }
  }
}
function Shims($rootId, $flag) {
  @(Descendants $rootId | Where-Object { $_.Name -eq 'cmd.exe' -and $_.CommandLine -match "$flag\s+([0-9a-f-]{36})" } | ForEach-Object { [void]($_.CommandLine -match "$flag\s+([0-9a-f-]{36})"); $Matches[1] })
}
function AllShims($rootId) { @(Shims $rootId '--session-id') + @(Shims $rootId '--resume') }
function SleepProcs($rootId) { @(Descendants $rootId | Where-Object { $_.Name -eq 'powershell.exe' -and $_.CommandLine -match 'Start-Sleep -Seconds 600' }).Count }
function Screen($ccId) {
  Start-Process powershell.exe -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"", '-Inner', 'screen', '-ProcId', $ccId, '-Out', "`"$screenFile`"") -WindowStyle Hidden -Wait
  Get-Content $screenFile -Raw -Encoding UTF8
}
function Wait-Until($sec, $cond) { $until = (Get-Date).AddSeconds($sec); while ((Get-Date) -lt $until) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 300 }; return $false }
# Run a ccnest command with the given environment (null = variable not set) and return
# (Code, Out, Err, Sec). The command runs under an orphaned `cmd.exe /c run-close.cmd <parentArgs>`
# (the cmd that started it has exited), so the parent walk of `--close` sees that cmd's command
# line (where `<parentArgs>` play the claude.exe flags) and then stops (gone parent).
function Run-Ccnest($argList, $pidEnv, $paneEnv, $parentArgs = @()) {
  $o = Join-Path $work 'cmd.out'; $e = Join-Path $work 'cmd.err'; $c = Join-Path $work 'cmd.code'; $s = Join-Path $work 'cmd.start'
  Remove-Item $o, $e, $c, $s -ErrorAction SilentlyContinue
  $bat = Join-Path $work 'run-close.cmd'
  Set-Content $bat @(
    '@echo off',
    'ping -n 2 127.0.0.1 >nul',
    "echo.>$s",
    "`"$exe`" $($argList -join ' ') >$o 2>$e",
    ">$c echo %errorlevel%"
  ) -Encoding ASCII
  $oldPid = $env:CCNEST_PID; $oldPane = $env:CCNEST_PANE
  if ($null -ne $pidEnv) { $env:CCNEST_PID = "$pidEnv" } else { Remove-Item env:CCNEST_PID -ErrorAction SilentlyContinue }
  if ($null -ne $paneEnv) { $env:CCNEST_PANE = "$paneEnv" } else { Remove-Item env:CCNEST_PANE -ErrorAction SilentlyContinue }
  try {
    Start-Process cmd.exe -ArgumentList "/c start `"`" /b cmd.exe /c $bat $($parentArgs -join ' ')" -WindowStyle Hidden
  } finally {
    if ($null -ne $oldPid) { $env:CCNEST_PID = $oldPid } else { Remove-Item env:CCNEST_PID -ErrorAction SilentlyContinue }
    if ($null -ne $oldPane) { $env:CCNEST_PANE = $oldPane } else { Remove-Item env:CCNEST_PANE -ErrorAction SilentlyContinue }
  }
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
  "  $ ccnest $($argList -join ' ')  [PID=$pidEnv PANE=$paneEnv parent: $($parentArgs -join ' ')]"
  "    exit=$($r.Code) ($($r.Sec)s)"
  foreach ($line in (("$($r.Out)`n$($r.Err)") -split "`r?`n" | Where-Object { $_.Trim() })) { "    | $line" }
  $script:last = $r
  # When ccnest actually started (the orphan launch waits ~1 s first).
  $script:lastStarted = $started
}
# The pane id (2nd field) the fake claude logged for the session id.
function PaneOf($sid) {
  foreach ($l in @(Get-Content $shimLog)) { $f = $l -split ' '; if ($l -match [regex]::Escape($sid)) { return $f[1] } }
  return $null
}

$before = @(Get-Process ccnest -ErrorAction SilentlyContinue).Count
# No console window at all (CREATE_NO_WINDOW): nothing shows up and nothing takes the keyboard
# focus from the user. The screen is read through the console API, which needs no window.
$si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$exe`""
$si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
$p = [Diagnostics.Process]::Start($si)
$logDir = $null
$inbox = $null
$p2 = $null
$inbox2 = $null
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
try {
  Start-Sleep -Seconds 6
  $cc = (Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $p.Id -and $_.Name -eq 'ccnest.exe' } | Select-Object -First 1).ProcessId
  if (-not $cc) { throw "no ccnest.exe under conhost $($p.Id)" }
  $id1 = @(Shims $cc '--session-id')[0]
  "disposable ccnest pid: $cc / tab1 session: $id1"
  $inbox = Join-Path $env:APPDATA "ccnest\requests\$cc"

  # Two more tabs (sessions with a conversation log; no user turn in the log so the last
  # message does not become the task name and override the tab name).
  $a = [guid]::NewGuid().ToString(); $b = [guid]::NewGuid().ToString(); $c = [guid]::NewGuid().ToString()
  $d = [guid]::NewGuid().ToString(); $e = [guid]::NewGuid().ToString()
  $enc = -join ($work.ToCharArray() | ForEach-Object { if ($_ -match '[A-Za-z0-9]') { $_ } else { '-' } })
  $logDir = Join-Path $env:USERPROFILE ".claude\projects\$enc"
  New-Item -ItemType Directory -Force $logDir | Out-Null
  foreach ($s in @($a, $b, $c, $d, $e)) {
    [IO.File]::WriteAllText((Join-Path $logDir "$s.jsonl"), ('{"type":"file-history-snapshot","sessionId":"' + $s + '"}' + "`n"), (New-Object Text.UTF8Encoding $false))
  }
  $o = Join-Path $work 'add.out'
  [void](Start-Process -FilePath $exe -ArgumentList @('--add', '--to', $cc, '--resume', "$a=tab-a", '--resume', "$b=tab-b", '--resume', "$c=tab-c", '--resume', "$d=tab-d", '--resume', "$e=tab-e") -NoNewWindow -Wait -PassThru -RedirectStandardOutput $o)
  $opened = Wait-Until 25 { $r = @(Shims $cc '--resume'); ($r -contains $a) -and ($r -contains $b) -and ($r -contains $c) -and ($r -contains $d) -and ($r -contains $e) }
  Start-Sleep -Seconds 1
  "setup: tabs added with --add (both started: $opened)"
  $pane1 = PaneOf $id1; $paneA = PaneOf $a; $paneB = PaneOf $b; $paneD = PaneOf $d
  "  panes: tab1=$pane1 tab-a=$paneA tab-b=$paneB tab-c=$(PaneOf $c) tab-d=$paneD tab-e=$(PaneOf $e)"
  Check ($opened -and $pane1 -and $paneA -and $paneB -and $paneD) "six tabs are open and each pane logged its CCNEST_PANE"
  Check ((@(Get-Content $shimLog | ForEach-Object { ($_ -split ' ')[0] } | Sort-Object -Unique) -join ',') -eq "$cc") "every pane got CCNEST_PID=$cc"
  Check ((@($pane1, $paneA, $paneB, (PaneOf $c), $paneD, (PaneOf $e) | Sort-Object -Unique)).Count -eq 6) "the six panes have distinct CCNEST_PANE values"
  $sleepBefore = SleepProcs $cc
  $tabRow = ((Screen $cc) -split "`n")[0]
  Check (($tabRow -match 'tab-a') -and ($tabRow -match 'tab-b')) "tab bar shows tab-a and tab-b (row: $($tabRow.TrimEnd()))"

  "2. --close --after 4 from tab-a"
  Run-Ccnest @('--close', '--after', '4') $cc $paneA
  $t0 = $lastStarted
  Check ($last.Code -eq 0) "exit code 0"
  Check ($last.Sec -lt 3) "returns at once (does not wait for the tab to close)"
  Check ($last.Out -match '(?<!\d)4 ') "the reply says 4 seconds"
  Start-Sleep -Milliseconds 1200
  Check (@(Shims $cc '--resume') -contains $a) "1.5 s in: tab-a is still open (the last reply stays visible)"
  $gone = Wait-Until 10 { @(Shims $cc '--resume') -notcontains $a }
  $elapsed = ((Get-Date) - $t0).TotalSeconds
  "  tab-a gone after $([math]::Round($elapsed, 1)) s"
  Check $gone "tab-a closed (its claude shim is gone)"
  Check ($elapsed -ge 3.5 -and $elapsed -le 8.5) "closed after about --after seconds (4 s + up to one 2 s tick; measured $([math]::Round($elapsed, 1)) s)"
  Check ((@(Shims $cc '--resume') -contains $b) -and (@(Shims $cc '--session-id') -contains $id1)) "the other tabs (tab1, tab-b) are untouched"
  Check ($last.Out -match "\u30da\u30a4\u30f3 $paneA ") "the reply says it decided by pane $paneA"
  Check ((SleepProcs $cc) -eq ($sleepBefore - 1)) "the whole process tree of tab-a ended (one fewer waiting powershell)"
  $screen = Screen $cc
  $tabRow = ($screen -split "`n")[0]
  Check (($tabRow -notmatch 'tab-a') -and ($tabRow -match 'tab-b')) "tab bar lost tab-a and kept tab-b (row: $($tabRow.TrimEnd()))"

  "3. --close twice for tab-b: the later deadline wins"
  Run-Ccnest @('--close', '--after', '20') $cc $paneB
  Check ($last.Code -eq 0) "first request accepted (20 s)"
  Run-Ccnest @('--close', '--after', '2') $cc $paneB
  Check ($last.Code -eq 0) "second request accepted (2 s)"
  $t1 = Get-Date
  $gone = Wait-Until 10 { @(Shims $cc '--resume') -notcontains $b }
  $elapsed = ((Get-Date) - $t1).TotalSeconds
  Check ($gone -and $elapsed -lt 8) "tab-b closed within about 2 s + a tick, not after 20 s (measured $([math]::Round($elapsed, 1)) s)"
  Check (@(Shims $cc '--session-id') -contains $id1) "tab1 is untouched"

  "4. stale CCNEST_PANE (tab-a, already closed) + parent --resume <tab-c>: tab-c closes"
  $t2 = Get-Date
  Run-Ccnest @('--close', '--after', '0') $cc $paneA @('--resume', $c)
  Check ($last.Code -eq 0) "exit code 0"
  Check ($last.Out -match ("\u30bb\u30c3\u30b7\u30e7\u30f3 " + $c.Substring(0, 8))) "the reply says it decided by the session of tab-c"
  $gone = Wait-Until 8 { @(Shims $cc '--resume') -notcontains $c }
  Check $gone "tab-c closed (measured $([math]::Round(((Get-Date) - $t2).TotalSeconds, 1)) s)"
  Check ((@(Shims $cc '--resume') -contains $d) -and (@(Shims $cc '--resume') -contains $e) -and (@(Shims $cc '--session-id') -contains $id1)) "tab1, tab-d, tab-e are untouched"

  "5. stale CCNEST_PANE points at another live tab (tab-d) + background-job parent of tab-e"
  $fork = [guid]::NewGuid().ToString()
  $jsonl = Join-Path $logDir "$e.jsonl"
  Run-Ccnest @('--close', '--after', '0') $cc $paneD @('--session-id', $fork, '--fork-session', '--resume', $jsonl)
  Check ($last.Code -eq 0) "exit code 0"
  Check ($last.Out -match ("\u30bb\u30c3\u30b7\u30e7\u30f3 " + $e.Substring(0, 8))) "the reply says it decided by the session of tab-e"
  $gone = Wait-Until 8 { @(Shims $cc '--resume') -notcontains $e }
  Check $gone "tab-e closed"
  Start-Sleep -Seconds 3
  Check ((@(Shims $cc '--resume') -contains $d) -and (@(Shims $cc '--session-id') -contains $id1)) "tab-d (named by the stale CCNEST_PANE) and tab1 stay open"

  "6. a session no tab has: nothing closes"
  $nobody = [guid]::NewGuid().ToString()
  $tabsBefore = @(AllShims $cc).Count
  Run-Ccnest @('--close', '--after', '0') $cc $paneD @('--resume', $nobody)
  Check ($last.Code -eq 1 -and $last.Err.Trim().Length -gt 0) "exit 1 with a reason"
  Check ($last.Err -match $nobody.Substring(0, 8)) "the error names the session"
  Start-Sleep -Seconds 4
  Check ((@(AllShims $cc).Count -eq $tabsBefore) -and (@(Shims $cc '--resume') -contains $d)) "no tab closed (tab-d named by CCNEST_PANE stays)"

  "7. explicit --session <tab-d> (CCNEST_PANE = tab1, alive)"
  Run-Ccnest @('--close', '--after', '0', '--session', $d) $cc $pane1
  Check ($last.Code -eq 0) "exit code 0"
  $gone = Wait-Until 8 { @(Shims $cc '--resume') -notcontains $d }
  Check $gone "tab-d closed"
  Start-Sleep -Seconds 2
  Check (@(Shims $cc '--session-id') -contains $id1) "tab1 (named by CCNEST_PANE) stays open"

  "8. no pane / no pid mark"
  Run-Ccnest @('--close') $cc $null
  Check ($last.Code -eq 1 -and $last.Sec -lt 3) "no CCNEST_PANE: exit 1 at once"
  Check ($last.Err -match 'CCNEST_PANE') "the error names CCNEST_PANE"
  Run-Ccnest @('--close') $null $pane1
  Check ($last.Code -eq 1 -and $last.Sec -lt 3) "no CCNEST_PID: exit 1 at once"

  "9. a pane id the window does not have"
  Run-Ccnest @('--close', '--after', '0') $cc 99999
  Check ($last.Code -eq 1 -and $last.Err.Trim().Length -gt 0) "exit 1 with a reason"
  Start-Sleep -Seconds 3
  Check (@(Shims $cc '--session-id') -contains $id1) "the window and tab1 keep running"

  "10. the last tab is refused"
  Run-Ccnest @('--close', '--after', '0') $cc $pane1
  Check ($last.Code -eq 1 -and $last.Err.Trim().Length -gt 0) "exit 1 with a reason"
  Start-Sleep -Seconds 4
  Check ((@(Shims $cc '--session-id') -contains $id1) -and (Get-Process -Id $cc -ErrorAction SilentlyContinue)) "tab1 stays open and ccnest is still running"

  "11. a pid that is not running"
  $dead = (Start-Process cmd.exe -ArgumentList '/c', 'exit' -WindowStyle Hidden -PassThru -Wait).Id
  Run-Ccnest @('--close') $dead 1
  Check ($last.Code -eq 1 -and $last.Sec -lt 3) "exit 1 at once"
  Check ($last.Err -match "pid $dead") "the error names the pid"

  Check (@(Get-ChildItem $inbox -ErrorAction SilentlyContinue).Count -eq 0) "the request folder is empty again (no leftovers)"

  if ($OldExe) {
    "12. a window of the old version ($OldExe) refuses a close by session"
    $oldExePath = (Resolve-Path $OldExe).Path
    $si2 = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$oldExePath`""
    $si2.UseShellExecute = $false; $si2.CreateNoWindow = $true; $si2.WorkingDirectory = $work
    $script:p2 = [Diagnostics.Process]::Start($si2)
    Start-Sleep -Seconds 6
    $cc2 = (Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $p2.Id -and $_.Name -eq (Split-Path $oldExePath -Leaf) } | Select-Object -First 1).ProcessId
    if (-not $cc2) { throw "no old ccnest.exe under $($p2.Id)" }
    $script:inbox2 = Join-Path $env:APPDATA "ccnest\requests\$cc2"
    $o1 = @(Shims $cc2 '--session-id')[0]
    $f = [guid]::NewGuid().ToString()
    [IO.File]::WriteAllText((Join-Path $logDir "$f.jsonl"), ('{"type":"file-history-snapshot","sessionId":"' + $f + '"}' + "`n"), (New-Object Text.UTF8Encoding $false))
    [void](Start-Process -FilePath $exe -ArgumentList @('--add', '--to', $cc2, '--resume', "$f=tab-f") -NoNewWindow -Wait -PassThru -RedirectStandardOutput $o)
    $opened2 = Wait-Until 14 { @(Shims $cc2 '--resume') -contains $f }
    Start-Sleep -Seconds 1
    $paneO1 = PaneOf $o1
    Check ($opened2 -and $paneO1) "old window $cc2 has two tabs (pane of tab1 = $paneO1)"
    Run-Ccnest @('--close', '--after', '0') $cc2 $paneO1 @('--resume', $f)
    Check ($last.Code -eq 1) "exit 1"
    Check ($last.Err -match '\u53e4\u3044\u7248' -and $last.Err -match 'v0\.1\.55') "the reply says the window is an old version (it could not read a request without a pane)"
    Start-Sleep -Seconds 4
    Check ((@(Shims $cc2 '--resume') -contains $f) -and (@(Shims $cc2 '--session-id') -contains $o1)) "both tabs of the old window stay open (CCNEST_PANE was not used)"
  }
  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  Kill-Tree $p.Id
  if ($p2) { Kill-Tree $p2.Id }
  if ($inbox2) { Remove-Item $inbox2 -Recurse -Force -ErrorAction SilentlyContinue }
  if ($logDir) { Remove-Item $logDir -Recurse -Force -ErrorAction SilentlyContinue }
  # A forced kill skips Drop, so the disposable window's request folder is removed here.
  if ($inbox) { Remove-Item $inbox -Recurse -Force -ErrorAction SilentlyContinue }
  Start-Sleep -Milliseconds 500
  "ccnest processes before=$before after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.2 - 2026-12-02 - v0.1.55: close by session id. --close runs under an orphaned cmd.exe
#                       whose command line plays the claude.exe flags; cases 4-7 (stale pane,
#                       background job, no match, explicit --session) and optional -OldExe (12).
#                       Descendants() takes one process snapshot per call.
# ver0.3 - 2026-12-05 - v0.1.58: CCNEST_WINDOW_STATE=off so the throw-away window does not write
#                       the real %APPDATA%\ccnest\windows.
