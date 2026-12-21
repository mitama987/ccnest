# The automatic Orchestrator (v0.1.80): with "auto_orchestrator" in ui.json (or the env var
# CCNEST_AUTO_ORCHESTRATOR=on, which wins), a window opens one Orchestrator tab (a new session,
# named Orchestrator, bypassPermissions, the set model, the first message from
# first-message.md) once its startup is done, and marks it as the parent. Real check with
# disposable ccnest windows started without a console window (CREATE_NO_WINDOW); the screen is
# read back with the inner mode of dblclick-rename-tab.ps1, the tabs with `--list --to <pid>`.
#
# The user's ccnest and the real %APPDATA%\ccnest files are not touched: CCNEST* env vars are
# removed, every command names the disposable window with --to, names / holds / groups / the
# parent mark / sends.log / ui.json are temp files, CCNEST_WINDOW_STATE=off, CCNEST_JP_TITLE=off,
# CCNEST_AUTO_GROUP=off, WORKLOG_OFF=1. The panes run a fake claude (CCNEST_CLAUDE_BIN) that only
# waits; its command line (the flags ccnest passed) is read from Win32_Process.
#
#  A. ui.json on, sidebar on, new window: 2 tabs; the 2nd is "Orchestrator", the only parent,
#     its session id is the only key of tab-parent.json; the first tab stays active; the first
#     sidebar header is "Orchestrator"; its claude got --model sonnet,
#     --dangerously-skip-permissions and the first message (from a temp prompt file)
#  B. `--add --to <A> --resume <x>` after that: one more tab, still one parent, no 2nd
#     Orchestrator. Then `--parent --off` on the Orchestrator and another `--add`: no new one
#  C. setting off (no key): 1 tab, no parent, no tab-parent.json after 3 ticks
#  D. ui.json on but CCNEST_AUTO_ORCHESTRATOR=off: none
#  E. env on (no ui.json key), CCNEST_ORCHESTRATOR_MODEL=opus, the prompt file missing: the tab
#     opens with --model opus and no first message
#  F. --resume of 2 sessions, the 2nd one already marked as the parent: after both opened and
#     3 more ticks, 2 tabs and that one is the only parent (no extra Orchestrator)
#  G. --resume of 2 plain sessions: the Orchestrator opens after both (3 tabs)
#  H. the tab bar (CCNEST_SIDEBAR=off): the Orchestrator becomes number 1, the first tab stays
#     active (now number 2)
#  R. (-Real) the real claude: the claude.exe of the Orchestrator runs with --model sonnet,
#     --dangerously-skip-permissions and the real first message (~/.claude/skills/ccnest-parent/
#     first-message.md), and its session log appears. The window is closed right after.
# ASCII only (no BOM needed).
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [switch]$Real
)
$ErrorActionPreference = 'Stop'

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$env:WORKLOG_OFF = '1'
$exe = (Resolve-Path $Exe).Path
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$tag = 'ccnest-e2e-auto-orch-' + (Get-Date -Format 'HHmmss')
$work = Join-Path $env:TEMP $tag
New-Item -ItemType Directory -Force $work | Out-Null
if ($work -match ' ') { throw "TEMP must not contain spaces for this script" }
$screenFile = Join-Path $work 'screen.txt'
$utf8 = New-Object Text.UTF8Encoding $false
$promptFile = Join-Path $work 'first-message.md'
[IO.File]::WriteAllText($promptFile, "hello-orchestrator-e2e`n", $utf8)

# Fake claude for the panes: just waits.
$shim = Join-Path $work 'claude-shim.cmd'
Set-Content $shim @('@echo off', 'title claude', 'echo SHIM idle', 'powershell.exe -NoProfile -Command Start-Sleep -Seconds 600') -Encoding ASCII

# Fake session logs for --resume (custom-title = the tab name is settled).
$enc = -join ($work.ToCharArray() | ForEach-Object { if ($_ -match '[A-Za-z0-9]') { $_ } else { '-' } })
$projDir = Join-Path $env:USERPROFILE ".claude\projects\$enc"
if (Test-Path $projDir) { throw "projects dir already exists: $projDir" }
New-Item -ItemType Directory -Force $projDir | Out-Null
function New-Session($name) {
  $id = [guid]::NewGuid().ToString()
  $lines = @(
    ('{"type":"user","message":{"role":"user","content":"please work on ' + $name + '"},"sessionId":"' + $id + '"}'),
    ('{"type":"custom-title","customTitle":"' + $name + '","sessionId":"' + $id + '"}')
  )
  [IO.File]::WriteAllText((Join-Path $projDir "$id.jsonl"), ($lines -join "`n") + "`n", $utf8)
  $id
}
$ids = [ordered]@{}
foreach ($n in @('alpha', 'bravo', 'cc', 'delta', 'echo', 'xray')) { $ids[$n] = New-Session $n }

