//! vendored vt100 の「幅が変わったら折り返し直す」(`Grid::set_size`) のテスト。
//!
//! 折り返しの印は 2 つある。`wrapped` は「最終列まで埋まって次の行へ続く」、
//! `wrap_pad` は「全角が最終列に入らず、1 桁空けて次の行へ送られた」。
//! 本物の ConPTY は、空けた 1 桁に空白を 1 つ書いてくる
//! (`.docs/resize-capture-2027-01.md`)。

/// `tests/fixtures/resize/` を取ったときの、最初の画面の大きさ (行, 桁)。
const INITIAL: (u16, u16) = (40, 140);

/// 画面 y 行の文字。全角の 2 桁目は飛ばし、行末の空白は落とす。
fn row_text(screen: &vt100::Screen, y: u16) -> String {
    let (_, cols) = screen.size();
    let mut s = String::new();
    for x in 0..cols {
        let cell = screen.cell(y, x).expect("行の長さは画面の幅と同じ");
        if cell.is_wide_continuation() {
            continue;
        }
        if cell.has_contents() {
            s.push_str(&cell.contents());
        } else {
            s.push(' ');
        }
    }
    s.trim_end().to_string()
}

/// 履歴の一番古い行から画面の一番下まで、(文字, 折り返しの印) を並べる。
/// 見ている位置は元に戻す。
fn all_rows(p: &mut vt100::Parser) -> Vec<(String, bool)> {
    let saved = p.screen().scrollback();
    let mut out = Vec::new();
    for offset in (1..=p.screen().scrollback_rows()).rev() {
        p.set_scrollback(offset);
        out.push((row_text(p.screen(), 0), p.screen().row_wrapped(0)));
    }
    p.set_scrollback(0);
    for y in 0..p.screen().size().0 {
        out.push((row_text(p.screen(), y), p.screen().row_wrapped(y)));
    }
    p.set_scrollback(saved);
    out
}

/// [`all_rows`] の文字だけ。下の空の行は落とす。
fn texts(p: &mut vt100::Parser) -> Vec<String> {
    let mut rows: Vec<String> = all_rows(p).into_iter().map(|(t, _)| t).collect();
    while rows.last().is_some_and(String::is_empty) {
        rows.pop();
    }
    rows
}

/// 全部の行を空白なしでつないだ文字。抜けと重なりを見る。
fn squeezed(p: &mut vt100::Parser) -> String {
    texts(p).concat().replace(' ', "")
}

/// どの行にも、最終列に全角の 1 桁目が無い。
fn assert_no_wide_in_last_column(p: &mut vt100::Parser) {
    let saved = p.screen().scrollback();
    let (rows, cols) = p.screen().size();
    for offset in (0..=p.screen().scrollback_rows()).rev() {
        p.set_scrollback(offset);
        let last = if offset == 0 { rows } else { 1 };
        for y in 0..last {
            let cell = p.screen().cell(y, cols - 1).unwrap();
            assert!(!cell.is_wide(), "offset {offset} y {y}");
        }
    }
    p.set_scrollback(saved);
}

/// 種を固定した乱数 (xorshift)。
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    /// 半角と全角の混ざった 1 行。空白の次は必ず半角、行末は空白にしない
    /// (最終列の本物の空白のあとに全角が来ると、詰め物と見分けられないため)。
    fn line(&mut self, max_chars: u64) -> String {
        let mut s = String::new();
        for _ in 0..self.below(max_chars) {
            match self.below(8) {
                0 => s.push_str(" x"),
                1..=3 => s.push(['日', '本', '語'][self.below(3) as usize]),
                _ => s.push(char::from(b'a' + self.below(26) as u8)),
            }
        }
        s
    }
}

// -- 縮める・広げる --

#[test]
fn shrink_moves_the_rest_of_a_long_row_to_the_next_row() {
    let mut p = vt100::Parser::new(5, 20, 100);
    p.process(b"abcdefghijklmnopqr\r\nnext");
    p.set_size(5, 10);
    assert_eq!(texts(&mut p), ["abcdefghij", "klmnopqr", "next"]);
    assert!(p.screen().row_wrapped(0));
    assert!(!p.screen().row_wrapped(1));
    // 下の空の行から使うので、履歴へは流れない。
    assert_eq!(p.screen().scrollback_rows(), 0);
}

#[test]
fn shrink_folds_rows_already_in_the_scrollback() {
    let mut p = vt100::Parser::new(3, 20, 100);
    p.process(b"1bcdefghijklmnopqr\r\n2bcdefghijklmnopqr\r\nx\r\ny\r\nz");
    assert_eq!(p.screen().scrollback_rows(), 2);
    p.set_size(3, 10);
    assert_eq!(
        texts(&mut p),
        [
            "1bcdefghij",
            "klmnopqr",
            "2bcdefghij",
            "klmnopqr",
            "x",
            "y",
            "z"
        ]
    );
    assert_eq!(p.screen().scrollback_rows(), 4);
    assert_eq!(p.screen().total_scrolled_off(), 4);
}

#[test]
fn widen_back_restores_rows_marks_and_counts() {
    // 9 桁にしたとき、画面の 1 行目がちょうど行の頭になる高さ。
    let mut p = vt100::Parser::new(5, 20, 100);
    // 1 行目は 20 桁をまたぐ本物の折り返し。
    p.process(b"abcdefghijklmnopqrstuvwxyz\r\n");
    for i in 0..6 {
        p.process(format!("{i}bcdefghijklmnop\r\n").as_bytes());
    }
    p.process(b"> ");
    let rows = all_rows(&mut p);
    assert!(rows[0].1, "前提: 1 行目は折り返しの途中");
    // 縮めて画面からあふれた行は履歴に残る。戻すと、画面の下が空く。
    p.set_size(5, 9);
    p.set_size(5, 20);
    let mut back = all_rows(&mut p);
    while back.last().is_some_and(|(t, _)| t.is_empty()) {
        back.pop();
    }
    assert_eq!(back, rows);

    // 画面に収まっている間は、行数も位置もそのまま戻る。
    let mut p = vt100::Parser::new(40, 20, 100);
    p.process(b"abcdefghijklmnopqrstuvwxyz\r\n0bcdefghijklmnop\r\n> ");
    let rows = all_rows(&mut p);
    let cursor = p.screen().cursor_position();
    p.set_size(40, 9);
    assert_ne!(all_rows(&mut p), rows);
    p.set_size(40, 20);
    assert_eq!(all_rows(&mut p), rows);
    assert_eq!(p.screen().cursor_position(), cursor);
    assert_eq!(p.screen().scrollback_rows(), 0);
}

// -- 全角が境目に来る --

#[test]
fn wide_char_on_the_edge_moves_down_whole() {
    let mut p = vt100::Parser::new(5, 20, 100);
    p.process("abc日本語の文字d\r\nnext".as_bytes());
    p.set_size(5, 8);
    // 3 桁 + 全角 2 つで 7 桁。8 桁目に 1 桁目だけが来る「語」は次の行へ。
    assert_eq!(texts(&mut p), ["abc日本", "語の文字", "d", "next"]);
    assert_no_wide_in_last_column(&mut p);
    p.set_size(5, 20);
    assert_eq!(texts(&mut p), ["abc日本語の文字d", "next"]);
}

#[test]
fn wide_char_deferred_by_the_edge_joins_when_widened() {
    let mut p = vt100::Parser::new(4, 10, 100);
    p.process("abcdefghi日\r\nnext".as_bytes());
    assert_eq!(texts(&mut p), ["abcdefghi", "日", "next"]);
    p.set_size(4, 20);
    assert_eq!(texts(&mut p), ["abcdefghi日", "next"]);
}

/// ConPTY は、空けた 1 桁に本物の空白を書いてから全角を送る
/// (fixture の `…日本語の文 字が…`)。
#[test]
fn conpty_pad_space_is_dropped_when_joined() {
    let mut p = vt100::Parser::new(4, 11, 100);
    p.process("日本語の文 字が\r\nnext".as_bytes());
    assert_eq!(texts(&mut p), ["日本語の文", "字が", "next"]);
    p.set_size(4, 20);
    assert_eq!(texts(&mut p), ["日本語の文字が", "next"]);
    // 縮めるときも、詰め物の空白は数えない。
    p.set_size(4, 11);
    p.set_size(4, 6);
    assert_eq!(texts(&mut p), ["日本語", "の文字", "が", "next"]);
}

/// 一番下の行では、ConPTY は改行で 1 行送ってから最終列へ戻り、空白をもう 1 回
/// 書いて続ける (fixture の `文字 CR LF ESC[39;140H ␠が…`)。
#[test]
fn conpty_pad_space_rewritten_after_scroll_is_dropped_too() {
    let mut p = vt100::Parser::new(2, 11, 100);
    p.process("top\r\n日本語の文 \r\n\x1b[1;11H 字が".as_bytes());
    assert_eq!(texts(&mut p), ["top", "日本語の文", "字が"]);
    p.set_size(2, 20);
    assert_eq!(texts(&mut p), ["top", "日本語の文字が"]);
}

