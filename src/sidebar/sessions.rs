//! 左のサイドバーの「Sessions」節: この窓のタブ (セッション) を 1 本 1 行で
//! 縦に並べる。ここは行の文字と並べ方だけを決める純粋関数 (描画・クリックの
//! 当たり判定は `ui::draw_sidebar` / `event.rs`)。
//!
//! v0.1.64 (P2): タブをグループ (`Tab::topic`・`tab_groups`) ごとにまとめ、
//! グループの頭に見出しの行 (`▾ Spike` / たたむと `▸ 雑務 (4)`) を置く。
//! グループが 1 つも無い (全部が未分類で保留も無い) ときは見出しを出さない。
//! v0.1.67: 見出しから 🟨 の数を消した (🟨 のタブへは Alt+←→ で飛ぶ)。

use crate::app::TabGroup;
use crate::claude::group::fold;
use crate::ui::{ellipsize_left, ellipsize_right, width_of};

/// 単発の用事をまとめるグループ。名前の付いたグループより下に置く。
pub const MISC_GROUP: &str = "雑務";
/// グループの無いタブの見出し。
pub const UNGROUPED: &str = "未分類";
/// 保留 (Alt+C) のタブの見出し。グループに関係なくいちばん下。
pub const HELD_GROUP: &str = "保留";
/// 親タブ (ほかのタブへ指示を配る統括のタブ・v0.1.71) の見出し。どのグループよりも上。
/// 画面の呼び名は Orchestrator (v0.1.72。中の名前は parent のまま)。
pub const PARENT_GROUP: &str = "Orchestrator";
/// v0.1.71 の見出し (配らずに v0.1.72 で Orchestrator に変えた)。AI のグループ名で
/// 使わせない (`claude::group`)。
pub const OLD_PARENT_GROUP: &str = "親";

/// 一覧でタブが入る所 (グループ)。並べる順は Parent → Named (最初に出た順・同じ系列は
/// 隣どうし) → Misc → Ungrouped → Held ([`family_order`])。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Bucket {
    /// 親タブ (グループ・保留に関係なく一番上・v0.1.71)。
    Parent,
    /// 名前の付いたグループ (案件・製品)。
    Named(String),
    /// 「雑務」。
    Misc,
    /// グループが無い。
    Ungrouped,
    /// 保留のタブ (グループに関係なく)。
    Held,
}

impl Bucket {
    /// 見出しに出す名前。たたんだ状態を覚えるときの鍵にも使う。
    pub fn name(&self) -> &str {
        match self {
            Bucket::Parent => PARENT_GROUP,
            Bucket::Named(n) => n,
            Bucket::Misc => MISC_GROUP,
            Bucket::Ungrouped => UNGROUPED,
            Bucket::Held => HELD_GROUP,
        }
    }

    /// 並べる順の段 (Named の中の順は [`family_order`])。
    fn rank(&self) -> u8 {
        match self {
            Bucket::Parent => 0,
            Bucket::Named(_) => 1,
            Bucket::Misc => 2,
            Bucket::Ungrouped => 3,
            Bucket::Held => 4,
        }
    }
}

/// 純粋関数: タブの入るグループ。親 (v0.1.71) は保留とグループより優先、保留は
/// グループより優先 (印を外せば元のグループへ戻る)。空・「未分類」はグループなし、
/// 「雑務」は雑務。
pub fn bucket_of(topic: Option<&str>, held: bool, parent: bool) -> Bucket {
    if parent {
        return Bucket::Parent;
    }
    if held {
        return Bucket::Held;
    }
    match topic.map(str::trim).filter(|t| !t.is_empty()) {
        None => Bucket::Ungrouped,
        Some(t) if t == UNGROUPED => Bucket::Ungrouped,
        Some(t) if t == MISC_GROUP => Bucket::Misc,
        Some(t) => Bucket::Named(t.to_string()),
    }
}

