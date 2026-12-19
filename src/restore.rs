//! 閉じた窓のタブを開き直す口 (`ccnest --restore` / `--restore-file` /
//! `--closed-windows`)。
//!
//! 読むのは各窓が書き続けている顔ぶれのファイル (`crate::window_state`・
//! `windows/<pid>.json`)。持ち主 (中身の `pid` と `started_at`) が動いていない
//! ファイルが「閉じた窓」。`ended` の有無は問わない (`"quit"` = Ctrl+Q でわざと
//! 終えた窓も戻せる)。
//!
//! - 1 セッション 1 タブで戻す (分割していたタブはペインごとに 1 タブ)。タブの順
//!   → ペインの順
//! - id は会話ファイルの `continued-in` をたどった最新の id (最大 10 段)
//! - 会話ファイルが無いセッション・動いている窓ですでに開いているセッション・
//!   同じ id の 2 回目は開かない
//! - `--restore-prompt-file` の文面は保留でないタブにだけ付け、付けたセッション
//!   だけ最後の `permissionMode` で始める
//! - 戻した一覧は `windows/restored/` へ移す (二重に開かない)
//!
//! 判定は純粋関数 ([`split_live`] / [`pick_latest`] / [`follow_chain`] /
//! [`open_sessions`] / [`plan`] / [`closed_entries`]) に寄せ、ファイルを読む
//! 部分は薄い包み ([`prepare_launch`] / [`prepare_add`] / [`closed_windows_json`])。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use uuid::Uuid;

use crate::claude::session;
use crate::cli::ResumeSpec;
use crate::remote::{SkipReason, Skipped};
use crate::window_state::{self, WindowState};

/// `continued-in` をたどる最大の段数。
pub const MAX_FOLLOW: usize = 10;

/// 置き場の 1 ファイル。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub path: PathBuf,
    pub state: WindowState,
}

/// `dir` 直下の `*.json` で読めるもの全部 (`restored/` の中は見ない)。
pub fn load_dir(dir: &Path) -> Vec<Listed> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Listed> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("json"))
        .filter_map(|path| window_state::load(&path).map(|state| Listed { path, state }))
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// 純粋: 動いている窓のファイルと閉じた窓のファイルに分ける。閉じた窓は
/// `saved_at` の新しい順 (同じ時刻はパスの順)。
pub fn split_live(
    all: Vec<Listed>,
    alive: impl Fn(u32, i64) -> bool,
) -> (Vec<Listed>, Vec<Listed>) {
    let (live, mut closed): (Vec<Listed>, Vec<Listed>) = all
        .into_iter()
        .partition(|l| alive(l.state.pid, l.state.started_at));
    closed.sort_by(|a, b| {
        b.state
            .saved_at
            .cmp(&a.state.saved_at)
            .then(a.path.cmp(&b.path))
    });
    (live, closed)
}

/// 純粋: 同じフォルダか (区切りの `/` と `\`・末尾の区切り・Windows では大文字
/// 小文字を区別しない)。
pub fn same_dir(a: &Path, b: &Path) -> bool {
    fn norm(p: &Path) -> String {
        let s = p.to_string_lossy().replace('/', "\\");
        let s = s.trim_end_matches('\\');
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s.to_string()
        }
    }
    norm(a) == norm(b)
}

/// 純粋: `cwd` でいちばん最近閉じた窓 (`closed` は [`split_live`] の新しい順)。
pub fn pick_latest<'a>(closed: &'a [Listed], cwd: &Path) -> Option<&'a Listed> {
    closed.iter().find(|l| same_dir(&l.state.cwd, cwd))
}

/// 純粋: `start` から `continued-in` (`next`) をたどった最新の id。行き先の会話
/// ファイルが無い (`exists` が偽) なら、ファイルのある最後の id で止める。輪に
/// なったら止める。最大 [`MAX_FOLLOW`] 段。
pub fn follow_chain(
    start: Uuid,
    next: impl Fn(&Uuid) -> Option<Uuid>,
    exists: impl Fn(&Uuid) -> bool,
) -> Uuid {
    let mut cur = start;
    let mut seen = HashSet::from([start]);
    for _ in 0..MAX_FOLLOW {
        let Some(n) = next(&cur) else {
            break;
        };
        if !seen.insert(n) || !exists(&n) {
            break;
        }
        cur = n;
    }
    cur
}

/// 純粋: 動いている窓で開いているセッション (各ペインの id と、それをたどった
/// id)。`follow` は (その窓のフォルダ, id) → 最新の id。
pub fn open_sessions(live: &[Listed], follow: impl Fn(&Path, &Uuid) -> Uuid) -> HashSet<Uuid> {
    let mut open = HashSet::new();
    for l in live {
        for pane in l.state.tabs.iter().flat_map(|t| t.panes.iter()) {
            open.insert(pane.session_id);
            open.insert(follow(&l.state.cwd, &pane.session_id));
        }
    }
    open
}

