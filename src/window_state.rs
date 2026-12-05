//! 窓ごとのタブの顔ぶれの保存 (`%APPDATA%\ccnest\windows\<pid>.json`)。
//!
//! 窓を事故で閉じても (× / Alt+F4 / Ctrl+Q)、その窓に開いていたタブの一覧が
//! 残るように、動いている間ずっと書き続ける。窓が × で閉じると終了処理は
//! 走らないので「終了時に書く」は当てにしない。
//!
//! - 窓 1 つに 1 ファイル。自分の窓の分しか書かない
//! - イベントループの 2 秒 tick で顔ぶれを組み立て、前回書いた中身と違うときだけ
//!   書く (`saved_at` は比べない)。書き込みは一時ファイル → rename
//! - 状態 (`status`) だけの変化は [`STATUS_ONLY_INTERVAL_SECS`] に 1 回まで
//!   (顔ぶれの変化は次の tick で書く)。`status` は「最後に書いた時点」の参考値
//! - 終わり方: 最後のタブを閉じた → ファイルを消す / Ctrl+Q → `ended: "quit"` を
//!   付けて書く / 入力が切れた (窓が閉じた) → `ended` なしで書く (事故の扱い)
//! - 起動時に、持ち主がもう動いていないファイルを片付ける ([`prune`]):
//!   [`MAX_AGE_SECS`] より古いものを消し、残りが [`MAX_DEAD_FILES`] を超えたら
//!   古い順に消す。動いている窓のファイルは触らない
//! - 自分と同じ pid の古いファイル (pid の使い回し) は、上書きする前に
//!   `<pid>-<その started_at>.json` へ名前を変えて残す。読む側はファイル名では
//!   なく中身の `pid` / `started_at` で持ち主を決めること
//! - `CCNEST_WINDOW_STATE_DIR=<dir>` で置き場を変えられる (E2E が本物に触らない
//!   ため)。`CCNEST_WINDOW_STATE=off` で機能ごと無効

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::pane::status::ClaudeStatus;

/// ファイルの形の版。
pub const VERSION: u32 = 1;

/// 動いていない窓のファイルを残す期間 (`saved_at` からの秒数)。14 日。
pub const MAX_AGE_SECS: i64 = 14 * 24 * 60 * 60;

/// 動いていない窓のファイルを残す数の上限。超えたら `saved_at` の古い順に消す。
pub const MAX_DEAD_FILES: usize = 30;

/// 「持ち主が動いているか」で、プロセスの作成時刻と `started_at` のずれを
/// 許す幅 (秒)。
pub const STARTED_AT_TOLERANCE_SECS: i64 = 2;

/// `ended` に入れる値 (Ctrl+Q でわざと終えた)。
pub const ENDED_QUIT: &str = "quit";

/// 状態 (`PaneEntry::status`) だけが変わったときに書く間隔 (秒)。顔ぶれ (タブ・
/// 名前・保留・セッション) が変わったときは待たずに書く。状態は実行中／待ちで
/// 1 分に何度も変わるので、変わるたびには書かない。
pub const STATUS_ONLY_INTERVAL_SECS: i64 = 30;

fn is_false(b: &bool) -> bool {
    !*b
}

/// 窓 1 つ分の顔ぶれ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowState {
    pub version: u32,
    pub pid: u32,
    /// このプロセスの起動時刻 (UNIX 秒)。Windows では OS の作成時刻
    /// ([`process_started_at`])。
    pub started_at: i64,
    pub cwd: PathBuf,
    /// 書いた時刻 (UNIX 秒)。差分の判定では比べない。
    #[serde(default)]
    pub saved_at: i64,
    /// わざと終えたとき (Ctrl+Q) だけ `"quit"`。無ければ動いている／事故で閉じた。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<String>,
    /// タブバーの並び順。そのあとに開き待ち (`pending: true`) が続く。
    #[serde(default)]
    pub tabs: Vec<TabEntry>,
}

/// タブ 1 本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabEntry {
    /// タブに出ている名前 (`App::tab_display_name`)。開き待ちは渡されたタブ名か
    /// フォルダ名。
    pub title: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub held: bool,
    /// まだ開いていない再開待ち (`App::pending_resumes`)。
    #[serde(default, skip_serializing_if = "is_false")]
    pub pending: bool,
    /// 分割の葉の順 (`Layout::leaves`)。
    #[serde(default)]
    pub panes: Vec<PaneEntry>,
}

/// ペイン 1 つ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneEntry {
    pub session_id: Uuid,
    /// 参考情報 ([`status_name`])。開き待ちには無い。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub asleep: bool,
    /// claude が走っている (シェルに切り戻したペインは false)。
    #[serde(default, skip_serializing_if = "is_false")]
    pub claude: bool,
}

