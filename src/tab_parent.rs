//! 親タブの印の保存 (`%APPDATA%\ccnest\tab-parent.json`・v0.1.71)。
//!
//! 「親タブ」= ほかのタブへ指示を配る司令塔のセッション。左の一覧の右クリック
//! (「親タブにする」) か `ccnest --parent` で付け、そのタブのペインのセッション id
//! ごとに覚える。窓を閉じても、同じセッションを開き直せば親のまま (一覧の一番上)。
//!
//! - ファイルは `セッション id → 親にした時刻 (UNIX 秒)` の JSON。時刻は
//!   [`MAX_ENTRIES`] を超えたときに古い順に落とすためだけに使う
//! - 1 つの窓で親は 1 タブだけ: 親にするときは、同じ窓のほかのタブのセッションの
//!   印を同じ書き込みで外す ([`set_parent`])。ほかの窓の親は消さない
//! - 複数の窓が同じファイルを使うので、書くときは必ず読み直してから足す／消す
//!   ([`crate::tab_holds`] と同じ型)。書き込みは一時ファイル → rename
//! - `CCNEST_TAB_PARENT=<path>` で置き場所を変えられる (E2E が本物のファイルに
//!   触らないため)

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// 覚えておく印の数。超えたら親にした時刻の古い順に落とす。
pub const MAX_ENTRIES: usize = 200;

/// 置き場所を変える環境変数 (E2E 用)。
pub const ENV: &str = "CCNEST_TAB_PARENT";

/// セッション id → 親にした時刻 (UNIX 秒)。
pub type Parents = HashMap<String, i64>;

/// 保存先。[`ENV`] があればそのパス、無ければ `%APPDATA%\ccnest\tab-parent.json`。
pub fn store_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(ENV).filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    Some(dirs::data_dir()?.join("ccnest").join("tab-parent.json"))
}