/// 空白で終わって改行しただけの行は、次が全角で始まっていてもつながない。
#[test]
fn row_ending_in_a_space_is_not_joined_after_a_line_break() {
    for (cols, text) in [
        (11, "日本語の文 \r\n字が"),
        (11, "日本語の文 \x1b[2;1H字が"),
        (11, "日本語の文\r\n字が"),
        (10, "abcdefghi\r\n日本"),
    ] {
        let mut p = vt100::Parser::new(4, cols, 100);
        p.process(text.as_bytes());
        let before = texts(&mut p);
        assert_eq!(before.len(), 2, "{text:?}");
        p.set_size(4, 30);
        assert_eq!(texts(&mut p), before, "{text:?}");
    }
}

/// 全角を送った先の行が別の文に書き替わっていたら、つながない。
#[test]
fn deferred_row_is_not_joined_to_a_rewritten_row() {
    let mut p = vt100::Parser::new(4, 10, 100);
    p.process("abcdefghi日\x1b[2;1Hother".as_bytes());
    p.set_size(4, 20);
    assert_eq!(texts(&mut p), ["abcdefghi", "other"]);
}

// -- 最終列へ書き直したら印を下ろす --

#[test]
fn rewriting_the_last_column_clears_the_wrap_mark() {
    for (first, redraw, rows) in [
        (
            "abcdefghijKLM",
            "\x1b[Habcdefghij\r\nKLM",
            ["abcdefghij", "KLM"],
        ),
        (
            "abcdefgh日KLM",
            "\x1b[Habcdefgh日\r\nKLM",
            ["abcdefgh日", "KLM"],
        ),
        ("日本語の文KLM", "\x1b[1;9Hxy\r\nKLM", ["日本語のxy", "KLM"]),
        // 最終列に 2 桁目がある全角を、1 桁目だけ半角で上書きした。
        ("日本語の文KLM", "\x1b[1;9Hx\x1b[2;1H", ["日本語のx", "KLM"]),
        // 詰め物の空白も「最終列への書き直し」。
        (
            "abcdefghi 日",
            "\x1b[Habcdefghi \r\n日",
            ["abcdefghi", "日"],
        ),
    ] {
        let mut p = vt100::Parser::new(4, 10, 100);
        p.process(first.as_bytes());
        assert!(p.screen().row_wrapped(0), "前提: {first:?}");
        p.process(redraw.as_bytes());
        assert!(!p.screen().row_wrapped(0), "{redraw:?}");
        p.set_size(4, 20);
        assert_eq!(texts(&mut p), rows, "{redraw:?}");
    }
}

#[test]
fn redrawing_a_folded_row_sets_the_wrap_mark_again() {
    let mut p = vt100::Parser::new(4, 10, 100);
    p.process(b"abcdefghijKLM\x1b[HabcdefghijKLM\x1b[K\r\nnext");
    assert!(p.screen().row_wrapped(0));
    p.set_size(4, 20);
    assert_eq!(texts(&mut p), ["abcdefghijKLM", "next"]);
}

// -- 色つきの空白・罫線 --

#[test]
fn colored_blank_row_stays_one_row() {
    let mut p = vt100::Parser::new(6, 120, 100);
    p.process(b"\x1b[44m");
    p.process(" ".repeat(100).as_bytes());
    p.process(b"\x1b[m\r\nnext");
    p.set_size(6, 40);
    assert_eq!(texts(&mut p), ["", "next"]);
    // 残った幅の色はそのまま。
    for x in [0, 39] {
        let bg = p.screen().cell(0, x).unwrap().bgcolor();
        assert_eq!(bg, vt100::Color::Idx(4), "x {x}");
    }
}

#[test]
fn rule_folds_and_comes_back_as_one_row() {
    let mut p = vt100::Parser::new(6, 100, 100);
    let rule = "─".repeat(100);
    p.process(rule.as_bytes());
    p.process(b"\r\nnext");
    p.set_size(6, 40);
    assert_eq!(
        texts(&mut p),
        [
            "─".repeat(40),
            "─".repeat(40),
            "─".repeat(20),
            "next".into()
        ]
    );
    p.set_size(6, 100);
    assert_eq!(texts(&mut p), [rule, "next".into()]);
}

// -- 見ている位置・カーソル --

#[test]
fn scrolled_view_keeps_its_top_row() {
    let mut p = vt100::Parser::new(3, 20, 100);
    for i in 0..12 {
        p.process(format!("{i:02}-efghijklmnopqr\r\n").as_bytes());
    }
    p.set_scrollback(6);
    let top = row_text(p.screen(), 0);
    assert_eq!(top, "04-efghijklmnopqr");
    p.set_size(3, 7);
    assert_eq!(row_text(p.screen(), 0), "04-efgh");
    assert_eq!(row_text(p.screen(), 1), "ijklmno");
    p.set_size(3, 20);
    assert_eq!(row_text(p.screen(), 0), top);

    // 一番下を見ているときは、一番下のまま。
    p.set_scrollback(0);
    p.set_size(3, 7);
    assert_eq!(p.screen().scrollback(), 0);
}

#[test]
fn cursor_stays_on_the_same_character() {
    let mut p = vt100::Parser::new(5, 20, 100);
    p.process(b"abcdefghijklmnopqr\r\nnext\x1b[1;13H");
    let at = |p: &vt100::Parser| {
        let (y, x) = p.screen().cursor_position();
        ((y, x), p.screen().cell(y, x).unwrap().contents())
    };
    assert_eq!(at(&p), ((0, 12), "m".into()));
    p.set_size(5, 10);
    assert_eq!(at(&p), ((1, 2), "m".into()));
    p.set_size(5, 20);
    assert_eq!(at(&p), ((0, 12), "m".into()));

    // 保存したカーソルも同じ。
    p.process(b"\x1b7\x1b[H");
    p.set_size(5, 10);
    p.process(b"\x1b8");
    assert_eq!(at(&p), ((1, 2), "m".into()));
}

/// 行末まで書いて折り返しを待っている位置は、幅が変わっても「最後の字の次」。
#[test]
fn text_continues_after_the_last_character() {
    for cols in [3, 5, 7, 10, 13, 20] {
        let mut p = vt100::Parser::new(8, 10, 100);
        p.process(b"abcdefghij");
        p.set_size(8, cols);
        p.process(b"KLM");
        assert_eq!(squeezed(&mut p), "abcdefghijKLM", "cols {cols}");
        p.set_size(8, 40);
        assert_eq!(texts(&mut p), ["abcdefghijKLM"], "cols {cols}");
    }
}

// -- 履歴と画面の境目 --

/// 境目をまたぐ行は、画面の 1 行目で必ず切る (ConPTY は画面の中だけで折り直す)。
#[test]
fn row_across_the_scrollback_edge_is_cut_at_the_screen_top() {
    let mut p = vt100::Parser::new(3, 10, 100);
    p.process(b"abcdefghijKLMNOPQRSTuvw\r\nx\r\ny");
    assert_eq!(texts(&mut p), ["abcdefghij", "KLMNOPQRST", "uvw", "x", "y"]);
    assert_eq!(p.screen().scrollback_rows(), 2);

    p.set_size(3, 30);
    // 抜けも重なりも無い。履歴の側の 2 行は 1 行に戻り、画面の 1 行目は動かない。
    assert_eq!(texts(&mut p), ["abcdefghijKLMNOPQRST", "uvw", "x", "y"]);
    assert_eq!(row_text(p.screen(), 0), "uvw");
    assert_eq!(p.screen().scrollback_rows(), 1);
    p.set_scrollback(1);
    assert!(!p.screen().row_wrapped(0), "境目の前の行の印は下りる");
    p.set_scrollback(0);

    for cols in [7, 30, 10, 3, 30] {
        p.set_size(3, cols);
        assert_eq!(squeezed(&mut p), "abcdefghijKLMNOPQRSTuvwxy", "{cols}");
    }
}

#[test]
fn counter_never_falls_below_the_scrollback() {
    let mut p = vt100::Parser::new(3, 20, 6);
    for i in 0..20 {
        p.process(format!("{i:02}-efghijklmnopqr\r\n").as_bytes());
    }
    for cols in [7, 20, 3, 40, 11, 20] {
        p.set_scrollback(4);
        p.set_size(3, cols);
        let s = p.screen();
        let limit = 6.max(6 * 20 / usize::from(cols));
        assert!(s.scrollback_rows() <= limit, "{cols}");
        assert!(s.scrollback() <= s.scrollback_rows(), "{cols}");
        assert!(
            s.total_scrolled_off() >= s.scrollback_rows() as u64,
            "{cols}"
        );
    }
}

// -- 代替画面・世代 --

#[test]
fn alternate_screen_is_still_truncated() {
    let mut p = vt100::Parser::new(4, 20, 100);
    p.process(b"main-fghijklmnop\r\n\x1b[?1049h\x1b[Habcdefghijklmno\r\nsecond");
    p.set_size(4, 10);
    assert_eq!(row_text(p.screen(), 0), "abcdefghij");
    assert_eq!(row_text(p.screen(), 1), "second");
    assert!(!p.screen().row_wrapped(0));
    // 裏の本画面は折り返し直してある。
    p.process(b"\x1b[?1049l");
    assert_eq!(texts(&mut p), ["main-fghij", "klmnop"]);
}

/// 幅が変わると行の番号がずれるので、古い選択が無効になるよう世代を進める。
#[test]
fn only_a_width_change_bumps_the_generation() {
    let mut p = vt100::Parser::new(4, 20, 100);
    p.process(b"abc");
    let start = p.screen().reset_generation();
    p.set_size(6, 20);
    p.set_size(6, 20);
    assert_eq!(p.screen().reset_generation(), start);
    p.set_size(6, 10);
    assert_eq!(p.screen().reset_generation(), start + 1);
    p.set_size(5, 20);
    assert_eq!(p.screen().reset_generation(), start + 2);
}