/// `ClaudeStatus` を小文字の文字列に。
pub fn status_name(s: ClaudeStatus) -> &'static str {
    match s {
        ClaudeStatus::Idle => "idle",
        ClaudeStatus::Busy => "busy",
        ClaudeStatus::Background => "background",
        ClaudeStatus::NeedsAttention => "needs_attention",
    }
}

/// 開き待ちのタブ 1 本 (ペインはセッション id だけ・最初の一言は入れない)。
pub fn pending_tab(title: String, session_id: Uuid) -> TabEntry {
    TabEntry {
        title,
        held: false,
        pending: true,
        panes: vec![PaneEntry {
            session_id,
            status: None,
            asleep: false,
            claude: false,
        }],
    }
}

/// 機能が有効か (`CCNEST_WINDOW_STATE=off` で無効)。
pub fn enabled() -> bool {
    enabled_from(std::env::var("CCNEST_WINDOW_STATE").ok().as_deref())
}

fn enabled_from(v: Option<&str>) -> bool {
    !v.is_some_and(|v| v.trim().eq_ignore_ascii_case("off"))
}

/// 置き場。`CCNEST_WINDOW_STATE_DIR` があればそれ、無ければ
/// `<data_dir>/ccnest/windows` (Windows では `%APPDATA%\ccnest\windows`)。
pub fn store_dir() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CCNEST_WINDOW_STATE_DIR").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    Some(dirs::data_dir()?.join("ccnest").join("windows"))
}

/// 窓 `pid` のファイルのパス。
pub fn file_path(dir: &Path, pid: u32) -> PathBuf {
    dir.join(format!("{pid}.json"))
}

/// 今の UNIX 秒。
pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// プロセス `pid` の作成時刻 (UNIX 秒・切り捨て)。Windows では GetProcessTimes。
/// 開けない (いない・権限が無い) なら None。Windows 以外は常に None。
pub fn process_started_at(pid: u32) -> Option<i64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
        use windows_sys::Win32::System::Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: OpenProcess は失敗時 0 を返す。得たハンドルは必ず CloseHandle する。
        // GetProcessTimes には有効なハンドルと書き込み先の FILETIME 4 つを渡す。
        let ok = unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                return None;
            }
            let ok = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user);
            CloseHandle(handle);
            ok
        };
        if ok == 0 {
            return None;
        }
        let ticks = ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64;
        Some(filetime_to_unix(ticks))
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        None
    }
}

/// FILETIME (1601-01-01 からの 100ns 単位) → UNIX 秒 (切り捨て)。
pub fn filetime_to_unix(ticks: u64) -> i64 {
    const TICKS_PER_SEC: u64 = 10_000_000;
    const EPOCH_DIFF_SECS: i64 = 11_644_473_600;
    (ticks / TICKS_PER_SEC) as i64 - EPOCH_DIFF_SECS
}

/// 作成時刻 `actual` が `started_at` と合うか (±[`STARTED_AT_TOLERANCE_SECS`])。
pub fn started_at_matches(actual: i64, started_at: i64) -> bool {
    (actual - started_at).abs() <= STARTED_AT_TOLERANCE_SECS
}

/// ファイルの持ち主 (pid と起動時刻の組) が今も動いているか。pid が生きていて、
/// そのプロセスの作成時刻が `started_at` と合う (pid の使い回しで別のプロセスが
/// 同じ番号になっていても「生きている」と読まない)。Windows 以外は pid だけで
/// 決める。
pub fn owner_alive(pid: u32, started_at: i64) -> bool {
    if !crate::remote::pid_alive(pid) {
        return false;
    }
    if cfg!(windows) {
        process_started_at(pid).is_some_and(|t| started_at_matches(t, started_at))
    } else {
        true
    }
}

/// ファイルを読む。無い・壊れている・版が違うなら None。
pub fn load(path: &Path) -> Option<WindowState> {
    let text = std::fs::read_to_string(path).ok()?;
    let state: WindowState = serde_json::from_str(&text).ok()?;
    (state.version == VERSION).then_some(state)
}

/// 自分の pid のファイルに前の持ち主 (`started_at` が違う) の分が残っていたら、
/// 退避先のファイル名 (`<pid>-<その started_at>.json`) を返す。
pub fn stale_own_rename(existing: Option<&WindowState>, started_at: i64) -> Option<String> {
    let old = existing?;
    (old.started_at != started_at).then(|| format!("{}-{}.json", old.pid, old.started_at))
}

