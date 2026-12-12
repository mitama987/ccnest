//! タブ (セッション) のグループの保存 (`%APPDATA%\ccnest\tab-groups.json`)。
//!
//! 左のセッション一覧で、セッションを「Spike」「ダンススクール」「雑務」のような
//! グループに分けて並べる。グループはセッション id ごとに覚えるので、窓を閉じても
//! `--resume <id>`・`ccnest --add`・Ctrl+Shift+T で同じセッションを開けば同じ
//! グループに入る。
//!
//! - ファイルは `セッション id → { group, by, at }` の JSON。`by` は誰が付けたか
//!   (`"user"` = 右クリックのメニューで手で付けた／`"ai"` = 自動 (v0.1.65 P3))。
//!   手で付けたものは自動で付け直さない。`at` は付けた時刻 (UNIX 秒) で、
//!   [`MAX_ENTRIES`] を超えたときに古い順に落とすためだけに使う
//! - `group` が空の文字列 = 手で「グループから外した」(未分類)。外したことを
//!   覚えておく (自動で付け直さない) ため、項目は消さずに残す
//! - 複数の窓が同じファイルを使うので、書くときは必ず読み直してから足す
//!   (ほかの窓の分を消さない)。[`crate::tab_names`] と同じ型
//! - 書き込みは一時ファイル → rename
//! - `CCNEST_TAB_GROUPS=<path>` で置き場所を変えられる (E2E が本物のファイルに
//!   触らないため)

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 覚えておくグループの数。超えたら付けた時刻の古い順に落とす。
pub const MAX_ENTRIES: usize = 500;

/// 誰がグループを付けたか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum By {
    /// 自動 (AI) で付けた。手で移せば `User` になる。
    Ai,
    /// 手で付けた (右クリックのメニュー)。自動では付け直さない。
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// グループ名。空 = 手でグループから外した (未分類)。
    pub group: String,
    pub by: By,
    /// 付けた時刻 (UNIX 秒)。
    #[serde(default)]
    pub at: i64,
}

impl Entry {
    /// 一覧で使うグループ名 (外した／空なら None = 未分類)。
    pub fn topic(&self) -> Option<&str> {
        let g = self.group.trim();
        (!g.is_empty()).then_some(g)
    }
}

/// セッション id → グループ。
pub type Groups = HashMap<String, Entry>;

/// 保存先。`CCNEST_TAB_GROUPS` があればそのパス、無ければ
/// `%APPDATA%\ccnest\tab-groups.json`。
pub fn store_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CCNEST_TAB_GROUPS").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    Some(dirs::data_dir()?.join("ccnest").join("tab-groups.json"))
}

