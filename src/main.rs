use std::backtrace::Backtrace;
use std::fs::{create_dir_all, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen, SetTitle,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;

use ccnest::app::{folder_title, App};
use ccnest::cli::{parse_args, Cli};
use ccnest::event::run_event_loop;
use ccnest::remote;
use ccnest::restore;

fn main() -> Result<()> {
    // raw mode に入る前に解析する (不正な引数はエラー表示で即終了)。
    let cli = parse_args(std::env::args().skip(1))?;
    if cli.closed_windows {
        // 閉じた窓の一覧を出すだけ (窓は開かない・何も書き換えない)。
        std::process::exit(run_closed_windows());
    }
    if cli.add {
        // 新しい窓は開かない。動いている窓へ依頼を送って結果を表示するだけ。
        std::process::exit(run_add(&cli));
    }
    if cli.close {
        // こちらも新しい窓は開かない。打ったペインのあるタブを閉じてもらう。
        std::process::exit(run_close(&cli));
    }
    if cli.list {
        // 動いている窓のタブの一覧を JSON で出すだけ。
        std::process::exit(run_list(&cli));
    }
    if cli.send {
        // 動いている窓の、そのセッションのタブへ文を送るだけ。
        std::process::exit(run_send(&cli));
    }
    if cli.parent {
        // 動いている窓の、このタブを親タブにする／外すだけ。
        std::process::exit(run_parent(&cli));
    }
    // `--restore` / `--restore-file`: 戻す段取りは raw mode に入る前に決める
    // (名指しの一覧が読めなければ、窓を開く前にエラーで終わる)。
    let restore = if cli.restoring() {
        let mut prepared = restore::prepare_launch(
            cli.cwd.clone(),
            cli.restore_file.as_deref(),
            cli.restore_prompt.as_deref(),
        )?;
        restore::set_model(&mut prepared.plan, cli.restore_model.as_deref());
        restore::carry_marks(&prepared.plan, now_secs());
        Some(prepared)
    } else {
        None
    };
    let (cwd, resumes) = match &restore {
        Some(p) => (p.cwd.clone(), p.plan.specs.clone()),
        None => (
            cli.cwd
                .unwrap_or_else(|| std::env::current_dir().expect("current_dir")),
            cli.resumes,
        ),
    };

    install_panic_hook();

    enable_raw_mode().context("enable_raw_mode")?;
    let mut stdout = io::stdout();
    // ウィンドウタイトル (= タスクバーの名前) を起動フォルダ名にする。
    // 未設定だと起動元 cmd の「C:\Windows\System32\cmd.exe」のままで窓を区別できない。
    execute!(
        stdout,
        SetTitle(folder_title(&cwd)),
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    )?;
    // Rust の io::Stdout は 1KB の LineWriter。フレーム差分がそれを超えると
    // 1KB ごとに WriteConsoleW が走るので、大きめのバッファで包む
    // (ratatui は draw の要所で flush する)。
    let backend = CrosstermBackend::new(BufWriter::with_capacity(1 << 20, stdout));
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::with_resumes(cwd, resumes)?;
    if let Some(p) = &restore {
        // 開けたので、一覧を restored/ へ移す (二重に開かない)。開くセッションが
        // 0 だった一覧も移す。
        if let Some(src) = p.movable_source() {
            let _ = restore::mark_restored(src, now_secs());
        }
        app.set_notice(p.notice());
    }
    let result = run_event_loop(&mut terminal, app);

    restore_terminal();
    terminal.show_cursor().ok();

    result
}

/// `ccnest --add [--to <pid>] --resume <uuid>[=<タブ名>]...`: 動いている窓へ
/// 「このセッションをタブで開いて」を送る。終了コードは、頼んだセッションが
/// すべてその窓のタブにある (開いた／開いていた) なら 0、それ以外は 1。
fn run_add(cli: &Cli) -> i32 {
    match send_add(cli) {
        Ok((text, ok)) => {
            println!("{text}");
            i32::from(!ok)
        }
        Err(e) => {
            eprintln!("ccnest --add: {e:#}");
            1
        }
    }
}

fn send_add(cli: &Cli) -> Result<(String, bool)> {
    let env = std::env::var(remote::PID_ENV).ok();
    let pid = remote::resolve_target(cli.to, env.as_deref())?;
    let root = remote::requests_root().context("no data dir for ccnest requests")?;
    if !remote::pid_alive(pid) {
        anyhow::bail!("pid {pid} の ccnest は動いていません");
    }
    if cli.restoring() {
        return send_add_restore(cli, pid, &root);
    }
    let reply = remote::send(&remote::inbox_dir(&root, pid), &cli.resumes, ADD_TIMEOUT)?;
    Ok((
        remote::format_reply(pid, &cli.resumes, &reply),
        reply.all_present(),
    ))
}

/// `--add [--to <pid>] --restore` / `--restore-file <path>`: 閉じた窓のタブを、動いている
/// 窓へ足す。窓から返事を受け取ったら一覧を restored/ へ移す (開くセッションが 0 なら
/// 送らずに移す)。成功 = 戻す一覧のセッションがすべてその窓 (か動いている別の窓) に
/// ある。
fn send_add_restore(cli: &Cli, pid: u32, root: &std::path::Path) -> Result<(String, bool)> {
    let mut prepared = restore::prepare_add(
        pid,
        cli.restore_file.as_deref(),
        cli.restore_prompt.as_deref(),
    )?;
    restore::set_model(&mut prepared.plan, cli.restore_model.as_deref());
    let plan = &prepared.plan;
    let source = prepared
        .source
        .as_ref()
        .map(|s| s.path.display().to_string())
        .unwrap_or_default();
    let mut text = format!(
        "閉じた窓の一覧 {source} から {} 件を戻します (フォルダ {})",
        plan.specs.len(),
        prepared.cwd.display()
    );
    let mut ok = plan
        .skipped
        .iter()
        .all(|s| s.reason == remote::SkipReason::AlreadyOpen);
    if plan.specs.is_empty() {
        text.push_str("\n戻すタブはありません (すでに開いているか、会話ログがありません)");
    } else {
        restore::carry_marks(plan, now_secs());
        let reply = remote::send(&remote::inbox_dir(root, pid), &plan.specs, ADD_TIMEOUT)?;
        text.push('\n');
        text.push_str(&remote::format_reply(pid, &plan.specs, &reply));
        ok &= reply.all_present();
        if reply.error.is_some() {
            // 受け付けられなかった。一覧は移さない (もう一度戻せる)。
            append_skips(&mut text, &plan.skipped);
            return Ok((text, false));
        }
    }
    append_skips(&mut text, &plan.skipped);
    if let Some(src) = prepared.movable_source() {
        match restore::mark_restored(src, now_secs()) {
            Ok(dest) => text.push_str(&format!("\n一覧を {} へ移しました", dest.display())),
            Err(e) => text.push_str(&format!("\n一覧を移せませんでした: {e:#}")),
        }
    }
    Ok((text, ok))
}

/// 戻す前に飛ばしたセッションの行。
fn append_skips(text: &mut String, skipped: &[remote::Skipped]) {
    for s in skipped {
        let why = match s.reason {
            remote::SkipReason::AlreadyOpen => "動いている窓ですでに開いています",
            remote::SkipReason::NoSessionLog => "会話ログがありません",
        };
        text.push_str(&format!("\n  スキップ  {}  ({why})", s.session_id));
    }
}

/// `ccnest --closed-windows`: 閉じた窓の一覧を JSON (配列・新しい順・ASCII だけ) で
/// 標準出力に出す。
fn run_closed_windows() -> i32 {
    match restore::closed_windows_json() {
        Ok(json) => {
            let mut out = io::stdout().lock();
            let _ = out.write_all(json.as_bytes());
            let _ = out.write_all(b"\n");
            let _ = out.flush();
            0
        }
        Err(e) => {
            eprintln!("ccnest --closed-windows: {e:#}");
            1
        }
    }
}

fn now_secs() -> i64 {
    ccnest::window_state::now_secs()
}

/// `ccnest --close [--after <秒>] [--session <uuid>]...`: このコマンドを打ったタブを、
/// 動いている窓 (環境変数 `CCNEST_PID`) に `--after` 秒後 (既定 5 秒) に閉じてもらう。
/// タブはセッション id で決める (`--session`、無ければ親プロセスをたどって拾う)。
/// 候補が 1 つも無いときだけ環境変数 `CCNEST_PANE` のペインで決める。
/// 返事は予約の受け付けまで (待たない)＝最後の返事が画面に出てからタブが閉じる。
/// 終了コードは受け付けられたら 0、それ以外 (目印なし・古い窓・最後のタブなど) は 1。
fn run_close(cli: &Cli) -> i32 {
    match send_close(cli) {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(e) => {
            eprintln!("ccnest --close: {e:#}");
            1
        }
    }
}

fn send_close(cli: &Cli) -> Result<String> {
    let pid_env = std::env::var(remote::PID_ENV).ok();
    let pane_env = std::env::var(remote::PANE_ENV).ok();
    let sessions = if cli.sessions.is_empty() {
        let window = pid_env
            .as_deref()
            .and_then(|v| v.trim().parse::<u32>().ok());
        ccnest::ancestry::session_ids_from_ancestors(window)
    } else {
        cli.sessions.clone()
    };
    let (pid, close) = remote::close_request(
        pid_env.as_deref(),
        pane_env.as_deref(),
        sessions,
        cli.after.unwrap_or(ccnest::cli::DEFAULT_CLOSE_AFTER_SECS),
    )?;
    let root = remote::requests_root().context("no data dir for ccnest requests")?;
    if !remote::pid_alive(pid) {
        anyhow::bail!("pid {pid} の ccnest は動いていません");
    }
    let request = remote::Request {
        close: Some(close.clone()),
        ..remote::Request::default()
    };
    let reply = remote::send_request(&remote::inbox_dir(&root, pid), &request, ADD_TIMEOUT)?;
    remote::format_close_reply(pid, &close, &reply)
}

/// 宛先の窓 (`--to` → 環境変数 `CCNEST_PID`) の pid と依頼フォルダ。動いていなければエラー。
fn target_inbox(cli: &Cli) -> Result<(u32, PathBuf)> {
    let env = std::env::var(remote::PID_ENV).ok();
    let pid = remote::resolve_target(cli.to, env.as_deref())?;
    let root = remote::requests_root().context("no data dir for ccnest requests")?;
    if !remote::pid_alive(pid) {
        anyhow::bail!("pid {pid} の ccnest は動いていません");
    }
    Ok((pid, remote::inbox_dir(&root, pid)))
}

/// `ccnest --list [--last] [--to <pid>]` (v0.1.70): 動いている窓のタブの一覧を JSON (配列・
/// ASCII だけ) で標準出力に出す。終了コードは出せたら 0、それ以外 (窓が無い・古い版) は 1。
///
/// `--last` (v0.1.72): 🟨 のペインに、最後の返答の本文 (`last_reply`) と判断待ちの項目
/// (`waiting`) を付ける。会話ログはここ (送る側) で読む (窓のイベントループでは読まない)。
/// 窓は会話ログの場所を決める起動フォルダだけを返す (v0.1.71 以前の窓は返さないので、
/// `~/.claude/projects/*/<id>.jsonl` を探す)。
fn run_list(cli: &Cli) -> i32 {
    let result = target_inbox(cli).and_then(|(pid, dir)| {
        let request = remote::Request {
            list: true,
            last: cli.last,
            ..remote::Request::default()
        };
        let mut reply = remote::send_request(&dir, &request, ADD_TIMEOUT)?;
        if cli.last {
            if let Some(tabs) = reply.tabs.as_mut() {
                let root = ccnest::claude::session::claude_projects_root();
                remote::fill_last_replies(tabs, |sid, cwd| {
                    ccnest::claude::session::last_reply_of(root.as_deref()?, cwd, sid)
                });
            }
        }
        remote::format_list_reply(pid, &reply)
    });
    match result {
        Ok(json) => {
            let mut out = io::stdout().lock();
            let _ = out.write_all(json.as_bytes());
            let _ = out.write_all(b"\n");
            let _ = out.flush();
            0
        }
        Err(e) => {
            eprintln!("ccnest --list: {e:#}");
            1
        }
    }
}

/// `ccnest --send --session <uuid> (--text <文> | --text-file <path>) [--to <pid>]`
/// (v0.1.70): 動いている窓の、そのセッションのタブの入力欄へ文を貼って Enter を押して
/// もらう。送る前に、文 (空・上限) と自分自身宛てでないかを見る。終了コードは送れたら 0、
/// 断られたら 1 (理由を出す・何も送っていない)。
fn run_send(cli: &Cli) -> i32 {
    match send_text(cli) {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(e) => {
            eprintln!("ccnest --send: {e:#}");
            1
        }
    }
}

fn send_text(cli: &Cli) -> Result<String> {
    let session = *cli
        .sessions
        .first()
        .context("--send needs --session <uuid>")?;
    let text = remote::check_send_text(cli.send_text.as_deref().unwrap_or_default())?;
    let (pid, dir) = target_inbox(cli)?;
    // 送り手のセッション (親プロセスのコマンドラインから)。自分のタブへは送らない。
    let own = ccnest::ancestry::session_ids_from_ancestors(Some(pid));
    remote::check_not_self(&own, session)?;
    let request = remote::Request {
        send: Some(remote::SendRequest { session, text }),
        ..remote::Request::default()
    };
    let reply = remote::send_request(&dir, &request, ADD_TIMEOUT)?;
    remote::format_send_reply(pid, &reply)
}

/// `ccnest --parent [--off] [--session <uuid>]... [--to <pid>]` (v0.1.71): 動いている窓
/// (`--to` → 環境変数 `CCNEST_PID`) の、このタブを親タブにする (`--off` なら印を外す)。
/// タブは `--close` と同じくセッションで決める (`--session`、無ければ親プロセスをたどって
/// 拾う)。候補が無ければ窓に頼まずに断る (`CCNEST_PANE` では決めない)。返事は 1 行。
/// 終了コードは受け付けられたら 0、それ以外 (候補なし・見つからない・古い窓) は 1。
fn run_parent(cli: &Cli) -> i32 {
    match send_parent(cli) {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(e) => {
            eprintln!("ccnest --parent: {e:#}");
            1
        }
    }
}

fn send_parent(cli: &Cli) -> Result<String> {
    let env = std::env::var(remote::PID_ENV).ok();
    let pid = remote::resolve_target(cli.to, env.as_deref())?;
    let sessions = if cli.sessions.is_empty() {
        ccnest::ancestry::session_ids_from_ancestors(Some(pid))
    } else {
        cli.sessions.clone()
    };
    let parent = remote::parent_request(sessions, !cli.off)?;
    let (pid, dir) = target_inbox(cli)?;
    let request = remote::Request {
        parent: Some(parent),
        ..remote::Request::default()
    };
    let reply = remote::send_request(&dir, &request, ADD_TIMEOUT)?;
    remote::format_parent_reply(pid, &reply)
}

/// 窓側は 2 秒 tick で拾う。tick が重い瞬間 (git の走査など) を見込んで余裕を持つ。
const ADD_TIMEOUT: Duration = Duration::from_secs(10);

/// Restore the terminal to a usable state. Safe to call multiple times and
/// from a panic context — every operation is best-effort and ignores errors
/// because by the time we get here the terminal may already be in a partial
/// state.
fn restore_terminal() {
    disable_raw_mode().ok();
    let mut stdout = io::stdout();
    execute!(
        stdout,
        LeaveAlternateScreen,
        DisableMouseCapture,
        DisableBracketedPaste
    )
    .ok();
}

/// Install a panic hook that:
/// 1. Restores the terminal so the user gets a working shell back instead of
///    a frozen alternate-screen with corrupted output.
/// 2. Appends panic info + backtrace to a crash log under the OS data dir
///    (e.g. `%APPDATA%\ccnest\crash-YYYYMMDD-HHMMSS.log` on Windows) so the
///    next session has something to diagnose from.
/// 3. Delegates to the default hook so the panic is also printed to stderr.
fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();

        if let Some(path) = write_crash_log(info) {
            eprintln!("ccnest: crash log written to {}", path.display());
        }

        default_hook(info);
    }));
}

