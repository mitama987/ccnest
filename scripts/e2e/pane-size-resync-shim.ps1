# Fake claude for pane-size-resync.ps1 (ASCII only: PowerShell 5.1 reads a BOM-less script as
# ANSI). -Mode:
#   still   = no size change, just draw the rows
#   modecon = `mode con cols=<C> lines=<rows>` first: the ConPTY's size is changed from inside
#   esc     = write ESC[8;<rows>;<C>t to the output first (how a relayed "resize the window"
#             request from a background job's PTY would arrive)
# After the change it notes the console size every 100 ms until the file -Go exists (the test
# switches tabs meanwhile), then draws the rows.
# The rows are exactly the console width each and are written back to back with no CR/LF,
# so the console wraps them itself and ConPTY sends them WITHOUT a newline (the terminal has
# to autowrap them at the same width - the bug shows when it does not).
# -Log gets one line per step: "<time> <step> <WindowWidth> <WindowHeight> <BufferWidth> <BufferHeight>".
# Only the first fake of a run does this; a fake started in a tab the test opened (Ctrl+T)
# just waits quietly.
param([string]$Mode = 'still', [string]$Log, [string]$Go)
try {
  $first = [IO.File]::Open($Log + '.first', 'CreateNew')
  $first.Close()
} catch {
  Start-Sleep -Seconds 900
  exit 0
}
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class V {
  [DllImport("kernel32.dll")] public static extern IntPtr GetStdHandle(int n);
  [DllImport("kernel32.dll")] public static extern bool GetConsoleMode(IntPtr h, out uint m);
  [DllImport("kernel32.dll")] public static extern bool SetConsoleMode(IntPtr h, uint m);
  public static void Vt() { IntPtr h = GetStdHandle(-11); uint m; GetConsoleMode(h, out m); SetConsoleMode(h, m | 4); }
}
"@
[V]::Vt()
function Size { "$([Console]::WindowWidth) $([Console]::WindowHeight) $([Console]::BufferWidth) $([Console]::BufferHeight)" }
# The test reads the log while this writes it: retry a few times instead of printing an error
# into the pane.
function Note($what) {
  $line = '{0} {1} {2}' -f (Get-Date -Format 'HH:mm:ss.fff'), $what, (Size)
  foreach ($try in 1..20) {
    try { [IO.File]::AppendAllText($Log, $line + "`r`n"); return } catch { Start-Sleep -Milliseconds 20 }
  }
}
# ccnest sizes the pane after its first draw: let that settle.
Start-Sleep -Milliseconds 2500
Note 'start'
$w0 = [Console]::WindowWidth
$h0 = [Console]::WindowHeight
$target = if ($w0 -eq 100) { 90 } else { 100 }
if ($Mode -eq 'modecon') {
  & mode.com con "cols=$target" "lines=$h0"
  Note 'shifted'
} elseif ($Mode -eq 'esc') {
  [Console]::Write("$([char]27)[8;$h0;$($target)t")
  Note 'shifted'
}
# Watch the console size every 100 ms until the test says go (at most 60 s).
$deadline = (Get-Date).AddSeconds(60)
while (-not (Test-Path $Go) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100; Note 'tick' }
$w = [Console]::WindowWidth
[Console]::Clear()
$s = ''
foreach ($i in 1..6) { $s += ('L0' + $i).PadRight($w, [char](48 + $i)) }
[Console]::Write($s)
Note 'drawn'
Start-Sleep -Seconds 900