/// 片付けの候補 1 つ (持ち主が動いていないファイル)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadFile {
    pub path: PathBuf,
    pub saved_at: i64,
}

/// 消すファイルを選ぶ: `saved_at` が [`MAX_AGE_SECS`] より古いもの全部と、
/// 残りが `max_keep` を超えた分の古い順。
pub fn select_to_remove(mut dead: Vec<DeadFile>, now: i64, max_keep: usize) -> Vec<PathBuf> {
    // 古い順 (同じ時刻はパスの順)。
    dead.sort_by(|a, b| a.saved_at.cmp(&b.saved_at).then(a.path.cmp(&b.path)));
    let (old, young): (Vec<DeadFile>, Vec<DeadFile>) = dead
        .into_iter()
        .partition(|d| now - d.saved_at > MAX_AGE_SECS);
    let over = young.len().saturating_sub(max_keep);
    old.into_iter()
        .chain(young.into_iter().take(over))
        .map(|d| d.path)
        .collect()
}

/// `dir` の `*.json` のうち、持ち主が動いていないものを片付ける。`own_pid` の
/// 名前のファイル (`<own_pid>.json`) は触らない (起動時の改名は [`Writer::open`])。
/// 壊れたファイル・版が違うファイルは触らない。消したパスを返す。
pub fn prune(dir: &Path, own_pid: u32, now: i64, alive: impl Fn(u32, i64) -> bool) -> Vec<PathBuf> {
    let own = file_path(dir, own_pid);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dead = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") || path == own {
            continue;
        }
        let Some(state) = load(&path) else {
            continue;
        };
        if !alive(state.pid, state.started_at) {
            dead.push(DeadFile {
                path,
                saved_at: state.saved_at,
            });
        }
    }
    let remove = select_to_remove(dead, now, MAX_DEAD_FILES);
    for p in &remove {
        let _ = std::fs::remove_file(p);
    }
    remove
}

/// 戻し終えた一覧の置き場 (`<dir>/restored/`)。`ccnest --restore` が移す
/// (二重に開かない)。[`MAX_AGE_SECS`] で消す。
pub const RESTORED_DIR: &str = "restored";

/// `restored/` の `*.json` のうち、`saved_at` が [`MAX_AGE_SECS`] より古いものを
/// 消す (読めないファイルはファイルの更新時刻で決める)。消したパスを返す。
pub fn prune_restored(dir: &Path, now: i64) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let saved_at = load(&path).map(|s| s.saved_at).or_else(|| {
            let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
            let secs = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
            Some(secs.as_secs() as i64)
        });
        if saved_at.is_some_and(|t| now - t > MAX_AGE_SECS) && std::fs::remove_file(&path).is_ok() {
            removed.push(path);
        }
    }
    removed
}

/// 一時ファイルに書いてから rename (読む側に書きかけを見せない)。
fn write_atomic(path: &Path, text: &str) -> bool {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, path).is_ok()
}

/// 自分の窓のファイルを書く係。イベントループが持つ。
#[derive(Debug)]
pub struct Writer {
    path: PathBuf,
    pid: u32,
    started_at: i64,
    cwd: PathBuf,
    /// 前回書いた中身 (`saved_at` を 0 にして JSON にしたもの)。
    last_key: Option<String>,
    /// 前回書いた中身から状態を除いたもの ([`lineup_key`])。
    last_lineup: Option<String>,
    /// 前回書いた時刻 (UNIX 秒)。
    last_written_at: i64,
}

/// 純粋: 顔ぶれだけの鍵 (`saved_at` と各ペインの `status` を除いた JSON)。
/// これが同じで全体が違う = 状態だけが変わった。
pub fn lineup_key(state: &WindowState) -> Option<String> {
    let mut s = state.clone();
    s.saved_at = 0;
    for pane in s.tabs.iter_mut().flat_map(|t| t.panes.iter_mut()) {
        pane.status = None;
    }
    serde_json::to_string(&s).ok()
}

/// 純粋: 状態だけの変化を今書くか。前に書いてから [`STATUS_ONLY_INTERVAL_SECS`]
/// たっていれば書く。時計が戻ったときも書く (待ち続けない)。
pub fn status_write_due(last_written_at: i64, now: i64) -> bool {
    (now - last_written_at).abs() >= STATUS_ONLY_INTERVAL_SECS
}

impl Writer {
    /// この ccnest 自身の係。無効 (`CCNEST_WINDOW_STATE=off`)・置き場が決まらない
    /// なら None。起動時の片付けと、自分の pid の古いファイルの退避もここでする。
    pub fn open_own(cwd: &Path) -> Option<Self> {
        if !enabled() {
            return None;
        }
        let dir = store_dir()?;
        let pid = std::process::id();
        let started_at = process_started_at(pid).unwrap_or_else(now_secs);
        Some(Self::open(
            &dir,
            pid,
            started_at,
            cwd,
            now_secs(),
            owner_alive,
        ))
    }