/// 一覧 1 つを戻す段取り。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    /// 開くセッション (タブの順 → ペインの順)。
    pub specs: Vec<ResumeSpec>,
    /// id が変わったセッション (元の id, 最新の id)。保留と手で付けた名前を写す。
    pub moved: Vec<(Uuid, Uuid)>,
    /// 保留のタブにあったセッション (最新の id)。保留のまま戻す。
    pub held: Vec<Uuid>,
    /// 開かないセッション (最新の id と理由)。
    pub skipped: Vec<Skipped>,
}

/// 純粋: 一覧 `state` → 開き直すセッション。
/// - `open`: 動いている窓で開いているセッション ([`open_sessions`])
/// - `follow`: id → 最新の id ([`follow_chain`])
/// - `has_log`: 会話ファイルがあるか
/// - `prompt`: 最初の一言 (保留のタブには付けない)
/// - `mode_of`: 最後の開始モード (文面を付けるセッションだけ聞く)
pub fn plan(
    state: &WindowState,
    open: &HashSet<Uuid>,
    follow: impl Fn(&Uuid) -> Uuid,
    has_log: impl Fn(&Uuid) -> bool,
    prompt: Option<&str>,
    mode_of: impl Fn(&Uuid) -> Option<String>,
) -> Plan {
    let mut out = Plan::default();
    let mut seen: HashSet<Uuid> = HashSet::new();
    for tab in &state.tabs {
        for pane in &tab.panes {
            let orig = pane.session_id;
            let id = follow(&orig);
            let reason = if open.contains(&orig) || open.contains(&id) || seen.contains(&id) {
                Some(SkipReason::AlreadyOpen)
            } else if !has_log(&id) {
                Some(SkipReason::NoSessionLog)
            } else {
                None
            };
            if let Some(reason) = reason {
                out.skipped.push(Skipped {
                    session_id: id,
                    reason,
                });
                continue;
            }
            seen.insert(id);
            let prompt = if tab.held {
                None
            } else {
                prompt.map(str::to_string)
            };
            let permission_mode = if prompt.is_some() {
                mode_of(&id).filter(|m| !m.is_empty() && m.chars().all(|c| c.is_ascii_alphabetic()))
            } else {
                None
            };
            let title = Some(tab.title.trim().to_string()).filter(|t| !t.is_empty());
            out.specs.push(ResumeSpec {
                session_id: id,
                title,
                prompt,
                permission_mode,
                model: None,
            });
            if id != orig {
                out.moved.push((orig, id));
            }
            if tab.held {
                out.held.push(id);
            }
        }
    }
    out
}

/// `--restore-model`: 開く全セッションをこのモデルで始める (`claude --model`)。
/// None なら何もしない (claude の既定)。
pub fn set_model(plan: &mut Plan, model: Option<&str>) {
    if let Some(m) = model {
        for spec in &mut plan.specs {
            spec.model = Some(m.to_string());
        }
    }
}

/// `cwd` の会話ファイル `id` のパス。
fn log_path(cwd: &Path, id: &Uuid) -> Option<PathBuf> {
    session::session_path(cwd, &id.to_string())
}

fn has_log(cwd: &Path, id: &Uuid) -> bool {
    log_path(cwd, id).is_some_and(|p| p.is_file())
}

/// `cwd` の会話ファイルで `id` の `continued-in` をたどる。
fn follow_in(cwd: &Path, id: &Uuid) -> Uuid {
    follow_chain(
        *id,
        |i| log_path(cwd, i).and_then(|p| session::continued_in(&p)),
        |i| has_log(cwd, i),
    )
}

fn mode_in(cwd: &Path, id: &Uuid) -> Option<String> {
    log_path(cwd, id).and_then(|p| session::last_permission_mode(&p))
}

/// 一覧 `state` を、会話ファイルを `cwd` で探して戻す段取り。
fn plan_in(state: &WindowState, open: &HashSet<Uuid>, cwd: &Path, prompt: Option<&str>) -> Plan {
    plan(
        state,
        open,
        |id| follow_in(cwd, id),
        |id| has_log(cwd, id),
        prompt,
        |id| mode_in(cwd, id),
    )
}

/// 置き場を読んで (動いている窓, 閉じた窓) に分ける。置き場が決まらなければ空。
fn read_store() -> (Option<PathBuf>, Vec<Listed>, Vec<Listed>) {
    match window_state::store_dir() {
        Some(dir) => {
            let (live, closed) = split_live(load_dir(&dir), window_state::owner_alive);
            (Some(dir), live, closed)
        }
        None => (None, Vec::new(), Vec::new()),
    }
}

