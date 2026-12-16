"""Ctrl+Z undoes in a Claude pane, Ctrl+_ is 0x1f, a shell pane still gets Ctrl+Z (v0.1.75).

Claude Code's undo (chat:undo) is Ctrl+_ = byte 0x1f; it does nothing on Ctrl+Z (0x1a). So in
a pane where Claude runs ccnest sends Ctrl+Z as 0x1f. A shell pane (cmd, or a pane turned into
a shell with Ctrl+C twice) keeps getting 0x1a. Ctrl+_ itself used to arrive as the text "-":
crossterm hands 0x1f over as Char('-') + CONTROL|SHIFT and ccnest sent the character.

This starts a disposable ccnest on its own ConPTY (pywinpty: no window, no focus) with a fake
claude (emoji-input-stub.js, logs the bytes it receives). After Ctrl+C twice the pane runs the
real cmd.exe; the same stub is then started from that prompt with its own log, so the pane is a
shell pane to ccnest and what a program in it receives is observable. (ComSpec cannot point at
a fake: the .cmd shim of the fake claude itself is run through ComSpec.) Keys are written the
way Windows Terminal sends them (win32-input-mode key records) and as the raw byte:
  claude pane  C1 Ctrl+Z (key record)          -> 1f
               C2 Ctrl+Z (raw 0x1a)            -> 1f
               C3 Ctrl+Shift+- (key record)    -> 1f   (Ctrl+_ on a US / JP layout)
               C4 Ctrl+_ (raw 0x1f)            -> 1f
               C5 Ctrl+Shift+Z (key record)    -> 1a   (unchanged)
               C6 Ctrl+] (raw 0x1d)            -> 1d
  Ctrl+C twice -> the pane becomes cmd.exe, which starts the stub
  shell pane   S1 Ctrl+Z (key record)          -> 1a
               S2 Ctrl+Z (raw 0x1a)            -> 1a
               S3 Ctrl+_ (raw 0x1f)            -> 1f

run: uv run --with pywinpty python scripts/e2e/ctrl-z-undo.py [path\\to\\ccnest.exe]
exit 0 = PASS. It never touches the user's ccnest or Windows Terminal (own process, own files).
ASCII only.
"""

from __future__ import annotations

import os
import shutil
import sys
import tempfile
import threading
import time
from pathlib import Path

from winpty import PtyProcess  # type: ignore

ROOT = Path(__file__).resolve().parents[2]
EXE = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "target" / "release" / "ccnest.exe"
STUB = Path(__file__).resolve().parent / "emoji-input-stub.js"

CTRL, SHIFT = 8, 16


def key(vk: int, sc: int, uc: int, cs: int) -> str:
    """One key press + release in win32-input-mode: ESC [ Vk ; Sc ; Uc ; Kd ; Cs ; Rc _"""
    return f"\x1b[{vk};{sc};{uc};1;{cs};1_\x1b[{vk};{sc};{uc};0;{cs};1_"


CTRL_Z = key(0x5A, 0x2C, 0x1A, CTRL)
CTRL_SHIFT_Z = key(0x5A, 0x2C, 0x1A, CTRL | SHIFT)
CTRL_SHIFT_MINUS = key(0xBD, 0x0C, 0x1F, CTRL | SHIFT)
CTRL_C = key(0x43, 0x2E, 0x03, CTRL)

CLAUDE_CASES: list[tuple[str, str, bytes]] = [
    ("C1 Ctrl+Z (key record) -> undo", CTRL_Z, b"\x1f"),
    ("C2 Ctrl+Z (raw 0x1a) -> undo", "\x1a", b"\x1f"),
    ("C3 Ctrl+Shift+- (key record) -> 0x1f", CTRL_SHIFT_MINUS, b"\x1f"),
    ("C4 Ctrl+_ (raw 0x1f) -> 0x1f", "\x1f", b"\x1f"),
    ("C5 Ctrl+Shift+Z unchanged -> 0x1a", CTRL_SHIFT_Z, b"\x1a"),
    ("C6 Ctrl+] (raw 0x1d) -> 0x1d", "\x1d", b"\x1d"),
]
SHELL_CASES: list[tuple[str, str, bytes]] = [
    ("S1 Ctrl+Z (key record) -> 0x1a", CTRL_Z, b"\x1a"),
    ("S2 Ctrl+Z (raw 0x1a) -> 0x1a", "\x1a", b"\x1a"),
    ("S3 Ctrl+_ (raw 0x1f) -> 0x1f", "\x1f", b"\x1f"),
]


