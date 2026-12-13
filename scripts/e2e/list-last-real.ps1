# `ccnest --list --last` (v0.1.72) with the REAL claude. A disposable ccnest with no console
# window (CREATE_NO_WINDOW) and one tab of the real claude (-Model, a light model):
#  1. --list --last while claude is ready (no reply yet): the pane is attention
#  2. --send "return these lines exactly" with a decision section -> when the reply is in the
#     conversation log and the pane is attention again, --list --last has
#     last_reply = (ends with) the log's last assistant text, waiting = the open item verbatim
#     (the "...たら、" item is out), and the item is on the screen
#  3. the same with a "・今はなし" section -> waiting = []
# WORKLOG_OFF=1: the real claude's hooks do not log this tab to the real Trello / Calendar.
# -Work must be a folder claude already trusts (the script stops at the trust dialog). The
# session logs it makes are removed. The user's ccnest is never addressed: every command has
# --to <the disposable window>. Cost: 2 short turns of -Model.
# Saved as UTF-8 with BOM (Japanese texts; PowerShell 5.1 reads a BOM-less script as ANSI).
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [string]$Work = (Join-Path $PSScriptRoot '..\..\target\e2e-list-last-real'),
  [string]$Model = 'sonnet',
  [int]$WaitSec = 120
)
$ErrorActionPreference = 'Stop'

foreach ($k in @([Environment]::GetEnvironmentVariables('Process').Keys)) {
  if (($k -like 'CLAUDE*' -or $k -like 'AI_AGENT*' -or $k -like 'CCNEST_*') -and $k -ne 'CLAUDE_CONFIG_DIR') {
    [Environment]::SetEnvironmentVariable($k, $null, 'Process')
  }
}
$exe = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $Work | Out-Null
$work = (Resolve-Path $Work).Path
$tmp = Join-Path $env:TEMP ('ccnest-e2e-list-last-real-' + (Get-Date -Format 'HHmmss'))
New-Item -ItemType Directory -Force $tmp | Out-Null
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$screenFile = Join-Path $tmp 'screen.txt'
$env:WORKLOG_OFF = '1'
$env:CCNEST_JP_TITLE = 'off'
$env:CCNEST_AUTO_GROUP = 'off'
$env:CCNEST_WINDOW_STATE = 'off'
$env:CCNEST_SIDEBAR = 'off'
$env:CCNEST_USAGE = 'off'
$env:CCNEST_UI_PREFS = Join-Path $tmp 'ui.json'
$env:CCNEST_TAB_PARENT = Join-Path $tmp 'tab-parent.json'
$env:CCNEST_TAB_NAMES = Join-Path $tmp 'tab-names.json'
$env:CCNEST_TAB_GROUPS = Join-Path $tmp 'tab-groups.json'
$env:CCNEST_TAB_HOLDS = Join-Path $tmp 'tab-holds.json'
$env:CCNEST_SENDS_LOG = Join-Path $tmp 'sends.log'
$env:ANTHROPIC_MODEL = $Model
$enc = -join ($work.ToCharArray() | ForEach-Object { if ($_ -match '[A-Za-z0-9]') { $_ } else { '-' } })
$logDir = Join-Path $env:USERPROFILE ".claude\projects\$enc"