/// ファイルが無い・壊れているときは空 (親の印が外れて見えるだけで、動作は止めない)。
pub fn load(path: &Path) -> Parents {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// 一時ファイルに書いてから rename (ほかの窓に書きかけを読ませない)。
fn save(path: &Path, parents: &Parents) {
    let Ok(text) = serde_json::to_string(parents) else {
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

/// 純粋関数: `mine` (親にするタブのセッション) に印を付け、`others` (同じ窓の
/// ほかのタブのセッション) の印を外す。`mine` と `others` の両方にある id は
/// `mine` が勝つ。[`MAX_ENTRIES`] を超えた分は古い順に落とす。
pub fn apply_set_parent(parents: &mut Parents, mine: &[String], others: &[String], now: i64) {
    for id in others {
        if !mine.contains(id) {
            parents.remove(id);
        }
    }
    for id in mine {
        parents.insert(id.clone(), now);
    }
    prune(parents, MAX_ENTRIES);
}

/// 純粋関数: `ids` の印を外す。
pub fn apply_remove(parents: &mut Parents, ids: &[String]) {
    for id in ids {
        parents.remove(id);
    }
}

/// `max` 件を超えた分を、親にした時刻の古い順に落とす (同じ時刻は id の順)。
fn prune(parents: &mut Parents, max: usize) {
    if parents.len() <= max {
        return;
    }
    let mut order: Vec<(i64, String)> = parents.iter().map(|(k, at)| (*at, k.clone())).collect();
    order.sort();
    let drop = parents.len() - max;
    for (_, id) in order.into_iter().take(drop) {
        parents.remove(&id);
    }
}

/// 読み直してから [`apply_set_parent`] して保存する。
pub fn set_parent(path: &Path, mine: &[String], others: &[String], now: i64) {
    let mut parents = load(path);
    apply_set_parent(&mut parents, mine, others, now);
    save(path, &parents);
}

/// 読み直してから `ids` の印を外して保存する。もともと 1 件も無ければ書かない。
pub fn remove(path: &Path, ids: &[String]) {
    let mut parents = load(path);
    let before = parents.len();
    apply_remove(&mut parents, ids);
    if parents.len() != before {
        save(path, &parents);
    }
}

/// セッション `id` に親の印があるか。
pub fn is_parent(path: &Path, id: &str) -> bool {
    load(path).contains_key(id)
}

/// 純粋関数: 窓に開いたタブを親として扱うか。印があっても、その窓にもう親の
/// タブがあれば親にしない (1 つの窓で親は 1 タブだけ。先に開いたほうが勝つ)。
pub fn opens_as_parent(saved: bool, window_has_parent: bool) -> bool {
    saved && !window_has_parent
}

/// Orchestrator のタブを閉じなかったときのお知らせ (ステータスバー) と、
/// `ccnest --close` の断りの文 (v0.1.81)。
pub const KEEP_NOTICE: &str = "Orchestrator は閉じません (左の一覧で右クリック →「Orchestrator を外す」、または ccnest --parent --off のあとなら閉じられます)";

/// 純粋関数: 閉じる操作を断るか (v0.1.81)。`parent` はそのタブが Orchestrator か、
/// `removes_tab` はその操作でタブが消えるか (中クリック・`--close`・最後の 1 ペインの
/// Ctrl+W)。両方のときだけ断り、お知らせの文を返す。分割中の 1 ペインは通す。
pub fn refuses_close(parent: bool, removes_tab: bool) -> Option<&'static str> {
    (parent && removes_tab).then_some(KEEP_NOTICE)
}

/// 純粋関数: セッション id が変わったとき (閉じた窓を戻す `restore`) に、印を
/// 新しい id へ写す。`moved` = (元の id, 新しい id)。写した数を返す。新しい id に
/// もう印があればそのまま。
pub fn apply_carry(parents: &mut Parents, moved: &[(String, String)], now: i64) -> usize {
    let mut carried = 0;
    for (old, new) in moved {
        if parents.contains_key(old) && !parents.contains_key(new) {
            parents.insert(new.clone(), now);
            carried += 1;
        }
    }
    if carried > 0 {
        prune(parents, MAX_ENTRIES);
    }
    carried
}

/// 読み直してから [`apply_carry`] して、写したものがあれば保存する。
pub fn carry(path: &Path, moved: &[(String, String)], now: i64) {
    let mut parents = load(path);
    if apply_carry(&mut parents, moved, now) > 0 {
        save(path, &parents);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn set_parent_then_is_parent_roundtrips_through_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("tab-parent.json");
        assert!(!is_parent(&path, "a"), "ファイルが無ければ親ではない");
        set_parent(&path, &ids(&["a", "a2"]), &[], 100);
        assert!(is_parent(&path, "a"));
        assert!(is_parent(&path, "a2"), "タブの全ペインのセッションに付ける");
        assert!(!is_parent(&path, "b"));
    }

    /// 1 つの窓で親は 1 タブだけ: 別のタブを親にすると、同じ窓のほかのタブの印は外れる。
    #[test]
    fn set_parent_clears_the_other_tabs_of_the_same_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tab-parent.json");
        set_parent(&path, &ids(&["a"]), &ids(&["b", "c"]), 1);
        set_parent(&path, &ids(&["b"]), &ids(&["a", "c"]), 2);
        assert!(!is_parent(&path, "a"), "前の親の印は外れる");
        assert!(is_parent(&path, "b"));
        assert_eq!(load(&path).len(), 1);
    }

    /// ほかの窓の親は消さない (書く前に読み直す・同じ窓のタブだけ外す)。
    #[test]
    fn set_parent_keeps_the_parent_of_another_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tab-parent.json");
        set_parent(&path, &ids(&["other-window"]), &[], 1);
        set_parent(&path, &ids(&["mine"]), &ids(&["x", "y"]), 2);
        assert!(is_parent(&path, "other-window"));
        assert!(is_parent(&path, "mine"));
    }

    /// `mine` と `others` の両方にある id (同じセッションが 2 タブ) は付ける側が勝つ。
    #[test]
    fn apply_set_parent_prefers_mine_over_others() {
        let mut p = Parents::new();
        apply_set_parent(&mut p, &ids(&["a"]), &ids(&["a", "b"]), 5);
        assert_eq!(p.get("a"), Some(&5));
        assert!(!p.contains_key("b"));
    }

    #[test]
    fn remove_drops_only_the_given_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tab-parent.json");
        set_parent(&path, &ids(&["a", "b"]), &[], 1);
        remove(&path, &ids(&["a", "nope"]));
        assert!(!is_parent(&path, "a"));
        assert!(is_parent(&path, "b"));
    }

    /// 外す相手が無いときはファイルを作らない。
    #[test]
    fn remove_of_unknown_session_does_not_create_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tab-parent.json");
        remove(&path, &ids(&["a"]));
        assert!(!path.exists());
    }

    #[test]
    fn broken_file_reads_as_empty_and_is_replaced_on_set() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tab-parent.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert!(load(&path).is_empty());
        set_parent(&path, &ids(&["a"]), &[], 1);
        assert!(is_parent(&path, "a"));
    }

    #[test]
    fn apply_set_parent_never_grows_past_max_entries() {
        let mut p = Parents::new();
        for i in 0..(MAX_ENTRIES as i64 + 20) {
            apply_set_parent(&mut p, &ids(&[&format!("s{i}")]), &[], i);
        }
        assert_eq!(p.len(), MAX_ENTRIES);
        assert!(!p.contains_key("s0"), "いちばん古い分は落ちる");
        assert!(p.contains_key(&format!("s{}", MAX_ENTRIES as i64 + 19)));
    }

    /// 窓に開くとき: 印があって、窓にまだ親がいないときだけ親。
    #[test]
    fn opens_as_parent_only_when_the_window_has_none_yet() {
        assert!(opens_as_parent(true, false));
        assert!(!opens_as_parent(true, true), "先に開いた親が勝つ");
        assert!(!opens_as_parent(false, false));
        assert!(!opens_as_parent(false, true));
    }

    /// id が変わったセッションへ印を写す。印の無い id・もう印のある新しい id はそのまま。
    #[test]
    fn carry_moves_the_mark_to_the_new_session_id() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tab-parent.json");
        set_parent(&path, &ids(&["old"]), &[], 1);
        let moved = vec![
            ("old".to_string(), "new".to_string()),
            ("plain".to_string(), "plain2".to_string()),
        ];
        carry(&path, &moved, 9);
        assert!(is_parent(&path, "new"));
        assert!(!is_parent(&path, "plain2"));
        let mut p = load(&path);
        assert_eq!(
            apply_carry(&mut p, &moved, 10),
            0,
            "もう写してあれば何もしない"
        );
    }

    /// v0.1.81: タブが消える閉じ方で、Orchestrator のときだけ断る (お知らせの文を返す)。
    #[test]
    fn refuses_close_only_when_the_orchestrator_tab_would_disappear() {
        let text = refuses_close(true, true).expect("Orchestrator のタブが消える閉じ方は断る");
        assert!(
            text.contains("Orchestrator") && text.contains("外す"),
            "{text}"
        );
        assert!(text.contains("ccnest --parent --off"), "{text}");
        assert_eq!(refuses_close(true, false), None, "分割中の 1 ペインは通す");
        assert_eq!(refuses_close(false, true), None, "印の無いタブは通す");
        assert_eq!(refuses_close(false, false), None);
    }

    /// 写すものが無ければファイルを作らない。
    #[test]
    fn carry_without_marks_does_not_create_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tab-parent.json");
        carry(&path, &[("a".to_string(), "b".to_string())], 1);
        assert!(!path.exists());
    }
}

// Version History
// ver0.1 - 2026-12-13 - New (v0.1.71 親タブ P2): the parent tab mark per session id in
//                       %APPDATA%\ccnest\tab-parent.json (CCNEST_TAB_PARENT overrides the path).
//                       set_parent marks the tab's sessions and clears the other tabs of the
//                       same window in one write (one parent per window; other windows keep
//                       theirs). Same shape as tab_holds (re-read before write, temp file,
//                       at most 200 entries). opens_as_parent (the first tab opened wins) and
//                       carry (copy the mark to a new session id when a window is restored).
// ver0.2 - 2026-12-22 - v0.1.81: refuses_close(parent, removes_tab) + KEEP_NOTICE. The
//                       Orchestrator tab is not closed by middle-click, Ctrl+W on its last pane
//                       or `ccnest --close`; the same text is the notice and the --close error.
