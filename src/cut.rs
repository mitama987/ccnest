//! 入力欄で反転させた所を Backspace / Delete / Ctrl+X で消す (v0.1.76)。
//!
//! Claude Code の入力欄には範囲選択が無い (Shift+← も Shift+Home もカーソルが
//! 動くだけ)。ccnest のドラッグの反転 (`app.selection`) は ccnest 自身の
//! 選択なので、Claude には届かない。そこで ccnest が Claude の代わりに打つ:
//!
//! 1. ←→ を送って、Claude のカーソル (vt100 の画面のカーソル) を選択の端へ動かす
//! 2. 選んだ文字の数 N より 1 少ない数だけ ← (または →) を送り、カーソルが反対の端の
//!    1 字手前に来たことを画面で確かめる (数え方が Claude と合っている証拠)。
//!    もう 1 回送って反対の端へ
//! 3. Delete (または Backspace) を N 個送る
//!
//! 2 で来なければ何も消さずにやめる (違う所を消すのが最悪の結果なので)。
//! 行の境目 (折り返し・改行) は同じ位置が 2 か所に描かれうるので、カーソルの
//! 行き先と確かめる所には使わない ([`route`])。
//!
//! クリックでカーソルを動かす手は使わない: ゆうさんの環境は
//! `CLAUDE_CODE_DISABLE_MOUSE_CLICKS=1` (~/.claude/settings.json の env) で、
//! Claude Code はクリックを無視する (2026-12-16 に Claude Code 2.1.348 で実測。
//! クリックを有効にした起動ではクリックの桁にカーソルが動く)。
//!
//! 実測 (2026-12-16・Claude Code 2.1.348・fullscreen):
//! - 入力欄は罫線 2 本のあいだ。1 行目は `❯` + NBSP、続きの行は 2 桁下げて始まる
//! - 画面のカーソル (DECTCEM が出ている所) が入力のカーソル。1 回の描画は
//!   `?25l … ?25h` で囲まれ、描画の途中はカーソルが隠れている
//! - 文字の間の空白は書かれない (空のセルのまま) ので、文字の範囲の中の空セルは空白 1 字
//! - Backspace / Delete / ←→ は書記素 1 つ分 (全角 1 字・絵文字 1 つ・
//!   異体字セレクタ付き・ZWJ 連結・国旗も 1 回)。`[Pasted text #1 +11 lines]` の札も 1 回
//! - 折り返した行の境目は描かれ方が幅で変わる: 幅 110 では行末と次の行頭の 2 つの
//!   止まり所があり (← 1 回で行末へ)、ccnest の中 (幅 108) では、全角で埋まった行の
//!   終わりの位置は次の行頭に描かれた (← で行末に置けない)
//! - 消したあとの Ctrl+_ (ccnest では Ctrl+Z) 1 回で元に戻る (約 1 秒以内の変更は 1 つにまとまる)

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::pane::PaneId;

/// 入力欄の文字が始まる桁 (`❯` と NBSP のあと。続きの行も同じ桁から)。
pub const TEXT_COL: u16 = 2;
/// Claude Code の入力欄の先頭の記号。
const PROMPT: &str = "❯";
/// こちらが送ったキーを Claude が読み終えたとみなす、カーソルが止まっている時間。
/// 1 回の書き込みは 1 回で読まれ 1 回で描かれるのが普通 (実測 20〜40ms)。途中の
/// 描画を「着いた」と取り違えないよう、止まってからこれだけ待つ。
pub const SETTLE: Duration = Duration::from_millis(100);
/// 1 回の切り取りに掛けてよい時間。過ぎたら何も消さずにやめる。
pub const DEADLINE: Duration = Duration::from_millis(2500);
/// カーソルを選択の端へ動かす往復の上限 (折り返しの境目ごとに 1 回増えうる)。
const MAX_ROUNDS: u8 = 8;
/// 1 回の切り取りで消せる字数の上限 (送るキーを 1 回の読み取りに収めるため)。
const MAX_UNITS: usize = 400;

/// 反転した所で何をするキーか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutKey {
    Backspace,
    Delete,
    /// Ctrl+X: コピーしてから消す。
    Cut,
}

/// 純粋関数: 反転した所を消すキーか。修飾キーなしの Backspace / Delete と、
/// Shift・Alt の付かない Ctrl+X (CapsLock の大文字も同じ)。
pub fn cut_key(k: &KeyEvent) -> Option<CutKey> {
    let m = k.modifiers;
    match k.code {
        KeyCode::Backspace if m.is_empty() => Some(CutKey::Backspace),
        KeyCode::Delete if m.is_empty() => Some(CutKey::Delete),
        KeyCode::Char('x') | KeyCode::Char('X') if m == KeyModifiers::CONTROL => Some(CutKey::Cut),
        _ => None,
    }
}

/// 画面の入力欄の行 (両端を含む)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputBox {
    pub first: u16,
    pub last: u16,
}

/// セルの中身が空 (Claude が書かなかった空白) か、空白・NBSP か。
fn blank(s: &str) -> bool {
    s.is_empty() || s == " " || s == "\u{a0}"
}

fn cell_text(screen: &vt100::Screen, row: u16, col: u16) -> String {
    screen
        .cell(row, col)
        .map(|c| c.contents())
        .unwrap_or_default()
}

/// 罫線の行か (左端から `─` が 3 つ並ぶ)。Claude Code の入力欄の上下の枠。
fn is_rule_row(screen: &vt100::Screen, row: u16) -> bool {
    (0..3).all(|c| cell_text(screen, row, c) == "─")
}

/// 純粋関数: 画面の入力欄を探す。最後の罫線と、その上の罫線のあいだで、
/// 1 行目が `❯` + 空白、続きの行の左 2 桁が空白のときだけ Some。形が違えば
/// (ダイアログ・シェルのモード `!`・読めない版) None = 横取りしない。
pub fn find_input_box(screen: &vt100::Screen) -> Option<InputBox> {
    let rows = screen.size().0;
    let bottom = (0..rows).rev().find(|&r| is_rule_row(screen, r))?;
    let top = (0..bottom).rev().find(|&r| is_rule_row(screen, r))?;
    if bottom - top < 2 {
        return None;
    }
    let (first, last) = (top + 1, bottom - 1);
    if cell_text(screen, first, 0) != PROMPT || !blank(&cell_text(screen, first, 1)) {
        return None;
    }
    let indented = (first + 1..=last)
        .all(|r| blank(&cell_text(screen, r, 0)) && blank(&cell_text(screen, r, 1)));
    indented.then_some(InputBox { first, last })
}

/// 入力欄の 1 行の中の、Claude の 1 回の ←/→/Backspace/Delete に当たる 1 つ分。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// 始まりの桁と終わりの桁 (終わりは含まない)。
    pub start: u16,
    pub end: u16,
    pub text: String,
    pub kind: UnitKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitKind {
    /// 打った文字 (既定の色で、数え方を確かめた字)。
    Text,
    /// 文字の範囲の中の空のセル = 空白 1 字。
    Space,
    /// `[Pasted text #1 +11 lines]` / `[Image #1]` の札 (何桁あっても 1 つ分)。
    Chip,
    /// 既定でない色の字 (見本の文・候補・色付きの強調)。入力かどうか読めない。
    Colored,
    /// 数え方を確かめられない字 (絵文字・結合文字・全角の片割れなど)。
    Unknown,
}