    /// `dir` に窓 `pid` の係を作る。置き場を作り、自分の pid の古いファイルを
    /// 退避し、動いていない窓のファイルを片付ける。
    pub fn open(
        dir: &Path,
        pid: u32,
        started_at: i64,
        cwd: &Path,
        now: i64,
        alive: impl Fn(u32, i64) -> bool,
    ) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let path = file_path(dir, pid);
        if let Some(name) = stale_own_rename(load(&path).as_ref(), started_at) {
            let _ = std::fs::rename(&path, dir.join(name));
        }
        prune(dir, pid, now, alive);
        prune_restored(&dir.join(RESTORED_DIR), now);
        Self {
            path,
            pid,
            started_at,
            cwd: cwd.to_path_buf(),
            last_key: None,
            last_lineup: None,
            last_written_at: 0,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 顔ぶれ `tabs` (と `ended`) の [`WindowState`]。`saved_at` は 0。
    pub fn state(&self, tabs: Vec<TabEntry>, ended: Option<&str>) -> WindowState {
        WindowState {
            version: VERSION,
            pid: self.pid,
            started_at: self.started_at,
            cwd: self.cwd.clone(),
            saved_at: 0,
            ended: ended.map(str::to_string),
            tabs,
        }
    }

    /// 前回書いた中身と違うときだけ書く (`saved_at` だけの違いでは書かない)。
    /// 顔ぶれが変わっていれば今書く。状態だけの変化は、前に書いてから
    /// [`STATUS_ONLY_INTERVAL_SECS`] たつまで待つ。
    /// 書いたら true。書けなかったら次の呼び出しでまた書きに行く。
    pub fn write_if_changed(&mut self, tabs: Vec<TabEntry>, now: i64) -> bool {
        self.write(tabs, None, now, false)
    }

    /// `force`: 状態だけの変化でも間隔を待たずに書く (終わるとき)。
    fn write(&mut self, tabs: Vec<TabEntry>, ended: Option<&str>, now: i64, force: bool) -> bool {
        let mut state = self.state(tabs, ended);
        let Ok(key) = serde_json::to_string(&state) else {
            return false;
        };
        if self.last_key.as_deref() == Some(key.as_str()) {
            return false;
        }
        let lineup = lineup_key(&state);
        let status_only = lineup.is_some() && lineup == self.last_lineup;
        if status_only && !force && !status_write_due(self.last_written_at, now) {
            return false;
        }
        state.saved_at = now;
        let Ok(text) = serde_json::to_string_pretty(&state) else {
            return false;
        };
        if write_atomic(&self.path, &text) {
            self.last_key = Some(key);
            self.last_lineup = lineup;
            self.last_written_at = now;
            true
        } else {
            false
        }
    }

    /// 終わるときに 1 回だけ呼ぶ。
    pub fn finish(&mut self, how: Finish, tabs: Vec<TabEntry>, now: i64) {
        match how {
            Finish::NoTabsLeft => {
                let _ = std::fs::remove_file(&self.path);
            }
            Finish::Quit => {
                self.write(tabs, Some(ENDED_QUIT), now, true);
            }
            Finish::Closed => {
                self.write(tabs, None, now, true);
            }
        }
    }
}

/// 終わり方 (ファイルの扱いが変わる分だけ)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    /// 最後のタブを閉じて終わった → ファイルを消す。
    NoTabsLeft,
    /// Ctrl+Q でわざと終えた → `ended: "quit"` を付けて書く。
    Quit,
    /// それ以外 (入力が切れた＝窓が閉じた など) → `ended` なしで書く。
    Closed,
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "7f460491-997d-48bd-9118-497e59f4bc95";
    const B: &str = "d86c5a88-97f6-4d96-a6c1-5433ec41d932";

    fn id(s: &str) -> Uuid {
        Uuid::parse_str(s).unwrap()
    }

    fn tab(title: &str, held: bool, sid: &str) -> TabEntry {
        TabEntry {
            title: title.to_string(),
            held,
            pending: false,
            panes: vec![PaneEntry {
                session_id: id(sid),
                status: Some(status_name(ClaudeStatus::Busy).to_string()),
                asleep: false,
                claude: true,
            }],
        }
    }

    fn never_alive(_: u32, _: i64) -> bool {
        false
    }

