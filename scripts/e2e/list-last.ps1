# `ccnest --list --last` (v0.1.72): the panes waiting for the user (attention, awake) get the
# body of the last reply (`last_reply`, the last 4,000 characters) and the open items of its
# "判断待ち" section (`waiting`), read from the session log by the command (not by the
# window). Real check with a disposable ccnest started without a console window and a fake
# claude per tab (send-tab-shim.ps1). Fake session logs (made-up short texts) go to
# ~/.claude/projects/<the temp folder encoded> and are removed at the end.
# The window starts with six tabs (--resume, one per 2 s tick):
#   tab-wait (W, idle, a log whose last reply has a decision section)
#   tab-cont (C, idle, a log that continued in C2; C2's last reply has no section)
#   tab-long (L, idle, a 5,000-character last reply with a section at the end)
#   tab-busy (B, busy, a log with a section)    tab-sleep (S, on hold, a log)
#   tab-nolog (N, idle, no log)
#  1. --list (no --last): ASCII, six tabs, no pane has cwd / last_reply / waiting
#  2. --list --last: ASCII, exit 0, answers within a few seconds
#     W: last_reply = the texts after the last prompt (no thinking / tool_use / sidechain /
#        older turn), joined; waiting = the two open items verbatim (the "...たら、" item is out)
#     C: the reply of C2 (continued-in followed); waiting = []
#     L: 4,001 characters starting with "…", ends with the section; waiting from the whole body
#     B (busy) / S (asleep) / N (no log): no last_reply and no waiting; no cwd anywhere
#  3. --last without --list: exit 1 at once
#  4. (only with -OldExe <v0.1.70 or v0.1.71 exe>) a window of the old version that does not
#     know `last`: the command finds the log under ~/.claude/projects/*/<id>.jsonl itself
# Every ccnest command gets --to <the disposable window>; CCNEST_PID is removed so nothing can
# reach the user's window. UTF-8 with BOM (Japanese in the fake logs).
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [string]$OldExe
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '_nowindow.ps1')

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$work = Join-Path $env:TEMP ('ccnest-e2e-list-last-' + (Get-Date -Format 'HHmmss'))
New-Item -ItemType Directory -Force $work | Out-Null
$utf8 = New-Object Text.UTF8Encoding $false
$env:WORKLOG_OFF = '1'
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
$env:CCNEST_SENDS_LOG = Join-Path $work 'sends.log'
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
function New-Id { [guid]::NewGuid().ToString() }
$W = New-Id; $C = New-Id; $C2 = New-Id; $L = New-Id; $B = New-Id; $S = New-Id; $N = New-Id; $O = New-Id
Set-Content $kinds @("$B=busy") -Encoding ASCII
[IO.File]::WriteAllText($env:CCNEST_TAB_HOLDS, ('{"' + $S + '":1765584000}'), $utf8)

# ---- fake session logs (the shapes of a real log, made-up texts) ----
$enc = -join ($work.ToCharArray() | ForEach-Object { if ($_ -match '[A-Za-z0-9]') { $_ } else { '-' } })
$projDir = Join-Path $env:USERPROFILE ".claude\projects\$enc"
if (Test-Path $projDir) { throw "projects dir already exists: $projDir" }
New-Item -ItemType Directory -Force $projDir | Out-Null
function J($o) { $o | ConvertTo-Json -Compress -Depth 8 }
function UserL($text) { J ([ordered]@{ type = 'user'; isSidechain = $false; message = [ordered]@{ role = 'user'; content = $text } }) }
function MetaL($text) { J ([ordered]@{ type = 'user'; isMeta = $true; isSidechain = $false; message = [ordered]@{ role = 'user'; content = $text } }) }
function ToolResultL { J ([ordered]@{ type = 'user'; isSidechain = $false; message = [ordered]@{ role = 'user'; content = @([ordered]@{ type = 'tool_result'; tool_use_id = 't1'; content = 'ok' }) } }) }
function TextL($text, $side = $false) { J ([ordered]@{ type = 'assistant'; isSidechain = $side; message = [ordered]@{ model = 'claude-opus-5-5'; content = @([ordered]@{ type = 'text'; text = $text }) } }) }
function BlockL($kind) { J ([ordered]@{ type = 'assistant'; isSidechain = $false; message = [ordered]@{ model = 'claude-opus-5-5'; content = @([ordered]@{ type = $kind; thinking = 'hmm'; name = 'Bash'; input = @{} }) } }) }
function Write-Log($id, $lines) { [IO.File]::WriteAllText((Join-Path $projDir "$id.jsonl"), ($lines -join "`n") + "`n", $utf8) }