/// 名指しの一覧を読む。
fn load_named(path: &Path) -> Result<Listed> {
    let state = window_state::load(path).ok_or_else(|| {
        anyhow!(
            "--restore-file: {} を読めません (無い・壊れている・形の版が違う)",
            path.display()
        )
    })?;
    Ok(Listed {
        path: path.to_path_buf(),
        state,
    })
}

/// 戻す段取りの結果 (起動・`--add` で共通)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// タブを開くフォルダ。
    pub cwd: PathBuf,
    /// 戻す一覧 (無ければ「戻せる窓がない」)。
    pub source: Option<Listed>,
    pub plan: Plan,
}

impl Prepared {
    /// 戻したあと `restored/` へ移してよい一覧。持ち主が動いている・もう
    /// `restored/` の中にあるなら None。
    pub fn movable_source(&self) -> Option<&Path> {
        let src = self.source.as_ref()?;
        if window_state::owner_alive(src.state.pid, src.state.started_at) {
            return None;
        }
        let in_restored = src
            .path
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|n| n == window_state::RESTORED_DIR);
        (!in_restored).then_some(src.path.as_path())
    }

    /// 起動したあとに出すお知らせ。
    pub fn notice(&self) -> String {
        if self.source.is_none() {
            return "戻せる窓がありません (このフォルダの閉じた窓がありません)".to_string();
        }
        let n = self.plan.specs.len();
        let k = self.plan.skipped.len();
        if n == 0 {
            return format!(
                "戻せる窓がありません (閉じた窓の {k} 件は、すでに開いているか会話ログがありません)"
            );
        }
        if k == 0 {
            format!("閉じた窓のタブを {n} 件戻します (2 秒ごとに 1 つずつ)")
        } else {
            format!(
                "閉じた窓のタブを {n} 件戻します (すでに開いている・会話ログが無い {k} 件は飛ばしました)"
            )
        }
    }
}

/// 起動 (`ccnest [<cwd>] --restore` / `--restore-file <path>`) の段取り。
/// `--restore-file` が読めなければエラー (窓を開く前に止める)。戻せる窓が
/// 無いのはエラーにしない (普通に起動してお知らせ)。
pub fn prepare_launch(
    cwd: Option<PathBuf>,
    file: Option<&Path>,
    prompt: Option<&str>,
) -> Result<Prepared> {
    let (_, live, closed) = read_store();
    let source = match file {
        Some(f) => Some(load_named(f)?),
        None => {
            let here = match &cwd {
                Some(c) => c.clone(),
                None => std::env::current_dir().context("current_dir")?,
            };
            pick_latest(&closed, &here).cloned()
        }
    };
    let cwd = match (cwd, &source, file) {
        (Some(c), _, _) => c,
        (None, Some(s), Some(_)) => s.state.cwd.clone(),
        _ => std::env::current_dir().context("current_dir")?,
    };
    let plan = match &source {
        Some(s) => {
            let open = open_sessions(&live, follow_in);
            plan_in(&s.state, &open, &cwd, prompt)
        }
        None => Plan::default(),
    };
    Ok(Prepared { cwd, source, plan })
}

/// `--add [--to <pid>] --restore` / `--restore-file` の段取り。宛先の窓のフォルダは、
/// その窓自身の顔ぶれファイル (`pid` が宛先で持ち主が動いている) の `cwd`。
/// `--restore` で取れなければ、戻せる窓が無ければ理由つきのエラー。
pub fn prepare_add(target: u32, file: Option<&Path>, prompt: Option<&str>) -> Result<Prepared> {
    let (dir, live, closed) = read_store();
    let target_cwd = live
        .iter()
        .find(|l| l.state.pid == target)
        .map(|l| l.state.cwd.clone());
    let (cwd, source) = match file {
        Some(f) => {
            let s = load_named(f)?;
            (target_cwd.unwrap_or_else(|| s.state.cwd.clone()), s)
        }
        None => {
            let Some(cwd) = target_cwd else {
                let where_ = dir
                    .map(|d| d.display().to_string())
                    .unwrap_or_else(|| "(置き場が決まりません)".to_string());
                return Err(anyhow!(
                    "宛先の窓 (pid {target}) の顔ぶれファイルが {where_} にありません。v0.1.58 より前の版の窓か、CCNEST_WINDOW_STATE=off で動いている窓です (窓のフォルダが分からないので --restore を使えません。--restore-file <path> で名指ししてください)"
                ));
            };
            let Some(s) = pick_latest(&closed, &cwd).cloned() else {
                return Err(anyhow!(
                    "戻せる窓がありません (フォルダ {} の閉じた窓がありません)",
                    cwd.display()
                ));
            };
            (cwd, s)
        }
    };
    let open = open_sessions(&live, follow_in);
    let plan = plan_in(&source.state, &open, &cwd, prompt);
    Ok(Prepared {
        cwd,
        source: Some(source),
        plan,
    })
}

