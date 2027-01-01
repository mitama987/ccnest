"""Long rows are folded again when a pane changes its width - check on the real binary.

Starts a disposable ccnest on its own ConPTY (pywinpty: no window, no focus) with a fake claude
that prints L01..L60 once (Japanese mixed in, ENDnn at the end of each row, both parities, so a
wide character meets the last column at any width) and then stays silent. After every change of
the size the pane is scrolled to the top with the mouse wheel and read down to the bottom, so
the checks see the whole scrollback the way a user does.

Scenes (each: smaller, then back):
  cols     the window gets narrower            rows   the window gets lower
  split    Ctrl+D, then Ctrl+W                 sidebar  the sidebar's border is dragged
  sleep    the tab is on hold (Alt+C: its claude is stopped, nobody repaints), then cols
Checks (numbers of the plan):
  1  before any change: all rows are there, exactly once
  2  smaller: END07 is on the row below L07, and every row can be read to its end
  3  every row ever shown has the frame in its left and right column
  4  L01..L60 and END01..END60 are there exactly once
  5  back: L07..END07 is one row again, no blank mixed in; the same for every row that fits
     (one row may stay split: the one across the top of the screen, see
     .docs/resize-capture-2027-01.md)
  6  4 after the rows scene      7  2 and 5 after the sleep scene
"Exactly once" is asked from the fake claude only: the real one prints rows again by itself.

  real     (not in the default list, costs one turn) the real claude (sonnet, --safe-mode): 40
           numbered long Japanese rows; counts how often each number is shown, whether each
           row can be read to its end (compared with the answer in the session log) and the frame.

run: uv run --no-project --with pywinpty --with psutil --with pyte python
         scripts/e2e/scrollback-reflow.py [--scene cols,rows,...] [--exe path] [--dump dir]
--dump writes what was read (rows, and every cell of every view with its colours) as json.
exit 0 = PASS. It never touches the user's ccnest (own process, own files; stops by pid).
ASCII only: characters are written as code points.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import re
import shutil
import sys
import tempfile
import threading
import time
from pathlib import Path

import psutil  # type: ignore
import pyte  # type: ignore
from winpty import PtyProcess  # type: ignore

ROOT = Path(__file__).resolve().parents[2]
_spec = importlib.util.spec_from_file_location("resize_capture", Path(__file__).with_name("resize-capture.py"))
assert _spec and _spec.loader
rc = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(rc)

BIG = (40, 140)
NARROW = (40, 90)
LOW = (20, 140)
REAL_BIG = (40, 147)  # the pane is 2 columns narrower than the window
REAL_NARROW = (40, 92)
COUNT = 60
JP = (
    "\u65e5\u672c\u8a9e\u306e\u6587\u5b57\u304c\u7a93\u306e\u5e45\u3067\u6298\u308a\u8fd4\u3059"
    "\u304b\u3092\u898b\u308b\u884c "
)
TOP_LEFT, TOP_RIGHT = "\u250c\u256d\u250f\u2554", "\u2510\u256e\u2513\u2557"
BOTTOM_LEFT, SIDE = "\u2514\u2570\u2517\u255a", "\u2502\u2503\u2551"


def line(i: int) -> str:
    """Odd: about 105 columns (1 row at 138, 2 at 88). Even: about 185 (2 and 3 rows).
    The x put a wide character across the last column: L07 at 88, L02 at 88, L04 at 138."""
    return f"L{i:02} " + "x" * (0, 1, 1, 4)[i % 4] + JP * (2 if i % 2 else 4) + f"abcdefghij END{i:02}"


# An idle screen of Claude Code under the rows: ccnest stops a tab on hold only if it sees one.
BOX = ["", "\u2500" * 60, "\u276f ", "\u2500" * 60, "  plan mode on (shift+tab to cycle)"]
STUB = r"""
const fs = require('fs');
process.stdin.setRawMode(true);
process.stdin.resume();
process.stdout.write(fs.readFileSync(process.env.STUB_TEXT, 'utf8'));
"""


class Nest:
    """A disposable ccnest and its screen."""

    def __init__(self, exe: Path, work: Path, env: dict[str, str], size: tuple[int, int]):
        self.scr = pyte.Screen(size[1], size[0])
        self.stream = pyte.Stream(self.scr)
        self.lock = threading.Lock()
        self.last = time.time()
        self.views: list[dict] = []
        self.bad_frame: list[str] = []
        self.frame_rows = 0
        self.proc = PtyProcess.spawn([str(exe), str(work)], cwd=str(work), env=env, dimensions=size)
        self.root = psutil.Process(self.proc.pid)
        threading.Thread(target=self._pump, daemon=True).start()

    def _pump(self) -> None:
        try:
            while True:
                text = self.proc.read(65536)
                if text:
                    with self.lock:
                        self.stream.feed(text)
                        self.last = time.time()
        except Exception:  # EOF
            pass

    def write(self, text: str, wait: float = 0.0) -> None:
        self.proc.write(text)
        time.sleep(wait)

    def resize(self, size: tuple[int, int], settle: float = 3.0) -> None:
        with self.lock:
            self.scr.resize(*size)
        self.proc.setwinsize(*size)
        time.sleep(settle)

    def cells(self) -> list[list]:
        with self.lock:
            return [[self.scr.buffer[y][x] for x in range(self.scr.columns)] for y in range(self.scr.lines)]

    def text(self) -> str:
        with self.lock:
            return "\n".join(self.scr.display)

    def frames(self, cells: list[list]) -> list[tuple[int, int, int, int]]:
        """(left, top, right, bottom) of every frame which starts on the highest frame row."""
        for y, row in enumerate(cells):
            lefts = [x for x, c in enumerate(row) if c.data and c.data in TOP_LEFT]
            rights = [x for x, c in enumerate(row) if c.data and c.data in TOP_RIGHT]
            if lefts and len(lefts) == len(rights):
                out = []
                for a, b in zip(lefts, rights):
                    bottom = next(
                        (v for v in range(y + 1, len(cells)) if cells[v][a].data and cells[v][a].data in BOTTOM_LEFT), 0
                    )
                    out.append((a, y, b, bottom))
                return out
        return []

    def view(self, pane: int) -> tuple[list[str], list[list], tuple[int, int, int, int]]:
        """The rows inside a pane's frame, once the screen has been quiet for a moment."""
        deadline = time.time() + 10
        while time.time() - self.last < 0.25 and time.time() < deadline:
            time.sleep(0.05)
        cells = self.cells()
        frames = self.frames(cells)
        if not frames:
            raise RuntimeError("no frame on the screen:\n" + self.text())
        a, t, b, bottom = frames[pane]
        return ["".join(c.data for c in cells[y][a + 1 : b]).rstrip() for y in range(t + 1, bottom)], cells, frames[pane]

    def wheel(self, pane: int, notches: int) -> None:
        a, t, b, bottom = self.frames(self.cells())[pane]
        button = 64 if notches > 0 else 65
        self.write(f"\x1b[<{button};{(a + b) // 2 + 1};{(t + bottom) // 2 + 1}M" * abs(notches), 0.25)

    def read_all(self, pane: int, label: str) -> list[str]:
        """Everything the pane holds, from the top of the scrollback to the last row."""

        def look() -> list[str]:
            rows, cells, (a, t, b, bottom) = self.view(pane)
            for y in range(t + 1, bottom):
                if not all(cells[y][x].data and cells[y][x].data in SIDE for x in (a, b)):
                    self.bad_frame.append(f"{label}: {rows[y - t - 1]}")
            self.frame_rows += bottom - t - 1
            self.views.append({"label": label, "pane": [a, t, b, bottom], "rows": rows, "cells": cells})
            return rows

        before = None
        while (now := self.view(pane)[0]) != before:
            before = now
            self.wheel(pane, 30)
        prev = look()
        out = list(prev)
        while True:
            step = max(1, len(prev) // 6)  # 3 rows a notch: about half a screen
            self.wheel(pane, -step)
            for _ in range(20):
                new = self.view(pane)[0]
                n = len(new)
                shift = next((s for s in (0, *range(min(3 * step, n - 1), 0, -1)) if prev[s:] == new[: n - s]), None)
                if shift is not None:
                    break
                time.sleep(0.2)
            else:
                # The real claude may change a row of its footer between two looks.
                def same(s: int) -> float:
                    return sum(x == y for x, y in zip(prev[s:], new)) / (n - s)

                shift = max(range(min(3 * step, n - 1), -1, -1), key=same)
                if same(shift) < 0.8:
                    raise RuntimeError("two views do not fit together")
            if shift == 0:
                return out
            prev = look()
            out += prev[n - shift :]

    def close(self) -> int:
        """Stop this process and its children only. Returns how many are left."""
        try:
            family = [self.root, *self.root.children(recursive=True)]
        except psutil.NoSuchProcess:
            family = []
        for p in family:
            try:
                p.kill()
            except psutil.NoSuchProcess:
                pass
        return len(psutil.wait_procs(family, timeout=5)[1])


class Result:
    def __init__(self) -> None:
        self.fails = 0

    def check(self, ok: bool, what: str, detail: str = "") -> None:
        self.fails += not ok
        print(f"    {'ok  ' if ok else 'FAIL'} {what}" + (f": {detail}" if detail else ""))


def squeeze(text: str) -> str:
    return text.replace(" ", "")


def numbers(ns: list[int]) -> str:
    return ",".join(f"{n:02}" for n in ns) or "none"


def check_once(r: Result, no: str, rows: list[str]) -> None:
    text = "\n".join(rows)
    wrong = []
    for i in range(1, COUNT + 1):
        a, b = len(re.findall(rf"L{i:02} ", text)), text.count(f"END{i:02}")
        if (a, b) != (1, 1):
            wrong.append(f"L{i:02} x{a} END{i:02} x{b}")
    r.check(not wrong, f"({no}) every Lnn and ENDnn exactly once", f"{len(wrong)} wrong: {'; '.join(wrong[:6])}" if wrong else "")


def check_small(r: Result, no: str, rows: list[str]) -> None:
    at = [y for y, row in enumerate(rows) if row.startswith("L07 ")]
    ok = len(at) == 1 and "END07" not in rows[at[0]] and "END07" in rows[at[0] + 1]
    r.check(ok, f"({no}) END07 is on the row below L07")
    check_text(r, no, rows)


def check_text(r: Result, no: str, rows: list[str]) -> None:
    joined = squeeze("".join(rows))
    cut = [i for i in range(1, COUNT + 1) if squeeze(line(i)) not in joined]
    r.check(not cut, f"({no}) every row can be read to its end", f"cut: {numbers(cut)}" if cut else "")


def check_back(r: Result, no: str, rows: list[str], width: int) -> None:
    r.check(rows.count(line(7)) == 1, f"({no}) L07 .. END07 is one row again")
    split = [i for i in range(1, COUNT + 1, 2) if rc_width(line(i)) <= width and line(i) not in rows]
    r.check(len(split) <= 1, f"({no}) the same for every row that fits (one may stay split)", f"split: {numbers(split)}")
    check_text(r, no, rows)


def rc_width(text: str) -> int:
    return sum(2 if ord(c) >= 0x1100 else 1 for c in text)


def start_fake(exe: Path, work: Path, box: bool, sidebar: bool) -> Nest:
    (work / "stub.js").write_text(STUB, encoding="ascii")
    text = "\r\n".join([line(i) for i in range(1, COUNT + 1)] + (BOX if box else ["READY"]))
    (work / "text.txt").write_text(text, encoding="utf-8", newline="")
    shim = work / "claude-shim.cmd"
    shim.write_text(f'@echo off\r\ntitle claude\r\nnode "{work / "stub.js"}"\r\n', encoding="ascii", newline="")
    env = rc.clean_env(work, "none")
    env.update({"CCNEST_CLAUDE_BIN": str(shim), "STUB_TEXT": str(work / "text.txt")})
    if sidebar:
        del env["CCNEST_SIDEBAR"]
    nest = Nest(exe, work, env, BIG)
    deadline = time.time() + 30
    while f"END{COUNT}" not in nest.text():
        if time.time() > deadline:
            nest.close()
            raise RuntimeError("the fake claude did not start")
        time.sleep(0.2)
    time.sleep(2)
    return nest


def drag_sidebar(nest: Nest, to: int) -> None:
    x0, y = nest.frames(nest.cells())[0][2], 10
    nest.write(f"\x1b[<0;{x0 + 1};{y}M", 0.2)
    step = 1 if to > x0 else -1
    for x in range(x0 + step, to + step, step):
        nest.write(f"\x1b[<32;{x + 1};{y}M", 0.02)
    nest.write(f"\x1b[<0;{to + 1};{y}m", 3)


def fake(exe: Path, work: Path, scene: str, r: Result, reads: dict) -> Nest:
    nest = start_fake(exe, work, box=scene == "sleep", sidebar=scene == "sidebar")
    pane = 1 if scene == "sidebar" else 0
    try:
        full = nest.view(pane)[2]
        if scene == "sleep":
            nest.write("\x1bc", 3)  # Alt+C
            alive = [p.name() for p in nest.root.children(recursive=True) if p.name().lower() == "node.exe"]
            r.check(not alive, "the claude of the tab on hold is stopped")
        rows = reads[f"{scene}-start"] = nest.read_all(pane, f"{scene}-start")
        print("   start:")
        check_text(r, "1", rows)
        check_once(r, "1", rows)
        if scene in ("cols", "sleep"):
            nest.resize(NARROW)
        elif scene == "rows":
            nest.resize(LOW)
        elif scene == "split":
            nest.write("\x04", 5)  # Ctrl+D
        else:
            side = nest.frames(nest.cells())[0][2]
            drag_sidebar(nest, side + 40)
        a, t, b, bottom = nest.view(pane)[2]
        print(f"   smaller: the pane is {bottom - t - 1}x{b - a - 1} (was {full[3] - full[1] - 1}x{full[2] - full[0] - 1})")
        r.check((b - a, bottom - t) != (full[2] - full[0], full[3] - full[1]), "the pane got smaller")
        rows = reads[f"{scene}-small"] = nest.read_all(pane, f"{scene}-small")
        if scene == "rows":
            check_text(r, "6", rows)
            check_once(r, "6", rows)
        else:
            check_small(r, "7" if scene == "sleep" else "2", rows)
            check_once(r, "4", rows)
        if scene in ("cols", "sleep", "rows"):
            nest.resize(BIG)
        elif scene == "split":
            nest.write("\x17", 4)  # Ctrl+W closes the new pane (it has the focus)
        else:
            drag_sidebar(nest, side)
        a, t, b, bottom = nest.view(pane)[2]
        print(f"   back: the pane is {bottom - t - 1}x{b - a - 1}")
        r.check((a, t, b, bottom) == full, "the pane has its old size")
        rows = reads[f"{scene}-back"] = nest.read_all(pane, f"{scene}-back")
        check_back(r, {"sleep": "7", "rows": "6"}.get(scene, "5"), rows, b - a - 1)
        check_once(r, "6" if scene == "rows" else "4", rows)
    finally:
        left = nest.close()
    r.check(not nest.bad_frame, f"(3) the frame is whole on {nest.frame_rows} rows", "; ".join(nest.bad_frame[:3]))
    r.check(left == 0, "no process is left", str(left) if left else "")
    return nest


def answer_items(work: Path) -> dict[int, str]:
    """The numbered rows as the model wrote them, from the session log of this folder."""
    enc = "".join(c if c.isascii() and c.isalnum() else "-" for c in str(work))
    base = Path(rc.os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude") / "projects" / enc
    text = ""
    for log in base.glob("*.jsonl"):
        for row in log.read_text(encoding="utf-8").splitlines():
            d = json.loads(row)
            if d.get("type") == "assistant":
                text += "".join(c.get("text", "") for c in d["message"]["content"] if c.get("type") == "text") + "\n"
    return {int(m[1]): m[0].strip() for m in re.finditer(r"\u3010(\d\d)\u3011[^\n]*", text)}


def real(exe: Path, work: Path, r: Result, reads: dict, dump: Path | None) -> Nest:
    claude = shutil.which("claude")
    if not claude:
        raise RuntimeError("no claude on PATH")
    shim = work / "claude-shim.cmd"
    flags = "--safe-mode --setting-sources project --strict-mcp-config"
    shim.write_text(f'@echo off\r\n"{claude}" %* {flags}\r\n', encoding="ascii", newline="")
    env = rc.clean_env(work, "sonnet")
    env["CCNEST_CLAUDE_BIN"] = str(shim)
    if dump:
        env["CCNEST_PTY_DUMP"] = str(dump / "real.bin")
    nest = Nest(exe, work, env, REAL_BIG)

    def wait(cond, sec: float, what: str) -> None:
        deadline = time.time() + sec
        while not cond():
            if time.time() > deadline:
                raise RuntimeError(f"waited {sec:.0f} s for: {what}\n{nest.text()}")
            time.sleep(0.3)

    try:
        wait(lambda: "\u276f" in nest.text() or "trust" in nest.text().lower(), 60, "the prompt")
        time.sleep(4)
        if re.search(r"trust\s+(this|the files)", nest.text(), re.I):
            raise RuntimeError("the trust dialog is shown (this script does not accept it)")
        nest.write(rc.PROMPT, 1.5)
        nest.write("\r")
        wait(lambda: len(answer_items(work)) == 40, 240, "the answer in the session log")
        time.sleep(3)
        wait(lambda: time.time() - nest.last > 1.5, 30, "a quiet screen")
        want = answer_items(work)
        for label, size in (("wide", None), ("narrow", REAL_NARROW), ("wide-again", REAL_BIG)):
            if size:
                nest.resize(size, 4)
            a, t, b, bottom = nest.view(0)[2]
            rows = reads[f"real-{label}"] = nest.read_all(0, f"real-{label}")
            print(f"   {label}: the pane is {bottom - t - 1}x{b - a - 1}, {len(rows)} rows")
            text, joined = "\n".join(rows), squeeze("".join(rows))
            cut = [n for n, item in want.items() if squeeze(item) not in joined]
            r.check(not cut, "(a) every row can be read to its end", f"cut: {numbers(cut)}" if cut else "")
            times: dict[int, list[int]] = {}
            for n in range(1, 41):
                times.setdefault(text.count(f"\u3010{n:02}\u3011"), []).append(n)
            r.check(0 not in times, "(c) how often each number is shown", "; ".join(f"x{k}: {numbers(v)}" for k, v in sorted(times.items())))
        reads["real-answer"] = [want[n] for n in sorted(want)]
    finally:
        left = nest.close()
        rc.drop_transcript(work)
    r.check(not nest.bad_frame, f"(b) the frame is whole on {nest.frame_rows} rows", "; ".join(nest.bad_frame[:3]))
    r.check(left == 0, "no process is left", str(left) if left else "")
    return nest


def save(dump: Path, scene: str, nest: Nest, reads: dict) -> None:
    for v in nest.views:
        v["cells"] = [[[c.data, c.fg, c.bg, c.bold, c.reverse] for c in row] for row in v["cells"]]
    (dump / f"{scene}.json").write_text(json.dumps({"reads": reads, "views": nest.views}, ensure_ascii=False), encoding="utf-8")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--scene", default="cols,split,sidebar,rows,sleep")
    ap.add_argument("--exe", type=Path, default=ROOT / "target" / "release" / "ccnest.exe")
    ap.add_argument("--dump", type=Path)
    a = ap.parse_args()
    exe = a.exe.resolve()
    if not exe.exists():
        print(f"no exe: {exe}")
        return 2
    dump = a.dump.resolve() if a.dump else None
    if dump:
        dump.mkdir(parents=True, exist_ok=True)
    fails = 0
    for scene in a.scene.split(","):
        # Under target/: claude already trusts this repository. The name is what
        # drop_transcript of resize-capture.py looks for.
        (ROOT / "target").mkdir(exist_ok=True)
        work = Path(tempfile.mkdtemp(prefix="resize-capture-reflow-", dir=ROOT / "target"))
        print(f"{scene}:")
        r, reads = Result(), {}
        try:
            nest = real(exe, work, r, reads, dump) if scene == "real" else fake(exe, work, scene, r, reads)
            if dump:
                save(dump, scene, nest, reads)
        except RuntimeError as e:
            r.check(False, scene, str(e))
        finally:
            shutil.rmtree(work, ignore_errors=True)
        fails += r.fails
    print("PASS" if fails == 0 else f"FAIL ({fails})")
    return 0 if fails == 0 else 1


if __name__ == "__main__":
    sys.exit(main())


# Version History
# ver0.1 - 2027-01-01 - New: E2E of the scrollback reflow (window narrower / lower, split,
#                       sidebar drag, tab on hold) with a fake claude, and the real claude once.