$finalW = "モックができた。`n`n▼ ゆうさんの判断待ち`n・色は A と B のどちらにするか`n・公開日は 12/20 でよいか`n・見本ができたら、OK をもらう`n`nこのセッション: まだ閉じないで（OK 待ち）"
Write-Log $W @(
  (UserL 'old ask'),
  (TextL "old reply`n`n▼ ゆうさんの判断待ち`n・old item"),
  (UserL 'make the mock'),
  (BlockL 'thinking'),
  (TextL 'Looking into it.'),
  (BlockL 'tool_use'),
  (ToolResultL),
  (TextL 'sidechain text' $true),
  (MetaL '<system-reminder>r</system-reminder>'),
  (TextL $finalW),
  '{"type":"system","subtype":"turn_duration","durationMs":5}'
)
$expectW = "Looking into it.`n`n" + $finalW
$expectWaitingW = @('色は A と B のどちらにするか', '公開日は 12/20 でよいか')

Write-Log $C @(
  (UserL 'c ask'),
  (TextL "old c reply`n`n▼ ゆうさんの判断待ち`n・should not show"),
  ('{"type":"continued-in","sessionId":"' + $C + '","continuedInSessionId":"' + $C2 + '"}')
)
$expectC = 'continued reply, nothing to decide.'
Write-Log $C2 @((UserL 'continue'), (TextL $expectC))

