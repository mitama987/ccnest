# Window tab lineup file (v0.1.58): every ccnest window keeps writing its tabs to
# <CCNEST_WINDOW_STATE_DIR>\<pid>.json (only when the lineup changes, on the 2 s tick).
# Real check with disposable ccnest windows started without a console window (fake claude =
# a cmd that waits). Keys are written straight into that console with WriteConsoleInputW (no
# SendInput, no focus change). CCNEST_WINDOW_STATE_DIR / CCNEST_TAB_NAMES / CCNEST_TAB_HOLDS
# point into a temp folder, so the real %APPDATA%\ccnest files are never touched.
#  1. start -> <pid>.json appears with the window's pid, started_at, cwd and 1 tab
#     (a planted file of a dead window saved 20 days ago is pruned at start; a recent one stays)
#  2. Ctrl+T -> the new tab is in the file within a few seconds
#  3. Ctrl+W (closes the new tab) -> it is gone from the file
#  4. Ctrl+T again, then Stop-Process on that ccnest -> the file stays, without "ended",
#     with the last lineup (2 tabs)
#  5. a second window: Ctrl+T, Ctrl+Q -> still running, no "ended" (v0.1.60: with 2+ tabs the
#     first Ctrl+Q only asks); Ctrl+Q 4 s later -> still running (starts over); Ctrl+Q again
#     within 3 s -> the process ends and the file says ended "quit"
#  5b. one tab: one Ctrl+Q ends it (ended "quit")
#  5c. CCNEST_QUIT_CONFIRM=off: two tabs, one Ctrl+Q ends it (ended "quit")
#  6. a third window: Ctrl+W on its only tab -> the process ends and its file is removed
#  7. CCNEST_WINDOW_STATE=off -> no file is written
# This script is ASCII only on purpose (no BOM needed). It never touches the user's ccnest:
# only the pids this script started are stopped.
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [string]$Inner, [int]$ProcId, [string]$Out, [string]$Ops
)
$ErrorActionPreference = 'Stop'