// -- 行数だけ変わる --

/// 1 行に 1 つずつ、`from` から `to` までの番号の行。最後は改行しない。
fn numbered(from: usize, to: usize) -> String {
    let rows: Vec<String> = (from..=to).map(|i| format!("row{i:02}")).collect();
    rows.join("\r\n")
}

#[test]
fn fewer_rows_drop_the_blank_rows_below_the_cursor_first() {
    let mut p = vt100::Parser::new(10, 20, 100);
    p.process(numbered(1, 4).as_bytes());
    p.set_size(5, 20);
    assert_eq!(texts(&mut p), ["row01", "row02", "row03", "row04"]);
    assert_eq!(p.screen().scrollback_rows(), 0);
    assert_eq!(p.screen().total_scrolled_off(), 0);
    assert_eq!(p.screen().cursor_position(), (3, 5));

    // 空の行だけでは足りない分は、上の行が履歴へ行く。
    p.set_size(3, 20);
    assert_eq!(texts(&mut p), ["row01", "row02", "row03", "row04"]);
    assert_eq!(row_text(p.screen(), 0), "row02");
    assert_eq!(p.screen().scrollback_rows(), 1);
    assert_eq!(p.screen().cursor_position(), (2, 5));
}

/// カーソルより上の空の行と、カーソルのある空の行は削らない。
#[test]
fn fewer_rows_keep_the_blank_row_of_the_cursor() {
    let mut p = vt100::Parser::new(6, 20, 100);
    p.process(b"a\r\nb\r\n\r\n");
    p.set_size(2, 20);
    assert_eq!(row_text(p.screen(), 0), "");
    assert_eq!(p.screen().cursor_position(), (1, 0));
    assert_eq!(p.screen().scrollback_rows(), 2);
    p.process(b"c");
    assert_eq!(texts(&mut p), ["a", "b", "", "c"]);
}

#[test]
fn fewer_rows_send_the_top_rows_to_the_scrollback() {
    let mut p = vt100::Parser::new(6, 20, 100);
    p.process(numbered(1, 8).as_bytes());
    assert_eq!(p.screen().scrollback_rows(), 2);
    let generation = p.screen().reset_generation();
    let abs_of_row08 = p.screen().total_scrolled_off() + 5;
    // row07 の 3 文字目にカーソルを保存する。
    p.process(b"\x1b[5;3H\x1b7\x1b[6;6H");

    p.set_size(3, 20);
    let all: Vec<String> = (1..=8).map(|i| format!("row{i:02}")).collect();
    assert_eq!(texts(&mut p), all);
    assert_eq!(row_text(p.screen(), 0), "row06");
    assert_eq!(p.screen().scrollback_rows(), 5);
    assert_eq!(p.screen().total_scrolled_off(), 5);
    assert_eq!(p.screen().cursor_position(), (2, 5));
    // 同じ行は、履歴から数えた番号も同じ (選択はずれない)。
    assert_eq!(p.screen().total_scrolled_off() + 2, abs_of_row08);
    assert_eq!(p.screen().reset_generation(), generation);
    p.process(b"\x1b8X");
    assert_eq!(row_text(p.screen(), 1), "roX07");
}

#[test]
fn more_rows_add_blank_rows_below_and_pull_nothing_back() {
    let mut p = vt100::Parser::new(3, 20, 100);
    p.process(numbered(1, 6).as_bytes());
    p.set_size(6, 20);
    assert_eq!(p.screen().scrollback_rows(), 3);
    assert_eq!(p.screen().total_scrolled_off(), 3);
    let rows: Vec<String> = (0..6).map(|y| row_text(p.screen(), y)).collect();
    assert_eq!(rows, ["row04", "row05", "row06", "", "", ""]);
    assert_eq!(p.screen().cursor_position(), (2, 5));

    // 減らして戻しても、抜けも重なりも無い。
    for rows in [2, 6, 1, 4, 3, 9] {
        p.set_size(rows, 20);
        assert_eq!(squeezed(&mut p), numbered(1, 6).replace("\r\n", ""));
        assert_eq!(p.screen().cursor_position().1, 5, "{rows}");
    }
}

#[test]
fn scrolled_view_keeps_its_top_row_when_only_the_rows_change() {
    let mut p = vt100::Parser::new(5, 20, 100);
    p.process(numbered(1, 20).as_bytes());
    p.set_scrollback(8);
    let top = row_text(p.screen(), 0);
    assert_eq!(top, "row08");
    for rows in [3, 1, 7, 2, 5] {
        p.set_size(rows, 20);
        assert_eq!(row_text(p.screen(), 0), top, "{rows}");
    }
    // 一番下を見ているときは、一番下のまま。
    p.set_scrollback(0);
    p.set_size(2, 20);
    assert_eq!(p.screen().scrollback(), 0);
    assert_eq!(row_text(p.screen(), 0), "row20");
}

/// カーソルが上のほうにあって下が埋まっているときも、残すのは下の行。
#[test]
fn fewer_rows_keep_the_bottom_rows_even_above_the_cursor() {
    let mut p = vt100::Parser::new(5, 20, 100);
    p.process(numbered(1, 5).as_bytes());
    p.process(b"\x1b[1;3H");
    p.set_size(3, 20);
    assert_eq!(row_text(p.screen(), 0), "row03");
    assert_eq!(p.screen().scrollback_rows(), 2);
    assert_eq!(p.screen().cursor_position(), (0, 2));
}

/// スクロール領域が残っていても、行は失わない。領域は画面の中の番号のまま、
/// 新しい高さに収める (アプリが大きさの変化を見て決め直すまでのつなぎ)。
#[test]
fn fewer_rows_with_a_scroll_region_lose_nothing() {
    let mut p = vt100::Parser::new(6, 20, 100);
    p.process(numbered(1, 6).as_bytes());
    p.process(b"\x1b[2;5r\x1b[6;6H");
    p.set_size(4, 20);
    assert_eq!(squeezed(&mut p), numbered(1, 6).replace("\r\n", ""));
    assert_eq!(p.screen().scrollback_rows(), 2);
    assert_eq!(p.screen().cursor_position(), (3, 5));
    // 領域は 2..=4 行目。その中で流れても、1 行目と履歴は動かない。
    p.process(b"\r\nnew");
    assert_eq!(row_text(p.screen(), 0), "row03");
    assert_eq!(row_text(p.screen(), 3), "new");
    assert_eq!(p.screen().scrollback_rows(), 2);

    // 領域がまるごと画面の外へ出たら、画面全体に戻る。
    let mut p = vt100::Parser::new(6, 20, 100);
    p.process(numbered(1, 6).as_bytes());
    p.process(b"\x1b[5;6r\x1b[6;6H");
    p.set_size(3, 20);
    p.process(b"\r\nrow07");
    assert_eq!(squeezed(&mut p), numbered(1, 7).replace("\r\n", ""));
}

/// 代替画面は今までどおり上を残す。裏の本画面は下を残し、何も失わない。
#[test]
fn fewer_rows_still_cut_the_bottom_of_the_alternate_screen() {
    let mut p = vt100::Parser::new(5, 20, 100);
    p.process(numbered(1, 5).as_bytes());
    p.process(b"\x1b[?1049h\x1b[H");
    p.process(numbered(11, 15).as_bytes());
    p.set_size(3, 20);
    let rows: Vec<String> = (0..3).map(|y| row_text(p.screen(), y)).collect();
    assert_eq!(rows, ["row11", "row12", "row13"]);
    assert_eq!(p.screen().total_scrolled_off(), 0);
    p.process(b"\x1b[?1049l");
    assert_eq!(squeezed(&mut p), numbered(1, 5).replace("\r\n", ""));
    assert_eq!(p.screen().cursor_position(), (2, 5));

    // 履歴を持たない画面も今までどおり。
    let mut p = vt100::Parser::new(5, 20, 0);
    p.process(numbered(1, 5).as_bytes());
    p.set_size(3, 20);
    assert_eq!(texts(&mut p), ["row01", "row02", "row03"]);
}

// -- 履歴の上限 --

#[test]
fn a_narrow_screen_keeps_more_rows() {
    // 40 桁で 10 行 = 20 桁なら 20 行。
    let mut p = vt100::Parser::new(3, 40, 10);
    for i in 0..10 {
        p.process(format!("{i:02}{}\r\n", "x".repeat(36)).as_bytes());
    }
    assert_eq!(p.screen().scrollback_rows(), 8);
    let before = squeezed(&mut p);
    // 幅を変えたときの押し出し。履歴の 8 行が 16 行に、画面から 2 行。
    p.set_size(3, 20);
    assert_eq!(p.screen().scrollback_rows(), 18);
    assert_eq!(squeezed(&mut p), before);
}

