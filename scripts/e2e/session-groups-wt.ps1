# 左のセッション一覧のグループ (v0.1.64 P2) の見た目を Windows Terminal の実画面で撮る。
# conhost では絵文字 (🟨 / 🟢) が U+FFFD に潰れて見えないので、使い捨ての ccnest を WT の
# 新しい窓で 1 回だけ起こし、PrintWindow(PW_RENDERFULLCONTENT) で撮る (ほかの窓に隠れていても
# 撮れる・前面に出たら元の窓へ戻す)。
# 名前 (tab-names.json)・グループ (tab-groups.json)・保留 (tab-holds.json) は一時フォルダに
# 先に書いておき、10 個のセッションを --resume で開く (偽 claude: 3 本目と 6 本目が作業中 🟢)。
#   Spike 2 本 / ダンススクール 2 本 (🟢 1) / 雑務 3 本 (🟢 1・たたむ) / 未分類 2 本 / 保留 1 本
# 雑務の見出しを押してたたみ (WriteConsoleInputW・dblclick-rename-tab.ps1 の内側・窓なし)、
# 画面の行を読んで確かめてから撮る。起動フォルダはリポ配下 target\ (gitignore)。
# ゆうさんの ccnest と %APPDATA%\ccnest には触らない。
# -Family (v0.1.85): 別名の表 (-Aliases。無指定なら XToolsPro → XTP の一時の表) を渡し、
#   XTP3 → X本垢・Spike → XToolsPro6 → クーポン → 雑務 の順に開いて、見出しが
#   XTP3・XTP6・X本垢・Spike・クーポン・雑務 になることを確かめて撮る。
param(
  [switch]$Family,
  [string]$Aliases = '',
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [int]$Cols = 120, [int]$Lines = 24,
  [string]$Shot = (Join-Path $env:TEMP 'ccnest-session-groups.png')
)
$ErrorActionPreference = 'Stop'

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$tag = 'ccnest-e2e-session-groups-wt-' + (Get-Date -Format 'HHmmss')
$work = Join-Path (Resolve-Path (Join-Path $PSScriptRoot '..\..\target')).Path $tag
New-Item -ItemType Directory -Force $work | Out-Null
$counter = Join-Path $work 'n.txt'
$shim = Join-Path $work 'claude-shim.cmd'
# 偽 claude: 3 本目と 6 本目は作業中 (🟢)、ほかは入力待ち (🟨)。
Set-Content $shim @(
  '@echo off',
  'setlocal',
  'set N=0',
  "if exist `"$counter`" set /p N=<`"$counter`"",
  'set /a N=N+1',
  ">`"$counter`" echo %N%",
  'title claude',
  'if %N%==3 goto busy',
  'if %N%==6 goto busy',
  'echo SHIM %N% idle',
  'goto wait',
  ':busy',
  'echo SHIM %N% working - esc to interrupt',
  ':wait',
  'powershell.exe -NoProfile -Command Start-Sleep -Seconds 600'
) -Encoding ASCII

# 開く順 = 偽 claude の N (保留の 10 本目は眠ったまま開くので最後)。
$tabs = @(
  @{ Name = 'note記事とフォーム'; Group = 'Spike' },
  @{ Name = 'Spike記事'; Group = 'Spike' },
  @{ Name = 'テスト環境を開く'; Group = 'ダンススクール' },
  @{ Name = '入金の確認'; Group = 'ダンススクール' },
  @{ Name = '秘書室の同日ノート'; Group = '雑務' },
  @{ Name = '確定申告の経費まとめ'; Group = '雑務' },
  @{ Name = 'Trelloの並び替え'; Group = '雑務' },
  @{ Name = 'ccnestのタブを縮める'; Group = $null },
  @{ Name = 'ココナラ出品案'; Group = $null },
  @{ Name = '再出品 お試し配布'; Group = 'Spike'; Held = $true }
)
if ($Family) {
  $tabs = @(
    @{ Name = 'インスタント投稿失敗'; Group = 'XTP3' },
    @{ Name = 'X本垢の予約とSpike'; Group = 'X本垢・Spike' },
    @{ Name = 'XTP6買収告知'; Group = 'XToolsPro6' },
    @{ Name = 'クーポンの朝の確認'; Group = 'クーポン' },
    @{ Name = '公式LINEの返信案'; Group = '雑務' }
  )
}
$now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
$namesJ = [ordered]@{}; $groupsJ = [ordered]@{}; $holdsJ = [ordered]@{}; $ids = @()
foreach ($t in $tabs) {
  $id = [guid]::NewGuid().ToString()
  $ids += $id
  $namesJ[$id] = [ordered]@{ name = $t.Name; at = $now }
  if ($t.Group) { $groupsJ[$id] = [ordered]@{ group = $t.Group; by = 'user'; at = $now } }
  if ($t.Held) { $holdsJ[$id] = $now }
}
$utf8 = New-Object Text.UTF8Encoding $false
$namesFile = Join-Path $work 'tab-names.json'; $groupsFile = Join-Path $work 'tab-groups.json'; $holdsFile = Join-Path $work 'tab-holds.json'
[IO.File]::WriteAllText($namesFile, ($namesJ | ConvertTo-Json -Compress), $utf8)
[IO.File]::WriteAllText($groupsFile, ($groupsJ | ConvertTo-Json -Compress), $utf8)
[IO.File]::WriteAllText($holdsFile, ($holdsJ | ConvertTo-Json -Compress), $utf8)

$aliasFile = Join-Path $work 'group-aliases.json'   # -Family でなければ無いまま (表なし)
if ($Family) {
  if ($Aliases) { $aliasFile = (Resolve-Path $Aliases).Path }
  else { [IO.File]::WriteAllText($aliasFile, '{"XToolsPro":"XTP"}', $utf8) }
}
$run = Join-Path $work 'run.cmd'
Set-Content $run @(
  '@echo off', 'chcp 65001 >nul', 'set CCNEST_PID=', 'set CCNEST_JP_TITLE=off', 'set CCNEST_AUTO_GROUP=off', 'set CCNEST_WINDOW_STATE=off', 'set CCNEST_UI_PREFS=%TEMP%\ccnest-e2e-ui-%RANDOM%.json', 'set CCNEST_TAB_PARENT=%TEMP%\ccnest-e2e-parent-%RANDOM%.json', 'set CCNEST_USAGE=off',
  "set CCNEST_TAB_NAMES=$namesFile", "set CCNEST_TAB_HOLDS=$holdsFile", "set CCNEST_TAB_GROUPS=$groupsFile", "set CCNEST_GROUP_ALIASES=$aliasFile",
  "set CCNEST_CLAUDE_BIN=$shim",
  "`"$exe`" `"$work`" $(($ids | ForEach-Object { "--resume $_" }) -join ' ')"
) -Encoding ASCII
$screenFile = Join-Path $work 'screen.txt'
$NROWS = 16
$ROWS = (0..($NROWS - 1)) -join ','
$FOLD = [string][char]0x25B8
$MISC = -join ([char]0x96D1, [char]0x52D9)   # 雑務

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
# キーとマウスを入れて、サイドバーの内側 (桁 1..26) の行を返す。
function Send($ccId, $ops) {
  $a = "-NoProfile -ExecutionPolicy Bypass -File `"$inner`" -Inner run -ProcId $ccId -Out `"$screenFile`" -Ops `"$ops`" -AlsoRows `"$ROWS`" -RowAttrs"
  $si = New-Object Diagnostics.ProcessStartInfo 'powershell.exe', $a
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true
  $pr = [Diagnostics.Process]::Start($si)
  if (-not $pr.WaitForExit(60000)) { Kill-Tree $pr.Id; throw 'inner timed out' }
  $l = @(Get-Content $screenFile -Encoding UTF8)
  $side = @()
  for ($r = 0; $r -lt $NROWS; $r++) {
    # 行ごとに 2 行 (全角の 2 桁目が NUL の生の行・色)。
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
  # --resume の 10 本は 2 秒ごとに開く。開き切って 🟢 が下へ寄るまで待つ (4 秒 + tick)。
  Start-Sleep -Seconds $(if ($Family) { 18 } else { 30 })
  $side = Send $cc 'sleep:300'
  for ($r = 0; $r -lt $NROWS; $r++) { if ($side[$r]) { "   [$r] " + $side[$r] } }
  if ($Family) {
    $heads = @($side | Where-Object { $_ -match "^[$([char]0x25BE)$FOLD] " } | ForEach-Object { $_.Substring(2) })
    $want = @('XTP3', 'XTP6', 'X本垢・Spike', 'クーポン', '雑務')
    "headers: $($heads -join ' / ')"
    if (($heads -join '|') -cne ($want -join '|')) { throw "the headers are not $($want -join ' / ')" }
    Take-Shot $hwnd $Shot
    'PASS'
    return
  }
  $h = -1
  for ($r = 2; $r -lt $NROWS; $r++) { if ($side[$r] -match "^. $MISC( |$)") { $h = $r; break } }
  if ($h -lt 0) { throw "no '$MISC' header" }
  # v0.1.74: たたむのは見出しの印 (桁 1) だけ。名前を押しても何も起きない。
  $side = Send $cc "click:1,$h|sleep:500"
  for ($r = 0; $r -lt $NROWS; $r++) { if ($side[$r]) { "   [$r] " + $side[$r] } }
  if ($side[$h] -notmatch "^$FOLD $MISC \(3\)") { throw "the '$MISC' header did not fold: '$($side[$h])'" }
  Take-Shot $hwnd $Shot
  'PASS'
} finally {
  if ($cc) { Kill-Tree $cc }
  if ($hwnd -ne [IntPtr]::Zero) { [void][W]::PostMessage($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
  Start-Sleep -Milliseconds 800
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$($beforePids.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.1 - 2026-12-12 - New (v0.1.64 P2): a screenshot of the grouped sessions list in one
#                       Windows Terminal window: 10 sessions opened with --resume, names /
#                       groups / hold written beforehand to temp files (CCNEST_TAB_NAMES /
#                       _GROUPS / _HOLDS), 3 groups + 雑務 (folded by a header click) +
#                       未分類 + 保留, two working (green) tabs.
# ver0.2 - 2026-12-16 - v0.1.74: fold 雑務 by clicking the header's mark (col 1) instead of
#                       its name (only the mark and the space after it fold a group now).
# ver0.3 - 2027-01-01 - v0.1.85: -Family (the alias table and the order of a family of groups);
#                       -Aliases <path> uses a given table. Without -Family no table is read.
