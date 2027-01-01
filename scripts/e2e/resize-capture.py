"""Record the raw bytes a pane receives while its size changes (no window, no focus).

Why: when the window is made smaller, the same text can show up twice in a pane. The fix
depends on who sends what after a resize: ConPTY (repaint) or Claude Code (rewrite). This
script only records; it checks nothing except that every scene produced bytes.

Scenes (each starts a disposable process on its own ConPTY, pywinpty):
  fake    a disposable ccnest with a fake claude that prints 60 numbered long rows (Japanese
          mixed in) once and then never writes again, so everything after a resize comes from
          ConPTY. Five runs, one change each: cols / rows / both, each smaller and back, then
          short-rows (only 8 rows printed, the screen is not full) and alt (alternate screen).
  real    a disposable ccnest with the real claude (-> sonnet, --safe-mode): one answer of 40
          numbered long Japanese rows, then cols / rows / both, smaller and back, then Ctrl+O.
  drag    like real, but the size changes the way a dragged window edge does: 5 columns (then
          2 rows) every 80 ms, smaller and back.
  direct  the real claude on the ConPTY without ccnest, same prompt and same steps. pywinpty
          brings its own conpty.dll + OpenConsole.exe (the host Windows Terminal is built
          from), ccnest uses the one in Windows: two hosts, same child.

Output, per run, in --out:
  <name>.bin          what the pane received (CCNEST_PTY_DUMP=<path>)
  <name>.bin.events   "<bytes in .bin when the size was sent> resize <rows>x<cols>"
  <name>.steps.txt    "<bytes> <what this script did>"

run: uv run --no-project --with pywinpty --with psutil python scripts/e2e/resize-capture.py
         [--scene fake,real,drag,direct] [--exe path] [--out dir]
The real scenes cost one turn each. mask() blanks what the banner and the footer of the real
claude tell about this PC (folder, plan, number of agents, user name) with the same number of
bytes, so the offsets stay right. Still read a recording before it goes anywhere: a new version
of claude may show something else. It never touches the user's ccnest.
ASCII only: characters are written as code points.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import sys
import tempfile
import threading
import time
from pathlib import Path

import psutil  # type: ignore
from winpty import PtyProcess  # type: ignore

ROOT = Path(__file__).resolve().parents[2]
BIG = (40, 140)
NARROW = (40, 90)
LOW = (24, 140)
SMALL = (24, 90)
SETTLE = 3.0

STUB = r"""
const rows = Number(process.env.STUB_ROWS || 60);
const jp = '\u65e5\u672c\u8a9e\u306e\u6587\u5b57\u304c\u7a93\u306e\u5e45\u3067\u6298\u308a\u8fd4\u3059\u304b\u3092\u898b\u308b\u884c ';
let out = process.env.STUB_ALT ? '\x1b[?1049h\x1b[H' : '';
for (let i = 1; i <= rows; i++) {
  const n = String(i).padStart(2, '0');
  // odd rows: about 118 columns (one row at 138, two at 88). even rows: about 200 columns.
  out += `L${n} ` + jp.repeat(i % 2 ? 2 : 4) + 'abcdefghij' + ` END${n}\r\n`;
}
process.stdin.setRawMode(true);
process.stdin.resume();
process.stdout.write(out + 'READY');
"""

# "No tools. Write 40 numbered rows, one sentence each, 80 to 100 Japanese characters, no blank
# rows, no heading, nothing before or after. Start each with the number in black brackets."
PROMPT = (
    "\u30c4\u30fc\u30eb\u306f\u4f7f\u308f\u305a\u3001\u67b6\u7a7a\u306e\u6e2f\u753a\u306e\u98a8\u666f\u306b\u3064\u3044\u3066"
    "\u3010\u0030\u0031\u3011\u304b\u3089\u3010\u0034\u0030\u3011\u307e\u3067\u756a\u53f7\u3092\u4ed8\u3051\u3066"
    "\u0034\u0030\u884c\u66f8\u3044\u3066\u304f\u3060\u3055\u3044\u3002\u0031\u884c\u306f\u0038\u0030\u301c\u0031\u0030\u0030\u6587\u5b57\u306e"
    "\u65e5\u672c\u8a9e\u306e\u0031\u6587\u3067\u3001\u884c\u306e\u9593\u306b\u7a7a\u884c\u306f\u5165\u308c\u305a\u3001"
    "\u524d\u7f6e\u304d\u3082\u7de0\u3081\u3082\u898b\u51fa\u3057\u3082\u66f8\u304b\u306a\u3044\u3067\u304f\u3060\u3055\u3044\u3002"
)
LAST_ROW = "\u301040\u3011"


def clean_env(work: Path, model: str) -> dict[str, str]:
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
            "WORKLOG_OFF": "1",
            "ANTHROPIC_MODEL": model,
            "CCNEST_JP_TITLE": "off",
            "CCNEST_AUTO_GROUP": "off",
            "CCNEST_AUTO_ORCHESTRATOR": "off",
            "CCNEST_WINDOW_STATE": "off",
            "CCNEST_SIDEBAR": "off",
            "CCNEST_USAGE": "off",
            "CCNEST_UI_PREFS": str(work / "ui.json"),
            "CCNEST_TAB_PARENT": str(work / "tab-parent.json"),
            "CCNEST_TAB_NAMES": str(work / "tab-names.json"),
            "CCNEST_TAB_GROUPS": str(work / "tab-groups.json"),
            "CCNEST_TAB_HOLDS": str(work / "tab-holds.json"),
            "CCNEST_JP_TITLES": str(work / "jp-titles.json"),
            "CCNEST_SENDS_LOG": str(work / "sends.log"),
            # The real claude asks before it does anything (and it is told to use no tools).
            "CCNEST_CLAUDE_PERMISSION_MODE": "default",
            "CCNEST_CLAUDE_NO_SKIP_PERMISSIONS": "1",
        }
    )
    return env


class Run:
    """One disposable process on its own ConPTY."""

    def __init__(self, argv: list[str], cwd: Path, env: dict[str, str], dump: Path, direct: bool):
        self.dump = dump
        self.direct = direct
        self.steps: list[str] = []
        self.proc = PtyProcess.spawn(argv, cwd=str(cwd), env=env, dimensions=BIG)
        self.root = psutil.Process(self.proc.pid)
        self.last_output = time.time()
        if direct:
            dump.write_bytes(b"")
        threading.Thread(target=self._pump, daemon=True).start()

    def _pump(self) -> None:
        try:
            while True:
                text = self.proc.read(65536)
                if not text:
                    continue
                self.last_output = time.time()
                if self.direct:
                    with self.dump.open("ab") as f:
                        f.write(text.encode("utf-8"))
                    # A terminal answers these; the host waits for it at the start.
                    if "\x1b[c" in text:
                        self.proc.write("\x1b[?61;4;6;7;14;21;22;23;24;28;32;42c")
                    if "\x1b[6n" in text:
                        self.proc.write("\x1b[1;1R")
        except Exception:  # EOF
            pass

    def size(self) -> int:
        return self.dump.stat().st_size if self.dump.exists() else 0

    def text(self) -> str:
        return self.dump.read_bytes().decode("utf-8", "replace") if self.dump.exists() else ""

    def note(self, what: str) -> None:
        self.steps.append(f"{self.size()} {what}")

    def resize(self, size: tuple[int, int], label: str, settle: float = SETTLE) -> None:
        self.note(f"{label} -> outer {size[0]}x{size[1]}")
        if self.direct:
            with Path(f"{self.dump}.events").open("a", encoding="ascii", newline="\n") as f:
                f.write(f"{self.size()} resize {size[0]}x{size[1]}\n")
        self.proc.setwinsize(*size)
        time.sleep(settle)

    def wait(self, cond, sec: float) -> bool:
        deadline = time.time() + sec
        while time.time() < deadline:
            if cond():
                return True
            time.sleep(0.3)
        return False

    def quiet(self, sec: float) -> bool:
        """The dump has not grown for `sec` seconds."""
        a = self.size()
        time.sleep(sec)
        return self.size() == a

    def close(self) -> int:
        """Stop this process and its children only. Returns how many are left."""
        try:
            family = [self.root, *self.root.children(recursive=True)]
        except psutil.NoSuchProcess:
            family = []
        for p in family:  # psutil checks the start time, so a reused pid is never hit
            try:
                p.kill()
            except psutil.NoSuchProcess:
                pass
        _, alive = psutil.wait_procs(family, timeout=5)
        self.dump.with_suffix(".steps.txt").write_text("\n".join(self.steps) + "\n", encoding="utf-8")
        return len(alive)


def steps_all(run: Run) -> None:
    run.resize(NARROW, "cols smaller")
    run.resize(BIG, "cols back")
    run.resize(LOW, "rows smaller")
    run.resize(BIG, "rows back")
    run.resize(SMALL, "both smaller")
    run.resize(BIG, "both back")


def steps_drag(run: Run) -> None:
    rows, cols = BIG
    small = [(rows, c) for c in range(cols - 5, NARROW[1] - 1, -5)]
    low = [(r, cols) for r in range(rows - 2, LOW[0] - 1, -2)]
    for path in (small, [*reversed(small[:-1]), BIG], low, [*reversed(low[:-1]), BIG]):
        for size in path:
            run.resize(size, "drag", settle=0.08)
        time.sleep(SETTLE)
        run.note("drag stopped")


FAKE = {
    "fake-cols": (NARROW, {}),
    "fake-rows": (LOW, {}),
    "fake-both": (SMALL, {}),
    "fake-short-rows": ((14, 140), {"STUB_ROWS": "8"}),
    "fake-alt": (SMALL, {"STUB_ALT": "1", "STUB_ROWS": "20"}),
}


def fake(exe: Path, out: Path, work: Path) -> int:
    fails = 0
    stub = work / "stub.js"
    stub.write_text(STUB, encoding="ascii")
    shim = work / "claude-shim.cmd"
    shim.write_text(f'@echo off\r\ntitle claude\r\nnode "{stub}"\r\n', encoding="ascii", newline="")
    for name, (small, extra) in FAKE.items():
        dump = out / f"{name}.bin"
        env = clean_env(work, "none")
        env.update({"CCNEST_CLAUDE_BIN": str(shim), "CCNEST_PTY_DUMP": str(dump), **extra})
        run = Run([str(exe), str(work)], work, env, dump, direct=False)
        try:
            ok = run.wait(lambda: "READY" in run.text(), 30)
            time.sleep(2)
            run.note("ready")
            run.resize(small, "smaller")
            run.resize(BIG, "back")
            run.note("end")
        finally:
            left = run.close()
        fails += 0 if ok and left == 0 else 1
        print(f"  {'ok  ' if ok else 'FAIL'} {name}: {dump.stat().st_size if dump.exists() else 0} bytes, processes left {left}")
    return fails


def real(exe: Path, out: Path, work: Path, name: str, model: str) -> int:
    direct = name == "direct"
    claude = shutil.which("claude")
    if not claude:
        print("  FAIL no claude on PATH")
        return 1
    dump = out / f"{name}.bin"
    env = clean_env(work, model)
    flags = ["--safe-mode", "--setting-sources", "project", "--strict-mcp-config"]
    if direct:
        # What ccnest gives its panes: the classic (main screen) renderer.
        env["CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN"] = "1"
        env.update({"TERM": "xterm-256color", "COLORTERM": "truecolor", "FORCE_COLOR": "1"})
        argv = [claude, *flags]
    else:
        shim = work / "claude-shim.cmd"
        shim.write_text(f'@echo off\r\n"{claude}" %* {" ".join(flags)}\r\n', encoding="ascii", newline="")
        env.update({"CCNEST_CLAUDE_BIN": str(shim), "CCNEST_PTY_DUMP": str(dump)})
        argv = [str(exe), str(work)]
    run = Run(argv, work, env, dump, direct)
    ok = False
    try:
        if not run.wait(lambda: "\u276f" in run.text() or "trust" in run.text().lower(), 60):
            print(f"  FAIL {name}: no prompt in 60 s")
            return 1
        time.sleep(4)
        if re.search(r"trust\s*(this|the files)", re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", " ", run.text()), re.I):
            print(f"  FAIL {name}: the trust dialog is shown in {work} (not accepted by this script)")
            return 1
        run.note("prompt sent")
        run.proc.write(PROMPT)
        time.sleep(1.5)
        sent_at = run.size()
        run.proc.write("\r")
        ok = run.wait(lambda: LAST_ROW in run.dump.read_bytes()[sent_at + 2000 :].decode("utf-8", "replace"), 180)
        ok = ok and run.wait(lambda: run.quiet(5), 60)
        run.note("answer finished" if ok else "answer NOT finished")
        if ok:
            (steps_drag if name == "drag" else steps_all)(run)
            run.note("Ctrl+O")
            run.proc.write("\x0f")
            time.sleep(4)
            run.note("end")
    finally:
        left = run.close()
        drop_transcript(work)
        if dump.exists():
            dump.write_bytes(mask(dump.read_bytes()))
    print(f"  {'ok  ' if ok else 'FAIL'} {name}: {run.size()} bytes, processes left {left}")
    return 0 if ok and left == 0 else 1


def mask(data: bytes) -> bytes:
    """Same length, same columns (every replaced text is ASCII)."""

    def x(m: re.Match[bytes]) -> bytes:
        return m[1] + b"x" * len(m[2])

    gap = rb"(?:\x1b\[\d*[CG]| )"
    out = re.sub(rb"((?:~|[A-Z]:)\\)([^\x1b\r\n ]*resize-capture-\w+)", x, data)
    out = re.sub(rb"(\xc2\xb7" + gap + rb"Claude" + gap + rb")(\w+)", x, out)
    out = re.sub(rb"\d(?=\d*" + gap + rb"agents)", b"0", out)
    user = os.environ.get("USERNAME", "").encode()
    if user:
        out = re.sub(rb"(?i)()(" + re.escape(user) + rb")", x, out)
    assert len(out) == len(data)
    return out


def drop_transcript(work: Path) -> None:
    """The conversation log of this throw-away folder (its name is unique to this run)."""
    enc = "".join(c if c.isascii() and c.isalnum() else "-" for c in str(work))
    base = Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude") / "projects"
    if "resize-capture-" in enc:
        shutil.rmtree(base / enc, ignore_errors=True)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--scene", default="fake")
    ap.add_argument("--exe", type=Path, default=ROOT / "target" / "release" / "ccnest.exe")
    ap.add_argument("--out", type=Path, default=ROOT / "target" / "resize-capture")
    ap.add_argument("--model", default="sonnet")
    a = ap.parse_args()
    exe, out = a.exe.resolve(), a.out.resolve()
    if not exe.exists():
        print(f"no exe: {exe}")
        return 2
    out.mkdir(parents=True, exist_ok=True)
    fails = 0
    for scene in a.scene.split(","):
        for old in out.glob(f"{scene}*"):
            old.unlink()
        # Under target/: claude already trusts this repository, a folder in %TEMP% would stop
        # at the trust dialog.
        work = Path(tempfile.mkdtemp(prefix="resize-capture-", dir=ROOT / "target"))
        try:
            print(f"{scene}:")
            if scene == "fake":
                fails += fake(exe, out, work)
            else:
                fails += real(exe, out, work, scene, a.model)
        finally:
            shutil.rmtree(work, ignore_errors=True)
    print("PASS" if fails == 0 else f"FAIL ({fails})")
    return 0 if fails == 0 else 1


if __name__ == "__main__":
    sys.exit(main())


# Version History
# ver0.1 - 2027-01-01 - New: records the bytes of a pane around a resize (fake claude / real
#                       claude in ccnest / real claude without ccnest), for the scrollback
#                       reflow work. Uses the .events file CCNEST_PTY_DUMP=<path> now writes.