/// 純粋関数: グループごとのタブ (グループを並べる順・グループの中を並べる順)。
/// `slots[i]` = タブ i の (グループ, 組)。グループは親 → 名前の付いたものが最初に
/// 出た順 (タブ番号の順で最初に出た所。末尾の数字だけ違う名前は隣どうし =
/// [`family_order`]) → 雑務 → 未分類 → 保留。グループの中は
/// 🟨 (`TabGroup::Left`) が上、🟢 (`TabGroup::Working`) が下、同じ組の中は
/// タブ番号の順。タブの無いグループは出さない。
pub fn grouped(slots: &[(Bucket, TabGroup)]) -> Vec<(Bucket, Vec<usize>)> {
    let mut groups: Vec<(Bucket, Vec<usize>)> = Vec::new();
    for (i, (bucket, _)) in slots.iter().enumerate() {
        match groups.iter_mut().find(|(b, _)| b == bucket) {
            Some((_, tabs)) => tabs.push(i),
            None => groups.push((bucket.clone(), vec![i])),
        }
    }
    let mut groups = family_order(groups, |(b, _)| b);
    for (_, tabs) in &mut groups {
        tabs.sort_by_key(|i| slots[*i].1);
    }
    groups
}

/// 純粋関数: グループ名の (系列, 番号)。末尾の数字を外した残りが系列 (XTP3・XTP6 は
/// どちらも `xtp`)。大文字小文字・全角半角・空白はならす。数字が無い・全部が数字・
/// 大きすぎる数字のときは、名前全体が系列で番号なし。
pub fn family_key(name: &str) -> (String, Option<u64>) {
    let key = fold(name);
    let family = key.trim_end_matches(|c: char| c.is_ascii_digit());
    if family.is_empty() {
        return (key, None);
    }
    match key[family.len()..].parse::<u64>() {
        Ok(n) => (family.to_string(), Some(n)),
        Err(_) => (key, None),
    }
}

/// 最初に出た順に並んだ `items` を、グループを並べる順にする (v0.1.85): 段
/// ([`Bucket::rank`]) → 系列 ([`family_key`]) が最初に出た所 → 番号 (なしが先・小さい
/// 順) → 最初に出た順。XTP3 の次に XTP6 が来る。数字の無い名前だけなら、最初に出た
/// 順のまま。一覧 ([`grouped`]) と右クリックの「<グループ> へ移す」で共用。
pub fn family_order<T>(items: Vec<T>, bucket: impl Fn(&T) -> &Bucket) -> Vec<T> {
    let mut families: Vec<String> = Vec::new();
    let mut keyed = Vec::with_capacity(items.len());
    for item in items {
        let b = bucket(&item);
        let rank = b.rank();
        let (family, number) = match b {
            Bucket::Named(name) => {
                let (family, number) = family_key(name);
                let at = families
                    .iter()
                    .position(|f| *f == family)
                    .unwrap_or_else(|| {
                        families.push(family);
                        families.len() - 1
                    });
                (at, number)
            }
            _ => (0, None),
        };
        keyed.push(((rank, family, number), item));
    }
    // sort_by_key は安定 = 同じ鍵は最初に出た順のまま。None < Some。
    keyed.sort_by_key(|(key, _)| *key);
    keyed.into_iter().map(|(_, item)| item).collect()
}

/// 純粋関数: 見出しを出すか。全部が未分類 (保留も親も無い) なら出さない (P1 と同じ
/// 見た目)。親があれば出す (「▾ 親」が一番上で、ほかと見分けが付く)。
pub fn has_groups(groups: &[(Bucket, Vec<usize>)]) -> bool {
    groups.iter().any(|(b, _)| *b != Bucket::Ungrouped)
}

/// 純粋関数: [`grouped`] をタブ番号の 1 列にする (`App::tab_order`・Alt+←→ の順)。
pub fn flatten(groups: &[(Bucket, Vec<usize>)]) -> Vec<usize> {
    groups.iter().flat_map(|(_, t)| t.iter().copied()).collect()
}