#[test]
fn the_limit_follows_the_width_while_scrolling() {
    let feed = |p: &mut vt100::Parser| {
        for i in 0..60 {
            p.process(format!("{i:02}\r\n").as_bytes());
        }
    };
    let mut p = vt100::Parser::new(3, 40, 10);
    p.set_size(3, 20);
    feed(&mut p);
    assert_eq!(p.screen().scrollback_rows(), 20);
    // 作ったときより広くしても、もとの行数は下回らない。
    p.set_size(3, 80);
    assert_eq!(p.screen().scrollback_rows(), 10);
    // 残るのは新しいほう。
    p.set_scrollback(10);
    assert_eq!(row_text(p.screen(), 0), "48");
    feed(&mut p);
    assert_eq!(p.screen().scrollback_rows(), 10);

    // ESC c で作り直しても、「作ったときの幅」は最初のまま。
    let mut p = vt100::Parser::new(3, 40, 10);
    p.set_size(3, 20);
    p.process(b"\x1bc");
    feed(&mut p);
    assert_eq!(p.screen().scrollback_rows(), 20);
    p.set_size(3, 40);
    feed(&mut p);
    assert_eq!(p.screen().scrollback_rows(), 10);
}

// -- 前からあった落ち方 --

/// 保存したカーソルが画面の外に残り、ESC 8 のあとの 1 文字で落ちていた。
#[test]
fn restoring_a_cursor_saved_before_the_shrink_does_not_panic() {
    for alt in ["", "\x1b[?1049h"] {
        for scrollback in [0, 100] {
            for (rows, cols) in [(4, 20), (10, 5), (4, 5), (1, 1)] {
                let mut p = vt100::Parser::new(10, 20, scrollback);
                p.process(alt.as_bytes());
                p.process(b"\x1b[10;20H\x1b7\x1b[H");
                p.set_size(rows, cols);
                p.process(b"\x1b8");
                let (y, x) = p.screen().cursor_position();
                assert!(y < rows && x < cols, "{alt:?} {rows}x{cols}: {y},{x}");
                p.process(b"\x1b[P\x1b[@x\xe6\x97\xa5y");
            }
        }
    }
}

/// 1 行だけの画面で折り返すと、前の行はもう履歴にある。そこへ印を付ける。
#[test]
fn wrapping_on_a_one_row_screen_does_not_panic() {
    for scrollback in [0, 100] {
        let mut p = vt100::Parser::new(1, 5, scrollback);
        p.process("abcdefghi日本".as_bytes());
        if scrollback > 0 {
            assert_eq!(texts(&mut p), ["abcde", "fghi", "日本"]);
            p.set_size(1, 30);
            // 画面の 1 行目との境目だけは切れたまま。
            assert_eq!(texts(&mut p), ["abcdefghi", "日本"]);
        } else {
            assert_eq!(texts(&mut p), ["日本"]);
        }
    }
}

/// 幅 1 桁に全角は入らない。落ちずに読み飛ばす。
#[test]
fn a_wide_char_on_a_one_column_screen_does_not_panic() {
    for alt in ["", "\x1b[?1049h"] {
        let mut p = vt100::Parser::new(3, 1, 100);
        p.process(alt.as_bytes());
        p.process("日a本b語\u{3099}".as_bytes());
        assert_eq!(row_text(p.screen(), 0), "a", "{alt:?}");
        assert!(row_text(p.screen(), 1).starts_with('b'), "{alt:?}");
        // 広げればまた書ける。
        p.set_size(3, 10);
        p.process("\x1b[3;1H日本".as_bytes());
        assert_eq!(row_text(p.screen(), 2), "日本", "{alt:?}");
    }
}

// -- 乱数・端の大きさ --

#[test]
fn random_writes_and_sizes_lose_nothing() {
    let mut rng = Rng(0x5851_f42d_4c95_7f2d);
    for round in 0..60 {
        let mut p = vt100::Parser::new(6, 40, 100_000);
        let mut expected = String::new();
        for _ in 0..30 {
            let line = rng.line(90);
            expected.push_str(&line.replace(' ', ""));
            p.process(line.as_bytes());
            p.process(b"\r\n");
            let cols = match rng.below(3) {
                0 => 2 + rng.below(90) as u16,
                _ => p.screen().size().1,
            };
            let rows = 1 + rng.below(12) as u16;
            p.set_scrollback(rng.below(5) as usize);
            p.set_size(rows, cols);
            assert_eq!(squeezed(&mut p), expected, "round {round}");
            assert_no_wide_in_last_column(&mut p);
            let s = p.screen();
            assert!(s.cursor_position().0 < rows, "round {round}");
            assert!(s.total_scrolled_off() >= s.scrollback_rows() as u64);
        }
    }
}

#[test]
fn random_widths_return_to_the_same_screen() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for round in 0..40 {
        let cols = 5 + rng.below(60) as u16;
        // 一番狭い幅でも画面に収まる行数 (境目で切れないように)。
        let mut p = vt100::Parser::new(2000, cols, 100);
        for _ in 0..12 {
            p.process(rng.line(150).as_bytes());
            p.process(b"\r\n");
        }
        p.process(b"> ");
        let rows = all_rows(&mut p);
        let cursor = p.screen().cursor_position();
        for _ in 0..6 {
            p.set_size(2000, 2 + rng.below(160) as u16);
            assert_no_wide_in_last_column(&mut p);
        }
        p.set_size(2000, cols);
        assert_eq!(all_rows(&mut p), rows, "round {round}");
        assert_eq!(p.screen().cursor_position(), cursor, "round {round}");
    }
}

#[test]
fn random_writes_and_widths_lose_nothing() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for round in 0..40 {
        let rows = 2 + rng.below(8) as u16;
        let mut p = vt100::Parser::new(rows, 40, 100_000);
        let mut expected = String::new();
        for _ in 0..30 {
            let line = rng.line(90);
            expected.push_str(&line.replace(' ', ""));
            p.process(line.as_bytes());
            p.process(b"\r\n");
            if rng.below(2) == 0 {
                p.set_scrollback(rng.below(5) as usize);
                p.set_size(rows, 2 + rng.below(90) as u16);
                assert_eq!(squeezed(&mut p), expected, "round {round}");
                assert_no_wide_in_last_column(&mut p);
            }
        }
    }
}

#[test]
fn one_column_does_not_panic() {
    let mut p = vt100::Parser::new(3, 10, 100);
    p.process("abcdefghi日本\r\nnext\r\nlast\r\n".as_bytes());
    p.set_scrollback(1);
    for cols in [1, 10, 1, 2, 1, 3, 1, 10] {
        p.set_size(3, cols);
        p.process(b"xy\r\nz");
        let _ = all_rows(&mut p);
        assert_eq!(p.screen().size(), (3, cols));
    }
}