fn write_crash_log(info: &std::panic::PanicHookInfo<'_>) -> Option<PathBuf> {
    let dir = dirs::data_dir()?.join("ccnest");
    create_dir_all(&dir).ok()?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let path = dir.join(format!("crash-{stamp}.log"));
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok()?;
    let _ = writeln!(
        file,
        "ccnest panic at {}",
        chrono::Local::now().to_rfc3339()
    );
    let _ = writeln!(file, "version: {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(file, "{info}");
    let _ = writeln!(file, "{}", Backtrace::force_capture());
    Some(path)
}

// Version History
// ver0.1 - 2026-09-06 - Wrap stdout in a 1 MB BufWriter so a large frame diff is
//                       not flushed to the console in 1 KB LineWriter chunks.
// ver0.2 - 2026-10-19 - Parse args with cli::parse_args (cwd + repeated
//                       `--resume <uuid>[=<title>]`) and start via
//                       App::with_resumes.
// ver0.3 - 2026-10-25 - Set the window title (taskbar name) to the start
//                       folder name (folder_title) so ccnest windows can be
//                       told apart instead of all reading "C:\Windows\...".
// ver0.4 - 2026-11-11 - `--add`: run_add() sends the `--resume` sessions to a
//                       running window (remote::send) and exits without
//                       entering raw mode; exit code 0 only when every
//                       requested session ends up as a tab there.
// ver0.5 - 2026-11-23 - `--close [--after <s>]`: run_close() asks the running window
//                       (CCNEST_PID + CCNEST_PANE) to close the tab of the pane the
//                       command was typed in; the window schedules it and replies at once.
// ver0.6 - 2026-12-02 - `--close` decides the tab by session id: `--session <uuid>`, else the
//                       nearest parent command line (ancestry::session_ids_from_ancestors);
//                       CCNEST_PANE only when no candidate is found (remote::close_request).
// ver0.7 - 2026-12-05 - Restore a closed window's tabs (restore.rs): `--restore` /
//                       `--restore-file` start the window with the planned sessions, move the
//                       list to windows/restored/ once App::with_resumes succeeded and show a
//                       notice; `--add --restore*` sends them to a running window and moves the
//                       list after its reply; `--closed-windows` prints the list (ASCII JSON).
// ver0.8 - 2026-12-13 - v0.1.70: `--list [--to <pid>]` (run_list: the running window's tabs as
//                       ASCII JSON) and `--send --session <uuid> (--text | --text-file) [--to]`
//                       (run_send: checks the text and refuses the sender's own session found
//                       through ancestry, then asks the window to paste it and press Enter).
//                       target_inbox() resolves --to / CCNEST_PID and checks the pid is alive.
// ver0.9 - 2026-12-13 - v0.1.71: `--parent [--off] [--session <uuid>]... [--to <pid>]` (run_parent:
//                       sessions from --session or ancestry; refuses before asking the window when
//                       there is no candidate; one-line reply via remote::format_parent_reply).
// ver0.10 - 2026-12-13 - v0.1.72: `--list --last`: run_list asks the window with Request.last and
//                       fills last_reply / waiting from the session logs on this side
//                       (remote::fill_last_replies + session::last_reply_of), never in the window.
