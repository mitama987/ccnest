# 左のセッション一覧 (v0.1.63 P1) の実機確認。
# 使い捨ての ccnest を窓なし (CREATE_NO_WINDOW) の conhost で起こし (偽 claude = タブごとに
# 題名を変えて待つだけの cmd)、キーとマウスは WriteConsoleInputW で入れる
# (dblclick-rename-tab.ps1 の内側 -Inner run を借りる。内側も窓なしで起こす。
# SendInput は使わない = ゆうさんのキーボード・マウスとぶつからない)。ゆうさんの ccnest には触らない。
# 窓なしの conhost は 120 桁。H だけ run.cmd で窓の幅を 80 桁に縮める。
#
#  A. 既定 (一覧あり): 5 タブを開く → 左に 5 本の行が並び順 (1..5) どおりにある /
#     上にタブバーが無い (行 0 にタブのラベル「N:名前」が無い・ペインの枠が行 0 から始まる)
#  B. タブ 2 の行を押す → 前面が 2 に替わる (行の色)。サイドバーの枠はフォーカスの色にならない
#     (キー入力はペインに残る)
#  C. タブ 1 の行を横に引く → 並べ替えは起きない (行の順は同じ)
#  D. タブ 3 の行をダブルクリック → その行が名前の入力になる (▎)。"zz" + Enter → 「3 zz」
#  E. タブ 4 の行を中クリック → タブ 4 が閉じる (行が 4 本・other4 が無い)
#  F. Ctrl+B → 一覧が閉じて上にタブバー (行 0 に「1:alpha」)。もう一度 Ctrl+B → 一覧に戻る
#  G. CCNEST_SIDEBAR=off: 起動時は今までのタブバー (行 0 に「1:alpha」・左に一覧なし)。
#     Ctrl+B → 一覧が出てタブバーが消える
#  H. 窓の幅 80 桁 (90 未満): 既定でも一覧は出さず、タブバー
# -Off: G だけ回す (今までのタブバー側の確認)。
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [switch]$Off
)
$ErrorActionPreference = 'Stop'

