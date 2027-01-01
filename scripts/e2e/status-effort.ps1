# Status bar effort (the word after the model name): starts a throw-away ccnest with no window
# (CREATE_NO_WINDOW), puts a fake transcript at its claude's session id and reads the status row
# from the console buffer. Nothing is sent to claude, and the user's ccnest is not touched.
# Several runs can go side by side (each has its own folder). Exit code 1 when a scene fails.
param([string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'))
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '_nowindow.ps1')
# Do not leak the env of a surrounding Claude session
Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$env:CCNEST_WINDOW_STATE = 'off'; $env:CCNEST_SIDEBAR = 'off'; $env:CCNEST_USAGE = 'off'
$env:CCNEST_AUTO_GROUP = 'off'; $env:CCNEST_JP_TITLE = 'off'; $env:CCNEST_AUTO_ORCHESTRATOR = 'off'
$env:WORKLOG_OFF = '1'
$cwd = Join-Path $env:TEMP "ccnest-e2e-status-effort-$PID"
New-Item -ItemType Directory -Force $cwd | Out-Null
$rowFile = Join-Path $cwd 'rows.txt'
$reader = Join-Path $PSScriptRoot 'read-console-row.ps1'
$bar = [string][char]0x2502
$utf8 = New-Object Text.UTF8Encoding $false
function Tree($id) {
  $all = @(Get-CimInstance Win32_Process); $ids = @($id); $out = @()
  while ($ids.Count) { $kids = @($all | Where-Object { $ids -contains $_.ParentProcessId -and $_.ProcessId -ne 0 }); $out += $kids; $ids = @($kids | ForEach-Object { $_.ProcessId }) }
  $out
}
$si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$exe`""
$si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $cwd
$p = [Diagnostics.Process]::Start($si)
$dir = $null; $failed = 0
try {
  $sid = $null; $until = (Get-Date).AddSeconds(30)
  while (-not $sid -and (Get-Date) -lt $until) {
    Start-Sleep -Milliseconds 700
    $tree = @(Tree $p.Id)
    foreach ($t in $tree) { if ($t.CommandLine -match '--session-id\s+([0-9a-f-]{36})') { $sid = $Matches[1]; break } }
  }
  if (-not $sid) { throw "no claude with --session-id under cmd $($p.Id)" }
  $ccnest = $tree | Where-Object { $_.ParentProcessId -eq $p.Id -and $_.Name -like 'ccnest*' } | Select-Object -First 1
  $enc = -join ($cwd.ToCharArray() | ForEach-Object { if ($_ -match '[A-Za-z0-9]') { $_ } else { '-' } })
  $dir = Join-Path $env:USERPROFILE ".claude\projects\$enc"
  New-Item -ItemType Directory -Force $dir | Out-Null
  $fake = Join-Path $dir "$sid.jsonl"
  if (Test-Path $fake) { throw "session file already exists: $fake" }
  "exe: $exe"
  # No branch (not a repo) and no usage: the model part is the end of the row.
  $scenes = @(
    @('A opus + high', '"effort":"high",', 'claude-opus-5-6', 'Opus 5.6 high'),
    @('B fable + xhigh', '"effort":"xhigh",', 'claude-fable-5-2', 'Fable 5.2 xhigh'),
    @('C haiku, no effort', '', 'claude-haiku-4-5-20251001', 'Haiku 4.5')
  )
  foreach ($s in $scenes) {
    [IO.File]::AppendAllText($fake, '{"type":"assistant",' + $s[1] + '"sessionId":"' + $sid + '","message":{"role":"assistant","model":"' + $s[2] + '","usage":{"input_tokens":10}}}' + "`n", $utf8)
    $ok = $false; $row = ''; $until = (Get-Date).AddSeconds(12)
    while (-not $ok -and (Get-Date) -lt $until) {
      Start-Sleep -Milliseconds 700
      [void](Start-NoWindow powershell.exe @('-NoProfile','-ExecutionPolicy','Bypass','-File',"`"$reader`"",'-ProcId',$ccnest.ProcessId,'-Out',"`"$rowFile`"",'-Rows',60))
      $row = [string](Get-Content $rowFile -Encoding UTF8 | Where-Object { $_ -match "$bar (Opus|Fable|Haiku|Claude|shell)" } | Select-Object -Last 1)
      # The reader can leave a stray character after the padding: the text must be followed by
      # two spaces or the end of the row (so "Haiku 4.5 xhigh" is not taken for "Haiku 4.5").
      $ok = $row -match ("$bar " + [regex]::Escape($s[3]) + '(\s{2}|$)')
    }
    if ($ok) { "PASS $($s[0]): $row" } else { $failed++; "FAIL $($s[0]): wanted '$($s[3])', got: $row" }
  }
} finally {
  $tree = @(Tree $p.Id)
  Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
  $tree | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
  Start-Sleep -Milliseconds 500
  if ($dir) { Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
  Remove-Item $cwd -Recurse -Force -ErrorAction SilentlyContinue
}
if ($failed) { exit 1 }

# Version History
# ver0.1 - 2027-01-01 - New: the effort after the model name (high, xhigh, and none).
