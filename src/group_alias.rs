//! グループ名の別名の表 (`%APPDATA%\ccnest\group-aliases.json`・v0.1.85)。
//!
//! 同じ製品が「XToolsPro6」と「XTP6」のように 2 通りの綴りで別のグループになるのを
//! 防ぐ。略し方は人によって違うので本体には書かず、`{ "長い綴り": "短い綴り" }` の
//! 表に出す。表が無ければ何も変えない。
//!
//! - 名前が長い綴りと同じ、または「長い綴り + 数字」なら、短い綴り (+ 数字) にする
//!   (`{"XToolsPro": "XTP"}` で XToolsPro6 → XTP6)。大文字小文字・全角半角・空白の
//!   違いは [`fold`] でならして照らす
//! - 長い綴りから先に照らす (`XTools` と `XToolsPro` の両方があれば `XToolsPro`)
//! - 当てるのは、AI の返事・手で打った名前・保存済みのグループを読むとき。
//!   `tab-groups.json` は書き戻さない (古い版の窓が書き足しても、読むときにそろう)
//! - `CCNEST_GROUP_ALIASES=<path>` で置き場所を変えられる
//! - 読むのは起動時の 1 回だけ (表を変えたら窓を開き直す)

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::claude::group::fold;

/// 別名の表。既定は空 (何も変えない)。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Aliases {
    /// (ならした長い綴り, 短い綴り)。長い綴りが長い順。
    pairs: Vec<(String, String)>,
}

impl Aliases {
    /// (長い綴り, 短い綴り) の列から作る。どちらかが空の組は捨てる。
    pub fn from_pairs<K: AsRef<str>, V: AsRef<str>>(
        pairs: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        let mut pairs: Vec<(String, String)> = pairs
            .into_iter()
            .map(|(k, v)| (fold(k.as_ref()), v.as_ref().trim().to_string()))
            .filter(|(k, v)| !k.is_empty() && !v.is_empty())
            .collect();
        // 長い綴りが先。同じ長さは綴りの順 (表の並びに左右されない)。
        pairs.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
        Self { pairs }
    }
}

/// 表の置き場。`CCNEST_GROUP_ALIASES` があればそのパス、無ければ
/// `%APPDATA%\ccnest\group-aliases.json`。
pub fn store_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CCNEST_GROUP_ALIASES").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    Some(dirs::data_dir()?.join("ccnest").join("group-aliases.json"))
}

/// 表を読む。無い・壊れているときは空。文字列でない値の組は捨てる。
pub fn load(path: &Path) -> Aliases {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Aliases::default();
    };
    // 手で作るファイルなので、BOM (PowerShell・メモ帳が付ける) は許す。
    let map: HashMap<String, serde_json::Value> =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default();
    Aliases::from_pairs(
        map.iter()
            .filter_map(|(k, v)| Some((k.as_str(), v.as_str()?))),
    )
}

/// いつもの置き場の表 (起動時に 1 回)。
pub fn load_default() -> Aliases {
    store_path().map(|p| load(&p)).unwrap_or_default()
}

/// 純粋関数: グループ名を短い綴りにそろえる。どの別名にも当たらなければそのまま。
pub fn canon(name: &str, aliases: &Aliases) -> String {
    let key = fold(name);
    for (long, short) in &aliases.pairs {
        if let Some(rest) = key.strip_prefix(long.as_str()) {
            // rest が空 = 長い綴りそのもの。
            if rest.bytes().all(|b| b.is_ascii_digit()) {
                return format!("{short}{rest}");
            }
        }
    }
    name.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Aliases {
        Aliases::from_pairs([("XToolsPro", "XTP"), ("ThreadsToolsPro", "TTP")])
    }

    #[test]
    fn canon_shortens_the_long_spelling_with_or_without_a_number() {
        for (from, to) in [
            ("XToolsPro6", "XTP6"),
            ("xtoolspro６", "XTP6"),
            ("XTools Pro 6", "XTP6"),
            ("XToolsPro3", "XTP3"),
            ("XToolsPro", "XTP"),
            ("ThreadsToolsPro", "TTP"),
            ("ThreadsToolsPro2", "TTP2"),
        ] {
            assert_eq!(canon(from, &table()), to, "{from}");
        }
    }

    #[test]
    fn canon_leaves_other_names_alone() {
        for name in [
            "XToolsProMax",
            "XToolsPro6 note",
            "新XToolsPro6",
            "XTP6",
            "xtp6",
            "Spike",
            "ダンススクール",
            "雑務",
            "",
        ] {
            assert_eq!(canon(name, &table()), name, "{name}");
        }
    }

    #[test]
    fn an_empty_table_changes_nothing() {
        assert_eq!(canon("XToolsPro6", &Aliases::default()), "XToolsPro6");
    }

    #[test]
    fn canon_twice_is_the_same() {
        for name in ["XToolsPro6", "ThreadsToolsPro", "XTP6", "Spike"] {
            let once = canon(name, &table());
            assert_eq!(canon(&once, &table()), once);
        }
    }

    #[test]
    fn the_longest_spelling_wins() {
        for pairs in [[("X", "a"), ("X1", "b")], [("X1", "b"), ("X", "a")]] {
            let t = Aliases::from_pairs(pairs);
            assert_eq!(canon("X12", &t), "b2");
            assert_eq!(canon("X2", &t), "a2");
        }
    }

    #[test]
    fn load_reads_the_file_and_ignores_what_it_cannot_use() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("group-aliases.json");
        assert_eq!(load(&path), Aliases::default(), "ファイルが無い");
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(load(&path), Aliases::default(), "壊れている");
        std::fs::write(
            &path,
            "\u{feff}{\"XToolsPro\": \"XTP\", \"\": \"a\", \"b\": \" \", \"c\": 1}",
        )
        .unwrap();
        let t = load(&path);
        assert_eq!(t, Aliases::from_pairs([("XToolsPro", "XTP")]));
        assert_eq!(canon("XToolsPro6", &t), "XTP6");
    }
}

// ---------------------------------------------------------------------------
// Version History
// ver0.1 - 2027-01-01 - New (v0.1.85): the alias table for group names
//                       (%APPDATA%\ccnest\group-aliases.json, { long: short };
//                       CCNEST_GROUP_ALIASES). Aliases / load / load_default / canon
//                       (the long spelling, alone or followed by digits, becomes the
//                       short one; no table = nothing changes).