/// 一覧の 1 行の中身 (文字はまだ作らない。キー操作と描画で共用)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// グループの見出し。`count` = タブの数。
    Header {
        bucket: Bucket,
        count: usize,
        folded: bool,
    },
    /// タブの行 (タブ番号)。
    Tab(usize),
}

/// 純粋関数: 一覧の行の並び。見出しを出さないとき ([`has_groups`] が偽) は
/// タブの行だけ。たたんだグループ (`folded(bucket)`) は見出しだけ。
pub fn entries(groups: &[(Bucket, Vec<usize>)], folded: impl Fn(&Bucket) -> bool) -> Vec<Entry> {
    if !has_groups(groups) {
        return flatten(groups).into_iter().map(Entry::Tab).collect();
    }
    let mut out = Vec::new();
    for (bucket, tabs) in groups {
        let is_folded = folded(bucket);
        out.push(Entry::Header {
            bucket: bucket.clone(),
            count: tabs.len(),
            folded: is_folded,
        });
        if !is_folded {
            out.extend(tabs.iter().map(|i| Entry::Tab(*i)));
        }
    }
    out
}

/// 見出しの開閉の印 (ファイルの木と同じ字・1 桁)。
const OPEN_MARK: &str = "\u{25be}";
const FOLDED_MARK: &str = "\u{25b8}";
/// 見出しを押して開閉する当たりの幅 (行の左端からの桁数。v0.1.74)。印 1 桁 +
/// その右の空白 1 桁 = [`header_label`] の出だし `"{mark} "` の幅。名前の文字には
/// 掛からない (1 桁だけだと狙いにくいので空白まで含める)。
pub const FOLD_MARK_HIT_W: usize = 2;

/// 純粋関数: 見出しの行の文字 (幅 `width` を超えない。右の空きは描く側が埋める)。
/// 開いていると `▾ Spike`、たたむと `▸ 雑務 (4)`。名前は幅に入らなければ末尾を
/// `…` にする (たたんだときの件数 `(4)` は残す)。
pub fn header_label(name: &str, count: usize, folded: bool, width: usize) -> String {
    let mark = if folded { FOLDED_MARK } else { OPEN_MARK };
    let suffix = if folded {
        format!(" ({count})")
    } else {
        String::new()
    };
    let head = format!("{mark} ");
    let room = width.saturating_sub(width_of(&head) + width_of(&suffix));
    let mut label = format!("{head}{}{suffix}", ellipsize_right(name, room));
    if width_of(&label) > width {
        label = ellipsize_right(&label, width);
    }
    label
}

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

/// 一覧の 1 行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Tab {
        tab_idx: usize,
        label: String,
    },
    /// グループの見出し (v0.1.64)。左端の印 (`▾`/`▸` とその右の空白・
    /// [`FOLD_MARK_HIT_W`] 桁) を押すと開閉する (v0.1.74。名前と右の余白は何もしない)。
    Header {
        bucket: Bucket,
        count: usize,
        folded: bool,
        label: String,
    },
}

/// 純粋関数: [`entries`] の並びどおりに行を作る。タブの行の材料は `specs`
/// (タブ番号で引く。無いタブの行は出さない)。
pub fn build_list(entries: &[Entry], specs: &[SessionSpec], width: usize) -> Vec<Row> {
    entries
        .iter()
        .filter_map(|e| match e {
            Entry::Header {
                bucket,
                count,
                folded,
            } => Some(Row::Header {
                bucket: bucket.clone(),
                count: *count,
                folded: *folded,
                label: header_label(bucket.name(), *count, *folded, width),
            }),
            Entry::Tab(i) => {
                let s = specs.iter().find(|s| s.tab_idx == *i)?;
                build_rows(std::slice::from_ref(s), width).pop()
            }
        })
        .collect()
}