/// 幅を変えるのにかかる時間。本物のペインと同じ大きさの、いっぱいの履歴で測る。
/// `cargo test --release --test vt100_reflow -- --ignored reflow_perf --nocapture`
#[test]
#[ignore = "時間を測るだけ (release で動かす)"]
fn reflow_perf() {
    let line = "日本語の文字と ascii の混ざった行。".repeat(8);
    let long: String = line.chars().take(80).collect();
    // 全部の行が長い / 半分は短い。
    for (what, short_every) in [("long", usize::MAX), ("half short", 2)] {
        let mut p = vt100::Parser::new(40, 140, 2000);
        for i in 0..2100 {
            if i % short_every == 1 {
                p.process(b"short\r\n");
            } else {
                p.process(format!("{i:04}{long}\r\n").as_bytes());
            }
        }
        assert_eq!(p.screen().scrollback_rows(), 2000);
        let mut times = [vec![], vec![]];
        for _ in 0..200 {
            for (times, cols) in times.iter_mut().zip([90, 140]) {
                let start = std::time::Instant::now();
                p.set_size(40, cols);
                times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        println!("{what}: {} rows after", p.screen().scrollback_rows());
        for (times, to) in times.iter_mut().zip(["140->90", "90->140"]) {
            // 1 回目だけは 2000 行が全部長いまま (狭くすると上限からあふれる)。
            println!("{what} {to}: first {:.2} ms", times[0]);
            times.sort_by(f64::total_cmp);
            println!(
                "{what} {to}: avg {:.2} ms, median {:.2} ms, max {:.2} ms",
                times.iter().sum::<f64>() / times.len() as f64,
                times[times.len() / 2],
                times[times.len() - 1],
            );
        }
    }
}

// -- 本物の ConPTY のバイト --

/// 記録の全部。
const ALL: [&str; 7] = [
    "fake-cols",
    "fake-rows",
    "fake-both",
    "fake-short-rows",
    "fake-alt",
    "real",
    "direct",
];

/// `tests/fixtures/resize/<name>.bin` の中身と、大きさを変えた所 (そこまでのバイト数,
/// 行, 桁) の並び。
fn load(name: &str) -> (Vec<u8>, Vec<(usize, u16, u16)>) {
    let path = format!(
        "{}/tests/fixtures/resize/{name}.bin",
        env!("CARGO_MANIFEST_DIR")
    );
    let bytes = std::fs::read(&path).unwrap();
    let events = std::fs::read_to_string(format!("{path}.events"))
        .unwrap()
        .lines()
        .map(|l| {
            let (at, size) = l.split_once(" resize ").unwrap();
            let (rows, cols) = size.split_once('x').unwrap();
            (
                at.parse().unwrap(),
                rows.parse().unwrap(),
                cols.parse().unwrap(),
            )
        })
        .collect();
    (bytes, events)
}

/// 記録を流す。大きさを変える所ごとに、`set_size` の直後に
/// `on_resize(何回目か, parser, 次の resize までのバイト)` を呼ぶ。`upto` 回目の resize
/// まで流して止める。
fn replay(
    name: &str,
    upto: usize,
    mut on_resize: impl FnMut(usize, &mut vt100::Parser, &[u8]),
) -> vt100::Parser {
    let (bytes, events) = load(name);
    let mut p = vt100::Parser::new(INITIAL.0, INITIAL.1, 2000);
    p.process(&bytes[..events[0].0]);
    for (i, &(at, rows, cols)) in events.iter().enumerate().take(upto) {
        let end = events.get(i + 1).map_or(bytes.len(), |e| e.0);
        p.set_size(rows, cols);
        on_resize(i, &mut p, &bytes[at..end]);
        p.process(&bytes[at..end]);
    }
    p
}

/// 偽 claude の `i` 行目 (`scripts/e2e/resize-capture.py` の STUB と同じ文)。
fn stub_line(i: usize) -> String {
    let jp = "日本語の文字が窓の幅で折り返すかを見る行".repeat(if i % 2 == 1 { 2 } else { 4 });
    format!("L{i:02}{jp}abcdefghijEND{i:02}")
}

/// 幅だけ縮める → 広げる。60 行が全部、抜けも重なりも無く並ぶ。
#[test]
fn fixture_width_change_keeps_every_line_once() {
    let expected: String = (1..=60).map(stub_line).chain(["READY".into()]).collect();
    for upto in 1..=3 {
        let mut p = replay("fake-cols", upto, |_, _, _| {});
        assert_eq!(squeezed(&mut p), expected, "upto {upto}");
        assert_no_wide_in_last_column(&mut p);
    }
    // 縮めた画面では、長い行の続きが次の行にある。
    let mut p = replay("fake-cols", 2, |_, _, _| {});
    let rows = texts(&mut p);
    let at = rows.iter().position(|r| r.starts_with("L07")).unwrap();
    assert!(rows[at + 1].ends_with("END07"), "{:?}", &rows[at..at + 2]);
    // 広げると 1 行に戻る (境目に掛かった 1 行を除く)。
    let mut p = replay("fake-cols", 3, |_, _, _| {});
    let whole = texts(&mut p)
        .iter()
        .filter(|r| r.starts_with('L') && r[3..].contains("END"))
        .count();
    assert!(whole >= 29, "{whole}");
}

/// 高さだけ・両方を変えても、偽 claude の行が全部、抜けも重なりも無く並ぶ。
#[test]
fn fixture_row_change_keeps_every_line_once() {
    for (name, lines) in [("fake-rows", 60), ("fake-both", 60), ("fake-short-rows", 8)] {
        let expected: String = (1..=lines).map(stub_line).chain(["READY".into()]).collect();
        for upto in 2..=3 {
            let mut p = replay(name, upto, |_, _, _| {});
            assert!(squeezed(&mut p) == expected, "{name} upto {upto}");
            assert_no_wide_in_last_column(&mut p);
        }
    }
}

/// 全部の記録で、大きさを変えた瞬間に何も消えず、増えもしない。
#[test]
fn fixtures_lose_nothing_at_the_moment_of_a_resize() {
    for name in ALL {
        if name == "fake-alt" {
            continue; // 代替画面は切り詰める
        }
        let (bytes, events) = load(name);
        let mut p = vt100::Parser::new(INITIAL.0, INITIAL.1, 2000);
        let mut at = 0;
        for (i, (end, rows, cols)) in events.into_iter().enumerate() {
            p.process(&bytes[at..end]);
            let before = squeezed(&mut p);
            p.set_size(rows, cols);
            assert!(squeezed(&mut p) == before, "{name} resize {i}");
            at = end;
        }
    }
}

/// 本物の claude の返答【01】〜【40】は、どこかに必ず 1 回は残る。2 回以上出るのは
/// Claude Code が履歴の分まで書き直すためで、不具合として扱わない。
#[test]
fn fixture_real_reply_has_no_missing_item() {
    // 高さだけ縮めた所では、Claude Code が 1 行少なく書き直すので、画面の一番上の
    // 1 行が上書きで消える。広げると戻る (ccnest なしでも同じ)。
    let overwritten = [("real", 4, 35), ("direct", 3, 38)];
    for name in ["real", "direct"] {
        for upto in 1..=load(name).1.len() {
            let all = squeezed(&mut replay(name, upto, |_, _, _| {}));
            for i in 1..=40 {
                assert!(
                    all.contains(&format!("【{i:02}】")) || overwritten.contains(&(name, upto, i)),
                    "{name} upto {upto} item {i}"
                );
            }
        }
    }
}

/// 全部の記録を最後まで流しても落ちず、行の番号の数え方も崩れない。
#[test]
fn fixtures_replay_to_the_end() {
    for name in ALL {
        let mut p = replay(name, usize::MAX, |_, p, _| {
            assert_no_wide_in_last_column(p);
            let s = p.screen();
            assert!(s.alternate_screen() || s.total_scrolled_off() >= s.scrollback_rows() as u64);
        });
        assert_no_wide_in_last_column(&mut p);
    }
}

/// 折り返し直した画面とカーソルが、ConPTY の描き直しの 1 枚目とそろう。
#[test]
fn fixture_reflow_agrees_with_the_conpty_repaint() {
    // fake-alt は代替画面、direct の ConPTY は画面を描き直さずに素通しする。
    for name in [
        "fake-cols",
        "fake-rows",
        "fake-both",
        "fake-short-rows",
        "real",
    ] {
        let mut compared = 0;
        replay(name, usize::MAX, |i, p, bytes| {
            // 1 つ目は起動した直後の大きさ合わせ。まだ何も描いていない。
            if i == 0 {
                return;
            }
            compared += 1;
            let show = b"\x1b[?25h";
            let end = bytes.windows(show.len()).position(|w| w == show).unwrap();
            let screen = |p: &vt100::Parser| {
                let s = p.screen();
                let rows: Vec<String> = (0..s.size().0).map(|y| row_text(s, y)).collect();
                (rows, s.cursor_position())
            };
            let ours = screen(p);
            let mut repaint = vt100::Parser::new(p.screen().size().0, p.screen().size().1, 0);
            repaint.process(&bytes[..end]);
            let theirs = screen(&repaint);
            for (y, (a, b)) in ours.0.iter().zip(&theirs.0).enumerate() {
                assert_eq!(a, b, "{name} resize {i} y {y}");
            }
            assert_eq!(ours.1, theirs.1, "{name} resize {i} cursor");
        });
        assert_eq!(compared, load(name).1.len() - 1, "{name}");
    }
}

// -- 書き直しの重なりを消す (`set_merge_repaints`) --
//
// 大きさが変わると、Claude Code は会話の末尾を左上から書き直す。書き直しの頭は、
// 履歴へ流れた行 (同じ文が 2 回出る) か、前の画面の途中 (その前の行が消える)。

/// Ctrl+O を押す直前までのバイト数。そのあとは別の画面 (全文の表示) になる。
fn before_ctrl_o(name: &str) -> usize {
    match name {
        "real" => 77243,
        "direct" => 82797,
        _ => usize::MAX,
    }
}

/// [`replay`] の、スイッチを選べる版。Ctrl+O の手前で止める。
fn replay_merging(name: &str, upto: usize, merge: bool) -> vt100::Parser {
    let (mut bytes, events) = load(name);
    bytes.truncate(before_ctrl_o(name));
    let mut p = vt100::Parser::new(INITIAL.0, INITIAL.1, 2000);
    p.set_merge_repaints(merge);
    p.process(&bytes[..events[0].0]);
    for (i, &(at, rows, cols)) in events.iter().enumerate().take(upto) {
        let end = events.get(i + 1).map_or(bytes.len(), |e| e.0);
        p.set_size(rows, cols);
        p.process(&bytes[at..end]);
    }
    p
}

fn merging(rows: u16, cols: u16) -> vt100::Parser {
    let mut p = vt100::Parser::new(rows, cols, 2000);
    p.set_merge_repaints(true);
    p
}

/// 番号つきの、頭の 24 字だけで見分けられる 32 字の行。
fn long_row(i: usize) -> String {
    format!("row{i:02}-abcdefghijklmnopqrstuvwxyz")
}

fn long_rows(range: std::ops::RangeInclusive<usize>) -> Vec<String> {
    range.map(long_row).collect()
}

/// Claude Code と同じ書き直し: 見えている行を 1 行ずつ消して、左上から書く。
fn rewrite(p: &mut vt100::Parser, rows: &[String]) {
    let height = usize::from(p.screen().size().0);
    p.process(b"\x1b[?2026h\x1b[H");
    p.process("\x1b[2K\x1b[1B".repeat(height).as_bytes());
    p.process(format!("\x1b[H{}\x1b[?2026l", rows.join("\r\n")).as_bytes());
}

/// ConPTY の描き直し: 今の画面をそのまま、カーソルを隠して書く。
fn conpty_repaint(p: &mut vt100::Parser) {
    let saved = p.screen().scrollback();
    p.set_scrollback(0);
    let rows: Vec<String> = (0..p.screen().size().0)
        .map(|y| format!("{}\x1b[K", row_text(p.screen(), y)))
        .collect();
    p.set_scrollback(saved);
    p.process(format!("\x1b[?25l\x1b[H{}\x1b[?25h", rows.join("\r\n")).as_bytes());
}

fn count(text: &str, part: &str) -> usize {
    text.match_indices(part).count()
}

/// あとにもう 1 回、同じ文が出る行の数 (日本語の行だけ。罫線や入力欄は数えない)。
fn repeated_rows(p: &mut vt100::Parser) -> usize {
    let all = squeezed(p);
    let mut at = 0;
    let mut repeated = 0;
    for row in texts(p) {
        let row = row.replace(' ', "");
        at += row.len();
        let japanese = row.chars().filter(|c| *c > '\u{3000}').count();
        repeated += usize::from(japanese >= 10 && all[at..].contains(&row));
    }
    repeated
}

/// 本物の返答の【02】〜【39】が、resize のたびに 1 回ずつ、全文で残る。
/// (【01】と【40】は入力した文にも出る)
#[test]
fn merging_keeps_every_item_of_a_real_reply_once() {
    for name in ["real", "direct"] {
        let (bytes, events) = load(name);
        // real の 1 回目は起動した直後の大きさ合わせ。返答はまだ無い。
        let first = usize::from(name == "real");
        let mut p = vt100::Parser::new(INITIAL.0, INITIAL.1, 2000);
        if name == "real" {
            p.set_size(events[0].1, events[0].2);
        }
        p.process(&bytes[..events[first].0]);
        let whole = squeezed(&mut p);
        let at = |i: usize| whole.rfind(&format!("【{i:02}】")).unwrap();
        let items: Vec<&str> = (2..=39).map(|i| &whole[at(i)..at(i + 1)]).collect();
        for upto in first + 1..=events.len() {
            let off = repeated_rows(&mut replay_merging(name, upto, false));
            let mut p = replay_merging(name, upto, true);
            let on = repeated_rows(&mut p);
            let (_, rows, cols) = events[upto - 1];
            println!("{name} {upto} -> {rows}x{cols}: repeated rows {off} -> {on}");
            let all = squeezed(&mut p);
            for (i, item) in (2..).zip(&items) {
                let mark = format!("【{i:02}】");
                assert_eq!(count(&all, &mark), 1, "{name} upto {upto} {mark}");
                assert!(all.contains(item), "{name} upto {upto} {mark}");
            }
            assert_eq!(on, 0, "{name} upto {upto}");
            assert_no_wide_in_last_column(&mut p);
            let s = p.screen();
            assert!(s.total_scrolled_off() >= s.scrollback_rows() as u64);
        }
    }
}

/// [`fixture_real_reply_has_no_missing_item`] の例外 2 つが要らない。
#[test]
fn merging_leaves_no_item_overwritten() {
    for name in ["real", "direct"] {
        for upto in 1..=load(name).1.len() {
            let all = squeezed(&mut replay_merging(name, upto, true));
            for i in 1..=40 {
                let item = format!("【{i:02}】");
                assert!(all.contains(&item), "{name} upto {upto} {item}");
            }
        }
    }
}

/// 偽 claude は書き直さない。ConPTY の描き直しだけでは何も変わらない。
#[test]
fn merging_changes_nothing_when_only_conpty_repaints() {
    for name in ALL.into_iter().filter(|n| n.starts_with("fake")) {
        for upto in 1..=load(name).1.len() {
            let mut off = replay_merging(name, upto, false);
            let mut on = replay_merging(name, upto, true);
            assert_eq!(state(&mut on), state(&mut off), "{name} upto {upto}");
        }
    }
}

type State = (Vec<(String, bool)>, (u16, u16), u64, u64);

fn state(p: &mut vt100::Parser) -> State {
    let s = p.screen();
    let (pos, total, generation) = (
        s.cursor_position(),
        s.total_scrolled_off(),
        s.reset_generation(),
    );
    (all_rows(p), pos, total, generation)
}

/// スイッチを入れなければ、記録の全部で、この機能が入る前と同じ結果になる。
#[test]
fn without_the_switch_nothing_changes() {
    let hash = |p: &mut vt100::Parser| {
        format!("{:?}", state(p))
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            })
    };
    let now: Vec<u64> = ALL
        .iter()
        .map(|name| hash(&mut replay(name, usize::MAX, |_, _, _| {})))
        .collect();
    assert_eq!(now, BEFORE_MERGING);
}

