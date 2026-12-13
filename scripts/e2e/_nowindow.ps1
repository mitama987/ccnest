# Dot-source helper for the E2E scripts: start a process with no console window at all
# (CREATE_NO_WINDOW) and wait for it. `Start-Process -WindowStyle Hidden` still creates a
# (hidden) console window that can become the foreground window and take the user's keyboard
# input; ProcessStartInfo.CreateNoWindow does not. Returns the process id.

# v0.1.68: the throw-away ccnest must not read the user's real %APPDATA%\ccnest\ui.json (a
# sidebar width the user dragged would move every column the scripts read). Point it at a
# per-run temp file unless the script already chose one. The scripts that start ccnest
# through a .bat (Windows Terminal) also put `set CCNEST_UI_PREFS=...` into the .bat.
if (-not $env:CCNEST_UI_PREFS) { $env:CCNEST_UI_PREFS = Join-Path $env:TEMP "ccnest-e2e-ui-$PID.json" }
# v0.1.71: the same for the parent tab mark (%APPDATA%\ccnest\tab-parent.json): a tab of the
# throw-away window must not open as the user's parent tab (or clear its mark).
if (-not $env:CCNEST_TAB_PARENT) { $env:CCNEST_TAB_PARENT = Join-Path $env:TEMP "ccnest-e2e-parent-$PID.json" }

function Start-NoWindow([string]$File, [string[]]$ArgList, [int]$TimeoutMs = 120000) {
  $si = New-Object Diagnostics.ProcessStartInfo $File, ($ArgList -join ' ')
  $si.UseShellExecute = $false; $si.CreateNoWindow = $true
  $p = [Diagnostics.Process]::Start($si)
  if (-not $p.WaitForExit($TimeoutMs)) {
    Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
    throw "$File timed out"
  }
  $p.Id
}

# Version History
# ver0.1 - 2026-12-12 - New (v0.1.64): Start-NoWindow, used instead of Start-Process
#                       -WindowStyle Hidden by the scripts the session-groups work re-ran.
# ver0.2 - 2026-12-13 - v0.1.68: sets CCNEST_UI_PREFS to a temp file (when unset) so the
#                       throw-away ccnest never reads the real ui.json.
# ver0.3 - 2026-12-13 - v0.1.71: sets CCNEST_TAB_PARENT to a temp file (when unset) so the
#                       throw-away ccnest never reads or writes the real tab-parent.json.