/// ファイルが無い・壊れているときは空 (全部が未分類に見えるだけで、動作は止めない)。
pub fn load(path: &Path) -> Groups {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// 一時ファイルに書いてから rename (ほかの窓に書きかけを読ませない)。
fn save(path: &Path, groups: &Groups) {
    let Ok(text) = serde_json::to_string(groups) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// `ids` の全部を `group` (空 = 外した) にする。[`MAX_ENTRIES`] を超えた分は古い順に落とす。
pub fn apply_set(groups: &mut Groups, ids: &[String], group: &str, by: By, now: i64) {
    for id in ids {
        groups.insert(
            id.clone(),
            Entry {
                group: group.trim().to_string(),
                by,
                at: now,
            },
        );
    }
    prune(groups, MAX_ENTRIES);
}

/// `max` 件を超えた分を、付けた時刻の古い順に落とす (同じ時刻は id の順)。
fn prune(groups: &mut Groups, max: usize) {
    if groups.len() <= max {
        return;
    }
    let mut order: Vec<(i64, String)> = groups.iter().map(|(k, e)| (e.at, k.clone())).collect();
    order.sort();
    let drop = groups.len() - max;
    for (_, id) in order.into_iter().take(drop) {
        groups.remove(&id);
    }
}

/// 読み直してから `ids` を `group` (空 = 外した) にして保存する。
pub fn set(path: &Path, ids: &[String], group: &str, by: By, now: i64) {
    let mut groups = load(path);
    apply_set(&mut groups, ids, group, by, now);
    save(path, &groups);
}

/// 読み直してから `ids` の項目を消して保存する (「グループを付け直す」の前。
/// 手で付けた／外したものも消す)。どれも無ければ書かない。
pub fn remove(path: &Path, ids: &[String]) {
    let mut groups = load(path);
    let before = groups.len();
    for id in ids {
        groups.remove(id);
    }
    if groups.len() != before {
        save(path, &groups);
    }
}

/// `ids` のどれかに項目 (外したものも含む) があるか。
pub fn has_any(path: &Path, ids: &[String]) -> bool {
    let groups = load(path);
    ids.iter().any(|id| groups.contains_key(id))
}

/// セッション `id` の項目 (外したものも含む)。
pub fn lookup(path: &Path, id: &str) -> Option<Entry> {
    load(path).remove(id)
}

/// セッション `id` のグループ名 (無い・外した = None)。
pub fn topic_of(path: &Path, id: &str) -> Option<String> {
    lookup(path, id).and_then(|e| e.topic().map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn set_then_lookup_roundtrips_through_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("tab-groups.json");
        assert_eq!(lookup(&path, "a"), None, "ファイルが無ければ None");
        set(&path, &ids(&["a", "b"]), "Spike", By::User, 100);
        assert_eq!(topic_of(&path, "a").as_deref(), Some("Spike"));
        assert_eq!(topic_of(&path, "b").as_deref(), Some("Spike"));
        assert_eq!(lookup(&path, "a").unwrap().by, By::User);
        assert_eq!(lookup(&path, "a").unwrap().at, 100);
        assert_eq!(topic_of(&path, "c"), None);
    }

    /// ファイルの形: `{ "<id>": { "group": "...", "by": "user", "at": 1 } }`。
    #[test]
    fn file_holds_group_by_and_at() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tab-groups.json");
        set(&path, &ids(&["a"]), "雑務", By::User, 7);
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["a"]["group"], "雑務");
        assert_eq!(v["a"]["by"], "user");
        assert_eq!(v["a"]["at"], 7);
        set(&path, &ids(&["b"]), "Spike", By::Ai, 8);
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["b"]["by"], "ai");
    }

    #[test]
    fn set_overwrites_the_group_of_the_same_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tab-groups.json");
        set(&path, &ids(&["a"]), "old", By::Ai, 1);
        set(&path, &ids(&["a"]), "new", By::User, 2);
        let e = lookup(&path, "a").unwrap();
        assert_eq!((e.group.as_str(), e.by), ("new", By::User));
        assert_eq!(load(&path).len(), 1);
    }

    /// ほかの窓が先に書いた分を消さない (書く前に読み直す)。
    #[test]
    fn set_keeps_entries_written_by_another_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tab-groups.json");
        set(&path, &ids(&["other-window"]), "別の窓", By::User, 1);
        set(&path, &ids(&["mine"]), "この窓", By::User, 2);
        assert_eq!(topic_of(&path, "other-window").as_deref(), Some("別の窓"));
        assert_eq!(topic_of(&path, "mine").as_deref(), Some("この窓"));
    }

    /// 外した (空のグループ) は項目として残り、グループ名は None。
    #[test]
    fn an_empty_group_is_kept_as_removed_by_hand() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tab-groups.json");
        set(&path, &ids(&["a"]), "Spike", By::User, 1);
        set(&path, &ids(&["a"]), "", By::User, 2);
        assert_eq!(topic_of(&path, "a"), None);
        let e = lookup(&path, "a").expect("外したことは覚えている");
        assert_eq!(e.by, By::User);
        assert_eq!(e.topic(), None);
    }

    #[test]
    fn remove_drops_only_the_given_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tab-groups.json");
        set(&path, &ids(&["a"]), "Spike", By::User, 1);
        set(&path, &ids(&["b"]), "", By::User, 2);
        set(&path, &ids(&["c"]), "x", By::Ai, 3);
        assert!(has_any(&path, &ids(&["z", "b"])), "外したものも記録");
        remove(&path, &ids(&["a", "b", "zz"]));
        assert_eq!(lookup(&path, "a"), None);
        assert_eq!(lookup(&path, "b"), None);
        assert!(!has_any(&path, &ids(&["a", "b"])));
        assert_eq!(topic_of(&path, "c").as_deref(), Some("x"));
        // ファイルが無ければ作らない
        let none = dir.path().join("none.json");
        remove(&none, &ids(&["a"]));
        assert!(!none.exists());
    }

    #[test]
    fn group_names_are_trimmed() {
        let mut g = Groups::new();
        apply_set(&mut g, &ids(&["a"]), "  Spike ", By::User, 1);
        assert_eq!(g["a"].group, "Spike");
        apply_set(&mut g, &ids(&["b"]), "   ", By::User, 1);
        assert_eq!(g["b"].topic(), None);
    }

    #[test]
    fn broken_file_reads_as_empty_and_is_replaced_on_set() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tab-groups.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert!(load(&path).is_empty());
        set(&path, &ids(&["a"]), "x", By::User, 1);
        assert_eq!(topic_of(&path, "a").as_deref(), Some("x"));
    }

    #[test]
    fn prune_drops_the_oldest_entries_beyond_the_limit() {
        let mut g = Groups::new();
        for i in 0..5i64 {
            apply_set(&mut g, &ids(&[&format!("s{i}")]), "n", By::User, i);
        }
        prune(&mut g, 3);
        let mut left: Vec<&str> = g.keys().map(String::as_str).collect();
        left.sort();
        assert_eq!(left, ["s2", "s3", "s4"]);
    }

    #[test]
    fn apply_set_never_grows_past_max_entries() {
        let mut g = Groups::new();
        for i in 0..(MAX_ENTRIES as i64 + 20) {
            apply_set(&mut g, &ids(&[&format!("s{i}")]), "n", By::Ai, i);
        }
        assert_eq!(g.len(), MAX_ENTRIES);
        assert!(!g.contains_key("s0"), "いちばん古い分は落ちる");
        assert!(g.contains_key(&format!("s{}", MAX_ENTRIES as i64 + 19)));
    }
}

// Version History
// ver0.2 - 2026-12-12 - v0.1.65 P3: remove (drop the entries of a tab before asking the
//                       AI again: 「グループを付け直す」) and has_any (does any pane of a tab
//                       have an entry, by user or by ai).
// ver0.1 - 2026-12-12 - New (v0.1.64 P2): the group of a session (sessions list
//                       on the left) is stored per session id in
//                       %APPDATA%\ccnest\tab-groups.json as { group, by:
//                       "ai" | "user", at }. An empty group = taken out of its
//                       group by hand (kept so the automatic grouping does not
//                       put it back). Same shape as tab_names (re-read before
//                       write, temp file, at most 500 entries).
//                       CCNEST_TAB_GROUPS overrides the path (E2E).