/// 縮めると、書き直しが履歴の行から始まる。履歴の側を落とす。
#[test]
fn merging_drops_rows_which_are_written_again() {
    let mut p = merging(6, 40);
    p.process(long_rows(1..=10).join("\r\n").as_bytes());
    p.set_size(4, 40);
    let generation = p.screen().reset_generation();
    conpty_repaint(&mut p);
    assert_eq!(p.screen().reset_generation(), generation, "まだ何もしない");
    assert_eq!(p.screen().scrollback_rows(), 6);
    rewrite(&mut p, &long_rows(5..=10));
    assert_eq!(texts(&mut p), long_rows(1..=10));
    assert_eq!(p.screen().scrollback_rows(), 6);
    assert_eq!(p.screen().total_scrolled_off(), 6);
    assert_eq!(p.screen().reset_generation(), generation + 1);
}

/// 広げると、書き直しが前の画面の途中から始まる。その前の行を履歴へ入れる。
#[test]
fn merging_keeps_rows_which_are_about_to_be_overwritten() {
    let mut p = merging(6, 40);
    p.process(long_rows(1..=10).join("\r\n").as_bytes());
    p.set_size(8, 40);
    let generation = p.screen().reset_generation();
    rewrite(&mut p, &long_rows(8..=10));
    assert_eq!(texts(&mut p), long_rows(1..=10));
    assert_eq!(p.screen().scrollback_rows(), 7);
    assert_eq!(p.screen().total_scrolled_off(), 7);
    assert_eq!(p.screen().reset_generation(), generation + 1);

    // 書き直しの続きが画面からあふれても、差し込むのは大きさを変えた所。
    let mut p = merging(6, 40);
    p.process(long_rows(1..=10).join("\r\n").as_bytes());
    p.set_size(7, 40);
    rewrite(&mut p, &long_rows(8..=20));
    assert_eq!(texts(&mut p), long_rows(1..=20));
}

/// 書き直しの頭が行の途中 (折り返しの 2 行目など) から始まる。
#[test]
fn merging_cuts_in_the_middle_of_a_row() {
    let whole = long_rows(1..=10).concat();
    // 履歴の側: row05 の 6 字目から書き直す。
    let mut p = merging(6, 40);
    p.process(long_rows(1..=10).join("\r\n").as_bytes());
    p.set_size(4, 40);
    let mut again = long_rows(5..=10);
    again[0] = again[0].split_off(6);
    rewrite(&mut p, &again);
    assert_eq!(squeezed(&mut p), whole);
    let rows = all_rows(&mut p);
    assert_eq!(rows[4], ("row05-".into(), false));
    assert_eq!(rows[5].0, "abcdefghijklmnopqrstuvwxyz");

    // 画面の側: row07 の途中から。全角の途中では切れない。
    let mut p = merging(6, 40);
    let mut lines = long_rows(1..=10);
    lines[6] = "日本語の文字0123456789abcdefghijklmn".into();
    p.process(lines.join("\r\n").as_bytes());
    p.set_size(7, 40);
    let mut again = lines[6..].to_vec();
    again[0] = again[0].chars().skip(2).collect();
    rewrite(&mut p, &again);
    assert_eq!(squeezed(&mut p), lines.concat());
    assert_eq!(all_rows(&mut p)[6], ("日本".into(), false));
    assert_no_wide_in_last_column(&mut p);

    // 折り返しの 2 行目から。前の行の「続く」の印は下りる。
    let mut p = merging(6, 40);
    let wrapped = format!("{}0123456789ABCDEFGHIJKLMNOP", "x".repeat(40));
    p.process(format!("{}\r\n{wrapped}\r\n", long_rows(1..=5).join("\r\n")).as_bytes());
    p.process(long_rows(6..=8).join("\r\n").as_bytes());
    p.set_size(4, 40);
    let mut again = vec![wrapped[40..].to_string()];
    again.extend(long_rows(6..=8));
    p.set_size(3, 40);
    rewrite(&mut p, &again);
    assert_eq!(count(&squeezed(&mut p), &wrapped), 1);
    assert_eq!(all_rows(&mut p)[5], ("x".repeat(40), false));
}

/// 同じ行が続く出力は、減りも増えもしない。
#[test]
fn merging_leaves_repeated_output_alone() {
    let same = "the same line of output, again and again";
    for (from, to) in [
        ((10, 60), (10, 45)),
        ((10, 60), (6, 60)),
        ((6, 60), (12, 80)),
    ] {
        for before in [0, 5, 50] {
            let mut p = merging(from.0, from.1);
            p.process(format!("{same}\r\n").repeat(before).as_bytes());
            p.set_size(to.0, to.1);
            for _ in 0..50 {
                p.process(format!("\x1b[?2026h{same}\r\n\x1b[?2026l").as_bytes());
            }
            let n = count(&squeezed(&mut p), &same.replace(' ', ""));
            assert_eq!(n, before + 50, "{from:?} -> {to:?}");
        }
    }
}

/// ふつうの続きの出力・入力で画面の頭が変わっても、書き直しと取り違えない。
#[test]
fn merging_leaves_normal_output_alone() {
    for size in [(6, 40), (12, 40), (8, 33), (8, 70)] {
        let mut p = merging(8, 40);
        p.process(long_rows(1..=20).join("\r\n").as_bytes());
        p.set_size(size.0, size.1);
        conpty_repaint(&mut p);
        let generation = p.screen().reset_generation();
        for i in 21..=27 {
            p.process(format!("\x1b[?2026h\r\n{}\x1b[?2026l", long_row(i)).as_bytes());
        }
        p.process(b"\x1b[?25l\r\n> typed\x1b[?25h");
        let expected = format!("{}>typed", long_rows(1..=27).concat());
        assert_eq!(squeezed(&mut p), expected, "{size:?}");
        assert_eq!(p.screen().reset_generation(), generation, "{size:?}");
    }
}