/// 純粋関数: Claude と vt100 で幅と 1 字の数え方が合うと確かめられる字か。
/// 1 つの符号位置で、`wide` (vt100 が全角で置いたか) が字の種類と合うときだけ真。
/// 絵文字 (異体字セレクタ・ZWJ 連結・国旗を含む) と結合文字は偽 (セルに 2 つ以上の
/// 符号位置が入るか、幅の数え方が端末ごとに違う)。
pub fn char_ok(s: &str, wide: bool) -> bool {
    let mut it = s.chars();
    let (Some(c), None) = (it.next(), it.next()) else {
        return false;
    };
    let u = c as u32;
    let narrow = matches!(u,
        0x20..=0x7E
        | 0xA1..=0xAC
        | 0xAE..=0x24F
        | 0x370..=0x3FF
        | 0x400..=0x4FF
        | 0x2010..=0x2027
        | 0x2030..=0x205E
        | 0x2190..=0x21FF
        | 0x2200..=0x22FF
        | 0x2500..=0x257F
        | 0x25A0..=0x25FC
        | 0xFF61..=0xFF9D);
    let full = matches!(u,
        0x3000..=0x303F
        | 0x3040..=0x30FF
        | 0x3100..=0x312F
        | 0x31F0..=0x31FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFF01..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x20000..=0x2FFFD
        | 0x30000..=0x3FFFD);
    (narrow && !wide) || (full && wide)
}

/// 純粋関数: `chars[0] == '['` から始まる札 `[<英字と空白> #<数字>]` /
/// `[<英字と空白> #<数字> <']' 以外>]` の長さ (`]` まで)。札でなければ None。
fn chip_len(chars: &[char]) -> Option<usize> {
    if chars.first() != Some(&'[') {
        return None;
    }
    let mut i = 1;
    let label_start = i;
    while i < chars.len()
        && (chars[i].is_ascii_alphabetic() || chars[i] == ' ')
        && i - label_start < 24
    {
        i += 1;
    }
    // 英字で始まり、空白で終わる名前 (`Pasted text ` / `Image `)。
    if i - label_start < 2 || !chars[label_start].is_ascii_alphabetic() || chars[i - 1] != ' ' {
        return None;
    }
    if chars.get(i) != Some(&'#') {
        return None;
    }
    i += 1;
    let digits = i;
    while i < chars.len() && chars[i].is_ascii_digit() && i - digits < 5 {
        i += 1;
    }
    if i == digits {
        return None;
    }
    if chars.get(i) == Some(&' ') {
        let rest = i;
        while i < chars.len() && chars[i] != ']' && i - rest < 32 {
            i += 1;
        }
    }
    (chars.get(i) == Some(&']')).then_some(i + 1)
}

/// 純粋関数: 入力欄の 1 行を Claude の 1 字ずつに分ける。範囲は文字の始まる桁
/// ([`TEXT_COL`]) から、最後に中身のあるセルまで (その後ろの空セルは数えない:
/// 行末の空白か埋めかを画面からは見分けられない)。札は 1 つにまとめる。
pub fn row_units(screen: &vt100::Screen, row: u16) -> Vec<Unit> {
    let cols = screen.size().1;
    let mut text_end = TEXT_COL;
    for c in TEXT_COL..cols {
        if let Some(cell) = screen.cell(row, c) {
            if cell.has_contents() && !cell.is_wide_continuation() && !blank(&cell.contents()) {
                text_end = (c + if cell.is_wide() { 2 } else { 1 }).min(cols);
            }
        }
    }
    let mut units = Vec::new();
    let mut c = TEXT_COL;
    while c < text_end {
        let Some(cell) = screen.cell(row, c) else {
            break;
        };
        if cell.is_wide_continuation() {
            // 全角の左半分が無い右半分 (崩れた画面)。
            units.push(Unit {
                start: c,
                end: c + 1,
                text: String::new(),
                kind: UnitKind::Unknown,
            });
            c += 1;
            continue;
        }
        let s = cell.contents();
        if blank(&s) {
            units.push(Unit {
                start: c,
                end: c + 1,
                text: " ".into(),
                kind: UnitKind::Space,
            });
            c += 1;
            continue;
        }
        let wide = cell.is_wide();
        let w = if wide { 2 } else { 1 };
        let kind = if !char_ok(&s, wide) {
            UnitKind::Unknown
        } else if cell.fgcolor() != vt100::Color::Default || cell.inverse() {
            UnitKind::Colored
        } else {
            UnitKind::Text
        };
        units.push(Unit {
            start: c,
            end: (c + w).min(cols),
            text: s,
            kind,
        });
        c += w;
    }
    merge_chips(units)
}

/// 純粋関数: 入力欄の 1 行のうち、打った入力の範囲の字 ([`row_units`] の前から、
/// 最後の「打った字・札・読めない字」まで)。その後ろの色付きの字 (コマンドの
/// 引数の見本など) と空白は入力とみなさない。色付きの字しか無い行 (空の入力欄の
/// 見本の文) は空になる。
pub fn input_units(screen: &vt100::Screen, row: u16) -> Vec<Unit> {
    let units = row_units(screen, row);
    let end = units
        .iter()
        .filter(|u| matches!(u.kind, UnitKind::Text | UnitKind::Chip | UnitKind::Unknown))
        .map(|u| u.end)
        .max()
        .unwrap_or(TEXT_COL);
    units.into_iter().filter(|u| u.end <= end).collect()
}

/// 札の字の並びを 1 つの [`UnitKind::Chip`] にまとめる。
fn merge_chips(units: Vec<Unit>) -> Vec<Unit> {
    let chars: Vec<char> = units
        .iter()
        .map(|u| {
            let mut it = u.text.chars();
            match (it.next(), it.next()) {
                (Some(c), None) => c,
                _ => '\u{0}',
            }
        })
        .collect();
    let mut out = Vec::with_capacity(units.len());
    let mut i = 0;
    while i < units.len() {
        if let Some(n) = chip_len(&chars[i..]) {
            let text: String = units[i..i + n].iter().map(|u| u.text.as_str()).collect();
            out.push(Unit {
                start: units[i].start,
                end: units[i + n - 1].end,
                text,
                kind: UnitKind::Chip,
            });
            i += n;
        } else {
            out.push(units[i].clone());
            i += 1;
        }
    }
    out
}

/// 入力欄の文字に掛かっているが消さない理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// 2 行以上にまたがる (まず 1 行の中だけ)。
    MultiRow,
    /// 絵文字など数え方を確かめられない字が入っている。
    Unknown,
    /// 既定でない色の字と、打った字が混ざっている。
    Colored,
    /// 札の一部だけが反転している。
    PartialChip,
    /// 行の右端まで埋まった所 (そのあとにカーソルを置けない)・長すぎる。
    Edge,
    /// 全角の字の右半分だけ (反転して見える字が無い)。
    HalfChar,
}

impl Refusal {
    /// ステータスバーのお知らせの文面 (理由の部分)。
    pub fn reason(self) -> &'static str {
        match self {
            Refusal::MultiRow => "2 行以上にまたがる反転は消せません (1 行の中だけ)",
            Refusal::Unknown => "絵文字など、数え方を確かめられない字が入っています",
            Refusal::Colored => "色の付いた字が入っています",
            Refusal::PartialChip => "[Pasted text …] の札の一部だけが反転しています",
            Refusal::Edge => "行の右端まで埋まった所・長すぎる所は消せません",
            Refusal::HalfChar => "全角の字の半分だけが反転しています",
        }
    }
}