    fn write_state(dir: &Path, name: &str, pid: u32, started_at: i64, saved_at: i64) -> PathBuf {
        let s = WindowState {
            version: VERSION,
            pid,
            started_at,
            cwd: PathBuf::from("C:\\w"),
            saved_at,
            ended: None,
            tabs: vec![tab("t", false, A)],
        };
        let p = dir.join(name);
        std::fs::write(&p, serde_json::to_string(&s).unwrap()).unwrap();
        p
    }

    /// 既定値のフィールド (false・None) は出さず、読むときは既定値で受ける。
    #[test]
    fn json_omits_default_fields_and_reads_them_back() {
        let s = WindowState {
            version: VERSION,
            pid: 1234,
            started_at: 100,
            cwd: PathBuf::from("C:\\path\\to"),
            saved_at: 200,
            ended: None,
            tabs: vec![
                tab("名前", false, A),
                pending_tab("開き待ち".to_string(), id(B)),
            ],
        };
        let text = serde_json::to_string(&s).unwrap();
        assert!(!text.contains("ended"), "{text}");
        assert!(!text.contains("\"held\""), "{text}");
        assert!(!text.contains("asleep"), "{text}");
        assert!(text.contains("\"pending\":true"), "{text}");
        assert!(text.contains("\"status\":\"busy\""), "{text}");
        let back: WindowState = serde_json::from_str(&text).unwrap();
        assert_eq!(back, s);
        // 開き待ちのペインは session_id だけ。
        assert!(
            text.contains(&format!("{{\"session_id\":\"{B}\"}}")),
            "{text}"
        );
    }

    #[test]
    fn status_names_are_lowercase() {
        assert_eq!(status_name(ClaudeStatus::Idle), "idle");
        assert_eq!(status_name(ClaudeStatus::Busy), "busy");
        assert_eq!(status_name(ClaudeStatus::Background), "background");
        assert_eq!(status_name(ClaudeStatus::NeedsAttention), "needs_attention");
    }

    #[test]
    fn off_disables_and_anything_else_enables() {
        assert!(enabled_from(None));
        assert!(enabled_from(Some("")));
        assert!(enabled_from(Some("on")));
        assert!(!enabled_from(Some("off")));
        assert!(!enabled_from(Some(" OFF ")));
    }

    /// 1601-01-01 → 1970-01-01 の差 11644473600 秒。
    #[test]
    fn filetime_converts_to_unix_seconds() {
        assert_eq!(filetime_to_unix(116_444_736_000_000_000), 0);
        assert_eq!(filetime_to_unix(116_444_736_000_000_000 + 15_000_000), 1);
    }

    #[test]
    fn started_at_matches_within_two_seconds() {
        assert!(started_at_matches(100, 100));
        assert!(started_at_matches(102, 100));
        assert!(started_at_matches(98, 100));
        assert!(!started_at_matches(103, 100));
        assert!(!started_at_matches(97, 100));
    }

    /// 自分のプロセスは「動いている」。起動時刻が大きくずれていれば別の持ち主。
    #[test]
    fn owner_alive_knows_this_process() {
        let pid = std::process::id();
        let started = process_started_at(pid).unwrap_or_else(now_secs);
        assert!(owner_alive(pid, started));
        if cfg!(windows) {
            assert!(!owner_alive(pid, started - 3600), "pid の使い回しは別人");
        }
    }

    /// Windows では自分の作成時刻が取れて、今より前・1 日以内。
    #[cfg(windows)]
    #[test]
    fn process_started_at_reads_this_process() {
        let t = process_started_at(std::process::id()).unwrap();
        let now = now_secs();
        assert!(t <= now && now - t < 86_400, "t={t} now={now}");
    }