/// 履歴の途中と頭だけ同じで、そのあとが違うときは、落とさない。
#[test]
fn merging_drops_nothing_unless_all_of_it_is_written_again() {
    let mut p = merging(6, 40);
    p.process(long_rows(1..=10).join("\r\n").as_bytes());
    p.set_size(4, 40);
    let mut again = long_rows(5..=10);
    again[1] = "something else, not in the scrollback".into();
    rewrite(&mut p, &again);
    let all = squeezed(&mut p);
    for i in 1..=6 {
        assert!(all.contains(&long_row(i)), "{i}");
    }
}

/// `?2026h` 〜 `?2026l` の途中 (消し終わって、まだ書いていない) では判定しない。
#[test]
fn merging_waits_for_the_end_of_the_frame() {
    let mut p = merging(6, 40);
    p.process(long_rows(1..=10).join("\r\n").as_bytes());
    p.set_size(7, 40);
    let before = p.screen().scrollback_rows();
    p.process(b"\x1b[?2026h\x1b[H\x1b[2K");
    p.process(format!("\x1b[H{}\x1b[K", long_row(8)).as_bytes());
    p.process(b"\x1b[?25h");
    assert_eq!(p.screen().scrollback_rows(), before);
    p.process(format!("\r\n{}\x1b[K\r\n{}\x1b[K", long_row(9), long_row(10)).as_bytes());
    p.process("\r\n\x1b[K".repeat(4).as_bytes());
    p.process(b"\x1b[?2026l");
    assert_eq!(texts(&mut p), long_rows(1..=10));
    assert_eq!(p.screen().scrollback_rows(), 7);

    // カーソルを隠して描く形 (Windows 付属の conhost) は ?25h が終わり。
    let mut p = merging(6, 40);
    p.process(long_rows(1..=10).join("\r\n").as_bytes());
    p.set_size(4, 40);
    p.process(b"\x1b[?2026h\x1b[?2026l\x1b[?25l\x1b[H");
    p.process(long_rows(5..=10).join("\x1b[K\r\n").as_bytes());
    assert_eq!(p.screen().scrollback_rows(), 8);
    p.process(b"\x1b[?25h");
    assert_eq!(texts(&mut p), long_rows(1..=10));
}

/// 書き直しでない合図が来たら、そこでやめる。
#[test]
fn merging_stops_after_a_clear_or_a_switch() {
    for stop in [
        "\x1b[2J",
        "\x1b[3J",
        "\x1b[J",
        "\x1b[?1049h\x1b[?1049l",
        "\x1b[?47h\x1b[?47l",
    ] {
        let mut p = merging(6, 40);
        p.process(long_rows(1..=10).join("\r\n").as_bytes());
        p.set_size(4, 40);
        p.process(stop.as_bytes());
        rewrite(&mut p, &long_rows(5..=10));
        assert_eq!(p.screen().scrollback_rows(), 8, "{stop:?}");
    }
    // ESC c のあとも、次の大きさの変更からはまた効く。
    let mut p = merging(6, 40);
    p.process(long_rows(1..=10).join("\r\n").as_bytes());
    p.set_size(4, 40);
    p.process(b"\x1bc");
    p.process(long_rows(1..=10).join("\r\n").as_bytes());
    p.process(b"\x1b[?25h");
    assert_eq!(texts(&mut p), long_rows(1..=10));
    p.set_size(3, 40);
    rewrite(&mut p, &long_rows(5..=10));
    assert_eq!(texts(&mut p), long_rows(1..=10));
}

/// 判定は大きさを変えたあとの 8 回まで。
#[test]
fn merging_gives_up_after_eight_frames() {
    for (frames, merged) in [(7, true), (8, false)] {
        let mut p = merging(6, 40);
        p.process(long_rows(1..=10).join("\r\n").as_bytes());
        p.set_size(4, 40);
        for _ in 0..frames {
            p.process(b"\x1b[?2026h\x1b[?2026l");
        }
        rewrite(&mut p, &long_rows(5..=10));
        assert_eq!(texts(&mut p) == long_rows(1..=10), merged, "{frames}");
    }
}

/// 印のあとに流れた行が画面の 4 倍を超えたら、もう書き直しではない。
#[test]
fn merging_gives_up_after_four_screens_of_output() {
    let mut p = merging(6, 40);
    p.process(long_rows(1..=10).join("\r\n").as_bytes());
    p.set_size(7, 40);
    // row05〜row07 が上書きで消えるが、1 つのフレームで 4 画面より多く流れた。
    rewrite(&mut p, &long_rows(8..=45));
    assert!(!squeezed(&mut p).contains(&long_row(7)));
    assert_eq!(p.screen().scrollback_rows(), 4 + 31);
}

/// さかのぼって見ている間は、一番上の行が動かない。
#[test]
fn merging_keeps_the_top_row_of_a_scrolled_view() {
    for (rows, again) in [(4, 5..=10), (7, 8..=10), (7, 8..=18)] {
        for back in 1..=8 {
            let mut p = merging(6, 40);
            p.process(long_rows(1..=10).join("\r\n").as_bytes());
            p.set_size(rows, 40);
            p.set_scrollback(back);
            if p.screen().scrollback() < back {
                continue;
            }
            let top = row_text(p.screen(), 0);
            rewrite(&mut p, &long_rows(again.clone()));
            let last = *again.end();
            let now = row_text(p.screen(), 0);
            if rows == 4 && top > long_row(4) {
                // 落とした範囲の中を見ていたら、書き直しの頭へ寄せる。
                assert_eq!(now, long_row(5), "{rows} {back}");
            } else {
                assert_eq!(now, top, "{rows} {back}");
            }
            assert_eq!(texts(&mut p), long_rows(1..=last), "{rows} {back}");
            let s = p.screen();
            assert!(s.scrollback() <= s.scrollback_rows());
            assert!(s.total_scrolled_off() >= s.scrollback_rows() as u64);
        }
    }
}

/// 履歴が上限まで埋まっていても数は崩れず、印より前まで押し出されたらやめる。
#[test]
fn merging_with_a_full_scrollback() {
    for limit in [1, 3, 5, 6, 8] {
        for (rows, again) in [(4, 15..=20), (8, 18..=20), (8, 18..=29)] {
            let mut p = vt100::Parser::new(6, 40, limit);
            p.set_merge_repaints(true);
            p.process(long_rows(1..=20).join("\r\n").as_bytes());
            p.set_size(rows, 40);
            p.set_scrollback(2);
            rewrite(&mut p, &long_rows(again.clone()));
            let s = p.screen();
            assert!(s.scrollback_rows() <= limit, "{limit} {again:?}");
            assert!(s.scrollback() <= s.scrollback_rows());
            assert!(s.total_scrolled_off() >= s.scrollback_rows() as u64);
            // 残っている分は、新しいほうから順に抜けなく並ぶ。
            // (row15 がもう押し出されていると、頭が見つからず重なりが残る)
            if limit < 5 && *again.start() == 15 {
                continue;
            }
            let rows = texts(&mut p);
            let last = *again.end();
            let expected = long_rows(last + 1 - rows.len()..=last);
            assert_eq!(rows, expected, "{limit} {again:?}");
        }
    }
}

/// 大きさの変更が続けて来て、書き直しが最後の 1 回だけでも、途中で来ても、消えない。
#[test]
fn merging_survives_resizes_in_a_row() {
    let wrap = |i: usize, cols: u16| -> Vec<String> {
        let cells: Vec<char> = long_row(i).chars().collect();
        cells
            .chunks(usize::from(cols))
            .map(|c| c.iter().collect())
            .collect()
    };
    for late in [false, true] {
        let mut p = merging(8, 40);
        p.process(long_rows(1..=20).join("\r\n").as_bytes());
        for (rows, cols) in [(8, 30), (5, 25), (9, 40), (12, 40), (4, 28)] {
            p.set_size(rows, cols);
            if late {
                // 前の大きさで書いた物が、次の大きさになってから届く。
                let rows: Vec<String> = (15..=20).flat_map(|i| wrap(i, cols)).collect();
                rewrite(&mut p, &rows);
            }
        }
        let rows: Vec<String> = (17..=20).flat_map(|i| wrap(i, 28)).collect();
        rewrite(&mut p, &rows);
        let all = squeezed(&mut p);
        for i in 1..=20 {
            assert!(all.contains(&long_row(i)), "late {late} {i}");
        }
    }
}

/// Claude Code のまね。出した行を全部覚えていて、大きさが変わると末尾だけ書き直す。
struct Chat {
    lines: Vec<Line>,
}

enum Line {
    /// 番号つきの、長さのばらばらな行。
    Text(String),
    /// 番号と、幅いっぱいの罫線。書き直すと長さが変わる。
    Rule(String),
    /// どれも同じ行。
    Same,
}

const SAME: &str = "the same line of output, again and again";

impl Chat {
    fn rows(line: &Line, cols: u16) -> Vec<String> {
        match line {
            Line::Text(text) => fold(text, cols),
            Line::Rule(no) => fold(&format!("{no:─<0$}", usize::from(cols)), cols * 2),
            Line::Same => fold(SAME, cols),
        }
    }

