# Orchestrator (親タブ・v0.1.71 P2。画面の呼び名は v0.1.72 で Orchestrator) の見た目を
# Windows Terminal の実画面で撮る (前と後の 2 枚)。
# session-groups-wt.ps1 と同じ作り: 使い捨ての ccnest を WT の新しい窓で 1 回だけ起こし、
# PrintWindow(PW_RENDERFULLCONTENT) で撮る (ほかの窓に隠れていても撮れる・前面に出たら元の窓へ戻す)。
# 名前・グループは一時フォルダに先に書いておき、7 個のセッションを --resume で開く (偽 claude)。
#   Spike 2 本 / Orchestrator (ccnest) / ダンススクール 2 本 / ccnest 1 本 / 未分類 1 本
# 1 枚目 (前): Orchestrator なし。2 枚目 (後): `ccnest --parent --to <この窓> --session <Orchestrator>`
# のあと、見出し「▾ Orchestrator」の下にそのタブが一番上に出る。画面の行を読んで確かめてから撮る。
# ゆうさんの ccnest と %APPDATA%\ccnest には触らない (宛先は必ず --to <使い捨ての pid>)。
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [int]$Cols = 120, [int]$Lines = 24,
  [string]$Before = (Join-Path $env:TEMP 'ccnest-parent-tab-before.png'),
  [string]$After = (Join-Path $env:TEMP 'ccnest-parent-tab-after.png')
)
$ErrorActionPreference = 'Stop'

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$tag = 'ccnest-e2e-parent-tab-wt-' + (Get-Date -Format 'HHmmss')
$work = Join-Path (Resolve-Path (Join-Path $PSScriptRoot '..\..\target')).Path $tag
New-Item -ItemType Directory -Force $work | Out-Null
$counter = Join-Path $work 'n.txt'
$shim = Join-Path $work 'claude-shim.cmd'
# 偽 claude: 2 本目と 4 本目は作業中 (🟢)、ほかは入力待ち (🟨)。
Set-Content $shim @(
  '@echo off',
  'setlocal',
  'set N=0',
  "if exist `"$counter`" set /p N=<`"$counter`"",
  'set /a N=N+1',
  ">`"$counter`" echo %N%",
  'title claude',
  'if %N%==2 goto busy',
  'if %N%==4 goto busy',
  'echo SHIM %N% idle',
  'goto wait',
  ':busy',
  'echo SHIM %N% working - esc to interrupt',
  ':wait',
  'powershell.exe -NoProfile -Command Start-Sleep -Seconds 600'
) -Encoding ASCII

$tabs = @(
  @{ Name = 'note記事とフォーム'; Group = 'Spike' },
  @{ Name = 'Spike記事'; Group = 'Spike' },
  @{ Name = 'Orchestrator'; Group = 'ccnest' },
  @{ Name = 'テスト環境を開く'; Group = 'ダンススクール' },
  @{ Name = '入金の確認'; Group = 'ダンススクール' },
  @{ Name = 'ccnestのタブを縮める'; Group = 'ccnest' },
  @{ Name = 'ココナラ出品案'; Group = $null }
)
$PARENT_NAME = 'Orchestrator'
$HEADER = 'Orchestrator'
$now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
$namesJ = [ordered]@{}; $groupsJ = [ordered]@{}; $ids = @(); $parentId = $null
foreach ($t in $tabs) {
  $id = [guid]::NewGuid().ToString()
  $ids += $id
  if ($t.Name -eq $PARENT_NAME) { $parentId = $id }
  $namesJ[$id] = [ordered]@{ name = $t.Name; at = $now }
  if ($t.Group) { $groupsJ[$id] = [ordered]@{ group = $t.Group; by = 'user'; at = $now } }
}
$utf8 = New-Object Text.UTF8Encoding $false
$namesFile = Join-Path $work 'tab-names.json'; $groupsFile = Join-Path $work 'tab-groups.json'
$holdsFile = Join-Path $work 'tab-holds.json'; $parentFile = Join-Path $work 'tab-parent.json'
[IO.File]::WriteAllText($namesFile, ($namesJ | ConvertTo-Json -Compress), $utf8)
[IO.File]::WriteAllText($groupsFile, ($groupsJ | ConvertTo-Json -Compress), $utf8)

$run = Join-Path $work 'run.cmd'
Set-Content $run @(
  '@echo off', 'chcp 65001 >nul', 'set CCNEST_PID=', 'set CCNEST_JP_TITLE=off', 'set CCNEST_AUTO_GROUP=off', 'set CCNEST_WINDOW_STATE=off', "set CCNEST_UI_PREFS=$(Join-Path $work 'ui.json')", 'set CCNEST_USAGE=off',
  "set CCNEST_TAB_NAMES=$namesFile", "set CCNEST_TAB_HOLDS=$holdsFile", "set CCNEST_TAB_GROUPS=$groupsFile", "set CCNEST_TAB_PARENT=$parentFile", "set CCNEST_SENDS_LOG=$(Join-Path $work 'sends.log')",
  "set CCNEST_CLAUDE_BIN=$shim",
  "`"$exe`" `"$work`" $(($ids | ForEach-Object { "--resume $_" }) -join ' ')"
) -Encoding ASCII
$screenFile = Join-Path $work 'screen.txt'
$NROWS = 20
$ROWS = (0..($NROWS - 1)) -join ','

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
# サイドバーの内側 (桁 1..26) の行を返す。
function Send($ccId, $ops) {
  $a = "-NoProfile -ExecutionPolicy Bypass -File `"$inner`" -Inner run -ProcId $ccId -Out `"$screenFile`" -Ops `"$ops`" -AlsoRows `"$ROWS`" -RowAttrs"
  $si = New-Object Diagnostics.ProcessStartInfo 'powershell.exe', $a
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true
  $pr = [Diagnostics.Process]::Start($si)
  if (-not $pr.WaitForExit(60000)) { Kill-Tree $pr.Id; throw 'inner timed out' }
  $l = @(Get-Content $screenFile -Encoding UTF8)
  $side = @()
  for ($r = 0; $r -lt $NROWS; $r++) {
    $raw = if ($l.Count -gt 2 + 2 * $r) { $l[2 + 2 * $r] } else { '' }
    $side += if ($raw.Length -ge 27) { ($raw.Substring(1, 26) -replace "`0", '').TrimEnd() } else { '' }
  }
  , $side
}

