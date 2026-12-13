# `ccnest --send` / `--list` (v0.1.70) with the REAL claude. A disposable ccnest with no console
# window (CREATE_NO_WINDOW) and two tabs of the real claude (-Model, a light model):
#  1. --list: both panes are claude, "attention" and sendable once claude is ready
#  2. --send a short text to tab A -> A's conversation log gains it as ONE user message and an
#     assistant reply after it; tab B's log does not change
#  3. --send a three-line text (file) to tab A -> one user message with the line breaks inside
#     (not three messages), and a reply
#  3b. --send a 200-line text (about 6,000 characters) to tab A -> one user message, a reply
#  4. --send a long job to tab B, wait until --list says B is busy, --send a second text to B
#     -> the reply says "working, read after the current work"; B's log gains the second text
#     as a user message with an assistant reply after it (and the order is printed)
# -EnterMs <n>: run only steps 2 and 3b with CCNEST_SEND_ENTER_MS=n (the gap between the paste and the
#   Enter) and report whether the text was submitted (measuring the gap).
# Keys (Ctrl+T for the second tab) go in through WriteConsoleInputW (dblclick-rename-tab.ps1).
# -Work must be a folder claude already trusts (a new folder stops at the trust dialog; this
# script stops there instead of accepting it). The session logs it makes are removed.
# The user's ccnest is never addressed: every command has --to <the disposable window>.
# Cost: steps 2-4 = 5 short turns of -Model (-EnterMs: 1).
# Saved as UTF-8 with BOM (Japanese texts; PowerShell 5.1 reads a BOM-less script as ANSI).
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [string]$Work = 'C:\Users\mitam\Desktop\work\1_own\80_tools\80_ccnest\target\e2e-send-tab-real',
  [string]$Model = 'sonnet',
  [int]$EnterMs = -1,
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
$tmp = Join-Path $env:TEMP ('ccnest-e2e-send-tab-real-' + (Get-Date -Format 'HHmmss'))
New-Item -ItemType Directory -Force $tmp | Out-Null
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$screenFile = Join-Path $tmp 'screen.txt'
$env:CCNEST_JP_TITLE = 'off'
$env:CCNEST_AUTO_GROUP = 'off'
$env:CCNEST_WINDOW_STATE = 'off'
# v0.1.72: the real claude's hooks must not log this throw-away tab to the real Trello /
# Google Calendar (~/.claude/scripts/worklog-hook.cmd does nothing while WORKLOG_OFF is set).
$env:WORKLOG_OFF = '1'
$env:CCNEST_SIDEBAR = 'off'
$env:CCNEST_USAGE = 'off'
$env:CCNEST_UI_PREFS = Join-Path $tmp 'ui.json'
$env:CCNEST_TAB_PARENT = Join-Path $tmp 'tab-parent.json'
$env:CCNEST_TAB_NAMES = Join-Path $tmp 'tab-names.json'
$env:CCNEST_TAB_GROUPS = Join-Path $tmp 'tab-groups.json'
$env:CCNEST_TAB_HOLDS = Join-Path $tmp 'tab-holds.json'
$env:CCNEST_SENDS_LOG = Join-Path $tmp 'sends.log'
if ($EnterMs -ge 0) { $env:CCNEST_SEND_ENTER_MS = "$EnterMs" }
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
# Run ccnest with arguments; returns (Code, Out, Err).
function Cc([string[]]$argList) {
  $o = Join-Path $tmp 'cc.out'; $e = Join-Path $tmp 'cc.err'
  $p = Start-Process -FilePath $exe -ArgumentList $argList -NoNewWindow -Wait -PassThru -RedirectStandardOutput $o -RedirectStandardError $e
  [pscustomobject]@{ Code = $p.ExitCode; Out = [IO.File]::ReadAllText($o, [Text.Encoding]::UTF8); Err = [IO.File]::ReadAllText($e, [Text.Encoding]::UTF8) }
}
function List($ccId) { $r = Cc @('--list', '--to', "$ccId"); if ($r.Code -ne 0) { throw "--list failed: $($r.Err)" }; @($r.Out | ConvertFrom-Json) | ForEach-Object { $_ } }
function Send-File($ccId, $sid, $text) {
  $f = Join-Path $tmp ('send-' + [guid]::NewGuid().ToString('N').Substring(0, 6) + '.txt')
  [IO.File]::WriteAllText($f, $text, (New-Object Text.UTF8Encoding $false))
  $t = Get-Date
  $r = Cc @('--send', '--to', "$ccId", '--session', $sid, '--text-file', "`"$f`"")
  "  $ ccnest --send --session $($sid.Substring(0, 8)) ($($text.Length) chars) -> exit $($r.Code) in $([math]::Round(((Get-Date) - $t).TotalSeconds, 1)) s"
  foreach ($line in (("$($r.Out)`n$($r.Err)") -split "`r?`n" | Where-Object { $_.Trim() })) { "    | $line" }
  $script:last = $r
  $script:sentAt = Get-Date
}
# (Returns the array as ONE item: assign it ($t = Turns ...) before piping it.)
# The turns of a conversation log in order: @{ Role = user|assistant; Text = ... }. Tool
# results and meta lines are left out.
function Turns($sid) {
  $path = Join-Path $logDir "$sid.jsonl"
  if (-not (Test-Path $path)) { return @() }
  $out = @()
  foreach ($line in [IO.File]::ReadAllLines($path, [Text.Encoding]::UTF8)) {
    if ($line -notmatch '"type":"(user|assistant)"') { continue }
    try { $o = $line | ConvertFrom-Json } catch { continue }
    if ($o.isMeta) { continue }
    $c = $o.message.content
    $text = if ($c -is [string]) { $c } else { (@($c | Where-Object { $_.type -eq 'text' } | ForEach-Object { $_.text }) -join '') }
    if ($text) { $out += [pscustomobject]@{ Role = $o.message.role; Text = $text } }
  }
  , $out
}
function LogLen($sid) { $p = Join-Path $logDir "$sid.jsonl"; if (Test-Path $p) { (Get-Item $p).Length } else { 0 } }
# Wait until the log has a user turn containing $needle and an assistant text after it.
function Wait-Reply($sid, $needle, $sec) {
  $until = (Get-Date).AddSeconds($sec)
  while ((Get-Date) -lt $until) {
    $t = Turns $sid
    for ($i = 0; $i -lt $t.Count; $i++) {
      if ($t[$i].Role -eq 'user' -and $t[$i].Text.Contains($needle)) {
        $after = @($t | Select-Object -Skip ($i + 1) | Where-Object { $_.Role -eq 'assistant' })
        if ($after.Count -gt 0) { return @{ Index = $i; User = $t[$i].Text; Reply = $after[0].Text; Turns = $t } }
      }
    }
    Start-Sleep -Seconds 2
  }
  $null
}
function Show-Turns($sid) { $t = Turns $sid; $t | ForEach-Object { $s = ($_.Text -replace "`r?`n", ' / '); if ($s.Length -gt 90) { $s = $s.Substring(0, 90) + '...' }; "    [$($_.Role)] $s" } }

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
  "disposable ccnest pid: $cc  work: $work  model: $Model  enter: $(if ($EnterMs -ge 0) { "$EnterMs ms" } else { 'default' })"
  Start-Sleep -Seconds 10
  $s = Keys $cc 'sleep:200'
  if (($s -join "`n") -match '(?i)trust this folder|Do you trust') { $s | Where-Object { $_ }; throw "the trust dialog is shown in $work (not accepted by this script)" }
  if ($EnterMs -lt 0) { [void](Keys $cc 'ctrl:t') }

  "1. --list: wait until claude is ready in every tab"
  $want = if ($EnterMs -lt 0) { 2 } else { 1 }
  $ready = $false; $until = (Get-Date).AddSeconds(60)
  while ((Get-Date) -lt $until) {
    $tabs = @(List $cc)
    if ($tabs.Count -eq $want -and @($tabs | Where-Object { $_.panes[0].sendable }).Count -eq $want) { $ready = $true; break }
    Start-Sleep -Seconds 2
  }
  $tabs | ForEach-Object { "    $($_.number) $($_.title) active=$($_.active) " + (($_.panes | ForEach-Object { "$($_.session_id.Substring(0, 8)) $($_.status) sendable=$($_.sendable) $($_.not_sendable)" }) -join '; ') }
  if (-not $ready) { "  screen:"; Keys $cc 'sleep:200' | Where-Object { $_ } | ForEach-Object { "    $_" } }
  Check $ready "$want tab(s) of claude, all sendable"
  Check (@($tabs | Where-Object { $_.panes[0].status -eq 'attention' }).Count -eq $want) "status attention"
  $sids = @($tabs | ForEach-Object { $_.panes[0].session_id })
  $A = $sids[0]; $B = if ($want -eq 2) { $sids[1] } else { $null }

  "2. a short text to tab A"
  $lenB0 = if ($B) { LogLen $B } else { 0 }
  $short = if ($EnterMs -ge 0) { "「いちご」とだけ返して。ツールは使わないで。" } else { "「りんご」とだけ返して。ツールは使わないで。" }
  $needle = $short.Substring(0, 5)
  Send-File $cc $A $short
  Check ($last.Code -eq 0) "accepted"
  $w = Wait-Reply $A $needle $WaitSec
  if ($w) { "    reply after $([int]((Get-Date) - $sentAt).TotalSeconds) s: $($w.Reply)" }
  Check ($w -and $w.User.Trim() -eq $short) "A's log: the text is one user message, exactly as sent"
  Check ($w -and $w.Reply.Contains($needle.Substring(1, 3))) "A's log: an assistant reply after it (contains the word)"
  if (-not $w) { "  screen of A:"; Keys $cc 'sleep:200' | Where-Object { $_ } | ForEach-Object { "    $_" } }
  if ($B) { Check ((LogLen $B) -eq $lenB0) "B's log did not change ($lenB0 bytes)" }

  if ($EnterMs -lt 0) {
    "3. a three-line text to tab A"
    $t = Turns $A; $userBefore = @($t | Where-Object { $_.Role -eq 'user' }).Count
    $multi = "この 3 行（この行を含む）を受け取ったら「受信」とだけ返して（ツールは使わない）。`r`n1 行目: みかん`r`n2 行目: ぶどう"
    Send-File $cc $A $multi
    Check ($last.Code -eq 0) "accepted"
    $w = Wait-Reply $A '2 行目: ぶどう' $WaitSec
    if ($w) { "    user message: $($w.User -replace "`n", ' <LF> ')"; "    reply: $($w.Reply)" }
    Check ($w -and $w.User.Contains("「受信」とだけ返して（ツールは使わない）。`n1 行目: みかん`n2 行目: ぶどう")) "one user message with the line breaks inside"
    $t = Turns $A; $userAfter = @($t | Where-Object { $_.Role -eq 'user' }).Count
    Check ($userAfter -eq $userBefore + 1) "exactly one more user message ($userBefore -> $userAfter)"
    if ($B) { Check ((LogLen $B) -eq $lenB0) "B's log still did not change" }
  }
  if ($true) {
    "3b. a long text (200 lines, about 6,000 characters) to tab A"
    $lines = 1..200 | ForEach-Object { "行 ${_}: これは貼り付けの長さを確かめるための文です。" }
    $big = (@("次の 200 行を読んだら「長文受領」とだけ返して（ツールは使わない）。") + $lines) -join "`n"
    Send-File $cc $A $big
    Check ($last.Code -eq 0) "accepted ($($big.Length) characters)"
    $w = Wait-Reply $A '200 行を読んだら' $WaitSec
    if ($w) {
      "    reply: $($w.Reply)"
      # Claude Code keeps a large paste as <pasted_content id="x"> TEXT </pasted_content id="x">.
      $u = $w.User.Trim()
      $wrapped = $u -match '^<pasted_content id="[^"]*">\n'
      $u = ($u -replace '^<pasted_content id="[^"]*">\n', '' -replace '\n?</pasted_content[^>]*>$', '').Trim()
      $script:bigUser = $u
      "    wrapped in <pasted_content>: $wrapped"
      $at = 0; while ($at -lt [Math]::Min($u.Length, $big.Length) -and $u[$at] -eq $big[$at]) { $at++ }
      "    user message: $($u.Length) characters (sent $($big.Length)), lines $(@($u -split "`n").Count); same up to $at"
      if ($at -lt [Math]::Max($u.Length, $big.Length)) {
        $s0 = [Math]::Max(0, $at - 20)
        "    log : " + ($u.Substring($s0, [Math]::Min(60, $u.Length - $s0)) -replace "`n", '<LF>')
        "    sent: " + ($big.Substring($s0, [Math]::Min(60, $big.Length - $s0)) -replace "`n", '<LF>')
        "    log end: " + ($w.User.Substring([Math]::Max(0, $w.User.Length - 80)) -replace "`n", '<LF>')
      }
    }
    Check ($w -and $bigUser -eq $big) "one user message holding the whole text (200 lines), and a reply after it"
  }
  if ($EnterMs -lt 0) {

    "4. a long job to tab B, then a second text while it works"
    $t = Turns $A; $userA0 = @($t | Where-Object { $_.Role -eq 'user' }).Count
    $long = "1 から 250 までの数を、1 行に 1 つずつ「数字: 英語の綴り」の形で全部書いて。ツールは使わないで。"
    Send-File $cc $B $long
    Check ($last.Code -eq 0) "the long job was accepted"
    $busy = $false; $until = (Get-Date).AddSeconds(40)
    while ((Get-Date) -lt $until) { $t = @(List $cc); if ($t[1].panes[0].status -eq 'busy') { $busy = $true; break }; Start-Sleep -Milliseconds 700 }
    Check $busy "--list says tab B is busy"
    $second = "「みかん」とだけ返して。ツールは使わないで。"
    Send-File $cc $B $second
    $wasWorking = ($last.Out -match '実行中なので、今の作業のあとに読まれます')
    Check ($last.Code -eq 0 -and $wasWorking) "accepted while working; the reply says it is read after the current work"
    $w = Wait-Reply $B '「みかん」とだけ' ($WaitSec + 60)
    "  B's conversation:"; Show-Turns $B
    Check ($w -and $w.User.Trim() -eq $second) "B's log: the second text is a user message, exactly as sent"
    Check ($w -and $w.Reply.Contains('みかん')) "B's log: an assistant reply after it"
    $t = Turns $B
    $iLong = -1; for ($i = 0; $i -lt $t.Count; $i++) { if ($t[$i].Role -eq 'user' -and $t[$i].Text.Contains('250')) { $iLong = $i; break } }
    $longDone = $w -and $iLong -ge 0 -and @($t | Select-Object -Skip ($iLong + 1) -First ([Math]::Max(0, $w.Index - $iLong - 1)) | Where-Object { $_.Role -eq 'assistant' -and $_.Text -match '250' }).Count -gt 0
    "    the long answer (up to 250) came before the second text: $longDone"
    $t = Turns $A; $userA1 = @($t | Where-Object { $_.Role -eq 'user' }).Count
    Check ($userA1 -eq $userA0) "A's log got no user message during B's sends ($userA0 -> $userA1)"
  }
  $sl = @(Get-Content $env:CCNEST_SENDS_LOG -Encoding UTF8 -ErrorAction SilentlyContinue)
  "  sends.log:"; $sl | ForEach-Object { "    $_" }
  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  if ($cc) { Kill-Tree $cc }
  if ($proc) { Kill-Tree $proc.Id }
  Start-Sleep -Milliseconds 800
  if ($cc) { $dir = Join-Path $env:APPDATA "ccnest\requests\$cc"; if (Test-Path $dir) { Remove-Item $dir -Recurse -Force } }
  foreach ($sid in $sids) { Remove-Item (Join-Path $logDir "$sid.jsonl") -ErrorAction SilentlyContinue; Remove-Item (Join-Path $logDir $sid) -Recurse -Force -ErrorAction SilentlyContinue }
  Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$($before.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.1 - 2026-12-13 - New (v0.1.70): --send / --list with the real claude in two tabs of a
#                       windowless disposable ccnest (one message per send, the other log
#                       untouched, multi-line as one message, queued while working);
#                       -EnterMs to measure the paste -> Enter gap.
