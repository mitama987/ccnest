"""タブを案件ごとのグループに分ける文面を、ccnest と同じ呼び方で試す (開発用)。

src/claude/group.rs の SYSTEM_PROMPT を読み、実物のタブ (`%APPDATA%\\ccnest\\windows\\*.json`
の各タブ) を 1 本ずつ `claude -p --model haiku` (設定・CLAUDE.md・MCP・ツール無し) に渡す。
入力は本体の `group::build_input` と同じ形 (今あるグループ・タブの名前 60 字・会話の話題
(ai-title)・最後の依頼 200 字)。話題と最後の依頼は、タブのセッションの会話ログ
(`~\\.claude\\projects\\*\\<session_id>.jsonl`) から本体と同じ決まりで読む (読むだけ)。

付いたグループは「今あるグループ」に足しながら進める (ccnest の中での動きと同じ: 先に
決まったタブのグループが、あとのタブの選択肢になる。ここでは全部の窓を 1 つの窓として
扱う)。返事の整え (今ある綴りに寄せる・未分類と保留は名前にしない) も本体の
`group::settle` と同じ。最後にグループごとの表を出す。

    uv run --no-project python -X utf8 scripts/dev/try_group_prompt.py              # ソースの文面
    uv run --no-project python -X utf8 scripts/dev/try_group_prompt.py prompt.txt   # 別の文面
    uv run --no-project python -X utf8 scripts/dev/try_group_prompt.py --dry        # 呼ばずに入力の数だけ
    uv run --no-project python -X utf8 scripts/dev/try_group_prompt.py --max 30     # 先頭 30 本だけ

本体と同じく、名前の決まっていないタブ (会話の話題も /rename の名前も無い) には頼まない。
1 本あたり入力 1000 トークン前後の Haiku 呼び出し (約 $0.0002)。
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import tempfile
import unicodedata
from pathlib import Path

SOURCE = Path(__file__).resolve().parents[2] / "src" / "claude" / "group.rs"

NAME_MAX_CHARS = 60
LAST_REQUEST_MAX_CHARS = 200
EXCLUDED_TASK_PREFIXES = (
    "<command-name>",
    "<command-message>",
    "<local-command-stdout>",
    "<system-reminder>",
    "[Request interrupted",
)
UNGROUPED = "未分類"
HELD_GROUP = "保留"


def source_prompt() -> str:
    """group.rs の `pub const SYSTEM_PROMPT: &str = "…";` を Rust の規則で読む。"""
    text = SOURCE.read_text(encoding="utf-8")
    m = re.search(r'const SYSTEM_PROMPT: &str =\s*"((?:[^"\\]|\\.)*)";', text, re.S)
    if not m:
        raise SystemExit(f"SYSTEM_PROMPT not found in {SOURCE}")
    # 行末の `\` は、改行と次の行の先頭の空白を飛ばす。
    return re.sub(r"\\\r?\n\s*", "", m.group(1))


def is_request(text: str) -> bool:
    """本体の `group::is_request` (<...>・! のコマンド・[Image #1] は依頼として入れない)。"""
    t = text.lstrip()
    return bool(t) and not t.startswith(("<", "!", "["))


def build_input(existing: list[str], shown: str, ai_title: str | None, last_user: str | None) -> str:
    """本体の `group::build_input` と同じ形。"""
    groups = "、".join(existing) if existing else "(まだ無い)"
    s = f"今あるグループ: {groups}\nタブ: {shown.strip()[:NAME_MAX_CHARS]}\n"
    if ai_title and ai_title.strip():
        s += f"会話の話題: {ai_title.strip()}\n"
    if last_user and is_request(last_user.strip()):
        s += f"最後の依頼: {last_user.strip()[:LAST_REQUEST_MAX_CHARS]}\n"
    return s


def clean_title(raw: str) -> str | None:
    """本体の `jp_title::clean_title` と同じ (1 行目・両端の引用符と句読点・40 字超は捨てる・16 字まで)。"""
    strip = "\"'`「」『』*#- 　。、.,！!"
    for line in raw.splitlines():
        line = line.strip()
        if line:
            t = line.strip(strip)
            if not t or len(t) > 40:
                return None
            return t[:16]
    return None


def fold(name: str) -> str:
    """本体の `group::fold` (全角英数を半角・小文字・空白を抜く)。"""
    out = []
    for c in name:
        if "！" <= c <= "～":
            c = chr(ord(c) - 0xFEE0)
        elif c == "　":
            c = " "
        if not c.isspace():
            out.append(c.lower())
    return "".join(out)


def settle(raw: str, existing: list[str]) -> str | None:
    """本体の `group::settle` と同じ。"""
    name = clean_title(raw)
    if name is None:
        return None
    for label in ("グループ名", "グループ"):
        if name.startswith(label):
            rest = name[len(label):].lstrip(":： 　")
            if len(rest) < len(name) - len(label):
                name = clean_title(rest)
                if name is None:
                    return None
            break
    key = fold(name)
    if not key or key in (fold(UNGROUPED), fold(HELD_GROUP)):
        return None
    return next((g for g in existing if fold(g) == key), name)


def user_task_text(entry: dict) -> str | None:
    if entry.get("isMeta") is True:
        return None
    content = (entry.get("message") or {}).get("content")
    if isinstance(content, str):
        text = content
    elif isinstance(content, list):
        text = next((b.get("text") for b in content if isinstance(b, dict) and b.get("type") == "text"), None)
        if text is None:
            return None
    else:
        return None
    first = (text.strip().splitlines() or [""])[0].strip()
    if not first or first.startswith(EXCLUDED_TASK_PREFIXES):
        return None
    return first[:200]


def session_info(session_id: str) -> tuple[str | None, str | None, str | None]:
    """会話ログから (ai-title, custom-title, 最後の依頼)。どれも最後が勝つ (本体と同じ)。"""
    root = Path.home() / ".claude" / "projects"
    paths = list(root.glob(f"*/{session_id}.jsonl"))
    if not paths:
        return None, None, None
    ai = custom = task = None
    with paths[0].open(encoding="utf-8", errors="replace") as f:
        for line in f:
            try:
                e = json.loads(line)
            except ValueError:
                continue
            kind = e.get("type")
            if kind == "user":
                t = user_task_text(e)
                if t:
                    task = t
            elif kind == "summary" and (e.get("summary") or "").strip():
                task = e["summary"].strip()[:200]
            elif kind == "ai-title" and (e.get("aiTitle") or "").strip():
                ai = e["aiTitle"].strip()[:200]
            elif kind == "custom-title" and (e.get("customTitle") or "").strip():
                custom = e["customTitle"].strip()[:200]
    return ai, custom, task


def real_tabs() -> list[tuple[str, str | None, str | None]]:
    """(タブの名前, ai-title, 最後の依頼)。名前の決まっていないタブ (話題も /rename の名前も
    手で付けた名前も無い) は外す (本体も頼まない)。同じセッションは 1 回だけ。"""
    base = Path(os.environ["APPDATA"]) / "ccnest"
    try:
        user_names = json.loads((base / "tab-names.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        user_names = {}
    seen: set[str] = set()
    out = []
    for f in sorted((base / "windows").glob("*.json"), key=lambda p: p.stat().st_mtime, reverse=True):
        try:
            data = json.loads(f.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        for tab in data.get("tabs", []):
            panes = [p for p in tab.get("panes", []) if p.get("claude")] or tab.get("panes", [])
            if not panes:
                continue
            sid = panes[0].get("session_id") or ""
            if not sid or sid in seen:
                continue
            seen.add(sid)
            ai, custom, task = session_info(sid)
            named = bool(ai or custom or (isinstance(user_names, dict) and sid in user_names))
            title = (tab.get("title") or "").strip()
            if named and title:
                out.append((title, ai, task))
    return out


def should_strip_env(key: str) -> bool:
    k = key.upper()
    return k != "CLAUDE_CONFIG_DIR" and (k.startswith("CLAUDE") or k.startswith("AI_AGENT"))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("prompt", nargs="?", help="別の文面のファイル (無ければ group.rs の SYSTEM_PROMPT)")
    ap.add_argument("--dry", action="store_true", help="Haiku を呼ばず、頼む本数だけ出す")
    ap.add_argument("--max", type=int, default=0, help="先頭 N 本だけ")
    args = ap.parse_args()
    prompt = Path(args.prompt).read_text(encoding="utf-8").strip() if args.prompt else source_prompt()
    if "\n" in prompt:
        print("note: the prompt has a newline (the Rust side keeps it on one line)")
    tabs = real_tabs()
    if args.max:
        tabs = tabs[: args.max]
    print(f"{len(tabs)} tabs")
    if args.dry:
        return
    env = {k: v for k, v in os.environ.items() if not should_strip_env(k)}
    workdir = tempfile.mkdtemp(prefix="ccnest-group-try-")
    groups: list[str] = []
    table: dict[str, list[str]] = {}
    for shown, ai, task in tabs:
        text = build_input(groups, shown, ai, task)
        r = subprocess.run(
            [
                "claude", "-p", "--model", "haiku", "--effort", "low",
                "--no-session-persistence", "--strict-mcp-config", "--tools", "",
                "--disable-slash-commands", "--setting-sources", "",
                "--system-prompt", prompt,
            ],
            input=text.encode("utf-8"),
            capture_output=True,
            env=env,
            cwd=workdir,
            timeout=60,
            check=False,
        )
        raw = r.stdout.decode("utf-8", "replace")
        got = settle(raw, groups)
        if got is None:
            group = f"{UNGROUPED} (reply {raw.strip()[:20]!r} rc={r.returncode})"
        else:
            group = got
            if got not in groups:
                groups.append(got)
        short = shown[:30]
        table.setdefault(group, []).append(short)
        print(f"{group}  <=  {short}", flush=True)
    print("\n==== グループごと ====")
    for group, names in table.items():
        print(f"{group} ({len(names)})")
        for t in names:
            print(f"    {t}")


if __name__ == "__main__":
    main()

# Version History
# ver0.2 - 2026-12-12 - v0.1.65 P3: reads SYSTEM_PROMPT from src/claude/group.rs; real tabs
#                       with the same input as group::build_input (groups, the shown name,
#                       ai-title and the last request from the session log, read only);
#                       group::settle / is_request mirrored; --dry / --max.
# ver0.1 - 2026-12-12 - New: tab names from %APPDATA%\ccnest\windows\*.json, one by one.