/// 純粋関数: 各行を描く行 (一覧の中の 0 始まりの行番号)。グループの見出しの上に
/// 1 行あける (v0.1.66。まとまりを見分けやすくする。端末は 1 行単位でしか空け
/// られない)。先頭の行の上はあけない。見出しの無い一覧 (グループなし) は詰めたまま。
/// 行の添字 (キー操作のカーソル・[`entries`] の添字) は変えず、描く位置だけずらす。
pub fn visual_lines(rows: &[Row]) -> Vec<usize> {
    let mut gaps = 0;
    rows.iter()
        .enumerate()
        .map(|(k, row)| {
            if k > 0 && matches!(row, Row::Header { .. }) {
                gaps += 1;
            }
            k + gaps
        })
        .collect()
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
            Row::Tab { label, .. } | Row::Header { label, .. } => label,
        }
    }

    use TabGroup::{Held as H, Left as L, Working as W};

    fn named(n: &str) -> Bucket {
        Bucket::Named(n.to_string())
    }

    #[test]
    fn bucket_of_puts_held_first_then_the_topic() {
        assert_eq!(bucket_of(Some("Spike"), false, false), named("Spike"));
        assert_eq!(bucket_of(Some("Spike"), true, false), Bucket::Held);
        assert_eq!(bucket_of(None, true, false), Bucket::Held);
        assert_eq!(bucket_of(None, false, false), Bucket::Ungrouped);
        assert_eq!(bucket_of(Some("  "), false, false), Bucket::Ungrouped);
        assert_eq!(bucket_of(Some("未分類"), false, false), Bucket::Ungrouped);
        assert_eq!(bucket_of(Some("雑務"), false, false), Bucket::Misc);
        assert_eq!(bucket_of(Some(" Spike "), false, false), named("Spike"));
    }

    /// v0.1.71: 親はグループよりも保留よりも優先 (印を外せば元のグループ／保留へ戻る)。
    #[test]
    fn bucket_of_puts_the_parent_before_held_and_the_topic() {
        assert_eq!(bucket_of(Some("Spike"), false, true), Bucket::Parent);
        assert_eq!(bucket_of(Some("Spike"), true, true), Bucket::Parent);
        assert_eq!(bucket_of(None, false, true), Bucket::Parent);
        assert_eq!(Bucket::Parent.name(), "Orchestrator");
    }

    /// 親はどのグループよりも上 (名前の付いたグループが先に出ていても)。
    #[test]
    fn the_parent_group_comes_first() {
        let slots = vec![
            (named("Spike"), L),    // 0
            (Bucket::Misc, L),      // 1
            (Bucket::Parent, W),    // 2
            (Bucket::Ungrouped, L), // 3
            (Bucket::Held, H),      // 4
        ];
        let g = grouped(&slots);
        let names: Vec<&str> = g.iter().map(|(b, _)| b.name()).collect();
        assert_eq!(names, ["Orchestrator", "Spike", "雑務", "未分類", "保留"]);
        assert_eq!(flatten(&g), vec![2, 0, 1, 3, 4]);
    }

    /// 親のほかは全部未分類でも、見出しを出す (「▾ 親」の下に親・「▾ 未分類」の下に残り)。
    #[test]
    fn a_parent_alone_turns_the_headers_on() {
        let g = grouped(&[
            (Bucket::Ungrouped, L),
            (Bucket::Parent, L),
            (Bucket::Ungrouped, L),
        ]);
        assert!(has_groups(&g));
        assert_eq!(
            entries(&g, |_| false),
            vec![
                Entry::Header {
                    bucket: Bucket::Parent,
                    count: 1,
                    folded: false
                },
                Entry::Tab(1),
                Entry::Header {
                    bucket: Bucket::Ungrouped,
                    count: 2,
                    folded: false
                },
                Entry::Tab(0),
                Entry::Tab(2),
            ]
        );
        let rows = build_list(
            &entries(&g, |_| false),
            &[
                spec(0, Some("🟨"), "a"),
                spec(1, Some("🟨"), "Orchestrator"),
                spec(2, Some("🟨"), "c"),
            ],
            26,
        );
        assert_eq!(label(&rows[0]), "\u{25be} Orchestrator");
        assert_eq!(label(&rows[1]), " 🟨 2 Orchestrator");
        assert_eq!(label(&rows[2]), "\u{25be} 未分類");
    }

    /// v0.1.72: 見出し「Orchestrator」(12 桁) は、ふつうの幅 (既定 28・最小 16 の内側)
    /// では切れずに出る。たためば件数も入る。狭すぎるときは幅を超えずに末尾を `…`。
    #[test]
    fn the_orchestrator_header_fits_and_is_cut_only_when_too_narrow() {
        let name = Bucket::Parent.name();
        // ▾ + 空白 + 12 桁 = 14 桁。
        assert_eq!(header_label(name, 1, false, 14), "\u{25be} Orchestrator");
        assert_eq!(header_label(name, 1, false, 26), "\u{25be} Orchestrator");
        // たたむと「 (1)」の 4 桁が付く (18 桁)。
        assert_eq!(header_label(name, 1, true, 18), "\u{25b8} Orchestrator (1)");
        // 狭いと名前の末尾が `…`、件数は残す。
        let l = header_label(name, 1, true, 14);
        assert!(l.contains('…') && l.ends_with(" (1)"), "{l:?}");
        let l = header_label(name, 1, false, 13);
        assert!(l.ends_with('…') && l.starts_with("\u{25be} Orch"), "{l:?}");
        for w in 0..30 {
            for folded in [false, true] {
                let l = header_label(name, 1, folded, w);
                assert!(width_of(&l) <= w, "w={w} {l:?}");
            }
        }
    }

    /// グループの順: 名前の付いたものは最初に出た順 → 雑務 → 未分類 → 保留。
    #[test]
    fn groups_are_in_first_seen_order_then_misc_ungrouped_held() {
        let slots = vec![
            (Bucket::Misc, L),      // 0
            (named("ダンス"), L),   // 1
            (Bucket::Ungrouped, L), // 2
            (named("Spike"), L),    // 3
            (Bucket::Held, H),      // 4
            (named("ダンス"), L),   // 5
            (Bucket::Misc, L),      // 6
        ];
        let g = grouped(&slots);
        let names: Vec<&str> = g.iter().map(|(b, _)| b.name()).collect();
        assert_eq!(names, ["ダンス", "Spike", "雑務", "未分類", "保留"]);
        assert_eq!(g[0].1, vec![1, 5]);
        assert_eq!(g[2].1, vec![0, 6]);
        assert_eq!(flatten(&g), vec![1, 5, 3, 0, 6, 2, 4]);
    }

    #[test]
    fn family_key_splits_the_number_at_the_end() {
        for (name, family, number) in [
            ("XTP6", "xtp", Some(6)),
            ("ｘｔｐ １２", "xtp", Some(12)),
            ("TTP", "ttp", None),
            ("TTP2", "ttp", Some(2)),
            ("メルかり３", "メルかり", Some(3)),
            ("Spike", "spike", None),
            ("ダンススクール", "ダンススクール", None),
            ("1アカウント1プロキシ", "1アカウント1プロキシ", None),
            ("Yu-2026-CC", "yu-2026-cc", None),
            ("2026", "2026", None),
            // u64 に入らない数字は番号にしない
            ("a99999999999999999999999", "a99999999999999999999999", None),
        ] {
            assert_eq!(family_key(name), (family.to_string(), number), "{name}");
        }
    }

    /// v0.1.85: 末尾の数字だけ違う名前は隣どうし (番号の小さい順)。系列は、その中で
    /// 一番先に出たグループの所に集まる。ほかのグループの順は変えない。
    #[test]
    fn groups_of_the_same_family_are_next_to_each_other() {
        for (seen, want) in [
            (
                vec!["XTP3", "X本垢・Spike", "XTP6", "クーポン", "Trello"],
                vec!["XTP3", "XTP6", "X本垢・Spike", "クーポン", "Trello"],
            ),
            (
                vec!["XTP6", "Spike", "XTP3", "XTP5"],
                vec!["XTP3", "XTP5", "XTP6", "Spike"],
            ),
            (vec!["TTP2", "ccnest", "TTP"], vec!["TTP", "TTP2", "ccnest"]),
            (vec!["a10", "b", "a9"], vec!["a9", "a10", "b"]),
            (vec!["ダンス", "Spike"], vec!["ダンス", "Spike"]),
        ] {
            let slots: Vec<_> = seen.iter().map(|n| (named(n), L)).collect();
            let g = grouped(&slots);
            let names: Vec<&str> = g.iter().map(|(b, _)| b.name()).collect();
            assert_eq!(names, want, "{seen:?}");
            let flat: Vec<&str> = flatten(&g).into_iter().map(|i| seen[i]).collect();
            assert_eq!(flat, want, "{seen:?}");
        }
    }

    /// 系列で集めても、親・雑務・未分類・保留の段は今までどおり。
    #[test]
    fn families_stay_between_the_parent_and_misc() {
        let slots = vec![
            (Bucket::Held, H),      // 0
            (Bucket::Misc, L),      // 1
            (named("XTP6"), L),     // 2
            (Bucket::Ungrouped, L), // 3
            (named("Spike"), L),    // 4
            (named("XTP3"), L),     // 5
            (Bucket::Parent, L),    // 6
        ];
        assert_eq!(flatten(&grouped(&slots)), vec![6, 5, 2, 4, 1, 3, 0]);
    }

    /// グループの中は 🟨 (Left) が上、🟢 (Working) が下。同じ組はタブ番号の順。
    #[test]
    fn inside_a_group_attention_comes_before_working() {
        let slots = vec![
            (named("Spike"), W), // 0
            (named("Spike"), L), // 1
            (named("Spike"), W), // 2
            (named("Spike"), L), // 3
        ];
        assert_eq!(flatten(&grouped(&slots)), vec![1, 3, 0, 2]);
    }

    /// グループが無い (全部未分類) ときは P1 と同じ順 (🟨 → 🟢)。
    #[test]
    fn without_groups_the_order_is_the_p1_order() {
        let slots = vec![
            (Bucket::Ungrouped, W),
            (Bucket::Ungrouped, L),
            (Bucket::Ungrouped, L),
        ];
        let g = grouped(&slots);
        assert!(!has_groups(&g));
        assert_eq!(flatten(&g), vec![1, 2, 0]);
        assert_eq!(flatten(&g), crate::app::display_order(&[W, L, L]));
    }

    #[test]
    fn has_groups_is_true_with_a_named_group_misc_or_a_held_tab() {
        let g = |b: Bucket| grouped(&[(Bucket::Ungrouped, L), (b, L)]);
        assert!(!has_groups(&g(Bucket::Ungrouped)));
        assert!(has_groups(&g(named("x"))));
        assert!(has_groups(&g(Bucket::Misc)));
        assert!(has_groups(&g(Bucket::Held)));
        assert!(!has_groups(&[]));
    }

    #[test]
    fn entries_without_groups_are_tab_rows_only() {
        let g = grouped(&[(Bucket::Ungrouped, L), (Bucket::Ungrouped, L)]);
        assert_eq!(entries(&g, |_| false), vec![Entry::Tab(0), Entry::Tab(1)]);
    }

    #[test]
    fn entries_put_a_header_on_top_of_each_group_and_fold_hides_its_tabs() {
        let slots = vec![
            (named("Spike"), L), // 0 🟨
            (Bucket::Misc, L),   // 1 🟨
            (named("Spike"), W), // 2 🟢
            (Bucket::Misc, L),   // 3 🟨
            (Bucket::Held, H),   // 4
        ];
        let g = grouped(&slots);
        let e = entries(&g, |b| *b == Bucket::Misc);
        assert_eq!(
            e,
            vec![
                Entry::Header {
                    bucket: named("Spike"),
                    count: 2,
                    folded: false
                },
                Entry::Tab(0),
                Entry::Tab(2),
                Entry::Header {
                    bucket: Bucket::Misc,
                    count: 2,
                    folded: true
                },
                Entry::Header {
                    bucket: Bucket::Held,
                    count: 1,
                    folded: false
                },
                Entry::Tab(4),
            ]
        );
    }

    /// v0.1.67: 見出しは名前だけ (🟨 の数は出さない)。
    #[test]
    fn header_label_open_is_the_name_only() {
        let l = header_label("Spike", 2, false, 26);
        assert_eq!(l, "\u{25be} Spike");
        assert!(!l.contains('\u{1f7e8}'), "{l:?}");
        let l = header_label("ダンススクール", 1, false, 26);
        assert_eq!(l, "\u{25be} ダンススクール");
        assert!(!l.contains("(1)"), "開いているときは件数を出さない");
    }

    /// v0.1.74: 開閉の当たり (左端から FOLD_MARK_HIT_W 桁) は印と空白の 2 桁ちょうど。
    /// 名前はその次の桁から始まる (当たりが名前の文字に掛からない)。
    #[test]
    fn the_fold_hit_width_is_the_mark_and_the_space_before_the_name() {
        for folded in [false, true] {
            let mark = if folded { FOLDED_MARK } else { OPEN_MARK };
            assert_eq!(width_of(mark), 1, "印は 1 桁");
            let l = header_label("Spike", 3, folded, 26);
            let head: String = l.chars().take(2).collect();
            assert_eq!(head, format!("{mark} "), "{l:?}");
            assert_eq!(width_of(&head), FOLD_MARK_HIT_W, "{l:?}");
            let name: String = l.chars().skip(2).take(5).collect();
            assert_eq!(name, "Spike", "名前は {FOLD_MARK_HIT_W} 桁目から: {l:?}");
        }
    }

    #[test]
    fn header_label_folded_shows_the_count_only() {
        let l = header_label("雑務", 4, true, 26);
        assert_eq!(l, "\u{25b8} 雑務 (4)");
        assert!(!l.contains('\u{1f7e8}'), "{l:?}");
        let l = header_label("保留", 1, true, 26);
        assert_eq!(l, "\u{25b8} 保留 (1)");
    }

    #[test]
    fn long_group_names_are_cut_but_keep_the_folded_count() {
        let name = "とても長いグループの名前がここに入ります";
        let l = header_label(name, 4, true, 26);
        assert!(width_of(&l) <= 26, "{l:?}");
        assert!(l.contains('…') && l.ends_with(" (4)"), "{l:?}");
        assert!(!l.contains('\u{1f7e8}'), "{l:?}");
        let l = header_label(name, 4, false, 26);
        assert!(width_of(&l) <= 26 && l.ends_with('…'), "{l:?}");
        for w in 0..40 {
            for folded in [false, true] {
                let l = header_label(name, 12, folded, w);
                assert!(width_of(&l) <= w, "w={w} {l:?}");
            }
        }
    }

    #[test]
    fn build_list_makes_headers_and_tab_rows_in_entry_order() {
        let specs = vec![
            spec(0, Some("🟨"), "note記事"),
            spec(2, Some("🟢"), "テスト"),
        ];
        let e = vec![
            Entry::Header {
                bucket: named("Spike"),
                count: 2,
                folded: false,
            },
            Entry::Tab(2),
            Entry::Tab(0),
            Entry::Tab(9), // 材料の無いタブは出さない
        ];
        let rows = build_list(&e, &specs, 26);
        assert_eq!(rows.len(), 3);
        assert_eq!(label(&rows[0]), "\u{25be} Spike");
        assert_eq!(label(&rows[1]), " 🟢 3 テスト");
        assert_eq!(label(&rows[2]), " 🟨 1 note記事");
    }

    fn header(name: &str) -> Row {
        Row::Header {
            bucket: named(name),
            count: 1,
            folded: false,
            label: name.to_string(),
        }
    }

    fn tab(i: usize) -> Row {
        Row::Tab {
            tab_idx: i,
            label: i.to_string(),
        }
    }

    /// 見出しの上に 1 行あける。先頭の見出しの上はあけない。
    #[test]
    fn visual_lines_leave_a_blank_line_above_each_header_but_the_first() {
        let rows = vec![
            header("a"),
            tab(0),
            tab(1),
            header("b"),
            tab(2),
            header("c"),
            header("d"),
            tab(3),
        ];
        assert_eq!(visual_lines(&rows), [0, 1, 2, 4, 5, 7, 9, 10]);
    }

    /// グループなし (見出しの無い一覧) は詰めたまま。
    #[test]
    fn visual_lines_without_headers_are_the_row_indexes() {
        let rows = vec![tab(0), tab(1), tab(2)];
        assert_eq!(visual_lines(&rows), [0, 1, 2]);
        assert!(visual_lines(&[]).is_empty());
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
            .filter_map(|r| match r {
                Row::Tab { tab_idx, .. } => Some(*tab_idx),
                Row::Header { .. } => None,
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
// ver0.7 - 2026-12-16 - v0.1.74: FOLD_MARK_HIT_W (= 2・見出しの印 + 空白。開閉の当たり
//                       の幅) を足した。header_label の出だしの幅と同じで、名前が
//                       その次の桁から始まることをテストで見張る。Row::Header の説明を
//                       「印を押すと開閉」に。
// ver0.6 - 2026-12-13 - v0.1.72: 見出しの呼び名を Orchestrator に (PARENT_GROUP)。v0.1.71 の
//                       「親」は OLD_PARENT_GROUP に残す (AI のグループ名ではじく)。
//                       見出しが狭い幅で切れても幅を超えないテストを足した。
// ver0.5- 2026-12-13 - v0.1.71 (親タブ P2): Bucket::Parent (見出し「親」・PARENT_GROUP)。
//                       どのグループよりも上 (rank 0、ほかは 1 つずつ下げた)。bucket_of に
//                       parent を足し、親は保留とグループより優先 (印を外せば元へ戻る)。
//                       親だけがあるときも見出しを出す (has_groups は変えずに満たす)。
// ver0.4 - 2026-12-13 - v0.1.67: 見出しから 🟨 の数を消した (`▾ Spike` /
//                       `▸ 雑務 (4)` だけ)。Entry::Header・Row::Header・entries()
//                       から attention を外し、HEADER_RIGHT_PAD を削除。
// ver0.3 - 2026-12-12 - v0.1.66: visual_lines — グループの見出しの上に 1 行あける
//                       (先頭の行は除く・グループなしは詰めたまま)。行の添字は
//                       変えず、描く位置だけずらす。
// ver0.2 - 2026-12-12 - v0.1.64 P2: グループ。Bucket (名前付き → 雑務 → 未分類 →
//                       保留) と bucket_of・grouped (グループは最初に出た順・中は
//                       🟨 → 🟢)・has_groups (全部未分類なら見出しなし)・flatten・
//                       entries (見出し + タブ・たたむと見出しだけ)・header_label
//                       (`▾ Spike  🟨2` / `▸ 雑務 (4)  🟨3`・件数は右端にそろえる)・
//                       Row::Header・build_list。
// ver0.1 - 2026-12-12 - 新規 (v0.1.63 P1): 左のサイドバーのセッション一覧の行
//                       `build_rows` (Row::Tab・「マーカー 番号 名前」・幅で `…`・
//                       入力中は入力の末尾を見せる) とスクロール位置
//                       `scroll_for` / `clamp_scroll`。
// ver0.8 - 2027-01-01 - v0.1.85: 末尾の数字だけ違うグループ (XTP3・XTP6) を隣に並べる
//                       (family_key / family_order・grouped が使う)。ほかの順は今までどおり。
