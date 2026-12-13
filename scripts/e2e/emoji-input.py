"""Emoji typed / pasted into a pane must reach the child (v0.1.73).

Windows Terminal hands IME text, emoji-panel picks and pastes to the console as text, and the
console turns every UTF-16 code unit into a key press AND a key release. crossterm 0.28.1
paired each half of a surrogate pair with its own release, so every character outside the
BMP (most emoji: U+1F602, U+1F7E2 ...) was dropped before ccnest saw it. The fork in
vendor/crossterm-0.28.1 (upstream fix 753a62d5) ignores the releases.

This starts a disposable ccnest on its own ConPTY (pywinpty: no window, no focus) with a fake
claude (emoji-input-stub.js) that logs the bytes it receives, writes the shapes below into the
ConPTY the way a terminal would, and checks what arrived:
  1. text with a non-BMP emoji            -> arrives once
  2. text with a BMP emoji (U+2728)       -> arrives once (worked before too)
  3. mixed text, emoji in the middle      -> nothing lost, order kept
  4. the same inside bracketed-paste marks
  5. win32-input-mode: presses only (what WM_CHAR from the emoji panel becomes)
  6. win32-input-mode: press+release per code unit
  7. win32-input-mode: both presses, then both releases -> once, not twice
  8. heart + variation selector, two emoji in a row, a CJK Ext-B kanji, a ZWJ family
  9. symbols Japanese text uses (arrow, star, kome, box drawing ...)

run: uv run --with pywinpty python scripts/e2e/emoji-input.py [path\\to\\ccnest.exe]
exit 0 = PASS. It never touches the user's ccnest or Windows Terminal (own process, own files).
ASCII only: characters are written as code points.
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

LAUGH = "\U0001F602"
SPARK = "\u2728"
HI, LO = 0xD83D, 0xDE02  # U+1F602 as UTF-16


def w32(uc: int, down: int) -> str:
    """One win32-input-mode key record: ESC [ Vk ; Sc ; Uc ; Kd ; Cs ; Rc _"""
    return f"\x1b[0;0;{uc};{down};0;1_"


CASES: list[tuple[str, str, str]] = [
    ("1 non-BMP emoji as text", LAUGH, LAUGH),
    ("2 BMP emoji as text", SPARK, SPARK),
    ("3 emoji inside text", f"ab{LAUGH}cd{SPARK}ef", f"ab{LAUGH}cd{SPARK}ef"),
    ("4 inside bracketed-paste marks", f"\x1b[200~xy{LAUGH}z{SPARK}w\x1b[201~", f"xy{LAUGH}z{SPARK}w"),
    ("5 win32 presses only", w32(HI, 1) + w32(LO, 1), LAUGH),
    ("6 win32 press+release per unit", w32(HI, 1) + w32(HI, 0) + w32(LO, 1) + w32(LO, 0), LAUGH),
    ("7 win32 presses then releases", w32(HI, 1) + w32(LO, 1) + w32(HI, 0) + w32(LO, 0), LAUGH),
    (
        "8 heart+VS16, two emoji, Ext-B kanji, ZWJ family",
        "\u2764\uFE0F\U0001F7E2\U0001F7E8\U00020BB7\U0001F468\u200D\U0001F469\u200D\U0001F467",
        "\u2764\uFE0F\U0001F7E2\U0001F7E8\U00020BB7\U0001F468\u200D\U0001F469\u200D\U0001F467",
    ),
    (
        "9 symbols",
        "\u2192\u2605\u203b\u25a0\u25bc\u2026\u2460\u2014\u00e9\u2500",
        "\u2192\u2605\u203b\u25a0\u25bc\u2026\u2460\u2014\u00e9\u2500",
    ),
]


def esc(s: str) -> str:
    return s.encode("unicode_escape").decode("ascii")


def main() -> int:
    if not EXE.exists():
        print(f"no exe: {EXE}")
        return 2
    if shutil.which("node") is None:
        print("node is needed for the fake claude")
        return 2
    work = Path(tempfile.mkdtemp(prefix="ccnest-e2e-emoji-input-"))
    log = work / "child.log"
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
            "EMOJI_LOG": str(log),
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
    proc = PtyProcess.spawn([str(EXE), str(work)], cwd=str(work), env=env, dimensions=(30, 120))

    def pump() -> None:
        try:
            while proc.isalive():
                proc.read(65536)
        except Exception:  # EOF
            pass

    threading.Thread(target=pump, daemon=True).start()
    try:
        deadline = time.time() + 30
        while time.time() < deadline and not log.exists():
            time.sleep(0.2)
        if not log.exists():
            print("FAIL: the fake claude did not start")
            return 1
        time.sleep(1.5)  # raw mode + the input pump
        for i, (_, data, _) in enumerate(CASES):
            proc.write(f"<{i}>")
            time.sleep(0.4)
            proc.write(data)
            time.sleep(1.0)
        proc.write(f"<{len(CASES)}>")
        time.sleep(1.5)
    finally:
        try:
            proc.terminate(force=True)
        except Exception:
            pass
    time.sleep(0.5)
    got = b"".join(
        bytes.fromhex(line[5:]) for line in log.read_text(encoding="ascii").splitlines() if line.startswith("DATA ")
    ).decode("utf-8", "replace")
    fails = 0
    print(f"ccnest: {EXE}")
    for i, (label, _, want) in enumerate(CASES):
        a, b = got.find(f"<{i}>"), got.find(f"<{i + 1}>")
        seg = got[a + len(f"<{i}>") : b] if a >= 0 and b > a else None
        ok = seg == want
        fails += 0 if ok else 1
        shown = "(marker missing)" if seg is None else esc(seg)
        print(f"  {'PASS' if ok else 'FAIL'}  {label}: got '{shown}'" + ("" if ok else f"  want '{esc(want)}'"))
    shutil.rmtree(work, ignore_errors=True)
    print("PASS" if fails == 0 else f"FAIL ({fails})")
    return 0 if fails == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
