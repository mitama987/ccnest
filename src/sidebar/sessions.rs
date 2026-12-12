//! 左のサイドバーの「Sessions」節: この窓のタブ (セッション) を 1 本 1 行で
//! 縦に並べる。ここは行の文字と並べ方だけを決める純粋関数 (描画・クリックの
//! 当たり判定は `ui::draw_sidebar` / `event.rs`)。

use crate::ui::{ellipsize_left, ellipsize_right, width_of};

/// 一覧に並べる 1 本ぶんの材料 (`ui::draw_sidebar` が App から集める)。
/// 並べる順 (`App::tab_order`) のまま渡す。
#[derive(Debug, Clone)]
pub struct SessionSpec<'a> {
    /// タブの添字 (0 始まり。クリックの当たり判定 `tab_rects` に入れる値)。
    pub tab_idx: usize,
    /// 状態のマーカー (🟨 / 🟢 / 保留の ●)。claude の無いタブは None。
    pub marker: Option<&'a str>,
    /// 出す名前 (手で付けた名前 → タスク名 → タブのタイトル)。
    pub name: &'a str,
    /// 名前の入力中ならその文字列。
    pub renaming: Option<&'a str>,
}

/// 一覧の 1 行。P1 はタブの行だけ (P2 でグループの見出しを足す)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Tab { tab_idx: usize, label: String },
}

/// マーカーの桁 (絵文字 2 桁にそろえる。保留の ● は 1 桁なので空白で埋める)。
const MARKER_W: usize = 2;
/// 番号の桁 (右寄せ。`🟨 3` / `🟢11`)。
const NUMBER_W: usize = 2;
/// 行頭の空白 (P2 の見出し `▾` とそろえる)。
const LEAD: &str = " ";
/// 名前の入力中のカーソル (タブバーの入力と同じ字)。
const RENAME_CURSOR: &str = "\u{258e}";

/// 名前の前に付く部分: ` 🟨 3 ` (行頭の空白 + マーカー + 番号 + 空白)。
fn prefix(marker: Option<&str>, number: usize) -> String {
    let m = marker.unwrap_or("");
    let pad = MARKER_W.saturating_sub(width_of(m));
    format!("{LEAD}{m}{}{number:>NUMBER_W$} ", " ".repeat(pad))
}

/// 純粋関数: 一覧の行を作る。`width` = 行の桁数 (サイドバーの内側の幅)。
/// ラベルは「マーカー 番号 名前」。名前は幅に入らなければ末尾を `…` にする。
/// 名前の入力中の行は、入力の末尾 (カーソルのある側) が見えるように先頭を `…` にする。
/// 番号は 1 始まりのタブ番号 (タブバーと同じ)。
pub fn build_rows(specs: &[SessionSpec], width: usize) -> Vec<Row> {
    specs
        .iter()
        .map(|s| {
            let head = prefix(s.marker, s.tab_idx + 1);
            let room = width.saturating_sub(width_of(&head));
            let body = match s.renaming {
                Some(text) => {
                    let room = room.saturating_sub(width_of(RENAME_CURSOR));
                    format!("{}{RENAME_CURSOR}", ellipsize_left(text, room))
                }
                None => ellipsize_right(s.name, room),
            };
            let mut label = format!("{head}{body}");
            // 幅が極端に狭いとき (番号まで入らない) も行からはみ出させない。
            if width_of(&label) > width {
                label = ellipsize_right(&label, width);
            }
            Row::Tab {
                tab_idx: s.tab_idx,
                label,
            }
        })
        .collect()
}

/// 純粋関数: 行が `height` 行に入りきらないとき、前面のタブの行 `active_row` が
/// 見えるスクロール位置 (先頭に出す行の番号)。今の位置 `offset` で見えていれば
/// そのまま、上にはみ出ていれば先頭に、下にはみ出ていれば末尾に来る位置。
pub fn scroll_for(active_row: usize, offset: usize, height: usize) -> usize {
    if height == 0 {
        return offset;
    }
    if active_row < offset {
        active_row
    } else if active_row >= offset + height {
        active_row + 1 - height
    } else {
        offset
    }
}

