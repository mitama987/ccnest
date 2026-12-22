# Fake claude for unseen-turn-end.ps1 and unseen-agents-green.ps1 (ASCII only: PowerShell 5.1 reads a BOM-less
# script as ANSI). Tab N (counted in <Work>\n.txt) is named alpha / bravo / cc, prints 80
# history lines and a busy line ("esc to interrupt" = Busy for ccnest), then waits for
# <Work>\done<N>. Then it appends a finished reply (60 lines, so the busy line leaves the
# screen) and a Claude Code style input box. The footer under the box has the background
# pill "1 shell" when <Work>\bg<N> exists (= Background for ccnest), else no pill
# (= NeedsAttention). Every line carries "tab<N>" so the test can tell the panes apart in
# CCNEST_STATUS_TRACE. The screen is never cleared (clearing would drop the history the
# test scrolls into).
# With <Work>\agent<N> the turn ends the way it does while agents run: the waiting line in
# place of the finished line, and the agent list under the footer (bg<N> adds the pill).
# Later, <Work>\agentdone<N> appends one more finished reply with only "1 shell" in the
# footer and no agent list (no busy line in between = the notice turn fell between two ticks).
param([string]$Work)
[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false
$counter = Join-Path $Work 'n.txt'
$n = 1
if (Test-Path $counter) { $n = [int](Get-Content $counter) + 1 }
Set-Content $counter $n
$names = @{ 1 = 'alpha'; 2 = 'bravo'; 3 = 'cc' }
$name = $names[$n]
if (-not $name) { $name = "other$n" }
[Console]::Title = $name

$sb = New-Object Text.StringBuilder
foreach ($i in 1..80) { [void]$sb.Append("tab$n history line $i`r`n") }
[void]$sb.Append("* Working... (esc to interrupt) tab$n")
[Console]::Write($sb.ToString())

$flag = Join-Path $Work "done$n"
while (-not (Test-Path $flag)) { Start-Sleep -Milliseconds 300 }

$rule = ([string][char]0x2500) * ([Console]::WindowWidth - 1)
$prompt = [string][char]0x276F
$dot = [string][char]0x00B7
$footer = "  >> bypass permissions on $dot tab$n"
if (Test-Path (Join-Path $Work "bg$n")) { $footer = "  >> bypass permissions on $dot 1 shell $dot tab$n" }
$sb = New-Object Text.StringBuilder
[void]$sb.Append("`r`n")
foreach ($i in 1..60) { [void]$sb.Append("tab$n reply line $i`r`n") }
$agents = Test-Path (Join-Path $Work "agent$n")
if ($agents) { [void]$sb.Append("* Waiting for 2 background agents to finish`r`n`r`n") }
else { [void]$sb.Append("* Worked for 9s $dot 1 shell still running`r`n`r`n") }
[void]$sb.Append("$rule`r`n$prompt `r`n$rule`r`n$footer")
if ($agents) {
  $down = [string][char]0x2193
  [void]$sb.Append("`r`n`r`n  $([char]0x25CF) main`r`n  $([char]0x25CB) general-purpose  tab$n working    2m 0s $dot $down 133.6k tokens")
}
[Console]::Write($sb.ToString())
if ($agents) {
  $flag = Join-Path $Work "agentdone$n"
  while (-not (Test-Path $flag)) { Start-Sleep -Milliseconds 300 }
  $sb = New-Object Text.StringBuilder
  [void]$sb.Append("`r`n")
  foreach ($i in 1..60) { [void]$sb.Append("tab$n report line $i`r`n") }
  [void]$sb.Append("* Churned for 1s $dot 1 shell still running`r`n`r`n")
  [void]$sb.Append("$rule`r`n$prompt `r`n$rule`r`n  >> bypass permissions on $dot 1 shell $dot tab$n")
  [Console]::Write($sb.ToString())
}
Start-Sleep -Seconds 600
# Version History
# ver0.2 - 2026-12-22 - agent<N> / agentdone<N> flags (v0.1.82, unseen-agents-green.ps1)
# ver0.1 - 2026-11-23 - new (v0.1.53)
