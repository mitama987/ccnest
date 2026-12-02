//! `ccnest --close` を打ったプロセスの「親をたどって、どの Claude のセッションから
//! 打たれたか」を調べる口。
//!
//! Claude Code がセッションを「裏のジョブ」に移すと、そのジョブは ccnest の子ではなく
//! なるのに、環境変数 `CCNEST_PANE` は元のペイン id のまま残る (古い番号が別の生きて
//! いるタブを指すことがある)。そこで `--close` は、親をたどって一番近い Claude の
//! コマンドラインからセッション id を拾い、窓はそのセッションのタブを閉じる。
//!
//! 拾う形 (実例):
//! - `claude.exe --session-id <uuid> …` (ccnest が新しく開いたタブ)
//! - `claude.exe --resume <uuid> …` (ccnest が開き直したタブ)
//! - `claude.exe --session-id <新> --fork-session --resume C:\…\<元>.jsonl` (裏のジョブ。
//!   `<新>` と `<元>` の両方を候補にする。窓のタブが持っているのは `<元>`)
//!
//! たどるのを止める所: 窓そのもの (`CCNEST_PID`)・名前が `ccnest.exe` の親 (窓の外へ
//! 出ない)・もういない親・親より後に生まれた「親」(pid の使い回し)・読めない親。

use uuid::Uuid;

/// 親をたどる上限 (ループや深すぎる木で止まらないように)。
const MAX_DEPTH: usize = 64;

/// プロセス 1 つ分の情報 (たどる処理の入力)。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProcInfo {
    /// 親の pid (0 は親なし)。
    pub ppid: u32,
    /// 実行ファイル名 (`claude.exe` など)。
    pub name: String,
    /// 生まれた時刻 (FILETIME の 100ns 単位)。読めなければ None。
    pub created: Option<u64>,
    /// コマンドライン。読めなければ None。
    pub cmdline: Option<String>,
}

/// 純粋: Windows のコマンドラインを引数に分ける (`CommandLineToArgvW` と同じ規則の
/// 要点: 空白で区切る・`"` で囲んだ中の空白は区切らない・`\` が 2n 個 + `"` は `\` n 個
/// と区切りの `"`・2n+1 個 + `"` は `\` n 個と文字の `"`)。
pub fn split_command_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let mut n = 1;
                while chars.peek() == Some(&'\\') {
                    chars.next();
                    n += 1;
                }
                in_token = true;
                if chars.peek() == Some(&'"') {
                    cur.extend(std::iter::repeat_n('\\', n / 2));
                    if n % 2 == 1 {
                        chars.next();
                        cur.push('"');
                    }
                } else {
                    cur.extend(std::iter::repeat_n('\\', n));
                }
            }
            '"' => {
                in_token = true;
                if in_quotes && chars.peek() == Some(&'"') {
                    // 囲みの中の `""` は文字の `"`。
                    chars.next();
                    cur.push('"');
                } else {
                    in_quotes = !in_quotes;
                }
            }
            c if c.is_whitespace() && !in_quotes => {
                if in_token {
                    out.push(std::mem::take(&mut cur));
                    in_token = false;
                }
            }
            c => {
                in_token = true;
                cur.push(c);
            }
        }
    }
    if in_token {
        out.push(cur);
    }
    out
}

/// 純粋: `--session-id` / `--resume` の値 1 つからセッション id を読む。
/// `<uuid>`・`<uuid>=<タブ名>`・`…\<uuid>.jsonl` (会話ログのパス) を受け付ける。
fn session_id_of_value(value: &str) -> Option<Uuid> {
    let value = value.trim().trim_matches('"');
    if let Ok(id) = Uuid::parse_str(value) {
        return Some(id);
    }
    if value.len() > 6 && value[value.len() - 6..].eq_ignore_ascii_case(".jsonl") {
        let stem = &value[..value.len() - 6];
        let name = stem.rsplit(['\\', '/']).next().unwrap_or(stem);
        return Uuid::parse_str(name).ok();
    }
    let (id, _title) = value.split_once('=')?;
    Uuid::parse_str(id.trim()).ok()
}