if ($Inner) {
  trap { ("inner error: " + $_) | Set-Content $Out -Encoding UTF8; exit 1 }
  Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class K {
  [DllImport("kernel32.dll")] public static extern bool FreeConsole();
  [DllImport("kernel32.dll")] public static extern bool AttachConsole(uint pid);
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr CreateFileW(string n, uint a, uint s, IntPtr sa, uint c, uint f, IntPtr t);
  [StructLayout(LayoutKind.Explicit, CharSet=CharSet.Unicode)] public struct KEY_REC {
    [FieldOffset(0)] public short EventType;
    [FieldOffset(4)] public int KeyDown;
    [FieldOffset(8)] public short Repeat;
    [FieldOffset(10)] public short Vk;
    [FieldOffset(12)] public short Scan;
    [FieldOffset(14)] public char Ch;
    [FieldOffset(16)] public uint Ctrl;
  }
  [DllImport("kernel32.dll", EntryPoint="WriteConsoleInputW")] public static extern bool WriteKeys(IntPtr h, KEY_REC[] r, uint n, out uint w);
  static IntPtr inH;
  public static bool Attach(uint pid) {
    FreeConsole();
    if (!AttachConsole(pid)) return false;
    inH = CreateFileW("CONIN$", 0xC0000000, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
    return inH != IntPtr.Zero && inH != new IntPtr(-1);
  }
  public static void Key(short vk, char ch, uint ctrl) {
    var l = new List<KEY_REC>();
    l.Add(new KEY_REC { EventType = 1, KeyDown = 1, Repeat = 1, Vk = vk, Ch = ch, Ctrl = ctrl });
    l.Add(new KEY_REC { EventType = 1, KeyDown = 0, Repeat = 1, Vk = vk, Ch = ch, Ctrl = ctrl });
    uint n; WriteKeys(inH, l.ToArray(), (uint)l.Count, out n);
  }
}
"@
  if (-not [K]::Attach([uint32]$ProcId)) { "attach failed" | Set-Content $Out -Encoding UTF8; exit 1 }
  # Ops = "ctrl:t|ctrl:w|...". Ctrl+<letter>: uChar is the control char, 0x8 = LEFT_CTRL.
  # sleep:<ms> waits; alive notes whether ccnest $ProcId is still running ("alive=True").
  $notes = @()
  foreach ($op in @($Ops -split '\|' | Where-Object { $_ })) {
    $name, $arg = $op -split ':', 2
    switch ($name) {
      'ctrl' { $u = [char]::ToUpper($arg[0]); [K]::Key([int16]$u, [char]([int]$u - 64), 0x8) }
      'sleep' { Start-Sleep -Milliseconds ([int]$arg) }
      'alive' { $notes += ('alive=' + [bool](Get-Process -Id $ProcId -ErrorAction SilentlyContinue)) }
    }
    Start-Sleep -Milliseconds 150
  }
  [void][K]::FreeConsole()
  ((@('ok') + $notes) -join ' ') | Set-Content $Out -Encoding UTF8
  exit 0
}

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$env:CCNEST_JP_TITLE = 'off'
$env:CCNEST_AUTO_GROUP = 'off'
$env:CCNEST_USAGE = 'off'
$env:CCNEST_SIDEBAR = 'off'
$exe = (Resolve-Path $Exe).Path
$work = Join-Path $env:TEMP ('ccnest-e2e-window-state-' + (Get-Date -Format 'HHmmss'))
New-Item -ItemType Directory -Force $work | Out-Null
$stateDir = Join-Path $work 'windows'
New-Item -ItemType Directory -Force $stateDir | Out-Null
$env:CCNEST_WINDOW_STATE_DIR = $stateDir
$env:CCNEST_UI_PREFS = Join-Path $env:TEMP "ccnest-e2e-ui-$PID.json"
$env:CCNEST_TAB_PARENT = Join-Path $env:TEMP "ccnest-e2e-parent-$PID.json"
$env:CCNEST_TAB_NAMES = Join-Path $work 'tab-names.json'
$env:CCNEST_TAB_HOLDS = Join-Path $work 'tab-holds.json'
$shim = Join-Path $work 'claude-shim.cmd'
Set-Content $shim @(
  '@echo off',
  'title claude',
  'echo SHIM %*',
  'powershell.exe -NoProfile -Command Start-Sleep -Seconds 600'
) -Encoding ASCII
$env:CCNEST_CLAUDE_BIN = $shim
$opsOut = Join-Path $work 'ops.txt'

$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
function Wait-Until($sec, $cond) { $until = (Get-Date).AddSeconds($sec); while ((Get-Date) -lt $until) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 300 }; return $false }
function Descendants($id) {
  $all = @(Get-CimInstance Win32_Process)
  $queue = New-Object System.Collections.Queue; $queue.Enqueue([uint32]$id)
  while ($queue.Count -gt 0) {
    $cur = $queue.Dequeue()
    foreach ($q in $all) { if ($q.ParentProcessId -eq $cur -and $q.ProcessId -ne $cur) { $q; $queue.Enqueue($q.ProcessId) } }
  }
}
# Every pid this script started (cmd hosts and all their descendants), stopped by id at the end.
$started = New-Object System.Collections.ArrayList
function Remember($rootId) { [void]$started.Add([int]$rootId); foreach ($d in @(Descendants $rootId)) { if ($started -notcontains [int]$d.ProcessId) { [void]$started.Add([int]$d.ProcessId) } } }
function Start-Window {
  $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$exe`""
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
  $h = [Diagnostics.Process]::Start($si)
  [void]$started.Add([int]$h.Id)
  $cc = $null
  [void](Wait-Until 15 { $script:ccFound = (Get-CimInstance Win32_Process -Filter "ParentProcessId=$($h.Id) AND Name='ccnest.exe'" | Select-Object -First 1).ProcessId; [bool]$script:ccFound })
  $cc = $script:ccFound
  if (-not $cc) { throw "no ccnest.exe under cmd $($h.Id)" }
  [void]$started.Add([int]$cc)
  return [int]$cc
}
function Keys-Report($ccId, $ops) {
  Remove-Item $opsOut -ErrorAction SilentlyContinue
  Start-Process powershell.exe -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"", '-Inner', 'keys', '-ProcId', $ccId, '-Out', "`"$opsOut`"", '-Ops', $ops) -WindowStyle Hidden -Wait
  return "$(Get-Content $opsOut -Raw -ErrorAction SilentlyContinue)".Trim()
}
function Keys($ccId, $ops) {
  $r = Keys-Report $ccId $ops
  if ($r -notlike 'ok*') { "  (keys $ops -> $r)" }
}
# Start a window with an extra environment variable set only for that start.
function Start-WindowWith($name, $value) {
  Set-Item "env:$name" $value
  try { return (Start-Window) } finally { Remove-Item "env:$name" -ErrorAction SilentlyContinue }
}
function Running($ccId) { [bool](Get-Process -Id $ccId -ErrorAction SilentlyContinue) }
function StateFile($ccId) { Join-Path $stateDir "$ccId.json" }
function Read-State($ccId) {
  $f = StateFile $ccId
  if (-not (Test-Path $f)) { return $null }
  try { return (Get-Content $f -Raw -Encoding UTF8 | ConvertFrom-Json) } catch { return $null }
}
function TabCount($s) { if ($null -eq $s) { -1 } else { @($s.tabs).Count } }
function Has-Ended($s) { $null -ne $s -and ($s.PSObject.Properties.Name -contains 'ended') }
# A file of a window that is not running (pid of an exited cmd), saved $days days ago.
function Plant($name, $deadPid, $days) {
  $now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
  $json = '{"version":1,"pid":' + $deadPid + ',"started_at":' + ($now - $days * 86400 - 60) + ',"cwd":"C:\\x","saved_at":' + ($now - $days * 86400) + ',"tabs":[]}'
  $p = Join-Path $stateDir $name
  [IO.File]::WriteAllText($p, $json, (New-Object Text.UTF8Encoding $false))
  $p
}