/// id が変わったセッションへ保留・手で付けた名前・グループ・親タブの印を写し、保留の
/// タブにあったセッションを保留にする (眠ったまま・保留のまま戻す)。ストアのパスは
/// `CCNEST_TAB_HOLDS` / `CCNEST_TAB_NAMES` / `CCNEST_TAB_GROUPS` / `CCNEST_TAB_PARENT`
/// に従う。
pub fn carry_marks(plan: &Plan, now: i64) {
    carry_marks_at(
        crate::tab_holds::store_path().as_deref(),
        crate::tab_names::store_path().as_deref(),
        plan,
        now,
    );
    carry_groups_at(crate::tab_groups::store_path().as_deref(), plan, now);
    carry_parent_at(crate::tab_parent::store_path().as_deref(), plan, now);
}

/// id が変わったセッションへ親タブの印を写す (v0.1.71)。新しい id にもう印があれば
/// そのまま。
pub fn carry_parent_at(parent: Option<&Path>, plan: &Plan, now: i64) {
    let Some(path) = parent else {
        return;
    };
    let moved: Vec<(String, String)> = plan
        .moved
        .iter()
        .map(|(old, new)| (old.to_string(), new.to_string()))
        .collect();
    crate::tab_parent::carry(path, &moved, now);
}

/// id が変わったセッションへグループを写す (付けた人 `by` もそのまま)。新しい id に
/// もうグループ (手で外したものも含む) があれば上書きしない。
pub fn carry_groups_at(groups: Option<&Path>, plan: &Plan, now: i64) {
    let Some(path) = groups else {
        return;
    };
    for (old, new) in &plan.moved {
        let new = new.to_string();
        if crate::tab_groups::lookup(path, &new).is_some() {
            continue;
        }
        if let Some(e) = crate::tab_groups::lookup(path, &old.to_string()) {
            crate::tab_groups::set(path, std::slice::from_ref(&new), &e.group, e.by, now);
        }
    }
}

/// [`carry_marks`] の本体 (ストアのパスを注入)。
pub fn carry_marks_at(holds: Option<&Path>, names: Option<&Path>, plan: &Plan, now: i64) {
    if let Some(path) = holds {
        let current = crate::tab_holds::load(path);
        let mut add: Vec<String> = plan
            .moved
            .iter()
            .filter(|(old, _)| current.contains_key(&old.to_string()))
            .map(|(_, new)| new.to_string())
            .chain(plan.held.iter().map(Uuid::to_string))
            .filter(|id| !current.contains_key(id))
            .collect();
        add.sort();
        add.dedup();
        if !add.is_empty() {
            crate::tab_holds::set(path, &add, now);
        }
    }
    if let Some(path) = names {
        for (old, new) in &plan.moved {
            let new = new.to_string();
            if crate::tab_names::lookup(path, &new).is_some() {
                continue;
            }
            if let Some(name) = crate::tab_names::lookup(path, &old.to_string()) {
                crate::tab_names::set(path, std::slice::from_ref(&new), &name, now);
            }
        }
    }
}

/// 戻した一覧を `<置き場>/restored/` へ移す。同じ名前があれば
/// `<名前>-<今の秒>.json`。移した先を返す。
pub fn mark_restored(path: &Path, now: i64) -> Result<PathBuf> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("{} の置き場が分かりません", path.display()))?;
    let dir = parent.join(window_state::RESTORED_DIR);
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let name = path
        .file_name()
        .ok_or_else(|| anyhow!("{} はファイルではありません", path.display()))?;
    let mut dest = dir.join(name);
    if dest.exists() {
        let stem = path.file_stem().unwrap_or(name).to_string_lossy();
        dest = dir.join(format!("{stem}-{now}.json"));
    }
    std::fs::rename(path, &dest)
        .with_context(|| format!("move {} to {}", path.display(), dest.display()))?;
    Ok(dest)
}

/// `--closed-windows` の 1 件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClosedEntry {
    pub file: PathBuf,
    pub cwd: PathBuf,
    pub saved_at: i64,
    pub ended: Option<String>,
    /// 戻せるセッションの数 (会話ファイルがあり、動いている窓で開いていない)。
    pub tabs: usize,
    /// 同じフォルダで動いている窓の pid (複数なら `saved_at` が新しい方)。
    pub live_pid: Option<u32>,
}

/// 純粋: 閉じた窓の一覧 (新しい順のまま)。戻せるセッションが 0 の窓は出さない。
/// `count` は 1 件の戻せるセッションの数。
pub fn closed_entries(
    live: &[Listed],
    closed: &[Listed],
    count: impl Fn(&Listed) -> usize,
) -> Vec<ClosedEntry> {
    closed
        .iter()
        .filter_map(|c| {
            let tabs = count(c);
            (tabs > 0).then(|| ClosedEntry {
                file: c.path.clone(),
                cwd: c.state.cwd.clone(),
                saved_at: c.state.saved_at,
                ended: c.state.ended.clone(),
                tabs,
                live_pid: live
                    .iter()
                    .filter(|l| same_dir(&l.state.cwd, &c.state.cwd))
                    .max_by_key(|l| l.state.saved_at)
                    .map(|l| l.state.pid),
            })
        })
        .collect()
}