/// 純粋: コマンドラインに出てくるセッション id (出てきた順・重複なし)。
/// `--session-id <v>`・`--resume <v>`・`-r <v>` と、それぞれの `=<v>` の形を見る。
pub fn session_ids_in_command_line(line: &str) -> Vec<Uuid> {
    const FLAGS: [&str; 3] = ["--session-id", "--resume", "-r"];
    let args = split_command_line(line);
    let mut out: Vec<Uuid> = Vec::new();
    let mut push = |id: Option<Uuid>| {
        if let Some(id) = id {
            if !out.contains(&id) {
                out.push(id);
            }
        }
    };
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if FLAGS.contains(&arg) {
            push(args.get(i + 1).and_then(|v| session_id_of_value(v)));
            i += 2;
            continue;
        }
        for flag in FLAGS {
            if let Some(v) = arg
                .strip_prefix(flag)
                .and_then(|rest| rest.strip_prefix('='))
            {
                push(session_id_of_value(v));
            }
        }
        i += 1;
    }
    out
}

/// 純粋: `start` (自分) から親をたどり、コマンドラインにセッション id がある一番近い
/// 親の id を返す。`window_pid` (窓) に着いた・名前が `ccnest.exe` の親・もういない親・
/// 子より後に生まれた親 (pid の使い回し)・生まれた時刻が読めない親で止まる (空を返す)。
pub fn nearest_session_ids(
    start: u32,
    window_pid: Option<u32>,
    info: impl Fn(u32) -> Option<ProcInfo>,
) -> Vec<Uuid> {
    let Some(mut child) = info(start) else {
        return Vec::new();
    };
    let mut seen = vec![start];
    for _ in 0..MAX_DEPTH {
        let ppid = child.ppid;
        if ppid == 0 || seen.contains(&ppid) || Some(ppid) == window_pid {
            break;
        }
        let Some(parent) = info(ppid) else {
            break; // もういない親
        };
        if parent.name.eq_ignore_ascii_case("ccnest.exe") {
            break; // 窓 (別の窓を含む) の外へは出ない
        }
        match (parent.created, child.created) {
            (Some(p), Some(c)) if p <= c => {}
            _ => break, // 使い回しの pid か、読めない親
        }
        let ids = parent
            .cmdline
            .as_deref()
            .map(session_ids_in_command_line)
            .unwrap_or_default();
        if !ids.is_empty() {
            return ids;
        }
        seen.push(ppid);
        child = parent;
    }
    Vec::new()
}

/// このプロセスから親をたどって、一番近い Claude のセッション id を拾う
/// ([`nearest_session_ids`] に本物のプロセス表を渡す)。Windows 以外は空。
pub fn session_ids_from_ancestors(window_pid: Option<u32>) -> Vec<Uuid> {
    #[cfg(windows)]
    {
        let table = imp::snapshot();
        nearest_session_ids(std::process::id(), window_pid, |pid| {
            let (ppid, name) = table.get(&pid)?.clone();
            Some(ProcInfo {
                ppid,
                name,
                created: imp::creation_time(pid),
                cmdline: imp::command_line(pid),
            })
        })
    }
    #[cfg(not(windows))]
    {
        let _ = window_pid;
        Vec::new()
    }
}

#[cfg(windows)]
mod imp {
    use std::collections::HashMap;
    use std::mem::{size_of, zeroed};