$finalL = ('x' * 5000) + "`n`n▼ ゆうさんの判断待ち`n・long item"
Write-Log $L @((UserL 'long'), (TextL $finalL))
Write-Log $B @((UserL 'busy ask'), (TextL "busy reply`n`n▼ ゆうさんの判断待ち`n・busy item"))
Write-Log $S @((UserL 'sleep ask'), (TextL "sleep reply`n`n▼ ゆうさんの判断待ち`n・sleep item"))

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
function Descendants($id) {
  $all = @(Get-CimInstance Win32_Process)
  $queue = New-Object System.Collections.Queue; $queue.Enqueue([uint32]$id)
  while ($queue.Count -gt 0) {
    $cur = $queue.Dequeue()
    foreach ($q in $all) { if ($q.ParentProcessId -eq $cur -and $q.ProcessId -ne $cur) { $q; $queue.Enqueue($q.ProcessId) } }
  }
}
function Shims($rootId) {
  @(Descendants $rootId | Where-Object { $_.Name -eq 'cmd.exe' -and $_.CommandLine -match '(?:--session-id|--resume)\s+([0-9a-f-]{36})' } | ForEach-Object { [void]($_.CommandLine -match '(?:--session-id|--resume)\s+([0-9a-f-]{36})'); $Matches[1] })
}
function Wait-Until($sec, $cond) { $until = (Get-Date).AddSeconds($sec); while ((Get-Date) -lt $until) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 200 }; return $false }
# Run a ccnest command with no console window; return (Code, Out, Err, Sec).
function Run-Ccnest($exePath, $argList) {
  $si = New-Object Diagnostics.ProcessStartInfo $exePath, ($argList -join ' ')
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true
  $si.RedirectStandardOutput = $true; $si.RedirectStandardError = $true
  $si.StandardOutputEncoding = $utf8; $si.StandardErrorEncoding = $utf8
  $t = Get-Date
  $p = [Diagnostics.Process]::Start($si)
  $outTask = $p.StandardOutput.ReadToEndAsync(); $errTask = $p.StandardError.ReadToEndAsync()
  if (-not $p.WaitForExit(30000)) { Stop-Process -Id $p.Id -Force; throw "ccnest $($argList -join ' ') timed out" }
  $r = [pscustomobject]@{ Code = $p.ExitCode; Out = $outTask.Result; Err = $errTask.Result; Sec = [math]::Round(((Get-Date) - $t).TotalSeconds, 1) }
  "  $ ccnest $($argList -join ' ')"
  "    exit=$($r.Code) ($($r.Sec)s)"
  if ($r.Err) { foreach ($line in ($r.Err -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -First 3)) { "    ! $line" } }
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
function IsAscii($s) { -not ($s.ToCharArray() | Where-Object { [int]$_ -gt 127 }) }
function Panes($json) { @(@($json | ConvertFrom-Json) | ForEach-Object { $_ } | ForEach-Object { $_.panes } | ForEach-Object { $_ }) }
function PaneOf($panes, $sid) { $panes | Where-Object { $_.session_id -eq $sid } | Select-Object -First 1 }
function Has($pane, $name) { @($pane.PSObject.Properties.Name) -contains $name }

$beforeCount = @(Get-Process ccnest -ErrorAction SilentlyContinue).Count
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
$win = $null; $old = $null
try {
  $win = Start-Window $exe @("$W=tab-wait", "$C=tab-cont", "$L=tab-long", "$B=tab-busy", "$S=tab-sleep", "$N=tab-nolog")
  $cc = $win.Id
  "disposable ccnest pid: $cc  work: $work"
  $all = Wait-Until 60 { $running = @(Shims $cc); (@($W, $C, $L, $B, $N) | Where-Object { $running -notcontains $_ }).Count -eq 0 }
  Check $all "five fake claudes are running (tab-sleep has none)"
  Start-Sleep -Seconds 4

  "1. --list (no --last)"
  Run-Ccnest $exe @('--list', '--to', $cc)
  Check ($last.Code -eq 0 -and (IsAscii $last.Out)) "exit 0, ASCII only"
  $panes = Panes $last.Out
  Check ($panes.Count -eq 6) "six panes (got $($panes.Count))"
  foreach ($p in $panes) { "    $($p.session_id.Substring(0, 8)) $($p.status) asleep=$($p.asleep)" }
  $extra = @($panes | Where-Object { (Has $_ 'cwd') -or (Has $_ 'last_reply') -or (Has $_ 'waiting') })
  Check ($extra.Count -eq 0) "no pane has cwd / last_reply / waiting"
  Check (-not $last.Out.Contains('last_reply') -and -not $last.Out.Contains('waiting') -and -not $last.Out.Contains('cwd')) "the words do not appear at all"
  $listPlain = $last.Out

  "2. --list --last"
  Run-Ccnest $exe @('--list', '--last', '--to', $cc)
  Check ($last.Code -eq 0 -and (IsAscii $last.Out)) "exit 0, ASCII only"
  Check ($last.Sec -lt 6) "answered in $($last.Sec) s"
  $listLast = $last.Out
  $panes = Panes $last.Out
  $pw = PaneOf $panes $W
  Check ($pw.status -eq 'attention' -and $pw.last_reply -eq $expectW) "tab-wait: last_reply = the texts of the last turn (no thinking / tool_use / sidechain / older turn)"
  if ($pw.last_reply -ne $expectW) { "    got: $($pw.last_reply)" }
  Check ((@($pw.waiting) -join '|') -eq ($expectWaitingW -join '|')) "tab-wait: waiting = the two open items verbatim (the later item is out)"
  "    waiting: " + (@($pw.waiting) -join ' / ')
  $pc = PaneOf $panes $C
  Check ($pc.last_reply -eq $expectC -and (Has $pc 'waiting') -and @($pc.waiting).Count -eq 0) "tab-cont: the reply of the continued session, waiting = []"
  $pl = PaneOf $panes $L
  Check ($pl.last_reply.Length -eq 4001 -and $pl.last_reply.StartsWith([string][char]0x2026) -and $pl.last_reply.EndsWith('・long item')) "tab-long: 4,001 characters starting with the ellipsis, ends with the section"
  Check ((@($pl.waiting) -join '|') -eq 'long item') "tab-long: waiting = [long item]"
  foreach ($pair in @(@($B, 'tab-busy'), @($S, 'tab-sleep'), @($N, 'tab-nolog'))) {
    $p = PaneOf $panes $pair[0]
    Check (-not (Has $p 'last_reply') -and -not (Has $p 'waiting')) "$($pair[1]) ($($p.status) asleep=$($p.asleep)): no last_reply and no waiting"
  }
  Check (@($panes | Where-Object { Has $_ 'cwd' }).Count -eq 0) "no cwd anywhere in the output"
  # Without the two new keys, the output is the same as plain --list (same window, same moment).
  $stripped = Panes $last.Out | ForEach-Object { $_.PSObject.Properties.Remove('last_reply'); $_.PSObject.Properties.Remove('waiting'); $_ | ConvertTo-Json -Compress }
  $plain = Panes $listPlain | ForEach-Object { $_ | ConvertTo-Json -Compress }
  Check ((@($stripped) -join "`n") -eq (@($plain) -join "`n")) "the other fields are the same as --list"

  "3. --last without --list"
  Run-Ccnest $exe @('--last', '--to', $cc)
  Check ($last.Code -eq 1 -and $last.Err -match '--last' -and $last.Sec -lt 3) "exit 1 at once"
  Check (@(Get-ChildItem (Join-Path $env:APPDATA "ccnest\requests\$cc") -ErrorAction SilentlyContinue).Count -eq 0) "the request folder is empty again"

  if ($OldExe) {
    "4. a window of the old version ($OldExe)"
    Write-Log $O @((UserL 'old window ask'), (TextL "old window reply`n`n▼ ゆうさんの判断待ち`n・old window item"))
    $old = Start-Window (Resolve-Path $OldExe).Path @("$O=old-tab")
    Check (Wait-Until 20 { @(Shims $old.Id) -contains $O }) "old window $($old.Id) is running its tab"
    Start-Sleep -Seconds 4
    Run-Ccnest $exe @('--list', '--last', '--to', $old.Id)
    $po = PaneOf (Panes $last.Out) $O
    Check ($last.Code -eq 0 -and $po.last_reply -eq "old window reply`n`n▼ ゆうさんの判断待ち`n・old window item") "found the log by searching ~/.claude/projects (the old window sends no cwd)"
    Check ((@($po.waiting) -join '|') -eq 'old window item') "waiting = [old window item]"
  }

  ""
  "sample (one pane of --list --last):"
  $tabs = @($listLast | ConvertFrom-Json) | ForEach-Object { $_ }
  "    titles: " + (@($tabs | ForEach-Object { $_.title }) -join ', ')
  $tabW = $tabs | Where-Object { @($_.panes | ForEach-Object { $_.session_id }) -contains $W } | Select-Object -First 1
  $tabW | ConvertTo-Json -Depth 6 | Out-String
  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  if ($win) { Kill-Tree $win.Proc.Id }
  if ($old) { Kill-Tree $old.Proc.Id }
  Start-Sleep -Milliseconds 500
  foreach ($one in @($win, $old)) { if ($one) { $dir = Join-Path $env:APPDATA "ccnest\requests\$($one.Id)"; if (Test-Path $dir) { Remove-Item $dir -Recurse -Force } } }
  if ($projDir -and (Test-Path $projDir)) { Remove-Item $projDir -Recurse -Force }
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$beforeCount after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.1 - 2026-12-13 - New (v0.1.72): --list --last against a windowless disposable ccnest with
#                       fake claudes (send-tab-shim.ps1) and fake session logs; optional -OldExe.
