"""Backspace / Delete / Ctrl+X on a selection in the Claude input box (v0.1.76).

ccnest moves Claude's caret with arrow keys to one end of the selection, checks on the screen
that N-1 more arrows land one char short of the other end, sends one more, then sends N
Delete (or Backspace). If the caret does not get there it deletes nothing.

This starts a disposable ccnest on its own ConPTY (pywinpty: no window, no focus) with a fake
claude (cut-input-stub.js: draws an input box like Claude Code and logs what it receives and
the input text after every read), drags with SGR mouse events and presses keys the way
Windows Terminal sends them (win32-input-mode key records). Pairs:

  deletes the selection          D1 Backspace on "bravo"           -> "alpha  charlie"
                                 D2 Delete on "charlie"            -> "alpha bravo "
                                 D3 Ctrl+X on "alpha" (input start)-> " bravo charlie", clipboard "alpha"
                                 D4 Backspace on 3 kana            -> 3 kana gone
                                 D5 Backspace, then "Z" at once    -> "alpha Z charlie" (Z after the cut)
  must not delete the selection  N1 no selection, Backspace        -> one 0x7f only (old behaviour)
                                 N2 selection on the conversation  -> one 0x7f only (old behaviour)
                                 N3 caret does not move (stuck)    -> no Delete / Backspace at all
                                 N4 stuck + Ctrl+X                 -> nothing deleted, clipboard "bravo"
                                 N5 shell pane (Ctrl+C twice)      -> one 0x7f only (old behaviour)

The Ctrl+X cases write the clipboard. The script saves its text first and puts it back at the
end; if the clipboard holds something other than text (an image, files) it skips those cases.

run: uv run --with pywinpty --with pyte python scripts/e2e/cut-selection.py [path\\to\\ccnest.exe]
exit 0 = PASS. It never touches the user's ccnest or Windows Terminal (own process, own files).
ASCII only: characters are written as code points.
"""

from __future__ import annotations

import base64
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

import pyte  # type: ignore
from winpty import PtyProcess  # type: ignore

ROOT = Path(__file__).resolve().parents[2]
EXE = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "target" / "release" / "ccnest.exe"
STUB = Path(__file__).resolve().parent / "cut-input-stub.js"
W, H = 120, 30
PROMPT = "\u276f\u00a0"
KANA = "\u3042\u3044\u3046\u3048\u304a \u304b\u304d\u304f\u3051\u3053"  # aiueo kakikukeko
KAKIKU = "\u304b\u304d\u304f"

CTRL, ENH = 8, 0x100


def key(vk: int, sc: int, uc: int, cs: int) -> str:
    """One key press + release in win32-input-mode: ESC [ Vk ; Sc ; Uc ; Kd ; Cs ; Rc _"""
    return f"\x1b[{vk};{sc};{uc};1;{cs};1_\x1b[{vk};{sc};{uc};0;{cs};1_"


BS = key(0x08, 0x0E, 0x08, 0)
DEL = key(0x2E, 0x53, 0x00, ENH)
CTRL_X = key(0x58, 0x2D, 0x18, CTRL)
CTRL_C = key(0x43, 0x2E, 0x03, CTRL)
CTRL_U = key(0x55, 0x16, 0x15, CTRL)


# --- clipboard: keep the user's text -------------------------------------------------------
PS_GET = (
    "Add-Type -AssemblyName System.Windows.Forms;"
    "$d=[System.Windows.Forms.Clipboard]::GetDataObject();"
    "if (-not $d -or $d.GetFormats().Count -eq 0) { 'EMPTY'; exit }"
    "$f=$d.GetFormats() | Where-Object { $_ -notin @('System.String','UnicodeText','Text','Locale','OEMText') };"
    "if ($f) { 'OTHER'; exit }"
    "'TEXT '+[Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes([System.Windows.Forms.Clipboard]::GetText()))"
)


def ps(script: str, stdin: bytes = b"") -> str:
    r = subprocess.run(
        ["powershell", "-NoProfile", "-STA", "-Command", script], input=stdin, capture_output=True
    )
    return r.stdout.decode("utf-8", "replace").strip()


def clip_state() -> tuple[str, str]:
    out = ps(PS_GET)
    if out.startswith("TEXT "):
        return "TEXT", base64.b64decode(out[5:]).decode("utf-8")
    return out or "OTHER", ""


def clip_set(text: str) -> None:
    ps(
        "Add-Type -AssemblyName System.Windows.Forms;"
        "$t=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String([Console]::In.ReadToEnd()));"
        "[System.Windows.Forms.Clipboard]::SetText($t)",
        base64.b64encode(text.encode("utf-8")),
    )


def clip_clear() -> None:
    ps("Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.Clipboard]::Clear()")


