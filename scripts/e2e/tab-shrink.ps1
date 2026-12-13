# タブが多くて 1 行に入らないときは名前を縮めて全部見せる (v0.1.61) の実機確認。
# 使い捨ての ccnest を窓なし (CREATE_NO_WINDOW) の conhost で起こし (偽 claude = 待つだけの cmd)、
# キーとマウスは WriteConsoleInputW で入れる (dblclick-rename-tab.ps1 の内側を借りる。
# SendInput は使わない = ゆうさんのキーボード・マウスとぶつからない)。ゆうさんの ccnest には触らない。
# タブ名は Alt+F で日本語の長い名前を付ける (CCNEST_TAB_NAMES は使い捨てのファイル)。
#
#  A. 3 タブ → 名前は今の長さ (上限 16 桁) のまま
#  B. 8 タブ (幅 120 では直す前ははみ出す) → 全部の番号が行 0 にあり、名前は … で縮む。
#     タブ 1 を押して前面が替わっても、どのタブの位置も動かない。タブ 5 をダブルクリック
#     → 名前の入力がタブ 5 で開く (隣に当たらない)
#  C. 12 タブ (上限 6 でも入らない) → 前面以外は「マーカー + 番号」で、全部の番号が行 0 にある。
#     タブ 1 を押してから右端のタブ (12) を押す → 前面が 12 に替わり、12 は名前つき
# -Wt: Windows Terminal の新しい窓 (幅 -Width 桁) に -Tabs 本を起こし、最後のタブを保留 (Alt+C)
#      にして、タブの行を PrintWindow で撮る (-Shot に保存)。直す前の exe との見比べ用。
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [switch]$Wt, [int]$Tabs = 14, [int]$Width = 200,
  [string]$Shot = (Join-Path $env:TEMP 'ccnest-e2e-tab-shrink.png')
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '_nowindow.ps1')

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$tag = 'ccnest-e2e-tab-shrink-' + (Get-Date -Format 'HHmmss')
$work = Join-Path $env:TEMP $tag
New-Item -ItemType Directory -Force $work | Out-Null
$shim = Join-Path $work 'claude-shim.cmd'
# 偽 claude: `title claude` (本物の起動直後と同じ汎用タイトル = タスク名にならない) で待つだけ。
Set-Content $shim @(
  '@echo off',
  'title claude',
  'echo SHIM',
  'powershell.exe -NoProfile -Command Start-Sleep -Seconds 600'
) -Encoding ASCII
$run = Join-Path $work 'run.cmd'
Set-Content $run @(
  '@echo off', 'set CCNEST_PID=', 'set CCNEST_JP_TITLE=off', 'set CCNEST_AUTO_GROUP=off', 'set CCNEST_WINDOW_STATE=off', 'set CCNEST_UI_PREFS=%TEMP%\ccnest-e2e-ui-%RANDOM%.json', 'set CCNEST_TAB_PARENT=%TEMP%\ccnest-e2e-parent-%RANDOM%.json', 'set CCNEST_SIDEBAR=off', 'set CCNEST_USAGE=off', 'set CCNEST_INPUT_TRACE=1',
  "set CCNEST_TAB_NAMES=$(Join-Path $work 'tab-names.json')", "set CCNEST_CLAUDE_BIN=$shim",
  "`"$exe`""
) -Encoding ASCII
$screenFile = Join-Path $work 'screen.txt'
$trace = Join-Path $env:APPDATA 'ccnest\input-trace.log'

# 日本語まじりの長い名前 (2026-12-05 のスクショに近いもの)。
$names = @(
  'ホワイトニング相談の準備', '決済GMO移行の確認', 'ネームギアDNSの設定', 'タブが多いと右が見切れる',
  'ダンススクールの入金待ち', 'XTP6へ送る動画のサムネ', 'PC移行の本番で分かったこと', 'pooh さん Instagram',
  '秘書室の同日ノート', 'ccnestのタブを縮める', 'ココナラの返信下書き', '毎朝のTrello整理',
  'ブログ記事の挿絵づくり', '確定申告の経費まとめ'
)
function Hex($s) { ($s.ToCharArray() | ForEach-Object { '{0:x}' -f [int]$_ }) -join ',' }
function Wide($c) { [int]$c -ge 0x2E80 }
# 画面の行での見え方 (全角の 2 桁目は NUL)。
function OnRow($s) { -join ($s.ToCharArray() | ForEach-Object { if (Wide $_) { "$_`0" } else { "$_" } }) }
# 上限 $max 桁に縮めた名前 (ellipsize_right と同じ: 入らなければ $max-1 桁まで + …)。
function Fit($s, $max) {
  $w = 0; foreach ($c in $s.ToCharArray()) { $w += $(if (Wide $c) { 2 } else { 1 }) }
  if ($w -le $max) { return $s }
  $out = ''; $w = 0
  foreach ($c in $s.ToCharArray()) { $cw = $(if (Wide $c) { 2 } else { 1 }); if ($w + $cw -gt $max - 1) { break }; $w += $cw; $out += $c }
  $out + [char]0x2026
}

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
function Send($ccId, $ops) {
  if (-not $ops) { $ops = 'sleep:1' }
  [void](Start-NoWindow powershell.exe (@('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$inner`"", '-Inner', 'run', '-ProcId', $ccId, '-Out', "`"$screenFile`"", '-Ops', "`"$ops`"")))
  $l = @(Get-Content $screenFile -Encoding UTF8)
  if ($l.Count -lt 2) { throw "inner failed: $($l -join ' ')" }
  @{ Row = $l[0]; Attrs = @($l[1] -split ' '); Text = ($l[0] -replace "`0", '').TrimEnd() }
}
function Col($s, $needle) { $s.Row.IndexOf($needle) }
# 名前つきタブ N の「N:」の桁 (前はマーカーの後の空白。「1:」が「11:」に当たらない)。
function NamedCol($s, $n) { $c = $s.Row.IndexOf(" ${n}:"); if ($c -ge 0) { $c + 1 } else { -1 } }
# 小さいタブ = マーカー (絵文字 2 桁: 字 + NUL) の直後に番号。@{ '3' = 番号の桁; ... }
function Small($s) {
  $cols = @{}
  foreach ($x in [regex]::Matches($s.Row, "\x00(\d+) ")) { $cols[$x.Groups[1].Value] = $x.Groups[1].Index }
  $cols
}
function TraceLen { if (Test-Path $trace) { @(Get-Content $trace -Encoding UTF8).Count } else { 0 } }
function TraceSince($from, $pattern) { @(Get-Content $trace -Encoding UTF8 | Select-Object -Skip $from | Where-Object { $_ -match $pattern }) }
# タブを 1 本足して (Ctrl+T)、Alt+F で名前を付ける。
function Add-NamedTab($ccId, $k) {
  if ($k -gt 1) { [void](Send $ccId 'ctrl:t'); Start-Sleep -Seconds 2 }
  [void](Send $ccId "alt:f|burstu:$(Hex $names[$k - 1])")
  Send $ccId 'enter'
}

$hwnd = [IntPtr]::Zero
if ($Wt) {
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
}
# PrintWindow(PW_RENDERFULLCONTENT): ほかの窓に隠れていても撮れる。上の 150 px (タブの行)。
function Take-Shot($path) {
  if ([W]::IsIconic($hwnd)) { [void][W]::ShowWindow($hwnd, 4); Start-Sleep -Milliseconds 500 }
  $r = New-Object W+RECT
  [void][W]::GetWindowRect($hwnd, [ref]$r)
  $full = New-Object Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
  $g = [Drawing.Graphics]::FromImage($full)
  $hdc = $g.GetHdc()
  [void][W]::PrintWindow($hwnd, $hdc, 2)
  $g.ReleaseHdc($hdc); $g.Dispose()
  $ch = [Math]::Min(150, $full.Height)
  $crop = $full.Clone((New-Object Drawing.Rectangle 0, 0, $full.Width, $ch), $full.PixelFormat)
  New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null
  $crop.Save($path, [Drawing.Imaging.ImageFormat]::Png)
  $crop.Dispose(); $full.Dispose()
  "   shot: $path ($((Get-Item $path).Length) bytes)"
}

$beforePids = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$p = $null; $cc = $null
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
$prevFg = [IntPtr]::Zero
try {
  if ($Wt) {
    $prevFg = [W]::GetForegroundWindow()
    Start-Process wt.exe -ArgumentList @('-w', 'new', '--size', "$Width,12", '-d', "`"$work`"", 'cmd.exe', '/c', "`"$run`"")
  } else {
    $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$run`""
    $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
    $p = [Diagnostics.Process]::Start($si)
  }
  $deadline = (Get-Date).AddSeconds(20)
  do {
    Start-Sleep -Milliseconds 500
    $cc = (Get-Process ccnest -ErrorAction SilentlyContinue | Where-Object { $beforePids -notcontains $_.Id } | Select-Object -First 1).Id
  } while (-not $cc -and (Get-Date) -lt $deadline)
  if (-not $cc) { throw "no new ccnest.exe" }
  "disposable ccnest pid: $cc"
  if ($Wt) {
    $deadline = (Get-Date).AddSeconds(15)
    do { Start-Sleep -Milliseconds 500; $hwnd = [W]::Find($tag) } while ($hwnd -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline)
    if ($hwnd -eq [IntPtr]::Zero) { throw "window '$tag' not found" }
    if ($prevFg -ne [IntPtr]::Zero) { [void][W]::SetForegroundWindow($prevFg) }
  }
  Start-Sleep -Seconds 4

  if ($Wt) {
    foreach ($k in 1..$Tabs) { $s = @(Add-NamedTab $cc $k)[-1] }
    # 最後のタブを保留にする (右端の ● の組。前面は隣のタブへ移る)。
    $s = Send $cc 'alt:c|sleep:600'
    "tab row ($($s.Row.Length) cols): " + $s.Text
    Take-Shot $Shot
    "PASS"
    return
  }

  "A. 3 tabs: the names keep today's length (16 cells)"
  foreach ($k in 1..3) { $s = @(Add-NamedTab $cc $k)[-1] }
  "   tab row ($($s.Row.Length) cols): " + $s.Text
  foreach ($k in 1..3) {
    $want = OnRow (Fit "${k}:$($names[$k - 1])" 16)
    Check ((Col $s $want) -ge 0) "tab $k reads '$(Fit "${k}:$($names[$k - 1])" 16)'"
  }

  "B. 8 tabs: names shrink, every number is on row 0, nothing moves when the front tab changes"
  foreach ($k in 4..8) { $s = @(Add-NamedTab $cc $k)[-1] }
  "   tab row: " + $s.Text
  $cols = @(1..8 | ForEach-Object { NamedCol $s $_ })
  Check (@($cols | Where-Object { $_ -lt 0 }).Count -eq 0) "all 8 tabs show 'N:' (cols $($cols -join ','))"
  Check ((($cols | Sort-Object) -join ',') -eq ($cols -join ',')) "in tab order"
  $ell = ([regex]::Matches($s.Text, [string][char]0x2026)).Count
  Check ($ell -eq 8) "every name is cut with an ellipsis ($ell of 8)"
  Check ((Col $s (OnRow (Fit "1:$($names[0])" 16))) -lt 0) "tab 1 is shorter than today's 16 cells"
  $attrActive = $s.Attrs[$cols[7] + 1]   # tab 8 is the front tab (the last one added)
  $s = Send $cc "click:$($cols[0] + 1),0"
  "   tab row: " + $s.Text
  $cols2 = @(1..8 | ForEach-Object { NamedCol $s $_ })
  Check ($s.Attrs[$cols2[0] + 1] -eq $attrActive) "tab 1 is the front tab now"
  Check (($cols2 -join ',') -eq ($cols -join ',')) "no tab moved (cols $($cols2 -join ','))"
  $n0 = TraceLen
  $s = Send $cc "dbl:$($cols[4] + 1),0"
  "   tab row: " + $s.Text
  Check (@(TraceSince $n0 'begin_rename_tab idx=4').Count -eq 1) "double-click on tab 5 opens its name input (begin_rename_tab idx=4)"
  [void](Send $cc 'esc')

  "C. 12 tabs: even 6 cells do not fit -> marker + number except the front tab"
  foreach ($k in 9..12) { $s = @(Add-NamedTab $cc $k)[-1] }
  "   tab row: " + $s.Text
  $sm = Small $s
  $smallNums = @($sm.Keys | ForEach-Object { [int]$_ } | Sort-Object) -join ','
  Check ($smallNums -eq '1,2,3,4,5,6,7,8,9,10,11') "small tabs 1..11 (got '$smallNums')"
  $c12 = NamedCol $s 12
  Check ($c12 -gt $sm['11']) "the front tab 12 is named, at the right end (col $c12)"
  $s = Send $cc "click:$($sm['1']),0"
  "   tab row: " + $s.Text
  Check ((NamedCol $s 1) -ge 0 -and (Small $s).Keys -contains '12') "tab 1 is the front tab (named), 12 is small"
  $c = (Small $s)['12']
  $s = Send $cc "click:$c,0"
  "   tab row: " + $s.Text
  $c12 = NamedCol $s 12
  Check ($c12 -ge 0 -and $s.Attrs[$c12 + 1] -eq $attrActive) "click on the rightmost tab: 12 is the front tab, named"
  $nums = @((Small $s).Keys | ForEach-Object { [int]$_ } | Sort-Object) -join ','
  Check ($nums -eq '1,2,3,4,5,6,7,8,9,10,11') "every number is still on row 0 (small: '$nums' + 12)"

  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  if ($cc) { Kill-Tree $cc }
  if ($p) { Kill-Tree $p.Id }
  if ($hwnd -ne [IntPtr]::Zero) { [void][W]::PostMessage($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
  Start-Sleep -Milliseconds 800
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$($beforePids.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}