def read_log(path: Path) -> bytes:
    if not path.exists():
        return b""
    return b"".join(
        bytes.fromhex(line[5:])
        for line in path.read_text(encoding="ascii").splitlines()
        if line.startswith("DATA ")
    )


def wait_for(path: Path, seconds: float) -> bool:
    deadline = time.time() + seconds
    while time.time() < deadline and not path.exists():
        time.sleep(0.2)
    return path.exists()


def run_cases(proc: PtyProcess, tag: str, cases: list[tuple[str, str, bytes]]) -> None:
    for i, (_, data, _) in enumerate(cases):
        proc.write(f"<{tag}{i}>")
        time.sleep(0.4)
        proc.write(data)
        time.sleep(0.8)
    proc.write(f"<{tag}{len(cases)}>")
    time.sleep(1.0)


def check(got: bytes, tag: str, cases: list[tuple[str, str, bytes]]) -> int:
    fails = 0
    for i, (label, _, want) in enumerate(cases):
        a_mark, b_mark = f"<{tag}{i}>".encode(), f"<{tag}{i + 1}>".encode()
        a, b = got.find(a_mark), got.find(b_mark)
        seg = got[a + len(a_mark) : b] if a >= 0 and b > a else None
        ok = seg == want
        fails += 0 if ok else 1
        shown = "(marker missing)" if seg is None else seg.hex() or "(nothing)"
        print(f"  {'PASS' if ok else 'FAIL'}  {label}: got {shown}" + ("" if ok else f"  want {want.hex()}"))
    return fails


def main() -> int:
    if not EXE.exists():
        print(f"no exe: {EXE}")
        return 2
    if shutil.which("node") is None:
        print("node is needed for the fake claude")
        return 2
    work = Path(tempfile.mkdtemp(prefix="ccnest-e2e-ctrl-z-"))
    claude_log = work / "claude.log"
    shell_log = work / "shell.log"
    claude_shim = work / "claude-shim.cmd"
    claude_shim.write_text(f'@echo off\r\ntitle claude\r\nnode "{STUB}"\r\n', encoding="ascii", newline="")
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
            "EMOJI_LOG": str(claude_log),
            "CTRLZ_SHELL_LOG": str(shell_log),
            "CTRLZ_STUB": str(STUB),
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
            "CCNEST_CLAUDE_BIN": str(claude_shim),
        }
    )
    proc = PtyProcess.spawn([str(EXE), str(work)], cwd=str(work), env=env, dimensions=(30, 120))

    def pump() -> None:
        try:
            while proc.isalive():
                proc.read(65536)
        except Exception:  # EOF
            pass

    threading.Thread(target=pump, daemon=True).start()
    shell_started = False
    try:
        if not wait_for(claude_log, 30):
            print("FAIL: the fake claude did not start")
            return 1
        time.sleep(1.5)  # raw mode + the input pump
        run_cases(proc, "c", CLAUDE_CASES)
        # Ctrl+C twice within 800 ms: the pane becomes cmd.exe. Start the stub from its prompt
        # (typed, then Enter on its own so it is not taken for a paste).
        proc.write(CTRL_C)
        time.sleep(0.2)
        proc.write(CTRL_C)
        time.sleep(2.5)
        proc.write('set EMOJI_LOG=%CTRLZ_SHELL_LOG%&& node "%CTRLZ_STUB%"')
        time.sleep(0.8)
        proc.write("\r")
        shell_started = wait_for(shell_log, 20)
        if shell_started:
            time.sleep(1.5)
            run_cases(proc, "s", SHELL_CASES)
    finally:
        try:
            proc.terminate(force=True)
        except Exception:
            pass
    time.sleep(0.5)
    print(f"ccnest: {EXE}")
    print(" claude pane (fake claude):")
    fails = check(read_log(claude_log), "c", CLAUDE_CASES)
    print(" shell pane (Ctrl+C twice, the stub started from cmd.exe):")
    if shell_started:
        fails += check(read_log(shell_log), "s", SHELL_CASES)
    else:
        print("  FAIL  the stub did not start in the shell pane after Ctrl+C twice")
        fails += 1
    shutil.rmtree(work, ignore_errors=True)
    print("PASS" if fails == 0 else f"FAIL ({fails})")
    return 0 if fails == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