    use windows_sys::Wdk::System::Threading::{
        NtQueryInformationProcess, ProcessCommandLineInformation,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE, UNICODE_STRING,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    /// pid → (親 pid, 実行ファイル名)。
    pub fn snapshot() -> HashMap<u32, (u32, String)> {
        let mut out = HashMap::new();
        // SAFETY: スナップショットのハンドルは必ず閉じる。PROCESSENTRY32W は dwSize を
        // 入れてから渡す。szExeFile は NUL 終端の UTF-16。
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut e: PROCESSENTRY32W = zeroed();
            e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut e) != 0 {
                loop {
                    let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
                    let name = String::from_utf16_lossy(&e.szExeFile[..len]);
                    out.insert(e.th32ProcessID, (e.th32ParentProcessID, name));
                    if Process32NextW(snap, &mut e) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        out
    }

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: open() が 0 でないハンドルだけを包む。
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    fn open(pid: u32) -> Option<Handle> {
        // SAFETY: 失敗時は 0 が返るだけ。
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (h != 0).then_some(Handle(h))
    }

    /// 生まれた時刻 (FILETIME の 100ns 単位)。
    pub fn creation_time(pid: u32) -> Option<u64> {
        let h = open(pid)?;
        // SAFETY: 4 つの FILETIME はこの関数の中の値。
        unsafe {
            let (mut c, mut x, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) =
                (zeroed(), zeroed(), zeroed(), zeroed());
            if GetProcessTimes(h.0, &mut c, &mut x, &mut k, &mut u) == 0 {
                return None;
            }
            Some((u64::from(c.dwHighDateTime) << 32) | u64::from(c.dwLowDateTime))
        }
    }

    /// コマンドライン (`NtQueryInformationProcess(ProcessCommandLineInformation)`・
    /// Windows 8.1 以降。PROCESS_QUERY_LIMITED_INFORMATION で読める)。
    pub fn command_line(pid: u32) -> Option<String> {
        let h = open(pid)?;
        // 結果は UNICODE_STRING とその後ろの文字列。Buffer はこの領域の中を指す。
        // u64 の配列で取って並びをそろえる。
        let mut buf: Vec<u64> = vec![0; 512];
        for _ in 0..3 {
            let bytes = (buf.len() * 8) as u32;
            let mut needed: u32 = 0;
            // SAFETY: buf は bytes バイトの書ける領域。
            let status = unsafe {
                NtQueryInformationProcess(
                    h.0,
                    ProcessCommandLineInformation,
                    buf.as_mut_ptr().cast(),
                    bytes,
                    &mut needed,
                )
            };
            if status >= 0 {
                // SAFETY: 成功時、先頭は UNICODE_STRING で、Buffer は Length バイトの
                // UTF-16 (buf の中) を指す。
                unsafe {
                    let us = &*(buf.as_ptr() as *const UNICODE_STRING);
                    if us.Buffer.is_null() || us.Length == 0 {
                        return Some(String::new());
                    }
                    let s = std::slice::from_raw_parts(us.Buffer, usize::from(us.Length) / 2);
                    return Some(String::from_utf16_lossy(s));
                }
            }
            if needed as usize <= buf.len() * 8 {
                return None;
            }
            buf = vec![0; (needed as usize).div_ceil(8) + 1];
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const NEW: &str = "11274a4b-0b6c-4a51-9d3e-3c2f1d0e9a77";
    const ORIG: &str = "992cfb44-5e1d-4c2a-8b7f-6a5d4c3b2a10";
    const OTHER: &str = "7f460491-997d-48bd-9118-497e59f4bc95";

    fn id(s: &str) -> Uuid {
        Uuid::parse_str(s).unwrap()
    }

    #[test]
    fn split_command_line_follows_windows_rules() {
        assert_eq!(
            split_command_line(r#"claude.exe  --resume "C:\a b\x.jsonl" -p"#),
            ["claude.exe", "--resume", r"C:\a b\x.jsonl", "-p"]
        );
        assert_eq!(split_command_line(r#"a "" b"#), ["a", "", "b"]);
        assert_eq!(split_command_line(r#"a\\"b c" d"#), [r"a\b c", "d"]);
        assert_eq!(split_command_line(r#"a\"b c"#), [r#"a"b"#, "c"]);
        assert_eq!(split_command_line(r"C:\x\y.exe"), [r"C:\x\y.exe"]);
        assert!(split_command_line("   ").is_empty());
    }

    /// 実例の 3 つの形 (`--session-id`・`--resume <uuid>`・`--resume <path>\<uuid>.jsonl`)。
    #[test]
    fn session_ids_from_the_three_real_forms() {
        // ccnest が新しく開いたタブ
        let line = format!(
            r#""C:\Users\u\.local\bin\claude.exe" --session-id {NEW} --permission-mode plan"#
        );
        assert_eq!(session_ids_in_command_line(&line), [id(NEW)]);
        // ccnest が開き直したタブ (ランチャーと claude.exe)
        let line =
            format!(r"C:\x\ccnest-claude-launcher.exe --resume {ORIG} --permission-mode plan");
        assert_eq!(session_ids_in_command_line(&line), [id(ORIG)]);
        // 裏のジョブ: 新しい id と、元のセッションの会話ログ
        let line = format!(
            r"claude.exe --session-id {NEW} --fork-session --resume C:\Users\u\.claude\projects\C--work\{ORIG}.jsonl"
        );
        assert_eq!(session_ids_in_command_line(&line), [id(NEW), id(ORIG)]);
        // bg-pty-host の形 (`--` の後ろに子のコマンドライン)
        let line = format!(
            r"claude.exe --bg-pty-host \\.\pipe\x-pty-{NEW} -- claude.exe --session-id {NEW} --fork-session --resume C:\p\{ORIG}.JSONL"
        );
        assert_eq!(session_ids_in_command_line(&line), [id(NEW), id(ORIG)]);
    }

    #[test]
    fn session_ids_other_forms_and_noise() {
        assert_eq!(
            session_ids_in_command_line(&format!("claude --resume={ORIG} -r {OTHER}")),
            [id(ORIG), id(OTHER)]
        );
        assert_eq!(
            session_ids_in_command_line(&format!("ccnest --resume {ORIG}=tab name")),
            [id(ORIG)]
        );
        assert_eq!(
            session_ids_in_command_line(&format!(r#"claude --resume "C:\a b\{ORIG}.jsonl""#)),
            [id(ORIG)]
        );
        // 値の無い・id でない・別の旗
        assert!(session_ids_in_command_line("claude --resume").is_empty());
        assert!(session_ids_in_command_line("claude --resume foo --session-id bar").is_empty());
        assert!(session_ids_in_command_line(&format!("claude --model {ORIG}")).is_empty());
        assert!(session_ids_in_command_line(&format!(r"bash -c 'echo {ORIG}'")).is_empty());
        assert!(session_ids_in_command_line(r"claude daemon run --origin transient").is_empty());
    }

    fn proc(ppid: u32, name: &str, created: u64, cmd: &str) -> ProcInfo {
        ProcInfo {
            ppid,
            name: name.to_string(),
            created: Some(created),
            cmdline: Some(cmd.to_string()),
        }
    }

    fn walk(table: &HashMap<u32, ProcInfo>, start: u32, window: Option<u32>) -> Vec<Uuid> {
        nearest_session_ids(start, window, |pid| table.get(&pid).cloned())
    }

    /// 実例の裏のジョブの木: 窓の子ではないので窓には着かず、一番近い claude の id を拾う。
    #[test]
    fn walk_finds_the_background_job_session() {
        let job =
            format!(r"claude.exe --session-id {NEW} --fork-session --resume C:\p\{ORIG}.jsonl");
        let table = HashMap::from([
            (1, proc(0, "explorer.exe", 1, "explorer.exe")),
            (
                10,
                proc(
                    1,
                    "claude.exe",
                    10,
                    "claude.exe daemon run --origin transient",
                ),
            ),
            (
                20,
                proc(
                    10,
                    "claude.exe",
                    20,
                    &format!(r"claude.exe --bg-pty-host \\.\pipe\p -- {job}"),
                ),
            ),
            (30, proc(20, "claude.exe", 30, &job)),
            (40, proc(30, "bash.exe", 40, "bash.exe -c ccnest --close")),
            (50, proc(40, "ccnest.exe", 50, "ccnest --close")),
        ]);
        assert_eq!(walk(&table, 50, Some(16096)), [id(NEW), id(ORIG)]);
    }

    /// ふつうのタブ: 窓 → ランチャー → claude → bash → ccnest --close。一番近い claude。
    #[test]
    fn walk_in_a_normal_tab_takes_the_nearest_claude() {
        let table = HashMap::from([
            (5, proc(1, "ccnest.exe", 5, "ccnest")),
            (
                6,
                proc(
                    5,
                    "ccnest-claude-launcher.exe",
                    6,
                    &format!("launcher --resume {OTHER}"),
                ),
            ),
            (
                7,
                proc(6, "claude.exe", 7, &format!("claude.exe --resume {ORIG}")),
            ),
            (8, proc(7, "bash.exe", 8, "bash")),
            (9, proc(8, "ccnest.exe", 9, "ccnest --close")),
        ]);
        assert_eq!(walk(&table, 9, Some(5)), [id(ORIG)], "近いほうだけ");
    }

    /// 止まる所: 窓・別の ccnest.exe・もういない親・pid の使い回し・読めない親・ループ。
    #[test]
    fn walk_stops_without_crossing_the_window_or_a_reused_pid() {
        let claude = format!("claude.exe --resume {ORIG}");
        // シェルのタブ (claude なし): 窓で止まる → 空 (ペインで決める)
        let table = HashMap::from([
            (5, proc(1, "claude.exe", 5, &claude)),
            (6, proc(5, "ccnest.exe", 6, "ccnest")),
            (7, proc(6, "cmd.exe", 7, "cmd.exe")),
            (8, proc(7, "ccnest.exe", 8, "ccnest --close")),
        ]);
        assert!(
            walk(&table, 8, Some(6)).is_empty(),
            "窓 (CCNEST_PID) で止まる"
        );
        assert!(
            walk(&table, 8, None).is_empty(),
            "名前が ccnest.exe の親で止まる"
        );
        // もういない親
        let table = HashMap::from([
            (7, proc(99, "cmd.exe", 7, "cmd.exe")),
            (8, proc(7, "ccnest.exe", 8, "ccnest --close")),
        ]);
        assert!(walk(&table, 8, None).is_empty());
        // 親の pid が使い回され、子より後に生まれた別のプロセスになっている
        let table = HashMap::from([
            (7, proc(1, "claude.exe", 100, &claude)),
            (8, proc(7, "ccnest.exe", 50, "ccnest --close")),
        ]);
        assert!(walk(&table, 8, None).is_empty());
        // 生まれた時刻が読めない親
        let mut unreadable = proc(1, "claude.exe", 0, &claude);
        unreadable.created = None;
        let table = HashMap::from([(7, unreadable), (8, proc(7, "ccnest.exe", 50, "x"))]);
        assert!(walk(&table, 8, None).is_empty());
        // ループ
        let table = HashMap::from([
            (7, proc(8, "cmd.exe", 1, "cmd")),
            (8, proc(7, "ccnest.exe", 2, "ccnest --close")),
        ]);
        assert!(walk(&table, 8, None).is_empty());
        // 自分が表に無い
        assert!(walk(&HashMap::new(), 8, None).is_empty());
    }

    /// 本物のプロセス表で呼んでも落ちない (テストの親は cargo なので中身は問わない)。
    #[test]
    fn walk_on_the_real_process_table_does_not_panic() {
        let _ = session_ids_from_ancestors(None);
    }

    /// 本物の読み取り: 自分のコマンドライン・生まれた時刻・親が表にあること。
    #[cfg(windows)]
    #[test]
    fn reads_the_own_command_line_and_creation_time() {
        let me = std::process::id();
        let line = imp::command_line(me).expect("own command line");
        let exe = std::env::current_exe().unwrap();
        let stem = exe.file_stem().unwrap().to_string_lossy().to_string();
        assert!(line.contains(&stem), "{line}");
        assert!(imp::creation_time(me).is_some());
        let table = imp::snapshot();
        let (ppid, name) = table.get(&me).expect("self in snapshot");
        assert!(name.to_ascii_lowercase().ends_with(".exe"));
        assert!(*ppid != 0);
    }
}

// Version History
// ver0.1 - 2026-12-02 - First version: `ccnest --close` finds the session it was typed in by
//                       walking up the parent processes (nearest command line with
//                       `--session-id` / `--resume <uuid>` / `--resume <…\uuid.jsonl>`),
//                       stopping at the window, a ccnest.exe, a gone / reused / unreadable
//                       parent. Windows: Toolhelp snapshot + GetProcessTimes +
//                       NtQueryInformationProcess(ProcessCommandLineInformation).