/// 純粋関数: スクロール位置を、行の数 `rows` と見える行数 `height` の範囲に収める
/// (最後の行より下に空きを作らない。入りきるなら 0)。
pub fn clamp_scroll(offset: usize, rows: usize, height: usize) -> usize {
    offset.min(rows.saturating_sub(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec<'a>(tab_idx: usize, marker: Option<&'a str>, name: &'a str) -> SessionSpec<'a> {
        SessionSpec {
            tab_idx,
            marker,
            name,
            renaming: None,
        }
    }

    fn label(r: &Row) -> &str {
        match r {
            Row::Tab { label, .. } => label,
        }
    }

    #[test]
    fn rows_keep_the_given_order_and_tab_numbers() {
        let specs = vec![
            spec(2, Some("🟨"), "note記事"),
            spec(0, Some("🟢"), "テスト"),
            spec(1, Some("●"), "保留中"),
        ];
        let rows = build_rows(&specs, 26);
        let idx: Vec<usize> = rows
            .iter()
            .map(|r| match r {
                Row::Tab { tab_idx, .. } => *tab_idx,
            })
            .collect();
        assert_eq!(idx, vec![2, 0, 1]);
        assert_eq!(label(&rows[0]), " 🟨 3 note記事");
        assert_eq!(label(&rows[1]), " 🟢 1 テスト");
        // 保留の ● は 1 桁なので、空白で絵文字と同じ 2 桁にそろえる。
        assert_eq!(label(&rows[2]), " ●  2 保留中");
    }

    #[test]
    fn two_digit_numbers_line_up_with_one_digit_ones() {
        let specs = vec![spec(2, Some("🟨"), "a"), spec(10, Some("🟢"), "b")];
        let rows = build_rows(&specs, 26);
        assert_eq!(label(&rows[0]), " 🟨 3 a");
        assert_eq!(label(&rows[1]), " 🟢11 b");
        // 名前の始まる桁が同じ。
        let head_w = |r: &Row| width_of(label(r)) - 1;
        assert_eq!(head_w(&rows[0]), head_w(&rows[1]));
    }

    #[test]
    fn tab_without_claude_has_a_blank_marker() {
        let rows = build_rows(&[spec(0, None, "cmd")], 26);
        assert_eq!(label(&rows[0]), "    1 cmd");
    }

    #[test]
    fn long_names_are_cut_with_an_ellipsis_to_the_width() {
        let name = "とても長い日本語のタブの名前がここに入っています";
        let rows = build_rows(&[spec(4, Some("🟨"), name)], 26);
        let l = label(&rows[0]);
        assert!(l.starts_with(" 🟨 5 とても"), "{l}");
        assert!(l.ends_with('…'), "{l}");
        assert!(width_of(l) <= 26, "{l}");
        // 全角の途中で切らないので、26 か 25 (全角 1 字が入らない余り)。
        assert!(width_of(l) >= 25, "{l}");
    }

    #[test]
    fn short_names_are_not_cut() {
        let rows = build_rows(&[spec(0, Some("🟨"), "Spike記事")], 26);
        assert_eq!(label(&rows[0]), " 🟨 1 Spike記事");
    }

    #[test]
    fn rows_never_exceed_the_width_across_the_whole_range() {
        let name = "名前name名前name名前name名前name";
        for w in 0..40 {
            for marker in [None, Some("🟨"), Some("●")] {
                let rows = build_rows(&[spec(11, marker, name)], w);
                assert!(width_of(label(&rows[0])) <= w, "w={w} {:?}", rows[0]);
                let mut s = spec(11, marker, name);
                s.renaming = Some(name);
                let rows = build_rows(&[s], w);
                assert!(width_of(label(&rows[0])) <= w, "w={w} {:?}", rows[0]);
            }
        }
    }

    #[test]
    fn renaming_row_shows_the_input_and_its_cursor() {
        let mut s = spec(2, Some("🟨"), "前の名前");
        s.renaming = Some("新しい");
        let rows = build_rows(&[s], 26);
        assert_eq!(label(&rows[0]), " 🟨 3 新しい\u{258e}");
    }

    #[test]
    fn long_renaming_input_keeps_its_end_visible() {
        let mut s = spec(2, Some("🟨"), "x");
        s.renaming = Some("abcdefghijklmnopqrstuvwxyz0123");
        let rows = build_rows(&[s], 26);
        let l = label(&rows[0]);
        assert!(l.ends_with("0123\u{258e}"), "{l}");
        assert!(l.contains('…'), "{l}");
        assert!(width_of(l) <= 26, "{l}");
    }

    #[test]
    fn no_specs_no_rows() {
        assert!(build_rows(&[], 26).is_empty());
    }

    #[test]
    fn scroll_stays_while_the_active_row_is_visible() {
        assert_eq!(scroll_for(0, 0, 5), 0);
        assert_eq!(scroll_for(4, 0, 5), 0);
        assert_eq!(scroll_for(5, 3, 5), 3);
        assert_eq!(scroll_for(7, 3, 5), 3);
    }

    #[test]
    fn scroll_moves_down_to_show_an_active_row_below() {
        // 行 0..=4 が見えているとき、行 7 を見せるには先頭を 3 に。
        assert_eq!(scroll_for(7, 0, 5), 3);
        assert_eq!(scroll_for(5, 0, 5), 1);
    }

    #[test]
    fn scroll_moves_up_to_show_an_active_row_above() {
        assert_eq!(scroll_for(1, 4, 5), 1);
        assert_eq!(scroll_for(0, 9, 5), 0);
    }

    #[test]
    fn scroll_with_no_height_keeps_the_offset() {
        assert_eq!(scroll_for(3, 2, 0), 2);
    }

    #[test]
    fn clamp_scroll_never_leaves_room_below_the_last_row() {
        // 13 行を 5 行で見る: 先頭は 8 まで。
        assert_eq!(clamp_scroll(20, 13, 5), 8);
        assert_eq!(clamp_scroll(8, 13, 5), 8);
        assert_eq!(clamp_scroll(3, 13, 5), 3);
        // 入りきるなら 0。
        assert_eq!(clamp_scroll(4, 3, 5), 0);
        assert_eq!(clamp_scroll(0, 0, 0), 0);
    }
}

// Version History
// ver0.1 - 2026-12-12 - 新規 (v0.1.63 P1): 左のサイドバーのセッション一覧の行
//                       `build_rows` (Row::Tab・「マーカー 番号 名前」・幅で `…`・
//                       入力中は入力の末尾を見せる) とスクロール位置
//                       `scroll_for` / `clamp_scroll`。