/// 消すと決めた所。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutSpec {
    /// 画面の行。
    pub row: u16,
    /// 桁 [start, end)。
    pub start: u16,
    pub end: u16,
    /// Claude の字数 (送る ←→ と Delete / Backspace の数)。
    pub units: usize,
    /// 消える文字 (Ctrl+X でコピーする)。
    pub text: String,
    /// 札を含む。
    pub has_chip: bool,
    /// 始まりが入力のいちばん先頭 (1 行目の最初の桁)。
    pub from_start: bool,
    /// 1 字目の後ろの桁と、最後の字の前の桁 (字が 1 つなら end と start)。
    pub first_end: u16,
    pub last_start: u16,
    /// 前の端が続きの行の頭なら、同じ位置のもう 1 つの描かれ方 (前の行の終わり)。
    pub alt_start: Option<(u16, u16)>,
    /// 後ろの端が次の行のある行の終わりなら、もう 1 つの描かれ方 (次の行の頭)。
    pub alt_end: Option<(u16, u16)>,
    /// [start, end) のセルの中身 (途中で入力が変わっていないかの照合用)。
    pub snapshot: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// 入力欄の (打った) 文字に掛かっていない: 今までどおりのキーの動き。
    Outside,
    /// 入力欄の文字に掛かっているが消さない。
    Refuse(Refusal),
    Cut(CutSpec),
}

fn snapshot(screen: &vt100::Screen, row: u16, start: u16, end: u16) -> Vec<String> {
    (start..end).map(|c| cell_text(screen, row, c)).collect()
}

/// 純粋関数: 反転 (画面の行・桁。`a` が前、`b` が後ろで `b` の桁を含む) から
/// 何をするかを決める。行は画面の行 (はみ出していてもよい)。
///
/// - 入力欄の打った文字 (既定の色の字・空白・札・読めない字) に掛かっていなければ
///   [`Plan::Outside`]。`❯` や行末の埋め、見本の文 (色の付いた字だけ) は掛かって
///   いないとみなす
/// - 2 行以上にまたがれば [`Refusal::MultiRow`]
/// - 1 行の中なら、`❯` と行末の埋めを外し、左端のセルが反転の中にある字だけを
///   数える (全角の字の反転の見た目・Ctrl+C のコピーと同じ。右半分だけなら
///   [`Refusal::HalfChar`])
pub fn plan(screen: &vt100::Screen, a: (u16, i64), b: (u16, i64)) -> Plan {
    let Some(ib) = find_input_box(screen) else {
        return Plan::Outside;
    };
    let cols = screen.size().1;
    let lo_row = a.1.max(ib.first as i64);
    let hi_row = b.1.min(ib.last as i64);
    let mut touched = false;
    let mut r = lo_row;
    while r <= hi_row {
        let (lo, hi) = if a.1 == b.1 {
            (a.0, b.0)
        } else if r == a.1 {
            (a.0, cols.saturating_sub(1))
        } else if r == b.1 {
            (0, b.0)
        } else {
            (0, cols.saturating_sub(1))
        };
        if input_units(screen, r as u16)
            .iter()
            .any(|u| u.end > lo && u.start <= hi)
        {
            touched = true;
        }
        r += 1;
    }
    if !touched {
        return Plan::Outside;
    }
    if a.1 != b.1 {
        return Plan::Refuse(Refusal::MultiRow);
    }
    let row = a.1 as u16;
    // 字は左端のセルが反転の中にあるときだけ入れる (全角の字の反転の見た目と
    // Ctrl+C のコピーが、左半分のセルで決まるのに合わせる)。札は一部でも
    // 掛かれば入れる (一部だけなら下で断る)。
    let picked: Vec<Unit> = input_units(screen, row)
        .into_iter()
        .filter(|u| {
            if u.kind == UnitKind::Chip {
                u.end > a.0 && u.start <= b.0
            } else {
                a.0 <= u.start && u.start <= b.0
            }
        })
        .collect();
    if picked.is_empty() {
        return Plan::Refuse(Refusal::HalfChar);
    }
    if picked
        .iter()
        .any(|u| u.kind == UnitKind::Chip && (u.start < a.0 || u.end > b.0 + 1))
    {
        return Plan::Refuse(Refusal::PartialChip);
    }
    if picked.iter().any(|u| u.kind == UnitKind::Unknown) {
        return Plan::Refuse(Refusal::Unknown);
    }
    if picked.iter().any(|u| u.kind == UnitKind::Colored) {
        return Plan::Refuse(Refusal::Colored);
    }
    let (Some(first), Some(last)) = (picked.first(), picked.last()) else {
        return Plan::Outside;
    };
    let (start, end) = (first.start, last.end);
    if end >= cols || picked.len() > MAX_UNITS {
        return Plan::Refuse(Refusal::Edge);
    }
    // 折り返し・改行の境目は、同じ位置が 2 か所に描かれうる (実測: 幅 108 では
    // 折り返した行の終わりが次の行の頭に描かれた)。そこはカーソルの行き先にも
    // 確かめる所にも使わない ([`route`])。
    let row_end = |r: u16| input_units(screen, r).last().map_or(TEXT_COL, |u| u.end);
    let alt_start = (start == TEXT_COL && row > ib.first).then(|| (row - 1, row_end(row - 1)));
    let alt_end = (row < ib.last && end == row_end(row)).then_some((row + 1, TEXT_COL));
    if alt_start.is_some() && alt_end.is_some() && picked.len() < 2 {
        return Plan::Refuse(Refusal::Edge);
    }
    Plan::Cut(CutSpec {
        row,
        start,
        end,
        units: picked.len(),
        text: picked.iter().map(|u| u.text.as_str()).collect(),
        has_chip: picked.iter().any(|u| u.kind == UnitKind::Chip),
        from_start: row == ib.first && start == TEXT_COL,
        first_end: first.end,
        last_start: last.start,
        alt_start,
        alt_end,
        snapshot: snapshot(screen, row, start, end),
    })
}

/// 純粋関数: カーソル `from` を `to` へ近づける ←→ の向きと数 (← なら true)。
/// 数は「少なくともこれだけ」の見込み: 行の境目の見えない 1 字 (改行・折り返しで
/// 消えた空白・折り返しの止まり所) は数えない。足りなければ着いた所から数え直す。
/// 行が違うときは最低 1 回。着いていれば None。
pub fn arrows_toward(
    screen: &vt100::Screen,
    from: (u16, u16),
    to: (u16, u16),
) -> Option<(bool, usize)> {
    if from == to {
        return None;
    }
    let count = |row: u16, lo: u16, hi: u16| -> usize {
        input_units(screen, row)
            .iter()
            .filter(|u| u.start >= lo && u.start < hi)
            .count()
    };
    let (fr, fc) = from;
    let (tr, tc) = to;
    let (left, n) = if fr == tr {
        if fc > tc {
            (true, count(fr, tc, fc))
        } else {
            (false, count(fr, fc, tc))
        }
    } else if fr > tr {
        let mid: usize = (tr + 1..fr).map(|r| count(r, 0, u16::MAX)).sum();
        (true, count(fr, 0, fc) + mid + count(tr, tc, u16::MAX))
    } else {
        let mid: usize = (fr + 1..tr).map(|r| count(r, 0, u16::MAX)).sum();
        (false, count(fr, fc, u16::MAX) + mid + count(tr, 0, tc))
    };
    Some((left, n.max(1)))
}

/// ←→ のバイト列 (DECCKM が立っていれば SS3)。
fn arrows(left: bool, n: usize, app_cursor: bool) -> Vec<u8> {
    let one: &[u8] = match (app_cursor, left) {
        (false, true) => b"\x1b[D",
        (false, false) => b"\x1b[C",
        (true, true) => b"\x1bOD",
        (true, false) => b"\x1bOC",
    };
    one.repeat(n)
}

