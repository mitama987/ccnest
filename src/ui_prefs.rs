//! 見た目の覚え書き (`%APPDATA%\ccnest\ui.json`)。
//!
//! 左のサイドバーの幅 (`{"sidebar_width": N}`)。右の枠線をドラッグして
//! 離したときに保存し、次に開く窓は起動時にそれを読む (開いているほかの窓は
//! 開き直すまで元の幅)。ほかに、ゆうさんが手で書く設定 `auto_orchestrator` /
//! `orchestrator_model` (v0.1.80・[`crate::auto_orchestrator`]) も同じファイルに置く
//! (ccnest は書かない・幅を保存するときも残す)。
//!
//! - ファイルが無い・壊れている・範囲外の値のときは既定の幅
//!   ([`crate::sidebar::SIDEBAR_DEFAULT_W`])
//! - 複数の窓が同じファイルを使い、あとで項目が増えてもよいように、書くときは
//!   必ず読み直してから自分の項目だけ替える (知らないキーは残す)。
//!   [`crate::tab_holds`] と同じ型
//! - 書き込みは一時ファイル → rename
//! - `CCNEST_UI_PREFS=<path>` で置き場所を変えられる (E2E が本物のファイルに
//!   触らないため)

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::sidebar::{SIDEBAR_DEFAULT_W, SIDEBAR_MIN_W};

/// サイドバーの幅のキー。
pub const KEY_SIDEBAR_WIDTH: &str = "sidebar_width";

/// 保存先。`CCNEST_UI_PREFS` があればそのパス、無ければ `%APPDATA%\ccnest\ui.json`。
pub fn store_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CCNEST_UI_PREFS").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    Some(dirs::data_dir()?.join("ccnest").join("ui.json"))
}

/// ファイルを JSON のオブジェクトとして読む。無い・壊れている・オブジェクトで
/// ないときは空。[`crate::auto_orchestrator`] も起動時にこれで読む (v0.1.80)。
pub(crate) fn load_map(path: &Path) -> Map<String, Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

/// 純粋関数: 読んだ中身からサイドバーの幅。無い・数でない・16 未満・u16 に
/// 入らないときは既定の幅。上は窓の幅しだいなので、ここでは切らない (描くときに
/// [`crate::sidebar::effective_width`] で詰める)。
pub fn sidebar_width_from(map: &Map<String, Value>) -> u16 {
    map.get(KEY_SIDEBAR_WIDTH)
        .and_then(Value::as_u64)
        .and_then(|n| u16::try_from(n).ok())
        .filter(|&w| w >= SIDEBAR_MIN_W)
        .unwrap_or(SIDEBAR_DEFAULT_W)
}

/// 覚えたサイドバーの幅 (起動時に読む)。
pub fn load_sidebar_width(path: &Path) -> u16 {
    sidebar_width_from(&load_map(path))
}

/// 読み直してからサイドバーの幅だけ替えて保存する (ほかのキーは残す)。
pub fn save_sidebar_width(path: &Path, width: u16) {
    let mut map = load_map(path);
    map.insert(KEY_SIDEBAR_WIDTH.to_string(), Value::from(width));
    save(path, &map);
}

/// 一時ファイルに書いてから rename (ほかの窓に書きかけを読ませない)。
fn save(path: &Path, map: &Map<String, Value>) {
    let Ok(text) = serde_json::to_string(map) else {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_reads_as_the_default_width() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ui.json");
        assert_eq!(load_sidebar_width(&path), SIDEBAR_DEFAULT_W);
        assert!(!path.exists(), "読むだけでは作らない");
    }

    #[test]
    fn save_then_load_roundtrips_through_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("ui.json");
        save_sidebar_width(&path, 40);
        assert_eq!(load_sidebar_width(&path), 40);
        let text = std::fs::read_to_string(&path).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["sidebar_width"], 40);
        assert!(
            !path.with_extension("json.tmp").exists(),
            "一時ファイルは残らない"
        );
    }

    #[test]
    fn broken_file_reads_as_the_default_and_is_replaced_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ui.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(load_sidebar_width(&path), SIDEBAR_DEFAULT_W);
        save_sidebar_width(&path, 33);
        assert_eq!(load_sidebar_width(&path), 33);
    }

    #[test]
    fn a_json_that_is_not_an_object_reads_as_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ui.json");
        std::fs::write(&path, "[1, 2]").unwrap();
        assert_eq!(load_sidebar_width(&path), SIDEBAR_DEFAULT_W);
    }

    #[test]
    fn out_of_range_values_read_as_the_default() {
        for text in [
            r#"{"sidebar_width": 15}"#,
            r#"{"sidebar_width": 0}"#,
            r#"{"sidebar_width": -3}"#,
            r#"{"sidebar_width": 70000}"#,
            r#"{"sidebar_width": 30.5}"#,
            r#"{"sidebar_width": "40"}"#,
            r#"{"sidebar_width": null}"#,
            r#"{}"#,
        ] {
            let map: Map<String, Value> = serde_json::from_str(text).unwrap();
            assert_eq!(sidebar_width_from(&map), SIDEBAR_DEFAULT_W, "{text}");
        }
        let map: Map<String, Value> = serde_json::from_str(r#"{"sidebar_width": 16}"#).unwrap();
        assert_eq!(sidebar_width_from(&map), 16, "16 はそのまま");
    }

    /// 知らないキー (あとで足す項目・新しい版が書いた項目) は残して書き戻す。
    #[test]
    fn save_keeps_keys_it_does_not_know() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ui.json");
        std::fs::write(
            &path,
            r#"{"sidebar_width": 30, "theme": "dark", "future": {"a": [1, 2]}}"#,
        )
        .unwrap();
        save_sidebar_width(&path, 44);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["sidebar_width"], 44);
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["future"]["a"][1], 2);
    }

    /// ほかの窓が先に書いた分を消さない (書く前に読み直す)。
    #[test]
    fn save_rereads_what_another_window_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ui.json");
        save_sidebar_width(&path, 30);
        // ほかの窓 (新しい版) が別の項目を足した。
        let mut map = load_map(&path);
        map.insert("other".to_string(), Value::from(true));
        save(&path, &map);
        save_sidebar_width(&path, 50);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["sidebar_width"], 50);
        assert_eq!(v["other"], true);
    }
}

// Version History
// ver0.1 - 2026-12-13 - New (v0.1.68): the sidebar width set by dragging its right
//                       border is stored in %APPDATA%\ccnest\ui.json
//                       ({"sidebar_width": N}) and read when a window opens. Missing /
//                       broken / out-of-range (< 16, not a u16) values read as the
//                       default 28. Same shape as tab_holds (re-read before write,
//                       temp file -> rename); unknown keys are kept.
//                       CCNEST_UI_PREFS overrides the path (E2E).
// ver0.2 - 2026-12-21 - v0.1.80: load_map is pub(crate) so auto_orchestrator reads its keys
//                       (auto_orchestrator / orchestrator_model, written by hand) from the
//                       same file at start. ccnest never writes those keys; save keeps them.