Add-Type @"
using System; using System.Text; using System.Runtime.InteropServices;
public static class W {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  public static IntPtr Find(string title) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => { if (!IsWindowVisible(h)) return true; var sb = new StringBuilder(512); GetWindowText(h, sb, 512); if (sb.ToString() == title) { found = h; return false; } return true; }, IntPtr.Zero);
    return found;
  }
}
"@
Add-Type -AssemblyName System.Drawing
[void][W]::SetProcessDPIAware()
function Take-Shot($hwnd, $path) {
  if ([W]::IsIconic($hwnd)) { [void][W]::ShowWindow($hwnd, 4); Start-Sleep -Milliseconds 500 }
  $r = New-Object W+RECT
  [void][W]::GetWindowRect($hwnd, [ref]$r)
  $bmp = New-Object Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
  $g = [Drawing.Graphics]::FromImage($bmp)
  $hdc = $g.GetHdc()
  [void][W]::PrintWindow($hwnd, $hdc, 2)
  $g.ReleaseHdc($hdc); $g.Dispose()
  New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null
  $bmp.Save($path, [Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
  "shot: $path ($((Get-Item $path).Length) bytes)"
}
function Show-Side($side) { for ($r = 0; $r -lt $NROWS; $r++) { if ($side[$r]) { "   [$r] " + $side[$r] } } }

$beforePids = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$cc = $null; $hwnd = [IntPtr]::Zero
try {
  $prevFg = [W]::GetForegroundWindow()
  Start-Process wt.exe -ArgumentList @('-w', 'new', '--size', "$Cols,$Lines", '-d', "`"$work`"", 'cmd.exe', '/c', "`"$run`"")
  $deadline = (Get-Date).AddSeconds(20)
  do {
    Start-Sleep -Milliseconds 500
    $cc = (Get-Process ccnest -ErrorAction SilentlyContinue | Where-Object { $beforePids -notcontains $_.Id } | Select-Object -First 1).Id
  } while (-not $cc -and (Get-Date) -lt $deadline)
  if (-not $cc) { throw 'no new ccnest.exe' }
  "disposable ccnest pid: $cc"
  $deadline = (Get-Date).AddSeconds(15)
  do { Start-Sleep -Milliseconds 500; $hwnd = [W]::Find($tag) } while ($hwnd -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline)
  if ($hwnd -eq [IntPtr]::Zero) { throw "window '$tag' not found" }
  if ($prevFg -ne [IntPtr]::Zero) { [void][W]::SetForegroundWindow($prevFg) }
  # --resume の 7 本は 2 秒ごとに開く。開き切って 🟢 が下へ寄るまで待つ。
  Start-Sleep -Seconds 24
  $side = Send $cc 'sleep:300'
  '-- before'
  Show-Side $side
  if (@($side | Where-Object { $_ -cmatch "^. $HEADER( |$)" -or $_ -match '^. 親( |$)' }).Count -ne 0) { throw 'a parent header before --parent' }
  Take-Shot $hwnd $Before

  $out = & $exe --parent --to $cc --session $parentId 2>&1
  "  $ ccnest --parent --to $cc --session $parentId  -> exit=$LASTEXITCODE | $out"
  if ($LASTEXITCODE -ne 0) { throw '--parent failed' }
  Start-Sleep -Seconds 3
  $side = Send $cc 'sleep:300'
  '-- after'
  Show-Side $side
  if ($side[2] -cne "$([char]0x25BE) $HEADER" -or $side[3] -notmatch "\d+ $PARENT_NAME$") { throw "the parent is not on top: '$($side[2])' / '$($side[3])'" }
  if (@($side | Where-Object { $_.Contains('親') }).Count -ne 0) { throw 'the old word 親 is still in the list' }
  # 返事の日本語はコンソールの文字コードで化けることがあるので、英字の部分だけ見る。
  if ("$out" -notmatch "Orchestrator") { throw "the --parent reply does not say Orchestrator: $out" }
  Take-Shot $hwnd $After
  'PASS'
} finally {
  if ($cc) { Kill-Tree $cc }
  if ($hwnd -ne [IntPtr]::Zero) { [void][W]::PostMessage($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
  if ($cc) { $dir = Join-Path $env:APPDATA "ccnest\requests\$cc"; if (Test-Path $dir) { Remove-Item $dir -Recurse -Force } }
  Start-Sleep -Milliseconds 800
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$($beforePids.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.1 - 2026-12-13 - New (v0.1.71 P2): before / after screenshots of the parent tab in one
#                       Windows Terminal window: 7 sessions opened with --resume (Spike /
#                       ccnest / ダンススクール / 未分類), then `--parent --to <pid> --session`
#                       puts 司令塔 under the 親 header on top.
# ver0.2 - 2026-12-13 - v0.1.72: the header is 「▾ Orchestrator」 (checked in full, no 親 left),
#                       the sample tab is named Orchestrator, the reply says "Orchestrator".