/// 切り取りの段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// カーソルを始めの所 ([`route`] の anchor) へ動かす。
    Move,
    /// i 番目の区間を送った。着いた所を確かめる。
    Leg(usize),
}

/// 決まった数の ←/→ と、着くはずの所。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Leg {
    left: bool,
    n: usize,
    expect: (u16, u16),
    /// 同じ位置のもう 1 つの描かれ方 (行の境目)。
    alt: Option<(u16, u16)>,
}

/// 純粋関数: カーソルを置く所 (anchor)・そこから送る区間・最後に Delete か
/// (偽なら Backspace)。
///
/// anchor と、最後の 1 字の手前で確かめる所は、1 か所にしか描かれない桁
/// (行の途中) にする。最後の 1 字分の ←/→ は確かめた所からの 1 字なので、
/// 着く位置は決まっている (描かれ方が 2 通りある行の境目でも、どちらかなら良い)。
/// - 後ろの端が 1 か所: 後ろの端へ → ← N-1 で 1 字目の後ろ → ← 1 → Delete N
/// - 後ろの端が 2 か所で前の端が 1 か所、または入力の先頭から:
///   前の端へ → → N-1 で最後の字の前 → → 1 → Backspace N
/// - 両方 2 か所 (字は 2 つ以上: [`plan`] が断る): 最後の字の前へ →
///   ← N-2 で 1 字目の後ろ → ← 1 → Delete N
fn route(spec: &CutSpec) -> ((u16, u16), Vec<Leg>, bool) {
    let r = spec.row;
    let n = spec.units;
    let (s, e) = ((r, spec.start), (r, spec.end));
    let (p1, pl) = ((r, spec.first_end), (r, spec.last_start));
    let leg = |left, n, expect, alt| Leg {
        left,
        n,
        expect,
        alt,
    };
    let (anchor, legs, forward) =
        if spec.alt_start.is_none() && (spec.from_start || spec.alt_end.is_some()) {
            let legs = vec![leg(false, n - 1, pl, None), leg(false, 1, e, spec.alt_end)];
            (s, legs, false)
        } else if spec.alt_end.is_none() {
            let legs = vec![leg(true, n - 1, p1, None), leg(true, 1, s, spec.alt_start)];
            (e, legs, true)
        } else {
            let legs = vec![
                leg(true, n.saturating_sub(2), p1, None),
                leg(true, 1, s, spec.alt_start),
            ];
            (pl, legs, true)
        };
    (
        anchor,
        legs.into_iter().filter(|l| l.n > 0).collect(),
        forward,
    )
}

/// 何もせずにやめた理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// 時間内にカーソルが来なかった。
    Timeout,
    /// N 回動かしたあと、反対の端に来なかった (字の数え方が合わない)。
    Mismatch,
    /// 途中で反転した所の文字が変わった。
    TextChanged,
    /// カーソルが入力欄の外にある。
    CaretOutside,
    /// 途中でペインが無くなった・Claude が終わった・画面が入れ替わった・大きさが変わった。
    PaneChanged,
    /// 途中でほかの入力 (マウスのボタンなど) がペインへ届いた。
    Interrupted,
}

impl Failure {
    pub fn reason(self) -> &'static str {
        match self {
            Failure::Timeout | Failure::CaretOutside => {
                "入力欄のカーソルが選んだ所へ来ませんでした"
            }
            Failure::Mismatch => "字の数え方が Claude と合いませんでした",
            Failure::TextChanged => "途中で入力欄が変わりました",
            Failure::PaneChanged => "途中で画面が変わりました",
            Failure::Interrupted => "途中でほかの入力がありました",
        }
    }
}

/// [`CutJob::step`] の答え。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// まだ待つ。
    Wait,
    /// これを書いて続ける。
    Send(Vec<u8>),
    /// これ (消すキー) を書いて終わり。
    Finish(Vec<u8>),
    /// 何も消さずにやめる。
    Fail(Failure),
}

/// 進行中の切り取り。イベントループが毎周 [`CutJob::step`] を呼ぶ。
#[derive(Debug, Clone)]
pub struct CutJob {
    pub pane_id: PaneId,
    pub key: CutKey,
    pub spec: CutSpec,
    phase: Phase,
    anchor: (u16, u16),
    legs: Vec<Leg>,
    /// 最後に Delete (前の端から前へ) か、Backspace (後ろの端から後ろへ) か。
    forward: bool,
    deadline: Instant,
    /// 最後に送った時刻と、そのときのカーソル (送ったキーが読まれるまで、
    /// カーソルはここから動かない)。まだ送っていなければ None。
    sent: Option<(Instant, (u16, u16))>,
    /// 最後に見たカーソルの位置と、そこに来た (見え始めた) 時刻。
    seen: Option<((u16, u16), Instant)>,
    rounds: u8,
    /// 始めたときの画面 (alt 画面か・reset 世代・大きさ)。食い違ったらやめる。
    pub alt: bool,
    pub grid_gen: u64,
    pub size: (u16, u16),
    /// こちらが最後に書いたあとのペインの書き込み回数 (ほかの書き込みを見分ける)。
    pub writes: u64,
}

impl CutJob {
    pub fn new(
        pane_id: PaneId,
        key: CutKey,
        spec: CutSpec,
        screen: &vt100::Screen,
        writes: u64,
        now: Instant,
    ) -> Self {
        let (anchor, legs, forward) = route(&spec);
        Self {
            pane_id,
            key,
            spec,
            phase: Phase::Move,
            anchor,
            legs,
            forward,
            deadline: now + DEADLINE,
            sent: None,
            seen: None,
            rounds: 0,
            alt: screen.alternate_screen(),
            grid_gen: screen.reset_generation(),
            size: screen.size(),
            writes,
        }
    }

    /// i 番目の区間を送る。
    fn send_leg(&mut self, i: usize, now: Instant, caret: (u16, u16), app_cursor: bool) -> Step {
        let leg = self.legs[i];
        self.phase = Phase::Leg(i);
        self.sent = Some((now, caret));
        Step::Send(arrows(leg.left, leg.n, app_cursor))
    }

    /// 画面を見て次の手を決める。`Send` / `Finish` を返したら呼び出し側が書く。
    pub fn step(&mut self, screen: &vt100::Screen, now: Instant) -> Step {
        if screen.alternate_screen() != self.alt
            || screen.reset_generation() != self.grid_gen
            || screen.size() != self.size
        {
            return Step::Fail(Failure::PaneChanged);
        }
        if now >= self.deadline {
            return Step::Fail(Failure::Timeout);
        }
        // 描画の途中 (カーソルが隠れている) は見ない。
        if screen.hide_cursor() {
            self.seen = None;
            return Step::Wait;
        }
        if snapshot(screen, self.spec.row, self.spec.start, self.spec.end) != self.spec.snapshot {
            return Step::Fail(Failure::TextChanged);
        }
        let caret = screen.cursor_position();
        match self.seen {
            Some((pos, _)) if pos == caret => {}
            _ => self.seen = Some((caret, now)),
        }
        if let Some((at, from)) = self.sent {
            // 送ったキーがまだ読まれていない (カーソルが送ったときの所のまま)。
            if caret == from {
                return Step::Wait;
            }
            let since = self.seen.map_or(now, |(_, t)| t);
            if now.duration_since(since) < SETTLE || now.duration_since(at) < SETTLE {
                return Step::Wait;
            }
        }
        let Some(ib) = find_input_box(screen) else {
            return Step::Wait;
        };
        if caret.0 < ib.first || caret.0 > ib.last || !(ib.first..=ib.last).contains(&self.spec.row)
        {
            return Step::Fail(Failure::CaretOutside);
        }
        let app_cursor = screen.application_cursor();
        match self.phase {
            Phase::Move => {
                if caret == self.anchor {
                    return self.send_leg(0, now, caret, app_cursor);
                }
                self.rounds += 1;
                if self.rounds > MAX_ROUNDS {
                    return Step::Fail(Failure::Timeout);
                }
                let Some((left, n)) = arrows_toward(screen, caret, self.anchor) else {
                    return Step::Wait;
                };
                self.sent = Some((now, caret));
                Step::Send(arrows(left, n, app_cursor))
            }
            Phase::Leg(i) => {
                let leg = self.legs[i];
                if caret != leg.expect && Some(caret) != leg.alt {
                    return Step::Fail(Failure::Mismatch);
                }
                if i + 1 < self.legs.len() {
                    return self.send_leg(i + 1, now, caret, app_cursor);
                }
                Step::Finish(if self.forward {
                    b"\x1b[3~".repeat(self.spec.units)
                } else {
                    vec![0x7f; self.spec.units]
                })
            }
        }
    }
}