Get-ChildItem env: | Where-Object { ($_.Name -like 'CLAUDE*' -or $_.Name -like 'AI_AGENT*' -or $_.Name -like 'CCNEST*') -and $_.Name -ne 'CLAUDE_CONFIG_DIR' } | ForEach-Object { Remove-Item "env:$($_.Name)" }
$exe = (Resolve-Path $Exe).Path
$inner = Join-Path $PSScriptRoot 'dblclick-rename-tab.ps1'
$tag = 'ccnest-e2e-session-sidebar-' + (Get-Date -Format 'HHmmss')
$work = Join-Path $env:TEMP $tag
New-Item -ItemType Directory -Force $work | Out-Null
$counter = Join-Path $work 'n.txt'
$shim = Join-Path $work 'claude-shim.cmd'
# 偽 claude: 起動の回数を数えて、タブごとに違う題名 (= タブの自動の名前) を付けて待つ。
Set-Content $shim @(
  '@echo off',
  'setlocal',
  'set N=0',
  "if exist `"$counter`" set /p N=<`"$counter`"",
  'set /a N=N+1',
  ">`"$counter`" echo %N%",
  'set T=other%N%',
  'if %N%==1 set T=alpha',
  'if %N%==2 set T=bravo-long-tab-name',
  'if %N%==3 set T=cc',
  'title %T%',
  'echo SHIM %N%',
  'powershell.exe -NoProfile -Command Start-Sleep -Seconds 600'
) -Encoding ASCII
function Write-Run($file, $cols, $sidebarOff) {
  # 窓なしの conhost は `mode con:` では大きさを変えられない (バッファが 120 x 9001)。
  # 窓の幅だけは変えられ、ccnest (crossterm) はその幅で描く。
  $lines = @('@echo off')
  if ($cols -ne 120) { $lines += "powershell.exe -NoProfile -Command `"`$w = `$Host.UI.RawUI.WindowSize; `$w.Width = $cols; `$Host.UI.RawUI.WindowSize = `$w`"" }
  $lines += @('set CCNEST_PID=', 'set CCNEST_JP_TITLE=off', 'set CCNEST_WINDOW_STATE=off', 'set CCNEST_USAGE=off')
  if ($sidebarOff) { $lines += 'set CCNEST_SIDEBAR=off' }
  $lines += @("set CCNEST_TAB_NAMES=$(Join-Path $work 'tab-names.json')", "set CCNEST_TAB_HOLDS=$(Join-Path $work 'tab-holds.json')", "set CCNEST_CLAUDE_BIN=$shim", "`"$exe`"")
  Set-Content $file $lines -Encoding ASCII
}
$screenFile = Join-Path $work 'screen.txt'
$CUR = [string][char]0x258E   # 名前の入力のカーソル
$ROWS = '0,1,2,3,4,5,6,7,8'

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
# 内側 (キーとマウスを入れて画面を読む) を窓なしで回す。返すのは行 0..8 の
# @{ Raw = 行 (全角の 2 桁目は NUL); Text = NUL を抜いた行; Attrs = 桁ごとの色 }。
function Send($ccId, $ops) {
  if (-not $ops) { $ops = 'sleep:1' }
  $args2 = "-NoProfile -ExecutionPolicy Bypass -File `"$inner`" -Inner run -ProcId $ccId -Out `"$screenFile`" -Ops `"$ops`" -AlsoRows `"$ROWS`" -RowAttrs"
  $si = New-Object Diagnostics.ProcessStartInfo 'powershell.exe', $args2
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true
  $pr = [Diagnostics.Process]::Start($si)
  if (-not $pr.WaitForExit(60000)) { Kill-Tree $pr.Id; throw "inner timed out" }
  $l = @(Get-Content $screenFile -Encoding UTF8)
  if ($l.Count -lt 2 + 18) { throw "inner failed: $($l -join ' ')" }
  $rows = @()
  for ($r = 0; $r -lt 9; $r++) {
    $raw = $l[2 + 2 * $r]
    $rows += @{ Raw = $raw; Text = ($raw -replace "`0", '').TrimEnd(); Attrs = @($l[3 + 2 * $r] -split ' ') }
  }
  , $rows
}
# 一覧の中で「番号 名前」の行 (行番号)。無ければ -1。
function RowOf($rows, $n, $name) {
  for ($r = 1; $r -lt $rows.Count; $r++) {
    # 行は「│ 🟨 1 alpha … │」。番号は右寄せ 2 桁なので、前は空白か絵文字の 2 桁目。
    if ($rows[$r].Text -match "^\S[^\[]{0,4}\s$n $([regex]::Escape($name))") { return $r }
  }
  -1
}
# 行 $r の名前の桁の背景色 (0 = 背景なし = 前面ではない)。
function Bg($rows, $r, $name) {
  $c = $rows[$r].Raw.IndexOf($name)
  if ($c -lt 0) { return -1 }
  [Convert]::ToInt32($rows[$r].Attrs[$c], 16) -band 0xF0
}
function HasTabBar($rows) { $rows[0].Text -match '\b1:alpha' }
function Dump($rows) { for ($r = 0; $r -lt 8; $r++) { "   [$r] " + $rows[$r].Text } }

function Start-Cc($runFile) {
  if (Test-Path $counter) { Remove-Item $counter -Force }
  $before = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
  $si = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', "/c `"$runFile`""
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true; $si.WorkingDirectory = $work
  $proc = [Diagnostics.Process]::Start($si)
  $deadline = (Get-Date).AddSeconds(20); $id = $null
  do {
    Start-Sleep -Milliseconds 500
    $id = (Get-Process ccnest -ErrorAction SilentlyContinue | Where-Object { $before -notcontains $_.Id } | Select-Object -First 1).Id
  } while (-not $id -and (Get-Date) -lt $deadline)
  if (-not $id) { Kill-Tree $proc.Id; throw "no new ccnest.exe" }
  Start-Sleep -Seconds 4
  @{ Host = $proc; Cc = $id }
}
function Stop-Cc($h) { if ($h) { Kill-Tree $h.Cc; Kill-Tree $h.Host.Id } }
# タブを足して (Ctrl+T) 合計 $n 本にする。
function Add-Tabs($ccId, $n) { foreach ($k in 2..$n) { [void](Send $ccId 'ctrl:t'); Start-Sleep -Seconds 2 } }

$beforePids = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$h = $null
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
$names = @('alpha', 'bravo-long-tab-name', 'cc', 'other4', 'other5')
try {
  if (-not $Off) {
    "A. default: the sessions list on the left, no tab bar on top"
    $run = Join-Path $work 'run.cmd'; Write-Run $run 120 $false
    $h = Start-Cc $run
    "   disposable ccnest pid: $($h.Cc)"
    Add-Tabs $h.Cc 5
    $s = Send $h.Cc 'sleep:2500'
    Dump $s
    $at = @(1..5 | ForEach-Object { RowOf $s $_ $names[$_ - 1] })
    Check (@($at | Where-Object { $_ -lt 0 }).Count -eq 0) "all 5 tabs have a row (rows $($at -join ','))"
    Check ((($at | Sort-Object) -join ',') -eq ($at -join ',') -and $at[0] -ge 2) "rows are in tab order, below the section line"
    Check (-not (HasTabBar $s)) "no tab bar on row 0 (no '1:alpha')"
    Check ($s[0].Text -match 'ccnest' -and $s[0].Text -match '\[\d+\]') "row 0 = the sidebar frame and the pane frame (the tab-bar row went to the panes)"
    Check ((Bg $s $at[4] 'other5') -gt 0 -and (Bg $s $at[0] 'alpha') -eq 0) "the front tab (5) is the highlighted row"

    "B. click on the row of tab 2 -> tab 2 is the front tab, keys stay with the pane"
    $s = Send $h.Cc "click:10,$($at[1])"
    Check ((Bg $s $at[1] 'bravo') -gt 0 -and (Bg $s $at[4] 'other5') -eq 0) "tab 2 is the highlighted row now"
    $border = [Convert]::ToInt32($s[0].Attrs[0], 16) -band 0x0F
    Check ($border -eq 8) "the sidebar frame keeps its idle colour (fg=$border, focused would be 11)"
    Check ($s[0].Text -match '\[2\]') "the pane frame shows the pane of tab 2"

    "C. drag the row of tab 1 sideways -> no reorder"
    $s = Send $h.Cc "drag:5,$($at[0]),22,$($at[0])"
    $at2 = @(1..5 | ForEach-Object { RowOf $s $_ $names[$_ - 1] })
    Check (($at2 -join ',') -eq ($at -join ',')) "rows unchanged ($($at2 -join ','))"
    Check ((Bg $s $at[0] 'alpha') -gt 0) "tab 1 is the front tab (the press switched to it)"

    "D. double-click the row of tab 3 -> its name input; 'zz' + Enter -> '3 zz'"
    $s = Send $h.Cc "dbl:10,$($at[2])"
    "   [$($at[2])] " + $s[$at[2]].Text
    Check ($s[$at[2]].Text.Contains($CUR)) "row 3 is the name input"
    Check ((Bg $s $at[2] 'cc') -gt 0) "drawn with a band (selected name)"
    $s = Send $h.Cc 'type:zz|enter'
    "   [$($at[2])] " + $s[$at[2]].Text
    Check ((RowOf $s 3 'zz') -eq $at[2] -and -not $s[$at[2]].Text.Contains($CUR)) "row 3 reads '3 zz'"

    "E. middle-click the row of tab 4 -> tab 4 is closed"
    $s = Send $h.Cc "mclick:10,$($at[3])|sleep:600"
    Dump $s
    Check (-not (($s | ForEach-Object { $_.Text }) -join "`n").Contains('other4')) "other4 is gone"
    Check ((RowOf $s 4 'other5') -ge 0) "the last tab is now number 4"

    "F. Ctrl+B -> tab bar on top; Ctrl+B again -> the list"
    $s = Send $h.Cc 'ctrl:b|sleep:300'
    "   [0] " + $s[0].Text
    Check ((HasTabBar $s) -and $s[0].Text -notmatch 'ccnest') "Ctrl+B: the tab bar is back on row 0"
    $s = Send $h.Cc 'ctrl:b|sleep:300'
    Check (-not (HasTabBar $s) -and (RowOf $s 1 'alpha') -ge 2) "Ctrl+B again: the list is back"
    Stop-Cc $h; $h = $null

    "H. a window 80 cells wide -> no list, the tab bar"
    $run3 = Join-Path $work 'run3.cmd'; Write-Run $run3 80 $false
    $h = Start-Cc $run3
    $s = Send $h.Cc 'sleep:500'
    "   [0] " + $s[0].Text
    Check ((HasTabBar $s) -and $s[0].Text -notmatch 'ccnest') "80 cells: the tab bar, no sidebar"
    Stop-Cc $h; $h = $null
  }

  "G. CCNEST_SIDEBAR=off -> today's tab bar; Ctrl+B -> the list"
  $run2 = Join-Path $work 'run2.cmd'; Write-Run $run2 120 $true
  $h = Start-Cc $run2
  Add-Tabs $h.Cc 3
  $s = Send $h.Cc 'sleep:2500'
  "   [0] " + $s[0].Text
  Check ((HasTabBar $s) -and $s[0].Text -match '\b2:bravo' -and $s[0].Text -match '\b3:cc') "row 0 is the tab bar with 3 tabs"
  Check ($s[0].Text -notmatch 'ccnest' -and (RowOf $s 1 'alpha') -lt 0) "no sidebar on the left"
  $s = Send $h.Cc 'ctrl:b|sleep:300'
  Dump $s
  Check (-not (HasTabBar $s) -and (RowOf $s 1 'alpha') -ge 2 -and (RowOf $s 3 'cc') -ge 2) "Ctrl+B: the list, no tab bar"

  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  Stop-Cc $h
  Start-Sleep -Milliseconds 800
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$($beforePids.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.1 - 2026-12-12 - New (v0.1.63 P1): the sessions list on the left (rows in tab order, no tab
#                       bar, click / double-click / middle-click on a row, no sideways reorder,
#                       Ctrl+B), CCNEST_SIDEBAR=off (-Off) and a window narrower than 90 cells.
