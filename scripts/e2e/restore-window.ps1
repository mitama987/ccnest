# Reopen the tabs of a closed window (v0.1.59): `--restore`, `--restore-file`,
# `--restore-prompt-file`, `--restore-model` (v0.1.78), `--add --restore` and `--closed-windows`.
# Real check with disposable ccnest windows started without a console window (CREATE_NO_WINDOW)
# and a fake claude (a cmd that logs CCNEST_PID and its arguments, then waits). The lineup files,
# tab holds and tab names live in a temp folder (CCNEST_WINDOW_STATE_DIR / CCNEST_TAB_HOLDS /
# CCNEST_TAB_NAMES), so the real %APPDATA%\ccnest files are never touched. The fake conversation
# logs go to ~/.claude/projects/<temp folder name> and are removed at the end.
#  1. --restore-file <planted list> --restore-prompt-file: 3 tabs (A moved on to A2 with
#     continued-in, B held, C). A2 and C get the prompt, A2 in its last permission mode
#     (acceptEdits), C in the window default; B opens asleep (no claude, no prompt) and stays held;
#     A's tab name follows to A2; the list moves to windows\restored\
#  2. --restore (no name) picks the newest closed window of the folder (F, not the older E);
#     the running windows' own files are not picked
#  3. --add --to <window 1> --restore: the newest closed list (G + A2) -> G is added to window 1,
#     A2 is skipped (already open), exit code 0, the list moves to restored\
#  4. --closed-windows: JSON read with ConvertFrom-Json -> 2 windows (H quit in another folder,
#     E), tabs / ended / live_pid; lists with nothing to restore are left out; no BOM, ASCII only
#  5. nothing to restore: --restore starts a plain window with a notice; --add --restore exits 1
#     with a reason (no closed window / a window without a lineup file)
# ASCII only on purpose (PS 5.1 reads a BOM-less file as ANSI); Japanese is built from code
# points. Only the pids this script started are stopped.
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [string]$Inner, [int]$ProcId, [string]$Out
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '_nowindow.ps1')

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
$env:CCNEST_JP_TITLE = 'off'
$env:CCNEST_AUTO_GROUP = 'off'
$env:CCNEST_USAGE = 'off'
$env:CCNEST_SIDEBAR = 'off'
$exe = (Resolve-Path $Exe).Path
$work = Join-Path $env:TEMP ('ccnest-e2e-restore-window-' + (Get-Date -Format 'HHmmss'))
New-Item -ItemType Directory -Force $work | Out-Null
$stateDir = Join-Path $work 'windows'
$restoredDir = Join-Path $stateDir 'restored'
New-Item -ItemType Directory -Force $stateDir | Out-Null
$env:CCNEST_WINDOW_STATE_DIR = $stateDir
$env:CCNEST_UI_PREFS = Join-Path $env:TEMP "ccnest-e2e-ui-$PID.json"
$env:CCNEST_TAB_PARENT = Join-Path $env:TEMP "ccnest-e2e-parent-$PID.json"
$holds = Join-Path $work 'tab-holds.json'
$names = Join-Path $work 'tab-names.json'
$env:CCNEST_TAB_HOLDS = $holds
$env:CCNEST_TAB_NAMES = $names
$env:CCNEST_TAB_GROUPS = Join-Path $work 'tab-groups.json'
# The window folders (the fake logs go to ~/.claude/projects/<encoded folder>).
$proj = Join-Path $work 'proj'; $other = Join-Path $work 'other'; $empty = Join-Path $work 'empty'
foreach ($d in @($proj, $other, $empty)) { New-Item -ItemType Directory -Force $d | Out-Null }
$shimLog = Join-Path $work 'shim.log'
$shim = Join-Path $work 'claude-shim.cmd'
Set-Content $shim @(
  '@echo off',
  'title claude',
  "echo %CCNEST_PID% %*>>`"$shimLog`"",
  'echo SHIM %*',
  'powershell.exe -NoProfile -Command Start-Sleep -Seconds 600'
) -Encoding ASCII
$env:CCNEST_CLAUDE_BIN = $shim
$promptFile = Join-Path $work 'prompt.txt'
[IO.File]::WriteAllText($promptFile, "go on from the restore`r`n  please`r`n", (New-Object Text.UTF8Encoding $true))
$prompt = 'go on from the restore please'
$screenFile = Join-Path $work 'screen.txt'
$utf8 = New-Object Text.UTF8Encoding $false
# Japanese strings from code points: "modoseru mado" (no window to restore) / "sude ni" (already).
$jpNothing = -join ([char]0x623B, [char]0x305B, [char]0x308B, [char]0x7A93)
$jpAlready = -join ([char]0x3059, [char]0x3067, [char]0x306B)

$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
function Wait-Until($sec, $cond) { $until = (Get-Date).AddSeconds($sec); while ((Get-Date) -lt $until) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 300 }; return $false }
function Kill-Tree($id) { Get-CimInstance Win32_Process -Filter "ParentProcessId=$id" | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
$started = New-Object System.Collections.ArrayList
# Starts ccnest.exe itself without a console window; returns its pid.
function Start-Window($argLine) {
  $si = New-Object Diagnostics.ProcessStartInfo $exe, $argLine
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
  $h = [Diagnostics.Process]::Start($si)
  [void]$started.Add([int]$h.Id)
  Write-Host "  started ccnest $($h.Id): $argLine"
  return [int]$h.Id
}
function Run($argList) {
  $o = Join-Path $work 'run.out'; $e = Join-Path $work 'run.err'
  $proc = Start-Process -FilePath $exe -ArgumentList $argList -NoNewWindow -Wait -PassThru -RedirectStandardOutput $o -RedirectStandardError $e
  $script:last = [pscustomobject]@{ Code = $proc.ExitCode; Out = (Get-Content $o -Raw -Encoding UTF8); Err = (Get-Content $e -Raw -Encoding UTF8); OutFile = $o }
  "  $ ccnest $($argList -join ' ')"
  "    exit=$($last.Code)"
  foreach ($line in (("$($last.Out)`n$($last.Err)") -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -First 14)) { "    | $line" }
}
function Screen($ccId) {
  [void](Start-NoWindow powershell.exe (@('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"", '-Inner', 'screen', '-ProcId', $ccId, '-Out', "`"$screenFile`"")))
  Get-Content $screenFile -Raw -Encoding UTF8
}
function ShimLines() { if (Test-Path $shimLog) { @(Get-Content $shimLog) } else { @() } }
function Launched($ccId, $sid) { @(ShimLines | Where-Object { $_ -match "^$ccId .*--resume $sid" }) }
function Read-State($ccId) {
  $f = Join-Path $stateDir "$ccId.json"
  if (-not (Test-Path $f)) { return $null }
  try { return (Get-Content $f -Raw -Encoding UTF8 | ConvertFrom-Json) } catch { return $null }
}
function Enc($dir) { -join ($dir.ToCharArray() | ForEach-Object { if ($_ -match '[A-Za-z0-9]') { $_ } else { '-' } }) }
$logDirs = @()
function LogDir($dir) { $d = Join-Path $env:USERPROFILE (".claude\projects\" + (Enc $dir)); New-Item -ItemType Directory -Force $d | Out-Null; $script:logDirs += $d; $d }
function Write-Log($dir, $sid, $lines) { [IO.File]::WriteAllText((Join-Path (LogDir $dir) "$sid.jsonl"), (($lines -join "`n") + "`n"), $utf8) }
function Snap($sid) { '{"type":"file-history-snapshot","sessionId":"' + $sid + '"}' }
function ContinuedIn($from, $to) { '{"type":"continued-in","timestamp":"2026-12-05T04:34:35.198Z","sessionId":"' + $from + '","continuedInSessionId":"' + $to + '"}' }
function Mode($sid, $m) { '{"type":"permission-mode","permissionMode":"' + $m + '","sessionId":"' + $sid + '"}' }
# A lineup file of a window that is not running (pid of an exited cmd).
$deadPid = (Start-NoWindow cmd.exe @('/c', 'exit'))
function Plant($name, $cwd, $agoSec, $tabs, $ended) {
  $now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
  $o = [ordered]@{ version = 1; pid = $deadPid; started_at = ($now - 86400); cwd = $cwd; saved_at = ($now - $agoSec) }
  if ($ended) { $o.ended = $ended }
  $o.tabs = @($tabs | ForEach-Object { $t = [ordered]@{ title = $_[0] }; if ($_[1]) { $t.held = $true }; $t.panes = @(@{ session_id = $_[2]; claude = $true }); $t })
  $p = Join-Path $stateDir $name
  [IO.File]::WriteAllText($p, (ConvertTo-Json -InputObject $o -Depth 6), $utf8)
  $p
}
function G { [guid]::NewGuid().ToString() }

$before = @(Get-Process ccnest -ErrorAction SilentlyContinue).Count
try {
  # A (log: stale continued-in -> X, a turn, then continued-in -> A2), A2 (acceptEdits), B, C.
  $a = G; $a2 = G; $b = G; $c = G; $x = G
  Write-Log $proj $a @((Snap $a), (ContinuedIn $a $x), '{"type":"user","message":{"role":"user","content":"x"}}', '{"type":"assistant","message":{"content":[]}}', (ContinuedIn $a $a2))
  Write-Log $proj $a2 @((Snap $a2), (Mode $a2 'acceptEdits'))
  Write-Log $proj $b @((Snap $b), (Mode $b 'bypassPermissions'))
  Write-Log $proj $c @((Snap $c))
  # Hold on B, a hand-made name on A.
  $tsNow = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
  [IO.File]::WriteAllText($holds, ('{"' + $b + '":' + $tsNow + '}'), $utf8)
  [IO.File]::WriteAllText($names, ('{"' + $a + '":{"name":"named-a","at":' + $tsNow + '}}'), $utf8)

  "1. --restore-file + --restore-prompt-file"
  $list1 = Plant 'w1.json' $proj 60 @(@('tab-a', $false, $a), @('tab-b', $true, $b), @('tab-c', $false, $c))
  $cc1 = Start-Window "`"$proj`" --restore-file `"$list1`" --restore-prompt-file `"$promptFile`" --restore-model fable"
  $ok = Wait-Until 15 { (Launched $cc1 $a2).Count -ge 1 -and (Launched $cc1 $c).Count -ge 1 }
  Check $ok "A2 and C were started with claude --resume (within 15 s)"
  Start-Sleep -Seconds 2
  "  shim log:"; ShimLines | ForEach-Object { "    $_" }
  $la2 = @(Launched $cc1 $a2)[0]; $lc = @(Launched $cc1 $c)[0]
  Check ($la2 -match "--resume $a2\s+--permission-mode\s+acceptEdits" -and $la2.Contains('"' + $prompt + '"')) "A2 (newest id along continued-in) got the prompt and its last mode (acceptEdits)"
  Check ($lc -match "--resume $c\s+--permission-mode\s+plan" -and $lc.Contains('"' + $prompt + '"')) "C got the prompt in the window default mode (no mode in its log)"
  Check ($la2 -match '--model fable' -and $lc -match '--model fable') "--restore-model fable: A2 and C were started with --model fable"
  Check (@(ShimLines | Where-Object { $_ -match "--resume $a\b" }).Count -eq 0) "the old id A was not opened"
  Check (@(ShimLines | Where-Object { $_ -match $b }).Count -eq 0) "held B did not start claude (opened asleep, no prompt)"
  $s1 = Read-State $cc1
  $ok = Wait-Until 8 { $s = Read-State $cc1; $null -ne $s -and @($s.tabs).Count -eq 3 }
  $s1 = Read-State $cc1
  $sids = @($s1.tabs | ForEach-Object { $_.panes[0].session_id })
  Check ($ok -and ($sids -join ',') -eq "$a2,$b,$c") "window 1 lists the tabs in order A2, B, C ($($sids -join ','))"
  $tb = @($s1.tabs | Where-Object { $_.panes[0].session_id -eq $b })[0]
  Check ($tb.held -eq $true -and $tb.panes[0].asleep -eq $true) "B is held and asleep in window 1"
  Check ($s1.tabs[0].title -eq 'named-a') "A's hand-made name followed to A2 (tab title $($s1.tabs[0].title))"
  Check ($s1.tabs[2].title -eq 'tab-c') "C keeps its tab name"
  $h = Get-Content $holds -Raw | ConvertFrom-Json
  Check ($h.PSObject.Properties.Name -contains $b) "B is still held in tab-holds.json"
  Check (-not (Test-Path $list1) -and (Test-Path (Join-Path $restoredDir 'w1.json'))) "the list moved to windows\restored\"

  "2. --restore picks the newest closed window of the folder"
  $e = G; $f = G
  Write-Log $proj $e @((Snap $e)); Write-Log $proj $f @((Snap $f))
  $listE = Plant 'wE.json' $proj 3000 @(, @('tab-e', $false, $e))
  $listF = Plant 'wF.json' $proj 600 @(, @('tab-f', $false, $f))
  $cc2 = Start-Window "`"$proj`" --restore"
  $ok = Wait-Until 12 { (Launched $cc2 $f).Count -ge 1 }
  Check $ok "F (newest closed list of the folder) was opened"
  Start-Sleep -Seconds 3
  Check ((Launched $cc2 $e).Count -eq 0) "E (older list) was not opened"
  Check (@(ShimLines | Where-Object { $_ -match "^$cc2 " -and $_ -match '--resume' }).Count -eq 1) "window 2 opened only F (the running window 1's own newer file was not picked)"
  Check ((Launched $cc2 $f)[0] -notmatch [regex]::Escape($prompt)) "no prompt without --restore-prompt-file"
  Check (@(Launched $cc2 $f)[0] -notmatch '--model') "no --model without --restore-model"
  Check (-not (Test-Path $listF) -and (Test-Path $listE)) "F's list moved, E's list stays"

  "3. --add --to <window 1> --restore"
  $g = G
  Write-Log $proj $g @((Snap $g))
  $listG = Plant 'wG.json' $proj 5 @(@('tab-g', $false, $g), @('tab-a2', $false, $a2))
  Run @('--add', '--to', $cc1, '--restore', '--restore-model', 'opus')
  Check ($last.Code -eq 0) "exit code 0"
  Check ($last.Out -match $jpAlready) "the reply says A2 is already open"
  $ok = Wait-Until 10 { (Launched $cc1 $g).Count -ge 1 }
  Check $ok "G was added to window 1 (CCNEST_PID $cc1)"
  Check (@(Launched $cc1 $g)[0] -match '--model opus') "--add --restore-model opus: G was started with --model opus"
  Check ((Launched $cc1 $a2).Count -eq 1) "A2 was not opened twice"
  Check (-not (Test-Path $listG) -and (Test-Path (Join-Path $restoredDir 'wG.json'))) "the list moved to restored\ after the reply"

  "4. --closed-windows"
  $hS = G; $n = G
  Write-Log $other $hS @((Snap $hS))
  $listH = Plant 'wH.json' $other 100 @(, @('tab-h', $false, $hS)) 'quit'
  $listOpen = Plant 'wOpen.json' $proj 50 @(, @('open', $false, $a2))
  $listNoLog = Plant 'wNoLog.json' $proj 40 @(, @('nolog', $false, $n))
  Run @('--closed-windows')
  $bytes = [IO.File]::ReadAllBytes($last.OutFile)
  Check ($last.Code -eq 0) "exit code 0"
  Check ($bytes.Length -gt 0 -and $bytes[0] -eq 0x5B -and @($bytes | Where-Object { $_ -gt 0x7F }).Count -eq 0) "plain ASCII JSON array, no BOM"
  # PS 5.1: ConvertFrom-Json writes the array as ONE object to the pipeline, so assign first,
  # then wrap with @() (an empty list "[]" becomes an empty array, one entry stays an array).
  $parsed = $last.Out | ConvertFrom-Json
  $list = @($parsed)
  Check ($list.Count -eq 2) "2 closed windows with something to restore (got $($list.Count))"
  Check ($list[0].file -eq $listH -and $list[0].ended -eq 'quit' -and $list[0].tabs -eq 1 -and $null -eq $list[0].live_pid -and $list[0].cwd -eq $other) "H first: ended quit, 1 tab, no live window in its folder"
  Check ($list[1].file -eq $listE -and $null -eq $list[1].ended -and $list[1].tabs -eq 1 -and @($cc1, $cc2) -contains $list[1].live_pid) "E second: ended null, 1 tab, live_pid is a running window of the folder ($($list[1].live_pid))"
  Check ((Test-Path $listOpen) -and (Test-Path $listNoLog) -and (Test-Path $listH)) "nothing was moved or rewritten"

  "5. nothing to restore"
  $cc3 = Start-Window "`"$empty`" --restore"
  $ok = Wait-Until 10 { @(ShimLines | Where-Object { $_ -match "^$cc3 .*--session-id" }).Count -ge 1 }
  Check $ok "--restore with nothing to restore starts a plain window (new session)"
  Start-Sleep -Milliseconds 1500
  $screen = Screen $cc3
  Check ($screen.Contains($jpNothing)) "the window shows the notice that there is no window to restore"
  Run @('--add', '--to', $cc3, '--restore')
  Check ($last.Code -eq 1 -and $last.Err.Contains($jpNothing)) "--add --restore without a closed window: exit 1 with the reason"
  $env:CCNEST_WINDOW_STATE = 'off'
  try { $cc4 = Start-Window "`"$proj`"" } finally { Remove-Item env:CCNEST_WINDOW_STATE -ErrorAction SilentlyContinue }
  [void](Wait-Until 10 { Test-Path (Join-Path $env:APPDATA "ccnest\requests\$cc4") })
  Run @('--add', '--to', $cc4, '--restore')
  Check ($last.Code -eq 1 -and $last.Err -match 'CCNEST_WINDOW_STATE=off') "--add --restore to a window without a lineup file: exit 1 with the reason"
  Check (Test-Path $listE) "E's list is still there"

  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  foreach ($id in $started) { Kill-Tree $id }
  Start-Sleep -Milliseconds 500
  "ccnest processes before=$before after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
  # The request folders of the disposable windows (a kill skips the Drop that removes them).
  foreach ($id in $started) {
    if ($id -gt 0) { Remove-Item (Join-Path $env:APPDATA "ccnest\requests\$id") -Recurse -Force -ErrorAction SilentlyContinue }
  }
  # Only the fake log folders made here (named after the temp folder) and the temp folder itself.
  $leaf = Enc (Split-Path $work -Leaf)
  foreach ($d in ($logDirs | Select-Object -Unique)) {
    if ($d -and (Split-Path $d -Leaf).Contains($leaf)) { Remove-Item $d -Recurse -Force -ErrorAction SilentlyContinue }
  }
  if ($work -and $work.StartsWith($env:TEMP) -and (Split-Path $work -Leaf) -like 'ccnest-e2e-restore-window-*') {
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
  }
}

# Version History
# ver0.1 - 2026-12-05 - New: v0.1.59 restore a closed window (--restore-file with a prompt /
#                       --restore / --add --restore / --closed-windows / nothing to restore).
