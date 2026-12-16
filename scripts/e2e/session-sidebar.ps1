# 左のセッション一覧 (v0.1.63 P1・v0.1.64 P2 のグループ) の実機確認。
# 使い捨ての ccnest を窓なし (CREATE_NO_WINDOW) の conhost で起こし (偽 claude = タブごとに
# 題名を変えて待つだけの cmd)、キーとマウスは WriteConsoleInputW で入れる
# (dblclick-rename-tab.ps1 の内側 -Inner run を借りる。内側も窓なしで起こす。
# SendInput は使わない = ゆうさんのキーボード・マウスとぶつからない)。ゆうさんの ccnest には触らない。
# 名前・保留・グループの保存先 (CCNEST_TAB_NAMES / _HOLDS / _GROUPS) は一時フォルダ。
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
#  H. 窓の幅 80 桁 (90 未満): 既定でも一覧は出さず、タブバー。Ctrl+1 を押しても一覧へ
#     フォーカスが移らない (打った文字がペインに届く)
# グループ (P2・偽 claude: 1 alpha / 2 bravo (作業中 🟢) / 3 cc / 4 delta (作業中 🟢) / 5 echo):
#  P1. グループが無い → 見出しは出ない (P1 と同じ見た目)。🟢 の 2 本は下 (alpha, cc, echo, bravo, delta)
#  P2. alpha の行を右クリック → 「新しいグループ…」→ "spike" + Enter → 見出し「▾ spike」の下に
#      alpha、「▾ 未分類」の下に残り。tab-groups.json に by: "user" で 1 件
#  P3. bravo・cc を右クリック → 「spike へ移す」→ spike の中は 🟨 (alpha, cc) が 🟢 (bravo) より上・
#      見出しに 🟨 が無い (v0.1.67: 見出しは「▾ spike」だけ)
#  P4. delta を右クリック → 「新しいグループ…」→ "dance" → 見出しは spike → dance → 未分類
#  P5. spike の見出しの名前を押す → 開いたまま (3 本の行が残る・v0.1.74)。見出しの印 (▾) を
#      押す → 「▸ spike (3)」になる (見出しに 🟨 が無い)・3 本の行が消える。
#      Alt+↑ で spike のタブ (bravo) へ移る → spike が開く (前面のタブのグループは開く)
#  P6. tab-groups.json: 4 件・全部 by: "user" (spike 3・dance 1)
#  P7. delta を右クリック → 「グループから外す」→ dance の見出しが消え delta は未分類。json は group ""
#  P8. 閉じて、4 つのセッションを --resume で開き直す → spike に 3 本・未分類に 1 本
#      (開き直しても同じグループ)・spike の中は 🟨 が 🟢 より上
# -Off: G だけ回す (今までのタブバー側の確認)。-Groups: P1..P8 だけ回す。
param(
  [string]$Exe = (Join-Path $PSScriptRoot '..\..\target\release\ccnest.exe'),
  [switch]$Off,
  [switch]$Groups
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
$groupsFile = Join-Path $work 'tab-groups.json'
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
# グループ (P2) 用の偽 claude: 2 本目と 4 本目は作業中 (🟢)、ほかは入力待ち (🟨)。
$shimG = Join-Path $work 'claude-shim-groups.cmd'
Set-Content $shimG @(
  '@echo off',
  'setlocal',
  'set N=0',
  "if exist `"$counter`" set /p N=<`"$counter`"",
  'set /a N=N+1',
  ">`"$counter`" echo %N%",
  'set T=g%N%',
  'if %N%==1 set T=alpha',
  'if %N%==2 set T=bravo',
  'if %N%==3 set T=cc',
  'if %N%==4 set T=delta',
  'if %N%==5 set T=echo',
  'title %T%',
  'if %N%==2 goto busy',
  'if %N%==4 goto busy',
  'echo SHIM %N% idle',
  'goto wait',
  ':busy',
  'echo SHIM %N% working - esc to interrupt',
  ':wait',
  'powershell.exe -NoProfile -Command Start-Sleep -Seconds 600'
) -Encoding ASCII
function Write-Run($file, $cols, $sidebarOff, $shimFile = $shim, $extraArgs = '') {
  # 窓なしの conhost は `mode con:` では大きさを変えられない (バッファが 120 x 9001)。
  # 窓の幅だけは変えられ、ccnest (crossterm) はその幅で描く。
  $lines = @('@echo off')
  if ($cols -ne 120) { $lines += "powershell.exe -NoProfile -Command `"`$w = `$Host.UI.RawUI.WindowSize; `$w.Width = $cols; `$Host.UI.RawUI.WindowSize = `$w`"" }
  $lines += @('set CCNEST_PID=', 'set CCNEST_JP_TITLE=off', 'set CCNEST_AUTO_GROUP=off', 'set CCNEST_WINDOW_STATE=off', 'set CCNEST_UI_PREFS=%TEMP%\ccnest-e2e-ui-%RANDOM%.json', 'set CCNEST_TAB_PARENT=%TEMP%\ccnest-e2e-parent-%RANDOM%.json', 'set CCNEST_USAGE=off')
  if ($sidebarOff) { $lines += 'set CCNEST_SIDEBAR=off' }
  $lines += @("set CCNEST_TAB_NAMES=$(Join-Path $work 'tab-names.json')", "set CCNEST_TAB_HOLDS=$(Join-Path $work 'tab-holds.json')", "set CCNEST_TAB_GROUPS=$groupsFile", "set CCNEST_CLAUDE_BIN=$shimFile", "`"$exe`" $extraArgs")
  Set-Content $file $lines -Encoding ASCII
}
$screenFile = Join-Path $work 'screen.txt'
$CUR = [string][char]0x258E   # 名前の入力のカーソル
$OPEN = [string][char]0x25BE  # 開いた見出し ▾
$FOLD = [string][char]0x25B8  # たたんだ見出し ▸
$UNGROUPED = -join ([char]0x672A, [char]0x5206, [char]0x985E)   # 未分類
$NEWGROUP = -join ([char]0x65B0, [char]0x3057, [char]0x3044)    # 新しい (「新しいグループ…」)
$MOVE = -join ([char]0x3078, [char]0x79FB, [char]0x3059)        # へ移す
$NROWS = 16
$ROWS = (0..($NROWS - 1)) -join ','

function Kill-Tree($id) { Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $id } | ForEach-Object { Kill-Tree $_.ProcessId }; Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
# 内側 (キーとマウスを入れて画面を読む) を窓なしで回す。返すのは行 0..$NROWS-1 の
# @{ Raw = 行 (全角の 2 桁目は NUL); Text = NUL を抜いた行; Side = サイドバーの内側 (桁 1..26);
#    Attrs = 桁ごとの色 }。
function Send($ccId, $ops) {
  if (-not $ops) { $ops = 'sleep:1' }
  $args2 = "-NoProfile -ExecutionPolicy Bypass -File `"$inner`" -Inner run -ProcId $ccId -Out `"$screenFile`" -Ops `"$ops`" -AlsoRows `"$ROWS`" -RowAttrs"
  $si = New-Object Diagnostics.ProcessStartInfo 'powershell.exe', $args2
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true
  $pr = [Diagnostics.Process]::Start($si)
  if (-not $pr.WaitForExit(60000)) { Kill-Tree $pr.Id; throw "inner timed out" }
  $l = @(Get-Content $screenFile -Encoding UTF8)
  if ($l.Count -lt 2 + 2 * $NROWS) { throw "inner failed: $($l -join ' ')" }
  $rows = @()
  for ($r = 0; $r -lt $NROWS; $r++) {
    $raw = $l[2 + 2 * $r]
    $side = if ($raw.Length -ge 27) { ($raw.Substring(1, 26) -replace "`0", '').TrimEnd() } else { '' }
    $rows += @{ Raw = $raw; Text = ($raw -replace "`0", '').TrimEnd(); Side = $side; Attrs = @($l[3 + 2 * $r] -split ' ') }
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
# 一覧の中で名前 $name の行 (番号は問わない)。無ければ -1。
function RowNamed($rows, $name) {
  for ($r = 2; $r -lt $rows.Count; $r++) {
    if ($rows[$r].Side -match "^\s\S{0,2}\s*\d+ $([regex]::Escape($name))$") { return $r }
  }
  -1
}
# グループの見出しの行 (▾ / ▸ + 名前)。無ければ -1。
function HeaderOf($rows, $name) {
  for ($r = 2; $r -lt $rows.Count; $r++) {
    if ($rows[$r].Side -match "^[$OPEN$FOLD] $([regex]::Escape($name))( |$)") { return $r }
  }
  -1
}
function HeaderCount($rows) { @($rows | Where-Object { $_.Side -match "^[$OPEN$FOLD] " }).Count }
# 見出しの行 $h の下にあるタブの行の数 (次の見出しか空の行まで)。
function TabsUnder($rows, $h) {
  $n = 0
  for ($r = $h + 1; $r -lt $rows.Count; $r++) {
    if ($rows[$r].Side -match "^[$OPEN$FOLD] " -or $rows[$r].Side -eq '') { break }
    $n++
  }
  $n
}
# 行 $r の名前の桁の背景色 (0 = 背景なし = 前面ではない)。
function Bg($rows, $r, $name) {
  $c = $rows[$r].Raw.IndexOf($name)
  if ($c -lt 0) { return -1 }
  [Convert]::ToInt32($rows[$r].Attrs[$c], 16) -band 0xF0
}
function HasTabBar($rows) { $rows[0].Text -match '\b1:alpha' }
function Dump($rows, $n = 9) { for ($r = 0; $r -lt $n; $r++) { "   [$r] " + $rows[$r].Text } }
function DumpSide($rows) { for ($r = 2; $r -lt $rows.Count; $r++) { if ($rows[$r].Side) { "   [$r] " + $rows[$r].Side } } }
function Groups { if (Test-Path $groupsFile) { Get-Content $groupsFile -Raw -Encoding UTF8 | ConvertFrom-Json } else { $null } }
function GroupEntries { $o = Groups; if ($o) { @($o.PSObject.Properties | ForEach-Object { @{ Id = $_.Name; Group = $_.Value.group; By = $_.Value.by } }) } else { @() } }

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
# 画面を読み直して $test (画面を受け取るスクリプトブロック) が真になるまで待つ (最大 $sec 秒)。
function Wait-For($ccId, $sec, $test) {
  $s = $null
  $deadline = (Get-Date).AddSeconds($sec)
  do { $s = Send $ccId 'sleep:200'; if (& $test $s) { break }; Start-Sleep -Milliseconds 600 } while ((Get-Date) -lt $deadline)
  , $s
}
# 一覧の行 $r を右クリックしてメニューを開き、項目 $item (0 始まり) を押す。メニューは押した
# 行の 1 つ下に枠の上端、項目はその下から並ぶ (ui::context_menu_rect)。
function Menu-Pick($ccId, $r, $item, $more = '') {
  $s = Send $ccId "rclick:8,$r|sleep:300"
  $label = ($s[$r + 2 + $item].Text)
  $ops = "click:12,$($r + 2 + $item)|sleep:300"
  if ($more) { $ops += "|$more" }
  $s2 = Send $ccId $ops
  @{ Menu = $s; After = $s2; Label = $label }
}

$beforePids = @(Get-Process ccnest -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
$h = $null
$fails = 0
function Check($ok, $msg) { if ($ok) { "  ok   $msg" } else { "  FAIL $msg"; $script:fails++ } }
$names = @('alpha', 'bravo-long-tab-name', 'cc', 'other4', 'other5')
try {
  if (-not $Off -and -not $Groups) {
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
    Check ((HeaderCount $s) -eq 0) "no group yet -> no header row (the P1 look)"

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
    # H と対: 一覧が出ているときは Ctrl+1 で一覧へフォーカスが移り、↑ + Enter で 1 つ上の行
    # (bravo) へ切り替わる。
    $rz = RowOf $s 3 'zz'; $rb = RowOf $s 2 'bravo'
    Check ((Bg $s $rz 'zz') -gt 0) "tab 3 (zz) is the front tab"
    $s = Send $h.Cc 'ctrldigit:1|sleep:300|up|sleep:300|enter|sleep:500'
    Check ((Bg $s $rb 'bravo') -gt 0 -and (Bg $s $rz 'zz') -eq 0) "Ctrl+1, Up, Enter in the shown list -> bravo (the row above) is the front tab"
    Stop-Cc $h; $h = $null

    "H. a window 80 cells wide -> no list, the tab bar; Ctrl+1 does not move the keys to the hidden list"
    $run3 = Join-Path $work 'run3.cmd'; Write-Run $run3 80 $false
    $h = Start-Cc $run3
    Add-Tabs $h.Cc 2
    $s = Send $h.Cc 'sleep:500'
    "   [0] " + $s[0].Text
    Check ((HasTabBar $s) -and $s[0].Text -notmatch 'ccnest') "80 cells: the tab bar, no sidebar"
    Check ((Bg @($s[0]) 0 '2:bravo') -gt 0) "tab 2 is the front tab"
    # 一覧にフォーカスが移っていたら、↑ でカーソルが 1 本目の行へ行き、Enter で 1 本目へ
    # 切り替わる。移っていなければ ↑ と Enter はペインへ行き、前面は 2 のまま。
    $s = Send $h.Cc 'ctrldigit:1|sleep:300|up|sleep:300|enter|sleep:500'
    "   [0] " + $s[0].Text
    Check ((HasTabBar $s) -and $s[0].Text -notmatch 'ccnest') "after Ctrl+1: still the tab bar (no sidebar)"
    Check ((Bg @($s[0]) 0 '2:bravo') -gt 0 -and (Bg @($s[0]) 0 '1:alpha') -eq 0) "Up + Enter went to the pane: tab 2 is still the front tab"
    Stop-Cc $h; $h = $null
  }

  if (-not $Off) {
    "P1. groups: none yet -> no header; the working tabs (bravo, delta) are below the others"
    $runG = Join-Path $work 'runG.cmd'; Write-Run $runG 120 $false $shimG
    $h = Start-Cc $runG
    "   disposable ccnest pid: $($h.Cc)"
    Add-Tabs $h.Cc 5
    $s = Wait-For $h.Cc 20 { param($x) (RowNamed $x 'delta') -gt (RowNamed $x 'echo') -and (RowNamed $x 'bravo') -gt (RowNamed $x 'echo') }
    DumpSide $s
    $ord = @('alpha', 'cc', 'echo', 'bravo', 'delta' | ForEach-Object { RowNamed $s $_ })
    Check (@($ord | Where-Object { $_ -lt 0 }).Count -eq 0 -and (($ord | Sort-Object) -join ',') -eq ($ord -join ',')) "order: alpha, cc, echo, bravo, delta (rows $($ord -join ','))"
    Check ((HeaderCount $s) -eq 0) "no header row (no group: the P1 look)"
    Check (-not (Test-Path $groupsFile)) "no tab-groups.json yet"

    "P2. right-click alpha -> new group 'spike'"
    $m = Menu-Pick $h.Cc (RowNamed $s 'alpha') 0 'type:spike|sleep:200|enter|sleep:400'
    "   menu item: " + $m.Label
    Check ($m.Label.Contains($NEWGROUP)) "the first item is the new-group item (no group to move to yet)"
    $s = $m.After
    DumpSide $s
    $hs = HeaderOf $s 'spike'; $hu = HeaderOf $s $UNGROUPED
    Check ($hs -eq 2 -and (RowNamed $s 'alpha') -eq 3) "'spike' header on top, alpha under it"
    Check ($hu -gt $hs -and (TabsUnder $s $hu) -eq 4) "the other 4 tabs under the '$UNGROUPED' header"
    $e = @(GroupEntries)
    Check ($e.Count -eq 1 -and $e[0].Group -eq 'spike' -and $e[0].By -eq 'user') "tab-groups.json: 1 entry, group spike, by user"
    $alphaId = $e[0].Id

    "P3. right-click bravo and cc -> 'spike' (move)"
    $m = Menu-Pick $h.Cc (RowNamed $s 'bravo') 0
    "   menu item: " + $m.Label
    Check ($m.Label.Contains('spike') -and $m.Label.Contains($MOVE)) "the first item moves to spike"
    $m = Menu-Pick $h.Cc (RowNamed $m.After 'cc') 0
    $s = $m.After
    DumpSide $s
    $hs = HeaderOf $s 'spike'
    $a = RowNamed $s 'alpha'; $c = RowNamed $s 'cc'; $b = RowNamed $s 'bravo'
    Check ((TabsUnder $s $hs) -eq 3 -and $hs -lt $a -and $a -lt $c -and $c -lt $b) "spike: alpha, cc (needs you) above bravo (working) - rows $a, $c, $b"
    Check ($s[$hs].Side -eq "$OPEN spike") "the spike header has no needs-you count (v0.1.67): '$($s[$hs].Side)'"

    "P4. right-click delta -> new group 'dance'"
    $m = Menu-Pick $h.Cc (RowNamed $s 'delta') 1 'type:dance|sleep:200|enter|sleep:400'
    "   menu item: " + $m.Label
    $s = $m.After
    DumpSide $s
    $hs = HeaderOf $s 'spike'; $hd = HeaderOf $s 'dance'; $hu = HeaderOf $s $UNGROUPED
    Check ($hs -ge 0 -and $hs -lt $hd -and $hd -lt $hu) "headers: spike, dance, $UNGROUPED (rows $hs, $hd, $hu)"
    Check ((TabsUnder $s $hd) -eq 1 -and (RowNamed $s 'delta') -eq $hd + 1) "delta under dance"
    Check ($s[$hd].Side -eq "$OPEN dance") "the dance header is the name only: '$($s[$hd].Side)'"

    "P5. click the spike header's name -> still open; click its mark -> folded; Alt+Up to a spike tab -> it opens"
    # v0.1.74: 開閉するのは印 (桁 1 = ▾・桁 2 = その右の空白) だけ。名前 (桁 3 から) は何もしない。
    $s = Send $h.Cc "click:5,$hs|sleep:300"
    DumpSide $s
    Check ($s[$hs].Side -eq "$OPEN spike" -and (TabsUnder $s $hs) -eq 3) "a click on the name (col 5) keeps spike open with its 3 rows: '$($s[$hs].Side)'"
    $s = Send $h.Cc "click:1,$hs|sleep:300"
    DumpSide $s
    Check ($s[$hs].Side -eq "$FOLD spike (3)") "a click on the mark (col 1) folds it: '$FOLD spike (3)' with no needs-you count: '$($s[$hs].Side)'"
    Check ((RowNamed $s 'alpha') -lt 0 -and (RowNamed $s 'cc') -lt 0 -and (RowNamed $s 'bravo') -lt 0) "its 3 rows are gone"
    # v0.1.66: one blank line above each header, so dance is 2 lines below the folded spike.
    Check ((HeaderOf $s 'dance') -eq $hs + 2 -and $s[$hs + 1].Side.Trim() -eq '') "dance comes below one blank line (the line between: '$($s[$hs + 1].Side)')"
    # 前面は delta (新しいグループの入力で前面になった)。並びは alpha, cc, bravo, delta, echo。
    $s = Send $h.Cc 'altup|sleep:300'
    DumpSide $s
    Check ($s[$hs].Side -match "^$OPEN spike" -and (RowNamed $s 'bravo') -gt $hs) "Alt+Up -> bravo is the front tab and spike is open again"

    "P6. tab-groups.json"
    $e = @(GroupEntries)
    $sp = @($e | Where-Object { $_.Group -eq 'spike' }).Count; $da = @($e | Where-Object { $_.Group -eq 'dance' }).Count
    Check ($e.Count -eq 4 -and $sp -eq 3 -and $da -eq 1 -and @($e | Where-Object { $_.By -ne 'user' }).Count -eq 0) "4 entries (spike 3, dance 1), all by user"
    $deltaId = ($e | Where-Object { $_.Group -eq 'dance' }).Id
    $spikeIds = @($e | Where-Object { $_.Group -eq 'spike' } | ForEach-Object { $_.Id })

    "P7. right-click delta -> take it out of its group"
    $m = Menu-Pick $h.Cc (RowNamed $s 'delta') 2
    "   menu item: " + $m.Label
    $s = $m.After
    DumpSide $s
    $hu = HeaderOf $s $UNGROUPED
    Check ((HeaderOf $s 'dance') -lt 0 -and (TabsUnder $s $hu) -eq 2 -and (RowNamed $s 'delta') -gt $hu) "the dance header is gone, delta is under $UNGROUPED"
    $d = (Groups).$deltaId
    Check ($d.group -eq '' -and $d.by -eq 'user') "tab-groups.json: delta kept as taken out by hand (group '', by user)"
    Stop-Cc $h; $h = $null

    "P8. reopen the 4 sessions with --resume -> the same groups"
    $resume = (@($spikeIds) + @($deltaId) | ForEach-Object { "--resume $_" }) -join ' '
    $runR = Join-Path $work 'runR.cmd'; Write-Run $runR 120 $false $shimG "`"$work`" $resume"
    $h = Start-Cc $runR
    $s = Wait-For $h.Cc 30 { param($x) ((HeaderOf $x 'spike') -ge 0) -and ((TabsUnder $x (HeaderOf $x 'spike')) -eq 3) -and ((HeaderOf $x $UNGROUPED) -ge 0) }
    DumpSide $s
    $hs = HeaderOf $s 'spike'; $hu = HeaderOf $s $UNGROUPED
    Check ($hs -ge 0 -and (TabsUnder $s $hs) -eq 3) "spike: 3 tabs"
    Check ($hu -gt $hs -and (TabsUnder $s $hu) -eq 1) "$UNGROUPED`: 1 tab (delta, taken out by hand)"
    # 開き直した 4 本は起動順に alpha, bravo (🟢), cc, delta (🟢)。spike の中は 🟨 が上。
    $s = Wait-For $h.Cc 15 { param($x) (RowNamed $x 'bravo') -gt (RowNamed $x 'cc') }
    $a = RowNamed $s 'alpha'; $b = RowNamed $s 'bravo'; $c = RowNamed $s 'cc'
    Check ($a -gt $hs -and $c -gt $a -and $b -gt $c) "spike: alpha, cc (needs you) above bravo (working) - rows $a, $c, $b"
    Stop-Cc $h; $h = $null
  }

  if (-not $Groups) {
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
  }

  if ($fails -eq 0) { "PASS" } else { "FAIL ($fails)" }
} finally {
  Stop-Cc $h
  Start-Sleep -Milliseconds 800
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
  "ccnest processes before=$($beforePids.Count) after=$(@(Get-Process ccnest -ErrorAction SilentlyContinue).Count)"
}

# Version History
# ver0.3 - 2026-12-16 - v0.1.74: P5 checks both sides of the fold click: a click on the
#                       header's name (col 5) keeps spike open with its 3 rows, a click on
#                       the mark (col 1) folds it.
# ver0.2 - 2026-12-12 - v0.1.64 P2: groups (P1..P8: no header without a group, new group /
#                       move / take out from the right-click menu, tab-groups.json by user,
#                       fold keeps the needs-you count, the front tab's group opens, needs-you
#                       above working inside a group, the same groups after --resume).
#                       CCNEST_TAB_GROUPS to a temp file. H: Ctrl+1 in an 80-cell window does
#                       not take the keys. -Groups runs P1..P8 only.
# ver0.1 - 2026-12-12 - New (v0.1.63 P1): the sessions list on the left (rows in tab order, no tab
#                       bar, click / double-click / middle-click on a row, no sideways reorder,
#                       Ctrl+B), CCNEST_SIDEBAR=off (-Off) and a window narrower than 90 cells.