# One scenario = one folder of temp files (ui.json, tab-parent.json, ...).
function New-Case($name, $uiJson) {
  $d = Join-Path $work $name
  New-Item -ItemType Directory -Force $d | Out-Null
  if ($uiJson) { [IO.File]::WriteAllText((Join-Path $d 'ui.json'), $uiJson, $utf8) }
  $d
}
function Write-Run($dir, $extraEnv, $argsLine, $useShim = $true, $cwd = $work) {
  $lines = @('@echo off', 'set CCNEST_PID=', 'set WORKLOG_OFF=1', 'set CCNEST_JP_TITLE=off', 'set CCNEST_WINDOW_STATE=off', 'set CCNEST_USAGE=off', 'set CCNEST_AUTO_GROUP=off',
    "set CCNEST_UI_PREFS=$(Join-Path $dir 'ui.json')", "set CCNEST_TAB_NAMES=$(Join-Path $dir 'tab-names.json')", "set CCNEST_TAB_HOLDS=$(Join-Path $dir 'tab-holds.json')",
    "set CCNEST_TAB_GROUPS=$(Join-Path $dir 'tab-groups.json')", "set CCNEST_TAB_PARENT=$(Join-Path $dir 'tab-parent.json')", "set CCNEST_SENDS_LOG=$(Join-Path $dir 'sends.log')")
  if ($useShim) { $lines += "set CCNEST_CLAUDE_BIN=$shim" }
  $lines += $extraEnv
  $lines += "`"$exe`" `"$cwd`" $argsLine"
  $f = Join-Path $dir 'run.cmd'
  Set-Content $f $lines -Encoding ASCII
  $f
}

$NROWS = 8
$ROWS = (0..($NROWS - 1)) -join ','
$OPEN = [string][char]0x25BE
$FOLD = [string][char]0x25B8
function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
function Screen($ccId) {
  $args2 = "-NoProfile -ExecutionPolicy Bypass -File `"$inner`" -Inner run -ProcId $ccId -Out `"$screenFile`" -Ops `"sleep:200`" -AlsoRows `"$ROWS`" -RowAttrs"
  $si = New-Object Diagnostics.ProcessStartInfo 'powershell.exe', $args2
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true
  $pr = [Diagnostics.Process]::Start($si)
  if (-not $pr.WaitForExit(60000)) { Kill-Tree $pr.Id; throw "inner timed out" }
  $l = @(Get-Content $screenFile -Encoding UTF8)
  $rows = @()
  for ($r = 0; $r -lt $NROWS; $r++) {
    $raw = if ($l.Count -gt 2 + 2 * $r) { $l[2 + 2 * $r] } else { '' }
    $rows += if ($raw.Length -ge 27) { ($raw.Substring(1, 26) -replace "`0", '').TrimEnd() } else { '' }
  }
  , $rows
}
function FirstHeader($rows) { for ($r = 0; $r -lt $rows.Count; $r++) { if ($rows[$r] -match "^[$OPEN$FOLD] (.*)$") { return $Matches[1].Trim() } }; '' }