/// 純粋: JSON の ASCII 以外を `\uXXXX` にする (PowerShell 5.1 が標準出力を
/// OEM コードページで読んでも文字化けしない)。serde_json の出力では ASCII 以外は
/// 文字列の中にしか無いので、置き換えても JSON のまま。
pub fn ascii_json(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut buf = [0u16; 2];
            for unit in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

/// `ccnest --closed-windows` の出力 (JSON の配列・新しい順・ASCII だけ)。
pub fn closed_windows_json() -> Result<String> {
    let (_, live, closed) = read_store();
    let open = open_sessions(&live, follow_in);
    let entries = closed_entries(&live, &closed, |c| {
        plan(
            &c.state,
            &open,
            |id| follow_in(&c.state.cwd, id),
            |id| has_log(&c.state.cwd, id),
            None,
            |_| None,
        )
        .specs
        .len()
    });
    Ok(ascii_json(&serde_json::to_string_pretty(&entries)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_state::{PaneEntry, TabEntry, VERSION};
    use std::collections::HashMap;

    fn id(n: u8) -> Uuid {
        Uuid::from_bytes([n; 16])
    }

    fn pane(sid: Uuid) -> PaneEntry {
        PaneEntry {
            session_id: sid,
            status: None,
            asleep: false,
            claude: true,
        }
    }

    fn tab(title: &str, held: bool, sids: &[Uuid]) -> TabEntry {
        TabEntry {
            title: title.to_string(),
            held,
            pending: false,
            panes: sids.iter().copied().map(pane).collect(),
        }
    }

    fn state(pid: u32, cwd: &str, saved_at: i64, tabs: Vec<TabEntry>) -> WindowState {
        WindowState {
            version: VERSION,
            pid,
            started_at: 1000 + pid as i64,
            cwd: PathBuf::from(cwd),
            saved_at,
            ended: None,
            tabs,
        }
    }

    fn listed(name: &str, s: WindowState) -> Listed {
        Listed {
            path: PathBuf::from(name),
            state: s,
        }
    }

    #[test]
    fn same_dir_ignores_separators_and_trailing_slash() {
        assert!(same_dir(Path::new(r"C:\w\repo"), Path::new(r"C:\w\repo\")));
        assert!(same_dir(Path::new(r"C:\w\repo"), Path::new("C:/w/repo")));
        assert!(!same_dir(Path::new(r"C:\w\repo"), Path::new(r"C:\w\repo2")));
        if cfg!(windows) {
            assert!(same_dir(Path::new(r"C:\W\Repo"), Path::new(r"c:\w\repo")));
        }
    }

    /// 動いている窓は候補にならない。同じフォルダの閉じた窓のうち最新が選ばれる
    /// (`ended` の有無は問わない)。
    #[test]
    fn picks_the_newest_closed_window_of_the_folder() {
        let mut quit = state(3, r"C:\w\a", 300, vec![tab("t", false, &[id(3)])]);
        quit.ended = Some("quit".to_string());
        let all = vec![
            listed("1.json", state(1, r"C:\w\a", 100, vec![])),
            listed("2.json", state(2, r"C:\w\a", 900, vec![])), // 動いている
            listed("3.json", quit),
            listed("4.json", state(4, r"C:\w\b", 999, vec![])),
        ];
        let (live, closed) = split_live(all, |pid, _| pid == 2);
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].state.pid, 2);
        let order: Vec<u32> = closed.iter().map(|l| l.state.pid).collect();
        assert_eq!(order, [4, 3, 1], "新しい順");
        assert_eq!(
            pick_latest(&closed, Path::new(r"C:\w\a"))
                .unwrap()
                .state
                .pid,
            3
        );
        assert_eq!(
            pick_latest(&closed, Path::new(r"C:\w\b\"))
                .unwrap()
                .state
                .pid,
            4
        );
        assert!(pick_latest(&closed, Path::new(r"C:\w\c")).is_none());
    }

    fn chain(links: &[(u8, u8)]) -> HashMap<Uuid, Uuid> {
        links.iter().map(|(a, b)| (id(*a), id(*b))).collect()
    }

    #[test]
    fn follow_chain_goes_to_the_newest_existing_id() {
        let links = chain(&[(1, 2), (2, 3)]);
        let next = |i: &Uuid| links.get(i).copied();
        assert_eq!(follow_chain(id(1), next, |_| true), id(3));
        assert_eq!(follow_chain(id(3), next, |_| true), id(3), "印が無い");
        // 3 の会話ファイルが無い → ファイルのある最後の 2 で止める。
        assert_eq!(follow_chain(id(1), next, |i| *i != id(3)), id(2));
    }

    #[test]
    fn follow_chain_stops_on_a_loop_and_after_10_steps() {
        let looped = chain(&[(1, 2), (2, 3), (3, 1)]);
        assert_eq!(
            follow_chain(id(1), |i| looped.get(i).copied(), |_| true),
            id(3)
        );
        let long: HashMap<Uuid, Uuid> = (1..30u8).map(|n| (id(n), id(n + 1))).collect();
        assert_eq!(
            follow_chain(id(1), |i| long.get(i).copied(), |_| true),
            id(1 + MAX_FOLLOW as u8),
            "最大 10 段"
        );
    }

    #[test]
    fn open_sessions_has_pane_ids_and_their_newest_ids() {
        let live = vec![listed(
            "9.json",
            state(9, r"C:\w", 1, vec![tab("a", false, &[id(1), id(2)])]),
        )];
        let open = open_sessions(&live, |_, i| if *i == id(1) { id(7) } else { *i });
        assert_eq!(open, HashSet::from([id(1), id(2), id(7)]));
    }

    /// タブの順 → ペインの順・分割はペインごとに 1 タブ・タブ名・最新の id。
    /// 保留のタブには文面もモードも付けない。開いている物・会話ログが無い物・
    /// 同じ id の 2 回目は飛ばす。
    #[test]
    fn plan_orders_dedups_and_skips() {
        let s = state(
            5,
            r"C:\w",
            1,
            vec![
                tab("one", false, &[id(1)]),
                tab("split", false, &[id(2), id(3)]),
                tab("held", true, &[id(4)]),
                tab("open", false, &[id(5)]),
                tab("nolog", false, &[id(6)]),
                tab("dup", false, &[id(10)]), // 10 → 2 (2 回目)
                tab("", false, &[id(11)]),
            ],
        );
        let open = HashSet::from([id(5)]);
        let follow = |i: &Uuid| match *i {
            x if x == id(1) => id(20),
            x if x == id(10) => id(2),
            x => x,
        };
        let p = plan(
            &s,
            &open,
            follow,
            |i| *i != id(6),
            Some("続けて"),
            |i| (*i == id(20)).then(|| "acceptEdits".to_string()),
        );
        let ids: Vec<Uuid> = p.specs.iter().map(|r| r.session_id).collect();
        assert_eq!(ids, [id(20), id(2), id(3), id(4), id(11)]);
        let titles: Vec<Option<&str>> = p.specs.iter().map(|r| r.title.as_deref()).collect();
        assert_eq!(
            titles,
            [
                Some("one"),
                Some("split"),
                Some("split"),
                Some("held"),
                None
            ]
        );
        assert_eq!(p.specs[0].prompt.as_deref(), Some("続けて"));
        assert_eq!(p.specs[0].permission_mode.as_deref(), Some("acceptEdits"));
        assert_eq!(p.specs[1].permission_mode, None, "モードが取れない");
        assert_eq!(p.specs[3].prompt, None, "保留のタブには文面を付けない");
        assert_eq!(p.specs[3].permission_mode, None);
        assert_eq!(p.moved, [(id(1), id(20))]);
        assert_eq!(p.held, [id(4)]);
        let skipped: Vec<(Uuid, SkipReason)> =
            p.skipped.iter().map(|s| (s.session_id, s.reason)).collect();
        assert_eq!(
            skipped,
            [
                (id(5), SkipReason::AlreadyOpen),
                (id(6), SkipReason::NoSessionLog),
                (id(2), SkipReason::AlreadyOpen),
            ]
        );
    }

    /// 文面が無ければモードも聞かない (窓の既定で開く)。たどった先が開いていれば飛ばす。
    #[test]
    fn plan_without_prompt_has_no_mode_and_skips_an_open_newer_id() {
        let s = state(
            5,
            r"C:\w",
            1,
            vec![tab("a", false, &[id(1)]), tab("b", false, &[id(2)])],
        );
        let open = HashSet::from([id(9)]);
        let p = plan(
            &s,
            &open,
            |i| if *i == id(2) { id(9) } else { *i },
            |_| true,
            None,
            |_| Some("plan".to_string()),
        );
        assert_eq!(p.specs.len(), 1);
        assert_eq!(p.specs[0].prompt, None);
        assert_eq!(p.specs[0].permission_mode, None);
        assert_eq!(p.skipped[0].reason, SkipReason::AlreadyOpen);
    }

    /// `--restore-model`: 開く全セッション (保留も) にモデルを付ける。None なら付けない。
    #[test]
    fn set_model_marks_every_spec() {
        let s = state(
            5,
            r"C:\w",
            1,
            vec![tab("a", false, &[id(1)]), tab("b", true, &[id(2)])],
        );
        let mut p = plan(
            &s,
            &HashSet::new(),
            |i| *i,
            |_| true,
            Some("続き"),
            |_| None,
        );
        set_model(&mut p, None);
        assert!(p.specs.iter().all(|r| r.model.is_none()));
        set_model(&mut p, Some("fable"));
        let models: Vec<Option<&str>> = p.specs.iter().map(|r| r.model.as_deref()).collect();
        assert_eq!(models, [Some("fable"), Some("fable")]);
    }

    /// id が変わったら保留と名前を写す。保留のタブのセッションは保留にする。
    #[test]
    fn carry_marks_copies_hold_and_name_to_the_new_id() {
        let dir = tempfile::tempdir().unwrap();
        let holds = dir.path().join("holds.json");
        let names = dir.path().join("names.json");
        crate::tab_holds::set(&holds, &[id(1).to_string()], 10);
        crate::tab_names::set(&names, &[id(1).to_string()], "名前", 10);
        crate::tab_names::set(&names, &[id(3).to_string()], "別", 10);
        crate::tab_names::set(&names, &[id(4).to_string()], "新しい方", 10);
        let p = Plan {
            moved: vec![(id(1), id(2)), (id(3), id(4))],
            held: vec![id(5)],
            ..Plan::default()
        };
        carry_marks_at(Some(&holds), Some(&names), &p, 20);
        assert!(crate::tab_holds::is_held(&holds, &id(2).to_string()));
        assert!(crate::tab_holds::is_held(&holds, &id(5).to_string()));
        assert!(!crate::tab_holds::is_held(&holds, &id(4).to_string()));
        assert_eq!(
            crate::tab_names::lookup(&names, &id(2).to_string()).as_deref(),
            Some("名前")
        );
        assert_eq!(
            crate::tab_names::lookup(&names, &id(4).to_string()).as_deref(),
            Some("新しい方"),
            "新しい id に名前があれば上書きしない"
        );
    }

    /// v0.1.71: id が変わったら親タブの印も写す (印の無いセッションは写さない)。
    #[test]
    fn carry_parent_copies_the_parent_mark_to_the_new_id() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("tab-parent.json");
        crate::tab_parent::set_parent(&parent, &[id(1).to_string()], &[], 10);
        let p = Plan {
            moved: vec![(id(1), id(2)), (id(3), id(4))],
            ..Plan::default()
        };
        carry_parent_at(Some(&parent), &p, 20);
        assert!(crate::tab_parent::is_parent(&parent, &id(2).to_string()));
        assert!(!crate::tab_parent::is_parent(&parent, &id(4).to_string()));
        carry_parent_at(None, &p, 20);
    }

    /// id が変わったらグループも写す (付けた人もそのまま)。新しい id にあれば上書きしない。
    #[test]
    fn carry_groups_copies_the_group_to_the_new_id() {
        use crate::tab_groups::{lookup, set, By};
        let dir = tempfile::tempdir().unwrap();
        let groups = dir.path().join("groups.json");
        set(&groups, &[id(1).to_string()], "Spike", By::User, 10);
        set(&groups, &[id(3).to_string()], "雑務", By::Ai, 10);
        set(&groups, &[id(4).to_string()], "新しい方", By::User, 10);
        set(&groups, &[id(6).to_string()], "", By::User, 10);
        let p = Plan {
            moved: vec![
                (id(1), id(2)),
                (id(3), id(4)),
                (id(6), id(7)),
                (id(8), id(9)),
            ],
            ..Plan::default()
        };
        carry_groups_at(Some(&groups), &p, 20);
        let e = lookup(&groups, &id(2).to_string()).unwrap();
        assert_eq!((e.group.as_str(), e.by, e.at), ("Spike", By::User, 20));
        assert_eq!(
            lookup(&groups, &id(4).to_string()).unwrap().group,
            "新しい方",
            "新しい id にグループがあれば上書きしない"
        );
        let e = lookup(&groups, &id(7).to_string()).expect("手で外したことも写す");
        assert_eq!((e.group.as_str(), e.by), ("", By::User));
        assert_eq!(
            lookup(&groups, &id(9).to_string()),
            None,
            "元に無ければ何もしない"
        );
        carry_groups_at(None, &p, 30);
    }

    #[test]
    fn mark_restored_moves_into_restored_and_keeps_both_on_a_clash() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("7.json");
        std::fs::write(&f, "{}").unwrap();
        let dest = mark_restored(&f, 50).unwrap();
        assert_eq!(dest, dir.path().join("restored").join("7.json"));
        assert!(!f.exists() && dest.exists());
        std::fs::write(&f, "{}").unwrap();
        let dest2 = mark_restored(&f, 51).unwrap();
        assert_eq!(dest2, dir.path().join("restored").join("7-51.json"));
        assert!(dest.exists() && dest2.exists());
    }

    /// 出すのは戻せる物がある閉じた窓だけ (新しい順のまま)。live_pid は同じ
    /// フォルダで動いている窓 (複数なら saved_at が新しい方)。
    #[test]
    fn closed_entries_lists_restorable_windows_with_live_pid() {
        let live = vec![
            listed("10.json", state(10, r"C:\w\a", 50, vec![])),
            listed("11.json", state(11, r"C:\w\a\", 70, vec![])),
        ];
        let mut quit = state(2, r"C:\w\b", 200, vec![]);
        quit.ended = Some("quit".to_string());
        let closed = vec![
            listed(r"C:\s\3.json", state(3, r"C:\w\a", 300, vec![])),
            listed(r"C:\s\2.json", quit),
            listed(r"C:\s\1.json", state(1, r"C:\w\c", 100, vec![])),
        ];
        let got = closed_entries(&live, &closed, |c| match c.state.pid {
            3 => 2,
            2 => 1,
            _ => 0,
        });
        assert_eq!(got.len(), 2, "戻せる物が 0 の窓は出さない");
        assert_eq!(got[0].file, PathBuf::from(r"C:\s\3.json"));
        assert_eq!(got[0].tabs, 2);
        assert_eq!(got[0].live_pid, Some(11));
        assert_eq!(got[0].ended, None);
        assert_eq!(got[1].ended.as_deref(), Some("quit"));
        assert_eq!(got[1].live_pid, None);
    }

    /// JSON は ASCII だけ。`\` は `\\`、日本語は `\uXXXX`。ended が無ければ null。
    #[test]
    fn closed_windows_json_is_ascii_and_escapes_paths() {
        let e = vec![ClosedEntry {
            file: PathBuf::from(r"C:\Users\me\AppData\Roaming\ccnest\windows\1.json"),
            cwd: PathBuf::from(r"C:\w\50_ブログ"),
            saved_at: 5,
            ended: None,
            tabs: 3,
            live_pid: None,
        }];
        let text = ascii_json(&serde_json::to_string_pretty(&e).unwrap());
        assert!(text.is_ascii(), "{text}");
        assert!(
            text.contains(r#""file": "C:\\Users\\me\\AppData"#),
            "{text}"
        );
        assert!(text.contains(r"50_\u30d6\u30ed\u30b0"), "{text}");
        assert!(text.contains(r#""ended": null"#), "{text}");
        assert!(text.contains(r#""live_pid": null"#), "{text}");
        let back: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(back[0]["cwd"], r"C:\w\50_ブログ");
        assert_eq!(back[0]["tabs"], 3);
        // サロゲートペアも戻る。
        let emoji = ascii_json(r#"["🟢"]"#);
        assert_eq!(emoji, r#"["\ud83d\udfe2"]"#);
        assert_eq!(serde_json::from_str::<Vec<String>>(&emoji).unwrap(), ["🟢"]);
    }

    /// 読み込みは直下の *.json だけ (restored/ の中・壊れたファイルは見ない)。
    #[test]
    fn load_dir_reads_only_valid_top_level_files() {
        let dir = tempfile::tempdir().unwrap();
        let s = state(1, r"C:\w", 1, vec![]);
        std::fs::write(
            dir.path().join("1.json"),
            serde_json::to_string(&s).unwrap(),
        )
        .unwrap();
        std::fs::write(dir.path().join("2.json"), "{ broken").unwrap();
        std::fs::create_dir_all(dir.path().join("restored")).unwrap();
        std::fs::write(
            dir.path().join("restored").join("3.json"),
            serde_json::to_string(&s).unwrap(),
        )
        .unwrap();
        let got = load_dir(dir.path());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].path, dir.path().join("1.json"));
    }
}

// Version History
// ver0.1 - 2026-12-05 - New: reopen the tabs of a closed window from its lineup
//                       file (window_state). `--restore` picks the newest
//                       closed window of the folder, `--restore-file` names
//                       one, `--add --restore*` sends them to a running window
//                       (its folder from its own lineup file). One tab per
//                       session (tab order, then pane order), newest id along
//                       continued-in (10 steps, loop-safe), skips sessions with
//                       no log / open in a running window / seen twice; the
//                       prompt goes to tabs that are not held, with the
//                       session's last permissionMode; hold and hand-made name
//                       follow a changed id. Restored lists move to
//                       windows/restored/. `--closed-windows` prints the list as
//                       ASCII-only JSON.
// ver0.2 - 2026-12-12 - v0.1.64: the group of a session (tab_groups) follows a
//                       changed id too (carry_groups_at, keeps who set it;
//                       never overwrites a group the new id already has).
// ver0.3 - 2026-12-13 - v0.1.71: the parent tab mark (tab_parent) follows a changed id
//                       too (carry_parent_at, called from carry_marks).
// ver0.4 - 2026-12-19 - v0.1.78: set_model gives every reopened session the model of
//                       `--restore-model` (held ones too; None leaves claude's default).