    /// 中身が同じなら saved_at が違っても 2 回目は書かない。変われば書く。
    #[test]
    fn writes_only_when_the_lineup_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Writer::open(dir.path(), 42, 1000, Path::new("C:\\w"), 2000, never_alive);
        assert!(w.write_if_changed(vec![tab("a", false, A)], 2000));
        let first = load(w.path()).unwrap();
        assert_eq!(first.saved_at, 2000);
        assert_eq!(first.pid, 42);
        assert_eq!(first.started_at, 1000);
        assert!(!w.write_if_changed(vec![tab("a", false, A)], 2002));
        assert_eq!(load(w.path()).unwrap().saved_at, 2000, "書き直していない");
        assert!(w.write_if_changed(vec![tab("a", true, A)], 2004));
        let second = load(w.path()).unwrap();
        assert!(second.tabs[0].held);
        assert_eq!(second.saved_at, 2004);
        assert!(
            !dir.path().join("42.json.tmp").exists(),
            "一時ファイルは残らない"
        );
    }

    fn tab_with_status(title: &str, sid: &str, status: ClaudeStatus) -> TabEntry {
        let mut t = tab(title, false, sid);
        t.panes[0].status = Some(status_name(status).to_string());
        t
    }

    /// 状態 (実行中／待ち) だけが変わったときは、前に書いてから
    /// [`STATUS_ONLY_INTERVAL_SECS`] たつまで書かない (13 本が動いていると状態は
    /// 1 分に何度も変わる)。たてば、そのときの状態で書く。
    #[test]
    fn a_status_only_change_waits_for_the_interval() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Writer::open(dir.path(), 42, 1000, Path::new("C:\\w"), 2000, never_alive);
        let busy = || vec![tab_with_status("a", A, ClaudeStatus::Busy)];
        let idle = || vec![tab_with_status("a", A, ClaudeStatus::Idle)];
        assert!(w.write_if_changed(busy(), 2000));
        assert!(
            !w.write_if_changed(idle(), 2002),
            "状態だけの変化はすぐには書かない"
        );
        assert!(!w.write_if_changed(idle(), 2000 + STATUS_ONLY_INTERVAL_SECS - 1));
        let kept = load(w.path()).unwrap();
        assert_eq!(kept.saved_at, 2000);
        assert_eq!(kept.tabs[0].panes[0].status.as_deref(), Some("busy"));
        assert!(w.write_if_changed(idle(), 2000 + STATUS_ONLY_INTERVAL_SECS));
        let later = load(w.path()).unwrap();
        assert_eq!(later.tabs[0].panes[0].status.as_deref(), Some("idle"));
        // 書いたあとは、同じ中身なら何度呼んでも書かない。
        assert!(!w.write_if_changed(idle(), 2000 + STATUS_ONLY_INTERVAL_SECS * 3));
    }

    /// 顔ぶれ (タブ・名前・保留・セッション) が変わったら、間隔を待たずに書く。
    /// そのとき状態も今の値で入る。
    #[test]
    fn a_lineup_change_is_written_at_once_with_the_current_status() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Writer::open(dir.path(), 42, 1000, Path::new("C:\\w"), 2000, never_alive);
        assert!(w.write_if_changed(vec![tab_with_status("a", A, ClaudeStatus::Busy)], 2000));
        assert!(w.write_if_changed(
            vec![
                tab_with_status("a", A, ClaudeStatus::Idle),
                tab_with_status("b", B, ClaudeStatus::Busy),
            ],
            2002
        ));
        let s = load(w.path()).unwrap();
        assert_eq!(s.tabs.len(), 2);
        assert_eq!(s.tabs[0].panes[0].status.as_deref(), Some("idle"));
    }

    /// 時計が戻っても、状態だけの変化を書かないままにはしない。
    #[test]
    fn a_clock_step_backwards_does_not_block_status_writes() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Writer::open(dir.path(), 42, 1000, Path::new("C:\\w"), 9000, never_alive);
        assert!(w.write_if_changed(vec![tab_with_status("a", A, ClaudeStatus::Busy)], 9000));
        assert!(w.write_if_changed(vec![tab_with_status("a", A, ClaudeStatus::Idle)], 5000));
    }

    /// 終わるときは、状態だけの違いでも間隔を待たずに書く (最後の状態を残す)。
    #[test]
    fn finish_writes_a_status_only_change_without_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Writer::open(dir.path(), 7, 1, Path::new("C:\\w"), 10, never_alive);
        w.write_if_changed(vec![tab_with_status("a", A, ClaudeStatus::Busy)], 10);
        w.finish(
            Finish::Closed,
            vec![tab_with_status("a", A, ClaudeStatus::Idle)],
            11,
        );
        let s = load(w.path()).unwrap();
        assert_eq!(s.tabs[0].panes[0].status.as_deref(), Some("idle"));
        assert_eq!(s.saved_at, 11);
    }

    /// 測るだけ (`cargo test tick_cost -- --ignored --nocapture`): 13 タブの窓で、
    /// 何も変わっていない tick 1 回 (組み立て済みの顔ぶれ → 鍵を作って比べる) に
    /// かかる時間。
    #[test]
    #[ignore]
    fn tick_cost_with_13_tabs() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Writer::open(dir.path(), 42, 1000, Path::new("C:\\w"), 2000, never_alive);
        let tabs = || -> Vec<TabEntry> {
            (0..13)
                .map(|i| tab(&format!("タブの名前 {i} を長めに付けておく"), i % 4 == 0, A))
                .collect()
        };
        assert!(w.write_if_changed(tabs(), 2000));
        let n = 10_000;
        let t = std::time::Instant::now();
        for i in 0..n {
            assert!(!w.write_if_changed(tabs(), 2000 + i));
        }
        let per = t.elapsed().as_secs_f64() * 1e6 / n as f64;
        let size = std::fs::metadata(w.path()).unwrap().len();
        println!("tick_cost: {per:.1} us per unchanged tick, file {size} bytes");
    }

    #[test]
    fn lineup_key_ignores_status_only() {
        let dir = tempfile::tempdir().unwrap();
        let w = Writer::open(dir.path(), 7, 1, Path::new("C:\\w"), 10, never_alive);
        let busy = w.state(vec![tab_with_status("a", A, ClaudeStatus::Busy)], None);
        let idle = w.state(vec![tab_with_status("a", A, ClaudeStatus::Idle)], None);
        let renamed = w.state(vec![tab_with_status("b", A, ClaudeStatus::Busy)], None);
        assert_eq!(lineup_key(&busy), lineup_key(&idle));
        assert_ne!(lineup_key(&busy), lineup_key(&renamed));
        let quit = w.state(
            vec![tab_with_status("a", A, ClaudeStatus::Busy)],
            Some(ENDED_QUIT),
        );
        assert_ne!(lineup_key(&busy), lineup_key(&quit), "ended は顔ぶれの側");
    }

    #[test]
    fn finish_quit_marks_ended_and_closed_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Writer::open(dir.path(), 7, 1, Path::new("C:\\w"), 10, never_alive);
        w.write_if_changed(vec![tab("a", false, A)], 10);
        w.finish(Finish::Quit, vec![tab("a", false, A)], 11);
        assert_eq!(load(w.path()).unwrap().ended.as_deref(), Some("quit"));

        let dir2 = tempfile::tempdir().unwrap();
        let mut w2 = Writer::open(dir2.path(), 7, 1, Path::new("C:\\w"), 10, never_alive);
        w2.write_if_changed(vec![tab("a", false, A)], 10);
        w2.finish(Finish::Closed, vec![tab("b", false, B)], 11);
        let s = load(w2.path()).unwrap();
        assert_eq!(s.ended, None);
        assert_eq!(s.tabs[0].title, "b", "最後の顔ぶれで書く");
    }

    #[test]
    fn finish_with_no_tabs_left_removes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Writer::open(dir.path(), 7, 1, Path::new("C:\\w"), 10, never_alive);
        w.write_if_changed(vec![tab("a", false, A)], 10);
        assert!(w.path().exists());
        w.finish(Finish::NoTabsLeft, Vec::new(), 11);
        assert!(!w.path().exists());
    }

    #[test]
    fn select_to_remove_drops_old_and_overflow_oldest_first() {
        let now = 100 * 86_400;
        let day = 86_400;
        let f = |name: &str, saved_at: i64| DeadFile {
            path: PathBuf::from(name),
            saved_at,
        };
        // 15 日前は消える。14 日ちょうどは残る。
        let got = select_to_remove(
            vec![
                f("old", now - 15 * day),
                f("edge", now - 14 * day),
                f("new", now),
            ],
            now,
            30,
        );
        assert_eq!(got, vec![PathBuf::from("old")]);
        // 上限 2 を超えた 1 個は、いちばん古いもの。
        let got = select_to_remove(
            vec![f("c", now - 1), f("a", now - 3), f("b", now - 2)],
            now,
            2,
        );
        assert_eq!(got, vec![PathBuf::from("a")]);
    }

    /// 動いている窓・壊れたファイル・json 以外は触らない。動いていない古い窓は消す。
    #[test]
    fn prune_removes_only_dead_files() {
        let dir = tempfile::tempdir().unwrap();
        let now = 100 * 86_400;
        let alive_old = write_state(dir.path(), "1.json", 1, 50, now - 20 * 86_400);
        let dead_old = write_state(dir.path(), "2.json", 2, 50, now - 20 * 86_400);
        let dead_new = write_state(dir.path(), "3-50.json", 3, 50, now - 86_400);
        let broken = dir.path().join("4.json");
        std::fs::write(&broken, "{ not json").unwrap();
        let other = dir.path().join("note.txt");
        std::fs::write(&other, "x").unwrap();
        let removed = prune(dir.path(), 999, now, |pid, _| pid == 1);
        assert_eq!(removed, vec![dead_old.clone()]);
        assert!(alive_old.exists());
        assert!(!dead_old.exists());
        assert!(dead_new.exists());
        assert!(broken.exists(), "壊れたファイルは無視");
        assert!(other.exists());
    }

    /// 動いていない窓が上限を超えたら、古い順に消して上限まで減らす。
    #[test]
    fn prune_keeps_at_most_max_dead_files() {
        let dir = tempfile::tempdir().unwrap();
        let now = 100 * 86_400;
        for i in 0..(MAX_DEAD_FILES as i64 + 3) {
            write_state(
                dir.path(),
                &format!("{}.json", 100 + i),
                (100 + i) as u32,
                1,
                now - 1000 + i,
            );
        }
        let removed = prune(dir.path(), 999, now, never_alive);
        assert_eq!(removed.len(), 3);
        for i in 0..3 {
            assert!(!dir.path().join(format!("{}.json", 100 + i)).exists());
        }
        assert!(dir.path().join(format!("{}.json", 103)).exists());
    }

    /// 自分と同じ pid の前の持ち主のファイルは、上書きする前に名前を変えて残す。
    #[test]
    fn stale_file_with_own_pid_is_renamed_before_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let now = 100 * 86_400;
        write_state(dir.path(), "42.json", 42, 500, now - 10);
        let mut w = Writer::open(dir.path(), 42, 900, Path::new("C:\\w"), now, never_alive);
        let kept = dir.path().join("42-500.json");
        assert!(kept.exists(), "前の持ち主の一覧が残る");
        assert_eq!(load(&kept).unwrap().started_at, 500);
        w.write_if_changed(vec![tab("mine", false, B)], now);
        assert_eq!(load(w.path()).unwrap().started_at, 900);
        assert!(kept.exists(), "最近のものなので片付けでも消えない");
    }

    /// 戻し終えた一覧 (`restored/`) は 14 日で消える。起動時の片付けで一緒に。
    #[test]
    fn restored_lists_are_removed_after_14_days_at_start() {
        let dir = tempfile::tempdir().unwrap();
        let now = 100 * 86_400;
        let restored = dir.path().join(RESTORED_DIR);
        std::fs::create_dir_all(&restored).unwrap();
        let old = write_state(&restored, "5.json", 5, 1, now - 15 * 86_400);
        let new = write_state(&restored, "6.json", 6, 1, now - 86_400);
        let _w = Writer::open(dir.path(), 42, 900, Path::new("C:\\w"), now, never_alive);
        assert!(!old.exists(), "15 日前の戻し済みは消える");
        assert!(new.exists(), "1 日前の戻し済みは残る");
    }

    #[test]
    fn stale_own_rename_only_when_started_at_differs() {
        let s = WindowState {
            version: VERSION,
            pid: 42,
            started_at: 500,
            cwd: PathBuf::new(),
            saved_at: 0,
            ended: None,
            tabs: Vec::new(),
        };
        assert_eq!(stale_own_rename(None, 500), None);
        assert_eq!(stale_own_rename(Some(&s), 500), None);
        assert_eq!(
            stale_own_rename(Some(&s), 900).as_deref(),
            Some("42-500.json")
        );
    }

    #[test]
    fn load_ignores_broken_or_other_version_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("1.json");
        std::fs::write(&p, "{ not json").unwrap();
        assert!(load(&p).is_none());
        std::fs::write(
            &p,
            r#"{"version":2,"pid":1,"started_at":1,"cwd":"x","tabs":[]}"#,
        )
        .unwrap();
        assert!(load(&p).is_none());
        std::fs::write(&p, r#"{"version":1,"pid":1,"started_at":1,"cwd":"x"}"#).unwrap();
        assert_eq!(load(&p).unwrap().tabs, Vec::new());
    }
}

// Version History
// ver0.1 - 2026-12-05 - New: each window keeps writing its tab lineup to
//                       %APPDATA%\ccnest\windows\<pid>.json (only when it
//                       changes, on the 2 s tick). Ctrl+Q writes ended:"quit",
//                       closing the last tab removes the file, a closed window
//                       leaves the last lineup. Startup prunes files of dead
//                       windows (14 days / 30 files) and keeps a stale file of
//                       the same pid as <pid>-<started_at>.json.
//                       CCNEST_WINDOW_STATE_DIR / CCNEST_WINDOW_STATE=off.
// ver0.2 - 2026-12-05 - A change of pane status alone (busy / idle flips many
//                       times a minute with a dozen tabs) is written at most
//                       every STATUS_ONLY_INTERVAL_SECS (30 s); a lineup change
//                       is still written on the next tick, and finish() writes
//                       at once (lineup_key / status_write_due).
// ver0.3 - 2026-12-05 - RESTORED_DIR ("restored/"): lists that `ccnest --restore`
//                       has opened again are moved there; prune_restored()
//                       removes them after 14 days, from Writer::open next to
//                       prune().