$NROWS = 40
$ROWS = (0..($NROWS - 1)) -join ','
function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
function Keys($ccId, $ops) {
  $args2 = "-NoProfile -ExecutionPolicy Bypass -File `"$inner`" -Inner run -ProcId $ccId -Out `"$screenFile`" -Ops `"$ops`" -AlsoRows `"$ROWS`""
  $si = New-Object Diagnostics.ProcessStartInfo 'powershell.exe', $args2
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true
  $pr = [Diagnostics.Process]::Start($si)
  if (-not $pr.WaitForExit(60000)) { Kill-Tree $pr.Id; throw "inner timed out" }
  $l = @(Get-Content $screenFile -Encoding UTF8)
  , @(for ($r = 0; $r -lt $NROWS; $r++) { ($l[2 + $r] -replace "`0", '').TrimEnd() })
}
function Cc([string[]]$argList) {
  $o = Join-Path $tmp 'cc.out'; $e = Join-Path $tmp 'cc.err'
  $p = Start-Process -FilePath $exe -ArgumentList $argList -NoNewWindow -Wait -PassThru -RedirectStandardOutput $o -RedirectStandardError $e
  [pscustomobject]@{ Code = $p.ExitCode; Out = [IO.File]::ReadAllText($o, [Text.Encoding]::UTF8); Err = [IO.File]::ReadAllText($e, [Text.Encoding]::UTF8) }
}
function ListLast($ccId) {
  $r = Cc @('--list', '--last', '--to', "$ccId")
  if ($r.Code -ne 0) { throw "--list --last failed: $($r.Err)" }
  $script:lastRaw = $r.Out
  @($r.Out | ConvertFrom-Json) | ForEach-Object { $_ }
}
function Send-File($ccId, $sid, $text) {
  $f = Join-Path $tmp ('send-' + [guid]::NewGuid().ToString('N').Substring(0, 6) + '.txt')
  [IO.File]::WriteAllText($f, $text, (New-Object Text.UTF8Encoding $false))
  $r = Cc @('--send', '--to', "$ccId", '--session', $sid, '--text-file', "`"$f`"")
  "  $ ccnest --send --session $($sid.Substring(0, 8)) ($($text.Length) chars) -> exit $($r.Code)"
  $script:last = $r
}
# The turns of a conversation log in order: @{ Role; Text } (tool results and meta lines out).
function Turns($sid) {
  $path = Join-Path $logDir "$sid.jsonl"
  if (-not (Test-Path $path)) { return @() }
  $out = @()
  foreach ($line in [IO.File]::ReadAllLines($path, [Text.Encoding]::UTF8)) {
    if ($line -notmatch '"type":"(user|assistant)"') { continue }
    try { $o = $line | ConvertFrom-Json } catch { continue }
    if ($o.isMeta -or $o.isSidechain) { continue }
    $c = $o.message.content
    $text = if ($c -is [string]) { $c } else { (@($c | Where-Object { $_.type -eq 'text' } | ForEach-Object { $_.text }) -join '') }
    if ($text) { $out += [pscustomobject]@{ Role = $o.message.role; Text = $text } }
  }
  , $out
}
# Wait until the log has a user turn containing $needle and an assistant text after it; returns
# the LAST assistant text of the log.
function Wait-Reply($sid, $needle, $sec) {
  $until = (Get-Date).AddSeconds($sec)
  while ((Get-Date) -lt $until) {
    $t = Turns $sid
    for ($i = 0; $i -lt $t.Count; $i++) {
      if ($t[$i].Role -eq 'user' -and $t[$i].Text.Contains($needle)) {
        $after = @($t | Select-Object -Skip ($i + 1) | Where-Object { $_.Role -eq 'assistant' })
        if ($after.Count -gt 0) { return $after[-1].Text }
      }
    }
    Start-Sleep -Seconds 2
  }
  $null
}
# Poll --list --last until the pane is attention and has last_reply ending with $tail.
function Wait-LastReply($ccId, $sid, $tail, $sec) {
  $until = (Get-Date).AddSeconds($sec)
  while ((Get-Date) -lt $until) {
    $p = @(ListLast $ccId | ForEach-Object { $_.panes } | Where-Object { $_.session_id -eq $sid })[0]
    if ($p -and $p.status -eq 'attention' -and $p.last_reply -and $p.last_reply.EndsWith($tail)) { return $p }
    Start-Sleep -Seconds 2
  }
  $p
}

$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
$before = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$proc = $null; $cc = $null; $sids = @()
try {
  $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$exe`""
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
  $proc = [Diagnostics.Process]::Start($si)
  $deadline = (Get-Date).AddSeconds(20)
  do { Start-Sleep -Milliseconds 500; $cc = (Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $proc.Id -and $_.Name -eq 'ccnest.exe' } | Select-Object -First 1).ProcessId } while (-not $cc -and (Get-Date) -lt $deadline)
  if (-not $cc) { throw "no new ccnest.exe" }
  "disposable ccnest pid: $cc  work: $work  model: $Model"
  Start-Sleep -Seconds 10
  $s = Keys $cc 'sleep:200'
  if (($s -join "`n") -match '(?i)trust this folder|Do you trust') { $s | Where-Object { $_ }; throw "the trust dialog is shown in $work (not accepted by this script)" }

  "1. --list --last: wait until claude is ready"
  $ready = $false; $until = (Get-Date).AddSeconds(60)
  while ((Get-Date) -lt $until) {
    $tabs = @(ListLast $cc)
    if ($tabs.Count -eq 1 -and $tabs[0].panes[0].sendable) { $ready = $true; break }
    Start-Sleep -Seconds 2
  }
  Check $ready "one tab of claude, sendable"
  $pane = $tabs[0].panes[0]
  $sids = @($pane.session_id); $A = $pane.session_id
  Check ($pane.status -eq 'attention') "status attention (last_reply before any reply: $([bool]$pane.last_reply))"

  "2. a reply with a decision section"
  $body = "テストの返答です。`n`n▼ ゆうさんの判断待ち`n・色は A と B のどちらにするか`n・見本ができたら、OK をもらう"
  $ask = "次の線のあいだの 4 行を、一字一句変えずに、前後に何も足さずに、そのまま返して。ツールは使わないで。`n-----`n$body`n-----"
  Send-File $cc $A $ask
  Check ($last.Code -eq 0) "accepted"
  $logReply = Wait-Reply $A '一字一句変えずに' $WaitSec
  Check ([bool]$logReply) "the log has the reply"
  "    log's last reply: $($logReply -replace "`n", ' / ')"
  $tail = if ($logReply) { $logReply.Trim() } else { '?' }
  $p = Wait-LastReply $cc $A $tail 30
  Check ($p.last_reply -and $p.last_reply.EndsWith($tail)) "last_reply ends with the log's last assistant text"
  "    last_reply: $($p.last_reply -replace "`n", ' / ')"
  "    waiting   : $(@($p.waiting) -join ' | ')"
  Check ((@($p.waiting) -join '|') -eq '色は A と B のどちらにするか') "waiting = the open item verbatim (the later item is out)"
  $screen = (Keys $cc 'sleep:200') -join "`n"
  Check ($screen.Contains('色は A と B のどちらにするか')) "the item is on the screen too"
  Check (($lastRaw.ToCharArray() | Where-Object { [int]$_ -gt 127 }).Count -eq 0 -and -not $lastRaw.Contains('"cwd"')) "the output is ASCII and has no cwd"

  "3. a reply whose section says there is nothing"
  $body2 = "二つ目のテストです。`n`n▼ ゆうさんの判断待ち`n・今はなし"
  $ask2 = "次の線のあいだの 4 行を、一字一句変えずに、前後に何も足さずに、そのまま返して（二回目）。ツールは使わないで。`n-----`n$body2`n-----"
  Send-File $cc $A $ask2
  $logReply2 = Wait-Reply $A '（二回目）' $WaitSec
  $tail2 = if ($logReply2) { $logReply2.Trim() } else { '?' }
  $p = Wait-LastReply $cc $A $tail2 30
  "    last_reply: $($p.last_reply -replace "`n", ' / ')"
  Check ($p.last_reply -and $p.last_reply.EndsWith($tail2) -and -not $p.last_reply.Contains('テストの返答です')) "last_reply is the new reply only (not the older turn)"
  Check ($null -ne $p.waiting -and @($p.waiting).Count -eq 0) "waiting = []"
  "  sample:"; ($lastRaw -split "`r?`n" | Select-Object -First 30) | ForEach-Object { "    $_" }
  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  if ($cc) { Kill-Tree $cc }
  if ($proc) { Kill-Tree $proc.Id }
  Start-Sleep -Milliseconds 800
  if ($cc) { $dir = Join-Path $env:APPDATA "ccnest\requests\$cc"; if (Test-Path $dir) { Remove-Item $dir -Recurse -Force } }
  foreach ($sid in $sids) { Remove-Item (Join-Path $logDir "$sid.jsonl") -ErrorAction SilentlyContinue; Remove-Item (Join-Path $logDir $sid) -Recurse -Force -ErrorAction SilentlyContinue }
  if ((Test-Path $logDir) -and @(Get-ChildItem $logDir -Force).Count -eq 0) { Remove-Item $logDir -Force }
  Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$($before.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.1 - 2026-12-13 - New (v0.1.72): --list --last with the real claude in one tab of a
#                       windowless disposable ccnest (last_reply ends with the log's last reply,
#                       waiting = the open items; a "none" section gives []). WORKLOG_OFF=1.