# --- the stub's log ------------------------------------------------------------------------
def log_lines(path: Path) -> list[str]:
    return path.read_text(encoding="ascii").splitlines() if path.exists() else []


def last_text(path: Path) -> str | None:
    for line in reversed(log_lines(path)):
        if line.startswith("TEXT "):
            return bytes.fromhex(line.split()[1]).decode("utf-8")
    return None


def data_since(path: Path, mark: int) -> bytes:
    return b"".join(
        bytes.fromhex(line[5:]) for line in log_lines(path)[mark:] if line.startswith("DATA ")
    )


def wait_for(path: Path, seconds: float) -> bool:
    deadline = time.time() + seconds
    while time.time() < deadline and not path.exists():
        time.sleep(0.2)
    return path.exists()


class Nest:
    def __init__(self, proc: PtyProcess) -> None:
        self.proc = proc
        self.scr = pyte.Screen(W, H)
        self.stream = pyte.Stream(self.scr)
        self.lock = threading.Lock()
        threading.Thread(target=self._pump, daemon=True).start()

    def _pump(self) -> None:
        try:
            while self.proc.isalive():
                s = self.proc.read(65536)
                with self.lock:
                    self.stream.feed(s)
        except Exception:  # EOF
            pass

    def write(self, s: str, wait: float = 0.0) -> None:
        self.proc.write(s)
        if wait:
            time.sleep(wait)

    def locate(self, text: str, row_has: str) -> tuple[int, int] | None:
        """(col, row) of `text` on the last screen row that contains `row_has`."""
        with self.lock:
            rows = [[self.scr.buffer[y][x].data for x in range(W)] for y in range(H)]
        for y in range(H - 1, -1, -1):
            s, starts = "", {}
            for x, d in enumerate(rows[y]):
                if d:  # the empty second cell of a wide char
                    starts.setdefault(len(s), x)
                    s += d
            if row_has in s and text in s:
                return starts[s.index(text)], y
        return None

    def drag(self, text: str, row_has: str) -> bool:
        pos = self.locate(text, row_has)
        if pos is None:
            print(f"  (not on screen: {text!r})")
            return False
        x0, y = pos
        x1 = x0 + sum(2 if ord(c) >= 0x1100 else 1 for c in text) - 1
        self.write(f"\x1b[<0;{x0 + 1};{y + 1}M", 0.1)
        for x in range(x0 + 1, x1 + 1):
            self.write(f"\x1b[<32;{x + 1};{y + 1}M", 0.03)
        self.write(f"\x1b[<0;{x1 + 1};{y + 1}m", 0.3)
        return True

    def screen_has(self, s: str) -> bool:
        with self.lock:
            return any(s in line for line in self.scr.display)