$script:started = @()
function Start-Cc($runFile) {
  $before = @(Get-Process ccnest* -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
  $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$runFile`""
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
  $proc = [Diagnostics.Process]::Start($si)
  $deadline = (Get-Date).AddSeconds(20); $id = $null
  do {
    Start-Sleep -Milliseconds 500
    $id = (Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $proc.Id -and $before -notcontains $_.ProcessId -and $_.Name -like '*.exe' -and $_.Name -ne 'conhost.exe' } | Select-Object -First 1).ProcessId
  } while (-not $id -and (Get-Date) -lt $deadline)
  if (-not $id) { Kill-Tree $proc.Id; throw "no ccnest under $($proc.Id)" }
  $h = @{ Host = $proc; Cc = $id }
  $script:started += $h
  $h
}
function Stop-Cc($h) {
  if ($h) {
    Kill-Tree $h.Cc; Kill-Tree $h.Host.Id
    $dir = Join-Path $env:APPDATA "ccnest\requests\$($h.Cc)"
    if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
  }
}
# Run a ccnest command (no CCNEST_PID: always --to) and return (Code, Out).
function Cc([string[]]$argList) {
  $o = Join-Path $work 'cmd.out'; $e = Join-Path $work 'cmd.err'
  $p = Start-Process -FilePath $exe -ArgumentList $argList -NoNewWindow -Wait -PassThru -RedirectStandardOutput $o -RedirectStandardError $e
  [pscustomobject]@{ Code = $p.ExitCode; Out = (Get-Content $o -Raw -Encoding UTF8); Err = (Get-Content $e -Raw -Encoding UTF8) }
}
function Tabs($ccId) {
  $r = Cc @('--list', '--to', "$ccId")
  if ($r.Code -ne 0) { throw "--list failed: $($r.Err)" }
  @($r.Out | ConvertFrom-Json) | ForEach-Object { $_ }
}
function Wait-Tabs($ccId, $sec, $test) {
  $t = @(); $deadline = (Get-Date).AddSeconds($sec)
  do { $t = @(Tabs $ccId); if (& $test $t) { break }; Start-Sleep -Milliseconds 700 } while ((Get-Date) -lt $deadline)
  , $t
}
function Marks($dir) { $f = Join-Path $dir 'tab-parent.json'; if (Test-Path $f) { $o = Get-Content $f -Raw -Encoding UTF8 | ConvertFrom-Json; @($o.PSObject.Properties | ForEach-Object { $_.Name }) } else { @() } }
function Desc($t) { (@($t) | ForEach-Object { "$($_.number):$($_.title)$(if ($_.parent) { '[P]' })$(if ($_.active) { '*' })" }) -join ' ' }
# Command lines of the processes under the ccnest pid (the panes' fake claude / claude.exe).
function ChildCmds($ccId) {
  $all = @(Get-CimInstance Win32_Process)
  $out = @(); $queue = @($ccId)
  while ($queue.Count) {
    $p = $queue[0]; $queue = @($queue | Select-Object -Skip 1)
    foreach ($c in @($all | Where-Object { $_.ParentProcessId -eq $p })) { $out += $c; $queue += $c.ProcessId }
  }
  $out
}
function CmdOf($ccId, $sessionId) { (ChildCmds $ccId | Where-Object { $_.CommandLine -and $_.CommandLine.Contains($sessionId) } | Select-Object -First 1).CommandLine }

$beforePids = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
$ON = '{"auto_orchestrator": true}'
$PF = "set CCNEST_ORCHESTRATOR_PROMPT_FILE=$promptFile"
try {
  "A. ui.json on, sidebar on, new window"
  $dA = New-Case 'A' $ON
  $hA = Start-Cc (Write-Run $dA @($PF) '')
  $t = Wait-Tabs $hA.Cc 15 { param($t) @($t).Count -ge 2 }
  "   tabs: $(Desc $t)"
  Check (@($t).Count -eq 2) 'two tabs'
  $orch = @($t | Where-Object { $_.parent })
  Check ($orch.Count -eq 1 -and $orch[0].title -eq 'Orchestrator') 'one parent, named Orchestrator'
  Check (@($t | Where-Object { $_.active })[0].parent -eq $false) 'the first tab stays active'
  $m = @(Marks $dA)
  $osid = if ($orch.Count) { $orch[0].panes[0].session_id } else { '' }
  Check ($m.Count -eq 1 -and $m[0] -eq $osid) "tab-parent.json = the Orchestrator's session ($($m -join ','))"
  $rows = Screen $hA.Cc
  "   sidebar: $(($rows | Where-Object { $_ }) -join ' / ')"
  Check ((FirstHeader $rows) -eq 'Orchestrator') 'the first sidebar header is Orchestrator'
  $cmd = CmdOf $hA.Cc $osid
  "   cmd: $cmd"
  Check ($cmd -match '--session-id' -and $cmd -match '--model sonnet' -and $cmd -match '--dangerously-skip-permissions' -and $cmd -match 'hello-orchestrator-e2e') 'new session, --model sonnet, bypass, first message'

  "B. --add into window A does not open a 2nd Orchestrator"
  $r = Cc @('--add', '--to', "$($hA.Cc)", '--resume', $ids.alpha)
  Check ($r.Code -eq 0) "--add exit 0"
  $t = Wait-Tabs $hA.Cc 10 { param($t) @($t).Count -ge 3 }
  Start-Sleep -Seconds 5
  $t = @(Tabs $hA.Cc)
  "   tabs: $(Desc $t)"
  Check (@($t).Count -eq 3 -and @($t | Where-Object { $_.parent }).Count -eq 1) 'three tabs, one parent'
  $r = Cc @('--parent', '--off', '--to', "$($hA.Cc)", '--session', $osid)
  Check ($r.Code -eq 0) "--parent --off exit 0"
  $r = Cc @('--add', '--to', "$($hA.Cc)", '--resume', $ids.bravo)
  $t = Wait-Tabs $hA.Cc 10 { param($t) @($t).Count -ge 4 }
  Start-Sleep -Seconds 5
  $t = @(Tabs $hA.Cc)
  "   tabs: $(Desc $t)"
  Check (@($t).Count -eq 4 -and @($t | Where-Object { $_.parent }).Count -eq 0 -and @($t | Where-Object { $_.title -eq 'Orchestrator' }).Count -eq 1) 'after --off and --add: 4 tabs, no new Orchestrator'
  Stop-Cc $hA

  "C. setting off"
  $dC = New-Case 'C' '{"sidebar_width": 30}'
  $hC = Start-Cc (Write-Run $dC @($PF) '')
  Start-Sleep -Seconds 7
  $t = @(Tabs $hC.Cc)
  "   tabs: $(Desc $t)"
  Check (@($t).Count -eq 1 -and -not @($t | Where-Object { $_.parent }).Count -and -not (Test-Path (Join-Path $dC 'tab-parent.json'))) 'one tab, no parent, no tab-parent.json'
  Stop-Cc $hC

  "D. ui.json on, CCNEST_AUTO_ORCHESTRATOR=off"
  $dD = New-Case 'D' $ON
  $hD = Start-Cc (Write-Run $dD @($PF, 'set CCNEST_AUTO_ORCHESTRATOR=off') '')
  Start-Sleep -Seconds 7
  $t = @(Tabs $hD.Cc)
  "   tabs: $(Desc $t)"
  Check (@($t).Count -eq 1) 'the env var off wins: one tab'
  Stop-Cc $hD

  "E. env on, model opus, no prompt file"
  $dE = New-Case 'E' $null
  $hE = Start-Cc (Write-Run $dE @('set CCNEST_AUTO_ORCHESTRATOR=on', 'set CCNEST_ORCHESTRATOR_MODEL=opus', "set CCNEST_ORCHESTRATOR_PROMPT_FILE=$(Join-Path $work 'missing.md')") '')
  $t = Wait-Tabs $hE.Cc 15 { param($t) @($t).Count -ge 2 }
  "   tabs: $(Desc $t)"
  $orch = @($t | Where-Object { $_.parent })
  Check ($orch.Count -eq 1 -and $orch[0].title -eq 'Orchestrator') 'opened by the env var'
  $cmd = if ($orch.Count) { CmdOf $hE.Cc $orch[0].panes[0].session_id } else { '' }
  "   cmd: $cmd"
  Check ($cmd -match '--model opus' -and $cmd -match '--dangerously-skip-permissions' -and $cmd -match '--model opus"?\s*$') '--model opus, bypass, no first message'
  Stop-Cc $hE

  "F. --resume, the 2nd session already the parent"
  $dF = New-Case 'F' $ON
  [IO.File]::WriteAllText((Join-Path $dF 'tab-parent.json'), ('{"' + $ids.delta + '":1}'), $utf8)
  $hF = Start-Cc (Write-Run $dF @($PF) "--resume $($ids.cc) --resume $($ids.delta)")
  $t = Wait-Tabs $hF.Cc 10 { param($t) @($t).Count -ge 2 }
  Start-Sleep -Seconds 7
  $t = @(Tabs $hF.Cc)
  "   tabs: $(Desc $t)"
  Check (@($t).Count -eq 2 -and @($t | Where-Object { $_.parent }).Count -eq 1 -and @($t | Where-Object { $_.parent })[0].title -eq 'delta') 'two tabs, delta is the only parent'
  Stop-Cc $hF

  "G. --resume of 2 plain sessions"
  $dG = New-Case 'G' $ON
  $hG = Start-Cc (Write-Run $dG @($PF) "--resume $($ids.echo) --resume $($ids.xray)")
  $t = Wait-Tabs $hG.Cc 15 { param($t) @($t).Count -ge 3 }
  Start-Sleep -Seconds 4
  $t = @(Tabs $hG.Cc)
  "   tabs: $(Desc $t)"
  Check (@($t).Count -eq 3 -and $t[2].title -eq 'Orchestrator' -and $t[2].parent -and $t[0].active) 'Orchestrator opened after both, echo stays active'
  Stop-Cc $hG

  "H. tab bar"
  $dH = New-Case 'H' $ON
  $hH = Start-Cc (Write-Run $dH @($PF, 'set CCNEST_SIDEBAR=off') '')
  $t = Wait-Tabs $hH.Cc 15 { param($t) @($t).Count -ge 2 }
  "   tabs: $(Desc $t)"
  Check (@($t).Count -eq 2 -and $t[0].title -eq 'Orchestrator' -and $t[0].parent -and $t[1].active -and -not $t[0].active) 'Orchestrator is number 1, the first tab stays active'
  Stop-Cc $hH

  if ($Real) {
    "R. the real claude"
    $dR = New-Case 'R' $ON
    # A new temp folder would stop the real claude at "trust this folder?", so the window starts
    # in a folder under the (trusted) repo: target\e2e-auto-orch-<time> (git-ignored).
    $cwdR = Join-Path (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path ('target\' + ($tag -replace '^ccnest-', ''))
    New-Item -ItemType Directory -Force $cwdR | Out-Null
    $encR = -join ($cwdR.ToCharArray() | ForEach-Object { if ($_ -match "[A-Za-z0-9]") { $_ } else { "-" } })
    $script:projDirR = Join-Path $env:USERPROFILE ".claude\projects\$encR"
    if (Test-Path $projDirR) { throw "projects dir already exists: $projDirR" }
    $hR = Start-Cc (Write-Run $dR @() "" $false $cwdR)
    $t = Wait-Tabs $hR.Cc 20 { param($t) @($t).Count -ge 2 }
    "   tabs: $(Desc $t)"
    $orch = @($t | Where-Object { $_.parent })
    Check ($orch.Count -eq 1 -and $orch[0].title -eq 'Orchestrator') 'Orchestrator tab'
    $sid = if ($orch.Count) { $orch[0].panes[0].session_id } else { 'none' }
    Check (@(Marks $dR) -contains $sid) 'tab-parent.json has its session'
    $cmd = $null; $deadline = (Get-Date).AddSeconds(15)
    do { Start-Sleep -Milliseconds 700; $cmd = (ChildCmds $hR.Cc | Where-Object { $_.Name -eq 'claude.exe' -and $_.CommandLine.Contains($sid) } | Select-Object -First 1).CommandLine } while (-not $cmd -and (Get-Date) -lt $deadline)
    $first = [IO.File]::ReadAllText((Join-Path $env:USERPROFILE '.claude\skills\ccnest-parent\first-message.md'), $utf8).Trim()
    "   claude.exe: $(if ($cmd) { $cmd.Substring(0, [Math]::Min(160, $cmd.Length)) })"
    Check ($cmd -and $cmd -match '--model sonnet' -and $cmd -match '--dangerously-skip-permissions' -and $cmd.Contains($first.Substring(0, 20))) 'claude.exe: --model sonnet, bypass, the real first message'
    $log = $null; $deadline = (Get-Date).AddSeconds(40)
    do { Start-Sleep -Seconds 1; $log = Get-ChildItem (Join-Path $projDirR "$sid.jsonl") -ErrorAction SilentlyContinue } while (-not $log -and (Get-Date) -lt $deadline)
    Check ([bool]$log) "the session log appeared ($sid.jsonl)"
    Stop-Cc $hR
  }
} finally {
  foreach ($h in $script:started) { Stop-Cc $h }
  Start-Sleep -Milliseconds 800
  Remove-Item $projDir -Recurse -Force -ErrorAction SilentlyContinue
  if ($script:projDirR) { Remove-Item "${script:projDirR}" -Recurse -Force -ErrorAction SilentlyContinue }
  if ($cwdR) { Remove-Item $cwdR -Recurse -Force -ErrorAction SilentlyContinue }
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$($beforePids.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}
if ($fails) { "FAIL ($fails)"; exit 1 }
"PASS"
exit 0

# Version History
# ver0.1 - 2026-12-21 - New (v0.1.80): the automatic Orchestrator (ui.json auto_orchestrator /
#                       CCNEST_AUTO_ORCHESTRATOR): opens once after the startup, never with
#                       --add, not when a restored tab is already the parent, off by default,
#                       the env var wins, the model / missing first message, the tab bar keeps
#                       the active tab. -Real checks the real claude.exe flags and session log.
