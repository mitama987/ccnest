# 左のセッション一覧 (v0.1.63 P1) の見た目を Windows Terminal の実画面で撮る。
# conhost では絵文字 (🟨 / 🟢) が U+FFFD に潰れて見えないので、使い捨ての ccnest を WT の
# 新しい窓で 1 回だけ起こし、PrintWindow(PW_RENDERFULLCONTENT) で撮る (ほかの窓に隠れていても
# 撮れる・前面に出たら元の窓へ戻す)。偽 claude (ask / 作業中 = "esc to interrupt") の 9 タブに
# Alt+F で日本語の名前を付け、2 本を 🟢 (右へ寄せる組)、最後の 1 本を保留 (Alt+C) にする。
#   1. 一覧を出した状態 → -Shot
#   2. Ctrl+B で一覧を閉じた状態 (= CCNEST_SIDEBAR=off と同じ今までのタブバー) → -ShotOff
# キーは WriteConsoleInputW (dblclick-rename-tab.ps1 の内側・窓なし) で入れる。
# 起動フォルダはリポ配下 target\ (gitignore) に作る。ゆうさんの ccnest には触らない。
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [int]$Cols = 120, [int]$Lines = 24,
  [string]$Shot = (Join-Path $env:TEMP 'ccnest-session-sidebar.png'),
  [string]$ShotOff = (Join-Path $env:TEMP 'ccnest-session-sidebar-off.png')
)
$ErrorActionPreference = 'Stop'

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$tag = 'ccnest-e2e-session-sidebar-wt-' + (Get-Date -Format 'HHmmss')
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
$run = Join-Path $work 'run.cmd'
Set-Content $run @(
  '@echo off', 'set CCNEST_PID=', 'set CCNEST_JP_TITLE=off', 'set CCNEST_AUTO_GROUP=off', 'set CCNEST_WINDOW_STATE=off', 'set CCNEST_UI_PREFS=%TEMP%\ccnest-e2e-ui-%RANDOM%.json', 'set CCNEST_TAB_PARENT=%TEMP%\ccnest-e2e-parent-%RANDOM%.json', 'set CCNEST_USAGE=off',
  "set CCNEST_TAB_NAMES=$(Join-Path $work 'tab-names.json')", "set CCNEST_TAB_HOLDS=$(Join-Path $work 'tab-holds.json')",
  "set CCNEST_CLAUDE_BIN=$shim",
  "`"$exe`""
) -Encoding ASCII
$screenFile = Join-Path $work 'screen.txt'

$names = @(
  'note記事とフォーム', 'ココナラ出品案', 'テスト環境を開く', '再出品 お試し配布',
  'Spike記事', 'ダンススクールの入金待ち', '秘書室の同日ノート', 'ccnestのタブを縮める',
  '確定申告の経費まとめ'
)
function Hex($s) { ($s.ToCharArray() | ForEach-Object { '{0:x}' -f [int]$_ }) -join ',' }
function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
function Send($ccId, $ops) {
  $a = "-NoProfile -ExecutionPolicy Bypass -File `"$inner`" -Inner run -ProcId $ccId -Out `"$screenFile`" -Ops `"$ops`""
  $si = New-Object Diagnostics.ProcessStartInfo 'powershell.exe', $a
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true
  $pr = [Diagnostics.Process]::Start($si)
  if (-not $pr.WaitForExit(60000)) { Kill-Tree $pr.Id; throw 'inner timed out' }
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
  Start-Sleep -Seconds 4

  foreach ($k in 1..$names.Count) {
    if ($k -gt 1) { Send $cc 'ctrl:t'; Start-Sleep -Seconds 2 }
    Send $cc "alt:f|burstu:$(Hex $names[$k - 1])|enter"
  }
  # 最後のタブを保留にする (前面は隣のタブへ)。🟢 の 2 本が右の組へ寄るのを待つ (4 秒 + tick)。
  Send $cc 'alt:c'
  Start-Sleep -Seconds 7
  # 前面は保留にしたタブの隣 (8 本目) のまま撮る。
  Send $cc 'sleep:500'
  Take-Shot $hwnd $Shot
  Send $cc 'ctrl:b|sleep:500'
  Take-Shot $hwnd $ShotOff
  'PASS'
} finally {
  if ($cc) { Kill-Tree $cc }
  if ($hwnd -ne [IntPtr]::Zero) { [void][W]::PostMessage($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
  Start-Sleep -Milliseconds 800
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$($beforePids.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.1 - 2026-12-12 - New (v0.1.63 P1): screenshots of the sessions list and of the tab bar
#                       (Ctrl+B) in one Windows Terminal window, 9 tabs with Japanese names,
#                       two working (green) and one held.