/// 切り取りのあいだに届いた入力 (終わってから順に流す)。
#[derive(Debug, Clone)]
pub enum Held {
    Key(KeyEvent),
    Paste(String),
}

/// お知らせの文面: 消さなかった (Ctrl+X ならコピーだけした)。
pub fn notice_not_cut(key: CutKey, reason: &str) -> String {
    match key {
        CutKey::Cut => format!("コピーだけしました。入力欄からは消していません: {reason}"),
        _ => format!("反転した所を消していません: {reason}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u16 = 40;
    const H: u16 = 8;

    /// Claude Code の fullscreen の入力欄を真似た画面。`lines` は入力欄の行
    /// (1 行目は `❯\u{a0}` の後ろ、続きは 2 桁下げ)。カーソルは `cur` (行, 桁)。
    fn screen_with(lines: &[&str], cur: (u16, u16)) -> vt100::Parser {
        let mut p = vt100::Parser::new(H, W, 0);
        p.process(b"\x1b[?1049h\x1b[H\x1b[2J");
        p.process("会話の行 ❯ conversation".as_bytes());
        let top = 2u16;
        let rule = "─".repeat(W as usize);
        p.process(format!("\x1b[{};1H{rule}", top + 1).as_bytes());
        for (i, l) in lines.iter().enumerate() {
            let prefix = if i == 0 { "❯\u{a0}" } else { "  " };
            p.process(format!("\x1b[{};1H{prefix}{l}", top + 2 + i as u16).as_bytes());
        }
        let bottom = top + 1 + lines.len() as u16;
        p.process(format!("\x1b[{};1H{rule}\x1b[{};1H  footer", bottom + 1, bottom + 2).as_bytes());
        move_cursor(&mut p, cur);
        p
    }

    fn move_cursor(p: &mut vt100::Parser, cur: (u16, u16)) {
        p.process(format!("\x1b[?25l\x1b[{};{}H\x1b[?25h", cur.0 + 1, cur.1 + 1).as_bytes());
    }

    fn kinds(units: &[Unit]) -> String {
        units
            .iter()
            .map(|u| match u.kind {
                UnitKind::Text => 't',
                UnitKind::Space => '_',
                UnitKind::Chip => 'C',
                UnitKind::Colored => 'c',
                UnitKind::Unknown => '?',
            })
            .collect()
    }

    #[test]
    fn cut_key_takes_plain_backspace_delete_and_ctrl_x_only() {
        let k = |code, m| KeyEvent::new(code, m);
        assert_eq!(
            cut_key(&k(KeyCode::Backspace, KeyModifiers::NONE)),
            Some(CutKey::Backspace)
        );
        assert_eq!(
            cut_key(&k(KeyCode::Delete, KeyModifiers::NONE)),
            Some(CutKey::Delete)
        );
        assert_eq!(
            cut_key(&k(KeyCode::Char('x'), KeyModifiers::CONTROL)),
            Some(CutKey::Cut)
        );
        assert_eq!(
            cut_key(&k(KeyCode::Char('X'), KeyModifiers::CONTROL)),
            Some(CutKey::Cut)
        );
        assert_eq!(cut_key(&k(KeyCode::Backspace, KeyModifiers::CONTROL)), None);
        assert_eq!(
            cut_key(&k(
                KeyCode::Char('x'),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT
            )),
            None
        );
        assert_eq!(cut_key(&k(KeyCode::Char('x'), KeyModifiers::NONE)), None);
        assert_eq!(cut_key(&k(KeyCode::Char('c'), KeyModifiers::CONTROL)), None);
    }

    #[test]
    fn finds_the_input_box_between_the_last_two_rules() {
        let p = screen_with(&["alpha", "bravo"], (3, 7));
        assert_eq!(
            find_input_box(p.screen()),
            Some(InputBox { first: 3, last: 4 })
        );
    }

    #[test]
    fn no_input_box_for_a_dialog_or_shell_mode() {
        // 罫線のあいだが `❯` で始まらない (許可のダイアログ・`!` のシェルモード)。
        let mut p = vt100::Parser::new(H, W, 0);
        let rule = "─".repeat(W as usize);
        p.process(format!("{rule}\x1b[2;1H! ls\x1b[3;1H{rule}").as_bytes());
        assert_eq!(find_input_box(p.screen()), None);
        let mut p = vt100::Parser::new(H, W, 0);
        p.process(b"no rules here");
        assert_eq!(find_input_box(p.screen()), None);
    }

    #[test]
    fn units_count_spaces_wide_chars_and_stop_at_the_last_char() {
        let p = screen_with(&["ab あい c   "], (3, 2));
        let u = row_units(p.screen(), 3);
        assert_eq!(kinds(&u), "tt_tt_t");
        assert_eq!((u[3].start, u[3].end, u[3].text.as_str()), (5, 7, "あ"));
        assert_eq!(u.last().unwrap().end, 11);
    }

    #[test]
    fn units_merge_chips_and_mark_emoji_and_colored_text() {
        let p = screen_with(&["ab [Pasted text #1 +11 lines] cd"], (3, 2));
        let u = row_units(p.screen(), 3);
        assert_eq!(kinds(&u), "tt_C_tt");
        assert_eq!(u[3].text, "[Pasted text #1 +11 lines]");
        assert_eq!((u[3].start, u[3].end), (5, 31));

        let p = screen_with(&["a[Image #2]b"], (3, 2));
        assert_eq!(kinds(&row_units(p.screen(), 3)), "tCt");

        let p = screen_with(&["a\u{2764}\u{fe0f}b\u{1F600}e\u{301}"], (3, 2));
        let k = kinds(&row_units(p.screen(), 3));
        assert!(k.starts_with("t?"), "{k}");
        assert!(!k.contains('C'));
        assert!(k.matches('?').count() >= 3, "{k}");

        let mut p = screen_with(&[""], (3, 2));
        p.process("\x1b[4;3H\x1b[38;2;168;168;168mTry this\x1b[39m".as_bytes());
        assert_eq!(kinds(&row_units(p.screen(), 3)), "ccc_cccc");
        // 色付きの字しか無い行 (見本の文) には入力が無い。
        assert!(input_units(p.screen(), 3).is_empty());
        // 打った字の後ろの色付きの見本は入力に入れない。
        let mut p = screen_with(&["/model "], (3, 9));
        p.process("\x1b[4;10H\x1b[38;2;168;168;168m[model]\x1b[39m".as_bytes());
        assert_eq!(kinds(&input_units(p.screen(), 3)), "tttttt");
    }

    #[test]
    fn char_ok_accepts_ascii_kana_kanji_and_rejects_emoji() {
        assert!(char_ok("a", false));
        assert!(char_ok("あ", true));
        assert!(char_ok("漢", true));
        assert!(char_ok("、", true));
        assert!(char_ok("Ａ", true));
        assert!(char_ok("→", false));
        assert!(
            !char_ok("あ", false),
            "全角の字が半角で置かれていたら数え方が合わない"
        );
        assert!(!char_ok("a", true));
        assert!(!char_ok("\u{1F600}", true));
        assert!(!char_ok("\u{2764}\u{fe0f}", true));
        assert!(!char_ok("e\u{301}", false));
        assert!(!char_ok("★", false), "絵文字になりうる記号の区画は数えない");
        assert!(
            !char_ok("\u{FF9E}", false),
            "半角の濁点は前の字と 1 つの書記素になる (セルは 2 つ)"
        );
        assert!(char_ok("\u{FF76}", false), "半角カナ (ｶ) は 1 字");
        assert!(!char_ok("", false));
    }

    #[test]
    fn plan_trims_prompt_and_padding_and_counts_units() {
        let p = screen_with(&["alpha bravo"], (3, 13));
        // 行ごと (ダブルクリック): ❯ から右端まで。
        let Plan::Cut(spec) = plan(p.screen(), (0, 3), (W - 1, 3)) else {
            panic!("cut")
        };
        assert_eq!((spec.start, spec.end, spec.units), (2, 13, 11));
        assert_eq!(spec.text, "alpha bravo");
        assert!(spec.from_start);
        // 「bravo」だけ。
        let Plan::Cut(spec) = plan(p.screen(), (8, 3), (12, 3)) else {
            panic!("cut")
        };
        assert_eq!(
            (spec.start, spec.end, spec.units, spec.text.as_str()),
            (8, 13, 5, "bravo")
        );
        assert!(!spec.from_start);
    }

    #[test]
    fn plan_counts_a_wide_char_by_its_left_half_like_copy_and_highlight() {
        let p = screen_with(&["あいうえお"], (3, 12));
        // 「い」の右半分 (5) から「う」の左半分 (6) まで。全角の字の反転と
        // Ctrl+C のコピーは左半分のセルで決まる → 「う」だけ (実機 2026-12-16:
        // 字の数で数えると「い」まで消えて、反転より 1 字多く消えた)。
        let Plan::Cut(spec) = plan(p.screen(), (5, 3), (6, 3)) else {
            panic!("cut")
        };
        assert_eq!(
            (spec.start, spec.end, spec.units, spec.text.as_str()),
            (6, 8, 1, "う")
        );
        // 左半分から右半分まで = 「い」「う」の 2 字。
        let Plan::Cut(spec) = plan(p.screen(), (4, 3), (7, 3)) else {
            panic!("cut")
        };
        assert_eq!((spec.start, spec.end, spec.text.as_str()), (4, 8, "いう"));
        // 「い」の右半分だけ: 反転して見える字が無い → 消さずにお知らせ。
        assert_eq!(
            plan(p.screen(), (5, 3), (5, 3)),
            Plan::Refuse(Refusal::HalfChar)
        );
    }

    #[test]
    fn plan_is_outside_for_conversation_prompt_mark_padding_and_placeholder() {
        let p = screen_with(&["alpha"], (3, 7));
        assert_eq!(
            plan(p.screen(), (0, 0), (10, 0)),
            Plan::Outside,
            "会話の部分"
        );
        assert_eq!(
            plan(p.screen(), (0, 3), (1, 3)),
            Plan::Outside,
            "❯ と NBSP だけ"
        );
        assert_eq!(
            plan(p.screen(), (10, 3), (W - 1, 3)),
            Plan::Outside,
            "行末の埋めだけ"
        );
        assert_eq!(
            plan(p.screen(), (0, -5), (5, -3)),
            Plan::Outside,
            "画面の外"
        );
        let mut p = screen_with(&[""], (3, 2));
        p.process("\x1b[4;3H\x1b[38;2;168;168;168mTry \"fix lint\"\x1b[39m".as_bytes());
        assert_eq!(plan(p.screen(), (2, 3), (10, 3)), Plan::Outside, "見本の文");
    }

    #[test]
    fn plan_refuses_multi_row_unknown_colored_and_partial_chip() {
        let p = screen_with(&["first line", "second line"], (4, 13));
        assert_eq!(
            plan(p.screen(), (4, 3), (5, 4)),
            Plan::Refuse(Refusal::MultiRow)
        );
        // 会話から入力欄へまたがる。
        assert_eq!(
            plan(p.screen(), (0, 0), (5, 3)),
            Plan::Refuse(Refusal::MultiRow)
        );
        // 2 行目の中だけなら消せる。
        let Plan::Cut(spec) = plan(p.screen(), (2, 4), (7, 4)) else {
            panic!("cut")
        };
        assert_eq!(
            (spec.row, spec.text.as_str(), spec.from_start),
            (4, "second", false)
        );

        let p = screen_with(&["a\u{1F600}b"], (3, 6));
        assert_eq!(
            plan(p.screen(), (2, 3), (6, 3)),
            Plan::Refuse(Refusal::Unknown)
        );
        // 絵文字の手前だけなら消せる。
        assert!(matches!(plan(p.screen(), (2, 3), (2, 3)), Plan::Cut(_)));

        // 打った字のあいだの色付きの字 (ultrathink の強調など)。
        let mut p = screen_with(&["ab   cd"], (3, 9));
        p.process("\x1b[4;5H\x1b[38;5;199mult\x1b[39m".as_bytes());
        assert_eq!(
            plan(p.screen(), (2, 3), (6, 3)),
            Plan::Refuse(Refusal::Colored)
        );

        let p = screen_with(&["ab [Image #1] cd"], (3, 18));
        assert_eq!(
            plan(p.screen(), (2, 3), (8, 3)),
            Plan::Refuse(Refusal::PartialChip)
        );
        let Plan::Cut(spec) = plan(p.screen(), (5, 3), (15, 3)) else {
            panic!("cut")
        };
        assert_eq!(
            (spec.units, spec.has_chip, spec.text.as_str()),
            (2, true, "[Image #1] ")
        );
    }

    #[test]
    fn plan_refuses_a_cut_that_reaches_the_right_edge() {
        let line = "x".repeat((W - 2) as usize);
        let p = screen_with(&[&line], (3, 2));
        assert_eq!(
            plan(p.screen(), (30, 3), (W - 1, 3)),
            Plan::Refuse(Refusal::Edge)
        );
    }

    #[test]
    fn arrows_toward_counts_units_on_one_row_and_a_lower_bound_across_rows() {
        let p = screen_with(&["ab あい cd", "efg"], (4, 5));
        let s = p.screen();
        // 同じ行: 「cd」の後ろ (12) から「あ」の前 (5) へ = あ い _ c d の 5 つ。
        assert_eq!(arrows_toward(s, (3, 12), (3, 5)), Some((true, 5)));
        assert_eq!(arrows_toward(s, (3, 5), (3, 12)), Some((false, 5)));
        assert_eq!(arrows_toward(s, (3, 5), (3, 5)), None);
        // 2 行目の末尾 (5) から 1 行目の「a」の後ろ (3) へ: efg 3 + 1 行目の 3 から後ろ 7。
        // 改行の 1 字は数えない (足りなければ数え直す)。
        assert_eq!(arrows_toward(s, (4, 5), (3, 3)), Some((true, 10)));
        assert_eq!(arrows_toward(s, (3, 3), (4, 5)), Some((false, 10)));
        // 行の境目だけ: 最低 1 回。
        assert_eq!(arrows_toward(s, (4, 2), (3, 12)), Some((true, 1)));
    }

    /// 偽の Claude: 送られた ←→ を 1 行の入力の中で動かして、カーソルを置き直す。
    fn apply_arrows(p: &mut vt100::Parser, bytes: &[u8], lo: u16, hi: u16) {
        let s = String::from_utf8_lossy(bytes);
        let (r, c) = p.screen().cursor_position();
        let lefts = s.matches("\x1b[D").count();
        let rights = s.matches("\x1b[C").count();
        let units: Vec<Unit> = row_units(p.screen(), r);
        // 1 行の中だけ: 字の境目を 1 つずつ動く。
        let mut stops: Vec<u16> = units.iter().map(|u| u.start).collect();
        stops.push(units.last().map_or(TEXT_COL, |u| u.end));
        let mut i = stops
            .iter()
            .position(|&x| x == c)
            .unwrap_or(stops.len() - 1);
        i = i.saturating_sub(lefts);
        i = (i + rights).min(stops.len() - 1);
        move_cursor(p, (r, stops[i].clamp(lo, hi)));
    }

    fn run_job(
        p: &mut vt100::Parser,
        spec: CutSpec,
        mut claude: impl FnMut(&mut vt100::Parser, &[u8]),
    ) -> (Step, Vec<Vec<u8>>) {
        let t0 = Instant::now();
        let mut job = CutJob::new(1, CutKey::Backspace, spec, p.screen(), 0, t0);
        let mut sent = Vec::new();
        let mut t = t0;
        for _ in 0..200 {
            match job.step(p.screen(), t) {
                Step::Wait => {}
                Step::Send(b) => {
                    claude(p, &b);
                    sent.push(b);
                }
                other => return (other, sent),
            }
            t += Duration::from_millis(20);
        }
        (Step::Wait, sent)
    }

    #[test]
    fn job_moves_to_the_end_verifies_the_start_then_deletes_forward() {
        let mut p = screen_with(&["alpha bravo charlie"], (3, 21));
        let Plan::Cut(spec) = plan(p.screen(), (8, 3), (12, 3)) else {
            panic!("cut")
        };
        let (end, sent) = run_job(&mut p, spec, |p, b| apply_arrows(p, b, 2, 21));
        // 後ろの端 (13) へ ← 8、← 4 で 1 字目の後ろ (9) を確かめ、← 1、Delete 5。
        assert_eq!(
            sent,
            vec![b"\x1b[D".repeat(8), b"\x1b[D".repeat(4), b"\x1b[D".to_vec()]
        );
        assert_eq!(end, Step::Finish(b"\x1b[3~".repeat(5)));
    }

    #[test]
    fn job_from_the_input_start_moves_there_and_backspaces() {
        let mut p = screen_with(&["alpha bravo"], (3, 13));
        let Plan::Cut(spec) = plan(p.screen(), (2, 3), (6, 3)) else {
            panic!("cut")
        };
        assert!(spec.from_start);
        let (end, sent) = run_job(&mut p, spec, |p, b| apply_arrows(p, b, 2, 13));
        assert_eq!(
            sent,
            vec![
                b"\x1b[D".repeat(11),
                b"\x1b[C".repeat(4),
                b"\x1b[C".to_vec()
            ]
        );
        assert_eq!(end, Step::Finish(vec![0x7f; 5]));
    }

    #[test]
    fn job_skips_the_move_when_the_caret_is_already_there() {
        let mut p = screen_with(&["alpha bravo"], (3, 13));
        let Plan::Cut(spec) = plan(p.screen(), (8, 3), (12, 3)) else {
            panic!("cut")
        };
        let (end, sent) = run_job(&mut p, spec, |p, b| apply_arrows(p, b, 2, 13));
        assert_eq!(sent, vec![b"\x1b[D".repeat(4), b"\x1b[D".to_vec()]);
        assert_eq!(end, Step::Finish(b"\x1b[3~".repeat(5)));
    }

    #[test]
    fn job_never_deletes_when_the_caret_does_not_move() {
        // カーソルが動かない Claude (クリックも矢印も効かない版など)。
        let mut p = screen_with(&["alpha bravo charlie"], (3, 21));
        let Plan::Cut(spec) = plan(p.screen(), (8, 3), (12, 3)) else {
            panic!("cut")
        };
        let (end, sent) = run_job(&mut p, spec, |_, _| {});
        assert_eq!(end, Step::Fail(Failure::Timeout));
        assert_eq!(sent.len(), 1, "最初の ← だけ送って待ち、消すキーは送らない");
    }

    #[test]
    fn job_fails_when_the_count_does_not_match() {
        // ← が 2 字ずつ動く (数え方が合わない) Claude。
        let mut p = screen_with(&["alpha bravo charlie"], (3, 13));
        let Plan::Cut(spec) = plan(p.screen(), (8, 3), (12, 3)) else {
            panic!("cut")
        };
        let (end, _) = run_job(&mut p, spec, |p, b| {
            let doubled: Vec<u8> = b.repeat(2);
            apply_arrows(p, &doubled, 2, 21)
        });
        assert_eq!(end, Step::Fail(Failure::Mismatch));
    }

    #[test]
    fn job_fails_when_the_text_changes_midway() {
        let mut p = screen_with(&["alpha bravo charlie"], (3, 21));
        let Plan::Cut(spec) = plan(p.screen(), (8, 3), (12, 3)) else {
            panic!("cut")
        };
        let (end, _) = run_job(&mut p, spec, |p, b| {
            p.process(b"\x1b[4;9HBRAVO");
            apply_arrows(p, b, 2, 21)
        });
        assert_eq!(end, Step::Fail(Failure::TextChanged));
    }

    #[test]
    fn job_waits_while_the_cursor_is_hidden_and_until_it_settles() {
        let mut p = screen_with(&["alpha bravo"], (3, 13));
        let Plan::Cut(spec) = plan(p.screen(), (2, 3), (6, 3)) else {
            panic!("cut")
        };
        let t0 = Instant::now();
        let mut job = CutJob::new(1, CutKey::Delete, spec, p.screen(), 0, t0);
        // 1 回目: すぐ動かし始める。
        assert_eq!(job.step(p.screen(), t0), Step::Send(b"\x1b[D".repeat(11)));
        // 描画の途中 (隠れている) は待つ。
        p.process(b"\x1b[?25l\x1b[4;3H");
        assert_eq!(
            job.step(p.screen(), t0 + Duration::from_millis(40)),
            Step::Wait
        );
        p.process(b"\x1b[?25h");
        // 着いても SETTLE のあいだは待つ。
        assert_eq!(
            job.step(p.screen(), t0 + Duration::from_millis(60)),
            Step::Wait
        );
        assert_eq!(
            job.step(p.screen(), t0 + Duration::from_millis(140)),
            Step::Wait
        );
        assert_eq!(
            job.step(p.screen(), t0 + Duration::from_millis(170)),
            Step::Send(b"\x1b[C".repeat(4))
        );
    }

    /// 偽の Claude (折り返しあり): 入力を字の位置 (offset) で持ち、←→ で 1 字ずつ
    /// 動かして、`disp[offset]` の所にカーソルを描く。
    fn offset_claude(off: &mut usize, disp: &[(u16, u16)], p: &mut vt100::Parser, b: &[u8]) {
        let s = String::from_utf8_lossy(b);
        let lefts = s.matches("\x1b[D").count();
        let rights = s.matches("\x1b[C").count();
        *off = off.saturating_sub(lefts);
        *off = (*off + rights).min(disp.len() - 1);
        move_cursor(p, disp[*off]);
    }

    /// 消すキーで消える字の位置 [lo, hi)。
    fn deleted(off: usize, end: &Step) -> (usize, usize) {
        match end {
            Step::Finish(b) if b.starts_with(b"\x1b[3~") => (off, off + b.len() / 4),
            Step::Finish(b) => (off - b.len(), off),
            other => panic!("finish: {other:?}"),
        }
    }

    /// 1 行目 "abcdefgh" (桁 2..10) が折り返して 2 行目 "ijk" (桁 2..5) へ続く入力の、
    /// 字の位置ごとのカーソル。`gap`: 折り返しで消えた空白が 1 つある (位置 8 が空白)。
    /// `end_at_row_end`: 行末の位置を、次の行頭ではなく行末 (3, 10) に描く。
    fn wrap_disp(gap: bool, end_at_row_end: bool) -> Vec<(u16, u16)> {
        let mut d: Vec<(u16, u16)> = (0..8).map(|o| (3, 2 + o)).collect();
        if gap {
            d.push((3, 10)); // "h" の後ろ (空白の前)
            d.extend((0..4).map(|o| (4, 2 + o))); // 空白の後ろ = 2 行目の頭 .. "k" の後ろ
        } else {
            d.push(if end_at_row_end { (3, 10) } else { (4, 2) });
            d.extend((1..4).map(|o| (4, 2 + o)));
        }
        d
    }

    #[test]
    fn plan_marks_ends_that_can_be_drawn_in_two_places() {
        let p = screen_with(&["abcdefgh", "ijk"], (4, 5));
        // 1 行目の終わりまで: 後ろの端は 2 行目の頭とも描かれうる。
        let Plan::Cut(spec) = plan(p.screen(), (7, 3), (W - 1, 3)) else {
            panic!("cut")
        };
        assert_eq!((spec.start, spec.end, spec.units), (7, 10, 3));
        assert_eq!((spec.first_end, spec.last_start), (8, 9));
        assert_eq!((spec.alt_start, spec.alt_end), (None, Some((4, 2))));
        // 2 行目の頭から: 前の端は 1 行目の終わりとも描かれうる。
        let Plan::Cut(spec) = plan(p.screen(), (2, 4), (3, 4)) else {
            panic!("cut")
        };
        assert_eq!((spec.alt_start, spec.alt_end), (Some((3, 10)), None));
        // 1 行目の途中だけ: どちらの端も 1 か所。
        let Plan::Cut(spec) = plan(p.screen(), (4, 3), (6, 3)) else {
            panic!("cut")
        };
        assert_eq!((spec.alt_start, spec.alt_end), (None, None));
    }

    #[test]
    fn plan_refuses_one_char_whose_both_ends_can_be_drawn_in_two_places() {
        let p = screen_with(&["abcdefgh", "i", "jk"], (5, 4));
        assert_eq!(
            plan(p.screen(), (2, 4), (2, 4)),
            Plan::Refuse(Refusal::Edge)
        );
    }

    #[test]
    fn job_cuts_up_to_a_wrapped_row_end_from_the_start_side() {
        // 実機 (2026-12-16・幅 108): 折り返した行の終わりは次の行の頭に描かれ、
        // 行末へカーソルを置こうとすると行末と次の行頭を行ったり来たりした。
        for (gap, at_end) in [(false, false), (false, true), (true, false)] {
            let disp = wrap_disp(gap, at_end);
            let mut p = screen_with(&["abcdefgh", "ijk"], *disp.last().unwrap());
            let Plan::Cut(spec) = plan(p.screen(), (7, 3), (W - 1, 3)) else {
                panic!("cut")
            };
            let mut off = disp.len() - 1;
            let (end, sent) = run_job(&mut p, spec, |p, b| offset_claude(&mut off, &disp, p, b));
            assert_eq!(
                sent[sent.len() - 2..],
                [b"\x1b[C".repeat(2), b"\x1b[C".to_vec()],
                "前の端 → 2 で最後の字の前を確かめ、→ 1 (gap={gap} at_end={at_end})"
            );
            assert_eq!(
                deleted(off, &end),
                (5, 8),
                "fgh だけ (gap={gap} at_end={at_end})"
            );
        }
    }

    #[test]
    fn job_cuts_from_a_continuation_row_start_from_the_end_side() {
        for (gap, at_end) in [(false, false), (false, true), (true, false)] {
            let disp = wrap_disp(gap, at_end);
            let mut p = screen_with(&["abcdefgh", "ijk"], *disp.last().unwrap());
            let Plan::Cut(spec) = plan(p.screen(), (2, 4), (4, 4)) else {
                panic!("cut")
            };
            let mut off = disp.len() - 1;
            let (end, sent) = run_job(&mut p, spec, |p, b| offset_claude(&mut off, &disp, p, b));
            assert_eq!(sent, [b"\x1b[D".repeat(2), b"\x1b[D".to_vec()]);
            let k = disp.len() - 1;
            assert_eq!(
                deleted(off, &end),
                (k - 3, k),
                "ijk だけ (gap={gap} at_end={at_end})"
            );
        }
    }

    #[test]
    fn job_starts_inside_when_both_ends_can_be_drawn_in_two_places() {
        // "abcdefgh" / "ijklmnop" / "qr" の 2 行目をまるごと (ダブルクリック)。
        let mut disp: Vec<(u16, u16)> = (0..8).map(|o| (3, 2 + o)).collect();
        disp.extend((0..8).map(|o| (4, 2 + o)));
        disp.extend((0..3).map(|o| (5, 2 + o)));
        let mut p = screen_with(&["abcdefgh", "ijklmnop", "qr"], (5, 4));
        let Plan::Cut(spec) = plan(p.screen(), (0, 4), (W - 1, 4)) else {
            panic!("cut")
        };
        assert_eq!(
            (spec.units, spec.alt_start.is_some(), spec.alt_end.is_some()),
            (8, true, true)
        );
        let mut off = disp.len() - 1;
        let (end, sent) = run_job(&mut p, spec, |p, b| offset_claude(&mut off, &disp, p, b));
        // 最後の字の前 (4, 9) へ動かし、← 6 で 1 字目の後ろ (4, 3) を確かめ、← 1。
        assert_eq!(
            sent[sent.len() - 2..],
            [b"\x1b[D".repeat(6), b"\x1b[D".to_vec()]
        );
        assert_eq!(deleted(off, &end), (8, 16), "ijklmnop だけ");
    }

    #[test]
    fn job_gives_up_when_the_screen_is_swapped() {
        let mut p = screen_with(&["alpha"], (3, 7));
        let Plan::Cut(spec) = plan(p.screen(), (2, 3), (6, 3)) else {
            panic!("cut")
        };
        let t0 = Instant::now();
        let mut job = CutJob::new(1, CutKey::Cut, spec, p.screen(), 0, t0);
        p.process(b"\x1b[?1049l");
        assert_eq!(job.step(p.screen(), t0), Step::Fail(Failure::PaneChanged));
    }
}

// Version History
// ver0.1 - 2026-12-16 - 新規 (v0.1.76): 入力欄で反転させた所を Backspace / Delete /
//                       Ctrl+X で消す。←→ でカーソルを 1 か所にしか描かれない端 (行の
//                       境目は避ける・両端とも境目なら最後の字の前) へ動かし、N-1 回で
//                       反対の端の 1 字手前に来たのを画面で確かめ、もう 1 回送ってから
//                       Delete / Backspace を N 個送る。全角の字は左半分のセルが反転の
//                       中にあるときだけ数える (反転の見た目・Ctrl+C と同じ)。