def main() -> int:
    if not EXE.exists():
        print(f"no exe: {EXE}")
        return 2
    if shutil.which("node") is None:
        print("node is needed for the fake claude")
        return 2
    work = Path(tempfile.mkdtemp(prefix="ccnest-e2e-cut-"))
    log = work / "claude.log"
    shell_log = work / "shell.log"
    stuck = work / "stuck"
    shim = work / "claude-shim.cmd"
    shim.write_text(f'@echo off\r\ntitle claude\r\nnode "{STUB}"\r\n', encoding="ascii", newline="")
    env = {
        k: v
        for k, v in os.environ.items()
        if not (
            (k.startswith("CLAUDE") and k != "CLAUDE_CONFIG_DIR")
            or k.startswith("AI_AGENT")
            or k.startswith("CCNEST")
        )
    }
    env.update(
        {
            "CUT_LOG": str(log),
            "CUT_STUCK_FILE": str(stuck),
            "CUT_SHELL_LOG": str(shell_log),
            "CUT_STUB": str(STUB),
            "WORKLOG_OFF": "1",
            "CCNEST_JP_TITLE": "off",
            "CCNEST_AUTO_GROUP": "off",
            "CCNEST_WINDOW_STATE": "off",
            "CCNEST_SIDEBAR": "off",
            "CCNEST_USAGE": "off",
            "CCNEST_UI_PREFS": str(work / "ui.json"),
            "CCNEST_TAB_PARENT": str(work / "tab-parent.json"),
            "CCNEST_TAB_NAMES": str(work / "tab-names.json"),
            "CCNEST_TAB_GROUPS": str(work / "tab-groups.json"),
            "CCNEST_TAB_HOLDS": str(work / "tab-holds.json"),
            "CCNEST_SENDS_LOG": str(work / "sends.log"),
            "CCNEST_CLAUDE_BIN": str(shim),
        }
    )
    clip_kind, clip_saved = clip_state()
    clip_ok = clip_kind in ("TEXT", "EMPTY")
    results: list[tuple[str, bool, str]] = []

    def record(label: str, ok: bool, detail: str) -> None:
        results.append((label, ok, detail))
        print(f"  {'PASS' if ok else 'FAIL'}  {label}: {detail}")

    proc = PtyProcess.spawn([str(EXE), str(work)], cwd=str(work), env=env, dimensions=(H, W))
    nest = Nest(proc)

    def reset(text: str, path: Path = log) -> int:
        nest.write(CTRL_U, 0.4)
        nest.write(text, 0.9)
        if last_text(path) != text:
            print(f"  (reset failed: {last_text(path)!r})")
        return len(log_lines(path))

    def case(label: str, base: str, sel: str | None, keys: str, want_text: str,
             want_no_delete: bool = False, want_bytes: bytes | None = None,
             row_has: str = PROMPT, path: Path = log, clip: str | None = None,
             wait: float = 1.6) -> None:
        if clip is not None and not clip_ok:
            print(f"  SKIP  {label}: the clipboard holds something other than text")
            return
        mark = reset(base, path)
        if clip is not None:
            clip_set("before-cut")
        if sel is not None and not nest.drag(sel, row_has):
            record(label, False, "could not drag")
            return
        nest.write(keys, wait)
        got = last_text(path)
        data = data_since(path, mark)
        detail = f"text {got!r}"
        ok = got == want_text
        if want_no_delete:
            no_del = b"\x7f" not in data and b"\x1b[3~" not in data
            ok = ok and no_del
            detail += f", delete keys sent: {not no_del}"
        if want_bytes is not None:
            ok = ok and data == want_bytes
            detail += f", bytes {data.hex() or '(nothing)'}"
        if clip is not None:
            c = clip_state()[1]
            ok = ok and c == clip
            detail += f", clipboard {c!r}"
        record(label, ok, detail)

    shell_started = False
    try:
        if not wait_for(log, 30):
            print("FAIL: the fake claude did not start")
            return 1
        time.sleep(1.5)
        base = "alpha bravo charlie"
        print(" claude pane, deletes the selection:")
        case("D1 Backspace on bravo", base, "bravo", BS, "alpha  charlie")
        case("D2 Delete on charlie", base, "charlie", DEL, "alpha bravo ")
        case("D3 Ctrl+X on alpha", base, "alpha", CTRL_X, " bravo charlie", clip="alpha")
        case("D4 Backspace on 3 kana", KANA, KAKIKU, BS, KANA.replace(KAKIKU, ""))
        case("D5 Backspace then Z at once", base, "bravo", BS + "Z", "alpha Z charlie")
        print(" claude pane, must not delete the selection:")
        case("N1 no selection", base, None, BS, "alpha bravo charli", want_bytes=b"\x7f")
        case("N2 selection on the conversation", base, "reply", BS, "alpha bravo charli",
             want_bytes=b"\x7f", row_has="not the input")
        stuck.write_text("1", encoding="ascii")
        # the job gives up after 2.5 s (cut::DEADLINE)
        case("N3 caret does not move", base, "bravo", BS, base, want_no_delete=True, wait=3.2)
        notice = nest.screen_has("\u6d88\u3057\u3066\u3044\u307e\u305b\u3093")  # "keshiteimasen"
        record("N3 notice on the status bar", notice, "shown" if notice else "missing")
        case("N4 caret does not move + Ctrl+X", base, "bravo", CTRL_X, base,
             want_no_delete=True, clip="bravo", wait=3.2)
        stuck.unlink()
        # Ctrl+C twice within 800 ms: the pane becomes cmd.exe. Start the stub from its prompt.
        nest.write(CTRL_C, 0.2)
        nest.write(CTRL_C, 2.5)
        nest.write('set CUT_LOG=%CUT_SHELL_LOG%&& node "%CUT_STUB%"', 0.8)
        nest.write("\r")
        shell_started = wait_for(shell_log, 20)
        print(" shell pane (Ctrl+C twice, the stub started from cmd.exe):")
        if shell_started:
            time.sleep(1.5)
            case("N5 shell pane", base, "bravo", BS, "alpha bravo charli", want_bytes=b"\x7f",
                 path=shell_log)
        else:
            record("N5 shell pane", False, "the stub did not start")
    finally:
        try:
            proc.terminate(force=True)
        except Exception:
            pass
        if clip_ok:
            if clip_kind == "TEXT":
                clip_set(clip_saved)
            else:
                clip_clear()
    time.sleep(0.5)
    restored = clip_state()[1] == clip_saved if clip_kind == "TEXT" else True
    print(f"ccnest: {EXE}")
    print(f"clipboard: {clip_kind.lower()}, " + ("put back" if restored else "NOT put back"))
    shutil.rmtree(work, ignore_errors=True)
    fails = sum(1 for _, ok, _ in results if not ok) + (0 if restored else 1)
    print("PASS" if fails == 0 else f"FAIL ({fails})")
    return 0 if fails == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