$before = @(Get-Process ccnest -ErrorAction SilentlyContinue).Count
try {
  $dead = (Start-Process cmd.exe -ArgumentList '/c', 'exit' -WindowStyle Hidden -PassThru -Wait).Id
  $oldDead = Plant "$dead.json" $dead 20
  $newDead = Plant "$dead-1.json" $dead 1

  "1. start -> <pid>.json with one tab"
  $t0 = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
  $cc = Start-Window
  "  disposable ccnest pid: $cc"
  $ok = Wait-Until 10 { (TabCount (Read-State $cc)) -eq 1 }
  $s = Read-State $cc
  Check $ok "file $cc.json exists with 1 tab"
  Check ($s.version -eq 1 -and $s.pid -eq $cc) "version 1, pid $cc"
  Check ([math]::Abs($s.started_at - $t0) -le 15) "started_at is the process start (started_at=$($s.started_at) now=$t0)"
  Check ($s.cwd -eq $work) "cwd is the window's folder ($($s.cwd))"
  Check (-not (Has-Ended $s)) "no ended while running"
  Check ($s.tabs[0].panes.Count -eq 1 -and $s.tabs[0].panes[0].session_id -match '^[0-9a-f-]{36}$' -and $s.tabs[0].panes[0].claude -eq $true) "the tab has one claude pane with a session id"
  Check (-not (Test-Path $oldDead)) "a dead window's file saved 20 days ago was pruned at start"
  Check (Test-Path $newDead) "a dead window's file saved 1 day ago stays"
  Check (@(Get-ChildItem $stateDir -Filter '*.tmp').Count -eq 0) "no temp files left"

  "2. Ctrl+T -> two tabs in the file"
  $t1 = Get-Date
  Keys $cc 'ctrl:t'
  $ok = Wait-Until 8 { (TabCount (Read-State $cc)) -eq 2 }
  Check $ok "the new tab is listed within $([math]::Round(((Get-Date) - $t1).TotalSeconds, 1)) s"
  $s = Read-State $cc
  $firstSid = $s.tabs[0].panes[0].session_id
  $secondSid = $s.tabs[1].panes[0].session_id
  Check ($firstSid -ne $secondSid) "the two tabs have different sessions"

  "3. Ctrl+W on the new tab -> one tab again"
  Keys $cc 'ctrl:w'
  $ok = Wait-Until 8 { (TabCount (Read-State $cc)) -eq 1 }
  $s = Read-State $cc
  Check ($ok -and $s.tabs[0].panes[0].session_id -eq $firstSid) "the closed tab is gone, the first tab stays"

  "4. Ctrl+T, then Stop-Process on ccnest -> the last lineup stays, without ended"
  Keys $cc 'ctrl:t'
  $ok = Wait-Until 8 { (TabCount (Read-State $cc)) -eq 2 }
  Check $ok "two tabs before the kill"
  Remember $cc
  Stop-Process -Id $cc -Force
  [void](Wait-Until 5 { -not (Get-Process -Id $cc -ErrorAction SilentlyContinue) })
  Start-Sleep -Milliseconds 500
  $s = Read-State $cc
  Check ((TabCount $s) -eq 2) "the file is still there with 2 tabs"
  Check (-not (Has-Ended $s)) "no ended (an accident)"

  "5. two tabs: Ctrl+Q asks first, quits on a second Ctrl+Q within 3 s -> ended quit"
  $cc2 = Start-Window
  "  disposable ccnest pid: $cc2"
  [void](Wait-Until 10 { (TabCount (Read-State $cc2)) -eq 1 })
  Keys $cc2 'ctrl:t'
  $ok = Wait-Until 8 { (TabCount (Read-State $cc2)) -eq 2 }
  Check $ok "two tabs before Ctrl+Q"
  Remember $cc2
  Keys $cc2 'ctrl:q'
  Start-Sleep -Milliseconds 1500
  $s = Read-State $cc2
  Check (Running $cc2) "after one Ctrl+Q ccnest $cc2 is still running"
  Check (-not (Has-Ended $s)) "after one Ctrl+Q the file has no ended"
  # The first Ctrl+Q above was at least 1.5 s ago; wait 4 s more inside the key sender, press
  # again (too late -> asks again), check it still runs, then press within 3 s -> quits.
  $r = Keys-Report $cc2 'sleep:4000|ctrl:q|sleep:1000|alive|ctrl:q'
  Check ($r -match 'alive=True') "a Ctrl+Q 4 s later starts over: still running ($r)"
  $exited = Wait-Until 10 { -not (Running $cc2) }
  $s = Read-State $cc2
  Check $exited "the next Ctrl+Q within 3 s ended ccnest $cc2"
  Check ((Has-Ended $s) -and $s.ended -eq 'quit') "ended is quit (ended=$($s.ended))"
  Check ((TabCount $s) -eq 2) "the lineup is kept (2 tabs)"
  Check (Test-Path (StateFile $cc)) "the file of the killed window ($cc) was not pruned (recent)"

  "5b. one tab: one Ctrl+Q quits"
  $cc5 = Start-Window
  "  disposable ccnest pid: $cc5"
  $ok = Wait-Until 10 { (TabCount (Read-State $cc5)) -eq 1 }
  Check $ok "file $cc5.json exists with 1 tab"
  Remember $cc5
  Keys $cc5 'ctrl:q'
  $exited = Wait-Until 10 { -not (Running $cc5) }
  $s = Read-State $cc5
  Check $exited "one Ctrl+Q ended ccnest $cc5"
  Check ((Has-Ended $s) -and $s.ended -eq 'quit') "ended is quit (ended=$($s.ended))"

  "5c. CCNEST_QUIT_CONFIRM=off: two tabs, one Ctrl+Q quits"
  $cc6 = Start-WindowWith 'CCNEST_QUIT_CONFIRM' 'off'
  "  disposable ccnest pid: $cc6"
  [void](Wait-Until 10 { (TabCount (Read-State $cc6)) -eq 1 })
  Keys $cc6 'ctrl:t'
  $ok = Wait-Until 8 { (TabCount (Read-State $cc6)) -eq 2 }
  Check $ok "two tabs before Ctrl+Q"
  Remember $cc6
  Keys $cc6 'ctrl:q'
  $exited = Wait-Until 10 { -not (Running $cc6) }
  $s = Read-State $cc6
  Check $exited "one Ctrl+Q ended ccnest $cc6"
  Check ((Has-Ended $s) -and $s.ended -eq 'quit') "ended is quit (ended=$($s.ended))"

  "6. close the only tab -> the file is removed"
  $cc3 = Start-Window
  "  disposable ccnest pid: $cc3"
  $ok = Wait-Until 10 { (TabCount (Read-State $cc3)) -eq 1 }
  Check $ok "file $cc3.json exists"
  Remember $cc3
  Keys $cc3 'ctrl:w'
  $exited = Wait-Until 10 { -not (Get-Process -Id $cc3 -ErrorAction SilentlyContinue) }
  Check $exited "ccnest $cc3 ended"
  Check (-not (Test-Path (StateFile $cc3))) "its file is gone"

  "7. CCNEST_WINDOW_STATE=off -> no file"
  $env:CCNEST_WINDOW_STATE = 'off'
  try { $cc4 = Start-Window } finally { Remove-Item env:CCNEST_WINDOW_STATE -ErrorAction SilentlyContinue }
  "  disposable ccnest pid: $cc4"
  Start-Sleep -Seconds 5
  Check (Get-Process -Id $cc4 -ErrorAction SilentlyContinue) "ccnest $cc4 is running"
  Check (-not (Test-Path (StateFile $cc4))) "no $cc4.json"
  Remember $cc4

  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  foreach ($id in $started) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
  Start-Sleep -Milliseconds 500
  "ccnest processes before=$before after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
  # Only the temp folder this script made (under TEMP, named ccnest-e2e-window-state-*).
  if ($work -and $work.StartsWith($env:TEMP) -and (Split-Path $work -Leaf) -like 'ccnest-e2e-window-state-*') {
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
  }
}

# Version History
# ver0.1 - 2026-12-05 - New: v0.1.58 window tab lineup file (start / Ctrl+T / Ctrl+W / kill /
#                       Ctrl+Q / last tab closed / CCNEST_WINDOW_STATE=off / start-up prune).
# ver0.2 - 2026-12-05 - v0.1.60 Ctrl+Q confirm: scene 5 presses twice (one press keeps running,
#                       4 s later starts over, within 3 s quits); 5b one tab quits at once;
#                       5c CCNEST_QUIT_CONFIRM=off quits at once. Key ops sleep:<ms> / alive.