    /// 行を 1 本足して、入力欄の上に出す。
    fn say(&mut self, p: &mut vt100::Parser, line: Line) {
        let rows = Self::rows(&line, p.screen().size().1).join("\r\n");
        p.process(format!("\x1b[?2026h\r\x1b[K{rows}\r\n> \x1b[?2026l").as_bytes());
        self.lines.push(line);
    }

    /// 今の幅で折り直した末尾。画面の高さより `extra` 行多い (負なら少ない)。
    fn tail(&self, size: (u16, u16), extra: i64) -> Vec<String> {
        let mut rows: Vec<String> = self
            .lines
            .iter()
            .flat_map(|l| Self::rows(l, size.1))
            .chain(["> ".into()])
            .collect();
        let want = (i64::from(size.0) + extra).max(2) as usize;
        rows.split_off(rows.len().saturating_sub(want))
    }

    /// (消えた行の数, 余分に出た行の数)
    fn check(&self, p: &mut vt100::Parser) -> (usize, usize) {
        let all = squeezed(p);
        let same = self.lines.iter().filter(|l| matches!(l, Line::Same));
        let mut found = vec![(count(&all, &SAME.replace(' ', "")), same.count())];
        for (i, line) in self.lines.iter().enumerate() {
            if !matches!(line, Line::Same) {
                found.push((count(&all, &format!("<{i:04}>")), 1));
            }
        }
        found.iter().fold((0, 0), |(lost, twice), (n, want)| {
            (
                lost + want.saturating_sub(*n),
                twice + n.saturating_sub(*want),
            )
        })
    }
}

/// `line` を `cols` 桁で折る (全角は 2 桁。最終列に半分だけは置かない)。
fn fold(line: &str, cols: u16) -> Vec<String> {
    let mut rows = vec![String::new()];
    let mut used = 0;
    for c in line.chars() {
        let width = if c > '\u{ff}' { 2 } else { 1 };
        if used + width > cols {
            rows.push(String::new());
            used = 0;
        }
        rows.last_mut().unwrap().push(c);
        used += width;
    }
    rows
}

/// 行を出す → 大きさを変える → 末尾を書き直す、を繰り返す。(消えた行, 余分に出た行)
/// の、書き直しのたびに数えた合計を返す。`line(番号, 乱数)` が次に出す行を決める。
fn random_chats(merge: bool, line: impl Fn(usize, &mut Rng) -> Line) -> (usize, usize) {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut total = (0, 0);
    for _ in 0..60 {
        let mut p = vt100::Parser::new(12, 60, 100_000);
        p.set_merge_repaints(merge);
        let mut chat = Chat { lines: vec![] };
        for _ in 0..12 {
            for _ in 0..rng.below(12) {
                let line = line(chat.lines.len(), &mut rng);
                chat.say(&mut p, line);
            }
            let size = (8 + rng.below(25) as u16, 30 + rng.below(70) as u16);
            if size == p.screen().size() {
                continue; // 大きさが同じなら Claude Code も書き直さない
            }
            p.set_scrollback(rng.below(3) as usize * 4);
            p.set_size(size.0, size.1);
            if rng.below(2) == 0 {
                conpty_repaint(&mut p);
            }
            let extra = match rng.below(4) {
                0 => rng.below(40) as i64,
                _ => rng.below(5) as i64 - 4,
            };
            let rows = chat.tail(size, extra);
            if rng.below(2) == 0 {
                rewrite(&mut p, &rows);
            } else {
                // Windows 付属の conhost: 合図は空で先に届き、中身はあとから。
                p.process(b"\x1b[?2026h\x1b[?2026l\x1b[?25l\x1b[H");
                p.process(format!("{}\x1b[K", rows.join("\x1b[K\r\n")).as_bytes());
                let (y, _) = p.screen().cursor_position();
                for y in y + 1..size.0 {
                    p.process(format!("\x1b[{};1H\x1b[K", y + 1).as_bytes());
                }
                p.process(format!("\x1b[{};3H\x1b[?25h", y + 1).as_bytes());
            }
            let (lost, twice) = chat.check(&mut p);
            total = (total.0 + lost, total.1 + twice);
            if merge && lost + twice == 0 && !chat.lines.iter().any(|l| matches!(l, Line::Rule(_)))
            {
                // 数だけでなく、順番も中身もそろう。
                let all = chat.tail(size, i64::from(u16::MAX)).concat();
                assert_eq!(squeezed(&mut p), all.replace(' ', ""));
            }
            let s = p.screen();
            assert!(s.total_scrolled_off() >= s.scrollback_rows() as u64);
            assert!(s.scrollback() <= s.scrollback_rows());
        }
    }
    total
}

/// 何も消えず、2 回出る行も無い。
#[test]
fn merging_loses_nothing_in_random_chats() {
    let line = |i: usize, rng: &mut Rng| Line::Text(format!("<{i:04}>{}", rng.line(120)));
    let (off, on) = (random_chats(false, line), random_chats(true, line));
    println!("text: (lost, twice) {off:?} -> {on:?}");
    assert!(
        off.0 > 0 && off.1 > 0,
        "前提: スイッチなしでは消えるし重なる"
    );
    assert_eq!(on, (0, 0));
}

/// 同じ行が混ざっていたり、罫線の長さが変わったりすると、重なりは残ることがある。
/// それでも何も消えず、重なりはスイッチなしより少ない。
#[test]
fn merging_loses_nothing_when_rows_repeat_or_change() {
    let same = |i: usize, rng: &mut Rng| match rng.below(2) {
        0 => Line::Same,
        _ => Line::Text(format!("<{i:04}>{}", rng.line(120))),
    };
    let rules = |i: usize, rng: &mut Rng| match rng.below(4) {
        0 => Line::Rule(format!("<{i:04}>")),
        _ => Line::Text(format!("<{i:04}>{}", rng.line(120))),
    };
    for (what, off, on) in [
        ("same", random_chats(false, same), random_chats(true, same)),
        (
            "rules",
            random_chats(false, rules),
            random_chats(true, rules),
        ),
    ] {
        println!("{what}: (lost, twice) {off:?} -> {on:?}");
        assert_eq!(on.0, 0, "{what}");
        assert!(on.1 < off.1, "{what}");
    }
}

/// 画面の一番上と同じ行が下にもあって、書き直しがそこから始まる。
#[test]
fn merging_keeps_rows_between_two_equal_rows() {
    let mut lines = long_rows(1..=10);
    lines[4] = SAME.into();
    lines[7] = SAME.into();
    let mut p = merging(6, 40);
    p.process(lines.join("\r\n").as_bytes());
    p.set_size(8, 40);
    assert_eq!(row_text(p.screen(), 0), SAME);
    rewrite(&mut p, &lines[7..]);
    assert_eq!(texts(&mut p), lines);
}

/// 書き直しの頭がどこにも無い・2 か所にあるときは、何も変えない (今までと同じ結果)。
/// 前の画面を丸ごと履歴へ入れる案は、乱数で比べて採らなかった: 頭が分からないときの
/// 重なりが 2 倍になり、起動時の枠だけの短い会話でも 1 画面ぶん増える。
#[test]
fn merging_changes_nothing_when_the_place_is_unknown() {
    let banner = |cols: usize| {
        vec![
            format!("╭{}╮", "─".repeat(cols - 2)),
            format!("│ hello{}│", " ".repeat(cols - 8)),
            format!("╰{}╯", "─".repeat(cols - 2)),
        ]
    };
    for first in [
        vec!["not seen before, nowhere at all".to_string()],
        banner(38),
    ] {
        let run = |merge: bool| {
            let mut p = vt100::Parser::new(12, 50, 100);
            p.set_merge_repaints(merge);
            p.process(banner(50).join("\r\n").as_bytes());
            p.process(format!("\r\n{}", long_rows(1..=5).join("\r\n")).as_bytes());
            p.set_size(12, 38);
            let mut again = first.clone();
            again.extend(long_rows(1..=5));
            rewrite(&mut p, &again);
            state(&mut p)
        };
        assert_eq!(run(true), run(false));
    }
}

/// 1 回の判定にかかる時間。
/// `cargo test --release --test vt100_reflow -- --ignored merge_perf --nocapture`
#[test]
#[ignore = "時間を測るだけ (release で動かす)"]
fn merge_perf() {
    let text = "日本語の文字と ascii の混ざった行。".repeat(4);
    let lines: Vec<String> = (0..2100).map(|i| format!("{i:04}{text}")).collect();
    for start in [2040, 2062, 2080] {
        let mut times = vec![];
        for _ in 0..50 {
            let mut p = merging(40, 140);
            p.process(lines.join("\r\n").as_bytes());
            p.set_size(39, 139);
            p.process(b"\x1b[?2026h\x1b[H");
            p.process(lines[start..].join("\x1b[K\r\n").as_bytes());
            p.process(b"\x1b[K");
            let t = std::time::Instant::now();
            p.process(b"\x1b[?2026l");
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_by(f64::total_cmp);
        println!(
            "from {start}: median {:.3} ms, max {:.3} ms",
            times[25], times[49]
        );
    }
}

/// [`without_the_switch_nothing_changes`] の値。`set_merge_repaints` が入る前の版で取った。
const BEFORE_MERGING: [u64; 7] = [
    10254372585478161961,
    8562217644307464002,
    12246025635667857350,
    9848760821893922926,
    171067108425624694,
    12474614998461249867,
    4579907276389253614,
];
