pub mod cursor;
pub mod theme;

use std::collections::HashMap;
use std::path::Path;

use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction as LDir, Layout as LLayout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Widget};
use ratatui::Frame;

use crate::app::{
    float_in_strip, folder_title, shown_tab_name, tab_group, tab_group_enabled, App,
    Rect as AppRect, TabGroup,
};
use crate::claude::usage::{UsageLabel, UsageLevel};
use crate::pane::grid::{Layout, SplitDir};
use crate::pane::status::{status_marker, ClaudeStatus};
use crate::pane::PaneId;
use crate::sidebar::sessions::{self, Row as SessionRow, SessionSpec};
use crate::sidebar::{
    claude_ctx, effective_width, filetree, panelist, sessions_shown, sidebar_shown, Section,
};

#[allow(clippy::too_many_arguments)]
pub fn draw(
    app: &App,
    frame: &mut Frame<'_>,
    pane_rects: &mut HashMap<PaneId, AppRect>,
    sidebar_file_rect: &mut Option<AppRect>,
    tab_rects: &mut Vec<(AppRect, usize)>,
    menu_rect: &mut Option<AppRect>,
    sessions_rect: &mut Option<AppRect>,
    group_rects: &mut Vec<(AppRect, String)>,
    sidebar_border: &mut Option<AppRect>,
) {
    let size = frame.area();
    let theme = theme::default_theme();
    // 一覧を出しているか (= 並び順) を描画の外でも同じに決めるため、幅を覚える。
    app.sidebar.term_w.set(size.width);

    // セッション一覧 (Sessions の節) は窓が狭いと閉じた扱い (タブバーに戻す)。
    let shown = sidebar_shown(app.sidebar.visible, app.sidebar.active, size.width);
    let sessions = sessions_shown(app.sidebar.visible, app.sidebar.active, size.width);
    // サイドバーの幅は覚えた幅 (右の枠線のドラッグで変わる) を窓に合わせて詰めたもの。
    let sidebar_w = effective_width(app.sidebar.width, size.width);
    let cols = if shown {
        vec![Constraint::Length(sidebar_w), Constraint::Min(10)]
    } else {
        vec![Constraint::Min(10)]
    };
    let chunks = LLayout::default()
        .direction(LDir::Horizontal)
        .constraints(cols)
        .split(size);

    let (sidebar_area, main_area) = if shown {
        (Some(chunks[0]), chunks[1])
    } else {
        (None, chunks[0])
    };

    // タブの当たり判定は、タブバーかセッション一覧のどちらか描いた方が入れる。
    tab_rects.clear();
    group_rects.clear();
    *sidebar_file_rect = None;
    *sessions_rect = None;
    *sidebar_border = sidebar_area.map(border_column);
    if let Some(area) = sidebar_area {
        draw_sidebar(
            app,
            frame,
            area,
            &theme,
            sidebar_file_rect,
            tab_rects,
            sessions_rect,
            group_rects,
        );
    }

    // 一覧を出しているあいだはタブバーを描かず、その 1 行をペインへ返す。
    let (tabbar_area, panes_area, status_area) = main_layout(main_area, !sessions);
    if !sessions {
        draw_tabbar(app, frame, tabbar_area, &theme, tab_rects);
    }
    draw_panes(app, frame, panes_area, pane_rects, &theme);
    draw_statusbar(app, frame, status_area, &theme);

    // サイドバーの右の枠線を引いている最中: ポインタの桁にガイドの縦線を、
    // サイドバーの上から下まで重ねる (幅は離したときに変わる)。メニューよりは下。
    if let (Some(rs), Some(border)) = (app.sidebar_resize, *sidebar_border) {
        draw_resize_guide(frame.buffer_mut(), rs.pointer_x, border, &theme);
    }

    // コンテキストメニューは最後に描いて最前面に重ねる。実際に描いた矩形を
    // イベント側へ返し、マウスヒットテストは常に「画面に出ているもの」と
    // 一致させる (sidebar_file_rect と同じパターン)。
    *menu_rect = None;
    if let Some(menu) = &app.context_menu {
        *menu_rect = Some(draw_context_menu(menu, frame, size, &theme));
    }
}

/// 純粋: サイドバーの矩形の右の枠線 (1 桁・上から下まで)。押して引くと幅を変える。
fn border_column(area: Rect) -> AppRect {
    AppRect {
        x: i32::from(area.x) + i32::from(area.width) - 1,
        y: i32::from(area.y),
        w: 1,
        h: i32::from(area.height),
    }
}

/// サイドバーの幅を変えるガイドの縦線 (オレンジ = Claude のペインの枠と同じ
/// `theme.border_claude` の `│`) を、桁
/// `pointer_x` (窓の中に収める) に `border` と同じ上下の範囲で重ねる。左隣が
/// 2 桁の文字なら、縦線が隠れないようにその文字を空白に替える。
fn draw_resize_guide(buf: &mut Buffer, pointer_x: i32, border: AppRect, theme: &theme::Theme) {
    let area = buf.area;
    if area.width == 0 || area.height == 0 {
        return;
    }
    let x = pointer_x.clamp(
        i32::from(area.x),
        i32::from(area.x) + i32::from(area.width) - 1,
    ) as u16;
    let top = border.y.max(i32::from(area.y)) as u16;
    let bottom = (border.y + border.h).min(i32::from(area.y) + i32::from(area.height)) as u16;
    for y in top..bottom {
        if x > area.x {
            if let Some(left) = buf.cell_mut((x - 1, y)) {
                if Span::raw(left.symbol()).width() > 1 {
                    left.set_symbol(" ");
                }
            }
        }
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.set_symbol("│").set_style(theme.border_claude);
        }
    }
}

/// 純粋: メイン列 (サイドバーの右) の縦割り。上から タブバー 1 行 /
/// ペイン領域 (残り全部) / ステータスバー 2 行。返り値は
/// (タブバー, ペイン領域, ステータスバー)。タブバーとペインの間に空き行は
/// 入れない (v0.1.16 で 1 行空けたが、本人の判断で v0.1.18 に撤回)。
/// `tabbar = false` (左にセッション一覧を出している) ならタブバーは 0 行で、
/// その 1 行もペインに回す。
fn main_layout(area: Rect, tabbar: bool) -> (Rect, Rect, Rect) {
    let vert = LLayout::default()
        .direction(LDir::Vertical)
        .constraints([
            Constraint::Length(u16::from(tabbar)),
            Constraint::Min(3),
            Constraint::Length(2),
        ])
        .split(area);
    (vert[0], vert[1], vert[2])
}

/// クリックセル (ax, ay) を基準に、端末 (term_w × term_h) 内へ必ず収まる
/// メニュー矩形を返す純粋関数。幅は「最大ラベル表示幅 + 左右パディング 2
/// と枠 2」、高さは「項目数 + 枠 2」。基本はクリック直下 (ay+1) に出し、
/// 右端はクランプ、下に入らなければクリックの上へ反転、それも入らない極小
/// 端末では下端寄せする。返り値は常に端末内 (ratatui の範囲外描画を防ぐ)。
fn context_menu_rect(
    ax: u16,
    ay: u16,
    n_items: u16,
    max_label_w: u16,
    term_w: u16,
    term_h: u16,
) -> Rect {
    // アンカーはまず端末内へクランプする。メニュー表示中に端末が縮むと、
    // 保存されたアンカーが新しい端末サイズの外を指し得る。そのまま flip 計算
    // (ay - h) すると端末外の矩形になり ratatui の描画が範囲外パニックする。
    let ax = ax.min(term_w.saturating_sub(1));
    let ay = ay.min(term_h.saturating_sub(1));
    let w = (max_label_w + 4).min(term_w);
    let h = (n_items + 2).min(term_h);
    let x = if ax + w <= term_w {
        ax
    } else {
        term_w.saturating_sub(w)
    };
    let y = if ay + 1 + h <= term_h {
        ay + 1
    } else if ay >= h {
        ay - h
    } else {
        term_h.saturating_sub(h)
    };
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

/// コンテキストメニューを最前面に描き、実際に使った矩形 (枠込み) を返す。
fn draw_context_menu(
    menu: &crate::app::ContextMenu,
    frame: &mut Frame<'_>,
    term: Rect,
    theme: &theme::Theme,
) -> AppRect {
    let max_label_w = menu
        .items
        .iter()
        .map(|i| Span::raw(i.label.as_ref()).width() as u16)
        .max()
        .unwrap_or(0);
    let rect = context_menu_rect(
        menu.anchor.0,
        menu.anchor.1,
        menu.items.len() as u16,
        max_label_w,
        term.width,
        term.height,
    );

    let inner_w = rect.width.saturating_sub(2) as usize;
    let lines: Vec<Line<'_>> = menu
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            // ハイライト帯が行全域に伸びるよう内側幅までスペースで埋める。
            let text = format!(" {}", item.label);
            let pad = inner_w.saturating_sub(Span::raw(text.as_str()).width());
            let padded = format!("{}{}", text, " ".repeat(pad));
            let style = if !item.enabled {
                theme.menu_disabled
            } else if i == menu.highlighted {
                theme.menu_highlight
            } else {
                Style::default()
            };
            Line::from(Span::styled(padded, style))
        })
        .collect();

    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(theme.border_focused),
        ),
        rect,
    );

    AppRect {
        x: rect.x as i32,
        y: rect.y as i32,
        w: rect.width as i32,
        h: rect.height as i32,
    }
}

fn draw_tabbar(
    app: &App,
    frame: &mut Frame<'_>,
    area: Rect,
    theme: &theme::Theme,
    tab_rects: &mut Vec<(AppRect, usize)>,
) {
    tab_rects.clear();
    let now = std::time::Instant::now();
    let area_end = area.x.saturating_add(area.width);
    let grouping = tab_group_enabled();
    // 緑が続いているタブは右へ小さく寄せ、保留 (Alt+C) のタブはさらに右へ
    // 小さく置く (並べる順 = App::tab_order)。組の境ごとに仕切りを 1 本入れる。
    // 1 回目: タブごとの材料を集めて並べ方を決める (入らなければ名前を縮める)。
    let order = app.tab_order();
    let specs: Vec<TabSpec> = order
        .iter()
        .map(|&i| {
            let tab = &app.tabs[i];
            let active = i == app.active_tab;
            // タブの状態色 = 配下全ペインの畳み込み。タスク名はフォーカスペインのもの。
            // マーカー絵文字は claude ペインを含むタブだけに出す
            // (shell のみのタブに 🟨 が付くと紛らわしい)。
            // 保留のタブは状態を出さず、保留のマーカーに固定する。
            let (has_claude, status) = app.tab_status(tab);
            TabSpec {
                number: i + 1,
                // 並びを変えない設定 (CCNEST_TAB_GROUP=off) では緑のタブを寄せない。
                // 保留はその場で小さく出す (仕切りは入れない)。
                group: tab_group(tab.held, grouping && tab.parked),
                active,
                marker: tab_marker(tab.held, has_claude, status),
                title: &tab.title,
                // 手で付けた名前 (ダブルクリック / Alt+F) があれば、タスク名より優先。
                task: shown_tab_name(
                    tab.user_title.as_deref(),
                    app.panes.get(&tab.focused).and_then(|p| p.task.as_deref()),
                ),
                renaming: if active {
                    app.renaming_tab.as_deref()
                } else {
                    None
                },
            }
        })
        .collect();
    let row = layout_tab_row(&specs, area.width as usize, grouping);
    // 2 回目: 決めた位置に描く。
    let mut items: Vec<TabItem> = Vec::with_capacity(app.tabs.len());
    for (k, &i) in order.iter().enumerate() {
        let tab = &app.tabs[i];
        let active = i == app.active_tab;
        let base = if active {
            theme.tab_active
        } else if tab.held {
            theme.tab_held
        } else {
            theme.tab_inactive
        };
        // 状態はマーカー絵文字だけで出す。タブ名の文字色は変えない
        // (ユーザー決定 2026-11-08: 色のパターンを減らす)。
        // 名前の入力を始めた直後 (まだ何も打っていない) は、今の名前が丸ごと
        // 選ばれている = 打てば置き換わることを、選択色の帯で見せる。
        let style = if specs[k].renaming.is_some() && app.rename_fresh {
            theme.tab_rename_selected
        } else {
            base
        };
        // 右へ寄せたタブ・保留のタブは「マーカー + 番号」だけ。前面のタブは
        // 寄せた位置のまま名前つきで出す (クリックした瞬間に位置を動かさない)。
        let label = row.labels[k].clone();
        let width = width_of(&label) as u16;
        let abs_x = area.x.saturating_add(row.xs[k]);
        if abs_x < area_end {
            let visible_w = area_end.saturating_sub(abs_x).min(width);
            tab_rects.push((
                AppRect {
                    x: abs_x as i32,
                    y: area.y as i32,
                    w: visible_w as i32,
                    h: 1,
                },
                i,
            ));
        }
        items.push(TabItem {
            label,
            style,
            x: abs_x as i32,
            // 並べ替えで押しのけられた／離されて収まる途中のタブは、定位置から
            // ずらして描く (時間とともに 0 へ)。当たり判定の矩形は定位置のまま。
            offset: tab.slide.map_or(0, |s| s.offset_at(now)),
        });
    }
    for x in row.dividers {
        put_tab_label(
            frame.buffer_mut(),
            area,
            area.x.saturating_add(x) as i32,
            TAB_GROUP_DIVIDER,
            theme.hint,
        );
    }
    // 引いているタブはポインタの位置に浮かせて最後に重ねる (定位置は空けておく)。
    // items は並べる順なので、タブ番号を items の位置に直す。
    let floating = app
        .tab_drag
        .filter(|d| d.floating)
        .and_then(|d| float_in_strip(tab_rects, &d).map(|(fx, _)| (d.idx, fx)))
        .and_then(|(idx, fx)| order.iter().position(|t| *t == idx).map(|p| (p, fx)));
    render_tab_items(
        frame.buffer_mut(),
        area,
        &items,
        floating,
        theme.tab_floating,
    );
}

/// タブバーに描く 1 枚ぶん。`x` は並び順どおりの定位置 (画面の絶対桁)、
/// `offset` はすべりの途中のずれ (0 = 定位置)。
struct TabItem {
    label: String,
    style: Style,
    x: i32,
    offset: i32,
}

/// タブを 1 枚ずつ `x + offset` に描く。`floating = (index, x)` のタブは定位置を
/// 空けたまま、最後に `floating_style` で `x` へ重ねる (ほかのタブの上に浮く)。
fn render_tab_items(
    buf: &mut Buffer,
    area: Rect,
    items: &[TabItem],
    floating: Option<(usize, i32)>,
    floating_style: Style,
) {
    let lifted = floating.filter(|(f, _)| *f < items.len());
    for (i, it) in items.iter().enumerate() {
        if lifted.is_some_and(|(f, _)| f == i) {
            continue;
        }
        put_tab_label(buf, area, it.x + it.offset, &it.label, it.style);
    }
    if let Some((f, fx)) = lifted {
        put_tab_label(buf, area, fx, &items[f].label, floating_style);
    }
}

/// ラベルを `area` の行の桁 `x` から描く (左は `area.x` で止め、右ははみ出た分を切る)。
/// すでに描かれた文字の上に重ねてよい。
fn put_tab_label(buf: &mut Buffer, area: Rect, x: i32, label: &str, style: Style) {
    let end = area.x as i32 + area.width as i32;
    let x = x.max(area.x as i32);
    if area.height == 0 || x >= end {
        return;
    }
    let (xu, y) = (x as u16, area.y);
    // 重ねる左端が全角 (絵文字) の 2 桁目に当たるときは、その文字を空白に戻す。
    // 残すと端末は 2 桁ぶん描いてしまい、重ねたラベルの 1 桁目が出ない。
    if xu > area.x {
        let left = &mut buf[(xu - 1, y)];
        if width_of(left.symbol()) > 1 {
            left.set_symbol(" ");
        }
    }
    buf.set_stringn(xu, y, label, (end - x) as usize, style);
}

/// ステータスバー 1 行目のセグメント区切り (表示幅 3 桁)。
const STATUS_SEP: &str = " │ ";
const STATUS_SEP_W: usize = 3;
/// cwd をこの幅未満までしか残せないなら、いっそ丸ごと落とす。
const MIN_CWD_WIDTH: usize = 10;
/// ブランチ名をこの幅未満までしか残せないなら、丸ごと落とす。
const MIN_BRANCH_WIDTH: usize = 8;

/// 幅計算済みのステータスバー 1 行目。空文字列 = そのセグメントは出さない。
#[derive(Debug, Default, PartialEq, Eq)]
struct StatusLayout {
    cwd: String,
    model: String,
    /// モデル名の後ろに空白 1 つで付ける effort (`high` など)。途中で切らない。
    effort: String,
    branch: String,
    /// 利用制限 (`5h 42% ⏳2h10m · wk 18% · Fable 7% ⏳2d9h`)。途中で切らない:
    /// 入らなければまず % だけ (`5h 42% · wk 18% · Fable 7%`) に差し替え、
    /// それでも入らなければ丸ごと落とす。
    usage: String,
}

impl StatusLayout {
    /// モデル名と effort をつないだ 1 かたまり (幅の計算用)。
    fn model_block(&self) -> String {
        if self.effort.is_empty() {
            self.model.clone()
        } else {
            format!("{} {}", self.model, self.effort)
        }
    }

    fn segments(&self) -> impl Iterator<Item = (&str, u8)> {
        [
            (self.cwd.as_str(), 0u8),
            (self.model.as_str(), 1),
            (self.branch.as_str(), 2),
            (self.usage.as_str(), 3),
        ]
        .into_iter()
        .filter(|(s, _)| !s.is_empty())
    }
}

pub(crate) fn width_of(s: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(s)
}

/// 末尾を残して先頭を `…` で詰める (パスは末尾のディレクトリ名が重要)。
pub(crate) fn ellipsize_left(s: &str, max: usize) -> String {
    if width_of(s) <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    if max == 1 {
        return "…".to_string();
    }
    let budget = max - 1;
    let mut tail: Vec<char> = Vec::new();
    let mut w = 0;
    for ch in s.chars().rev() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw > budget {
            break;
        }
        w += cw;
        tail.push(ch);
    }
    let mut out = String::from("…");
    out.extend(tail.into_iter().rev());
    out
}

/// 先頭を残して末尾を `…` で詰める。
pub(crate) fn ellipsize_right(s: &str, max: usize) -> String {
    if width_of(s) <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    if max == 1 {
        return "…".to_string();
    }
    let budget = max - 1;
    let mut out = String::new();
    let mut w = 0;
    for ch in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw > budget {
            break;
        }
        w += cw;
        out.push(ch);
    }
    out.push('…');
    out
}

fn joined_width(parts: &[&str]) -> usize {
    let live: Vec<&&str> = parts.iter().filter(|s| !s.is_empty()).collect();
    if live.is_empty() {
        return 0;
    }
    live.iter().map(|s| width_of(s)).sum::<usize>() + STATUS_SEP_W * (live.len() - 1)
}

/// 幅 `width` に収まるようセグメントを削る。
///
/// **モデル名を最後まで守る**（cwd は既にタブタイトルにも出ているため）。
/// 削る順は cwd → ブランチ → 利用制限の残り時間 (`usage_full` → `usage_bare`)
/// → effort → 利用制限を丸ごと → モデル。利用制限と effort は途中で切ると
/// 読み違えるので、詰めずに段階ごと差し替える。
fn layout_status(
    cwd: &str,
    model: &str,
    effort: &str,
    branch: &str,
    usage_full: &str,
    usage_bare: &str,
    width: usize,
) -> StatusLayout {
    let mut l = StatusLayout {
        cwd: cwd.to_string(),
        model: model.to_string(),
        effort: effort.to_string(),
        branch: branch.to_string(),
        usage: usage_full.to_string(),
    };
    let fits =
        |l: &StatusLayout| joined_width(&[&l.cwd, &l.model_block(), &l.branch, &l.usage]) <= width;

    if fits(&l) {
        return l;
    }

    // 1) cwd を左から詰める。確保できる幅が足りなければ丸ごと落とす。
    if !l.cwd.is_empty() {
        let others = joined_width(&[&l.model_block(), &l.branch, &l.usage]);
        let sep = if others > 0 { STATUS_SEP_W } else { 0 };
        let avail = width.saturating_sub(others + sep);
        l.cwd = if avail >= MIN_CWD_WIDTH {
            ellipsize_left(&l.cwd, avail)
        } else {
            String::new()
        };
        if fits(&l) {
            return l;
        }
    }

    // 2) ブランチを右から詰める。
    if !l.branch.is_empty() {
        let others = joined_width(&[&l.cwd, &l.model_block(), &l.usage]);
        let sep = if others > 0 { STATUS_SEP_W } else { 0 };
        let avail = width.saturating_sub(others + sep);
        l.branch = if avail >= MIN_BRANCH_WIDTH {
            ellipsize_right(&l.branch, avail)
        } else {
            String::new()
        };
        if fits(&l) {
            return l;
        }
    }

    // 3) 利用制限の残り時間を落として % だけにする (cwd / ブランチは 1)・2) で
    //    詰めた分のまま。戻して詰め直すより、短い方を優先して残す)。
    if !l.usage.is_empty() && l.usage != usage_bare {
        l.usage = usage_bare.to_string();
        if fits(&l) {
            return l;
        }
    }

    // 4) effort を丸ごと落とす。
    if !l.effort.is_empty() {
        l.effort = String::new();
        if fits(&l) {
            return l;
        }
    }

    // 5) 利用制限を丸ごと落とす。
    if !l.usage.is_empty() {
        l.usage = String::new();
        if fits(&l) {
            return l;
        }
    }

    // 6) 最後の砦。モデル名だけを幅に押し込む。
    StatusLayout {
        model: ellipsize_right(&l.model, width),
        ..StatusLayout::default()
    }
}

/// ステータスバー 1 行目を組み立てる純粋関数。App に触らないので
/// TestBackend で実バッファを検証できる。
fn status_line<'a>(
    cwd: &str,
    model: &str,
    effort: &str,
    branch: &str,
    usage: &UsageLabel,
    width: usize,
    theme: &theme::Theme,
) -> Line<'a> {
    let layout = layout_status(cwd, model, effort, branch, &usage.full, &usage.bare, width);
    let usage_level = usage.level;
    let mut spans: Vec<Span> = Vec::new();
    for (text, kind) in layout.segments() {
        if !spans.is_empty() {
            spans.push(Span::styled(STATUS_SEP, theme.hint));
        }
        let style = match kind {
            1 => theme.status_model,
            2 => theme.status_branch,
            3 => match usage_level {
                UsageLevel::Normal => theme.status_usage,
                UsageLevel::Warn => theme.status_usage_warn,
                UsageLevel::Crit => theme.status_usage_crit,
            },
            _ => theme.hint,
        };
        spans.push(Span::styled(text.to_string(), style));
        if kind == 1 && !layout.effort.is_empty() {
            spans.push(Span::raw(" "));
            spans.push(Span::styled(layout.effort.clone(), theme.status_effort));
        }
    }
    Line::from(spans)
}

/// タブラベルの表示幅上限 (セル)。タスク名が長くてもタブが際限なく
/// 育たないよう抑える。2026-11-15 に 20 → 16 (ユーザー要望「タブの文字を短く」)。
/// 日本語タブ名の目安 (全角 6 文字 = 12 セル) に「NN:」を付けても切れない幅。
const TAB_LABEL_MAX: usize = 16;

/// タブ 1 個のラベル文字列。タスクがあれば「N:短縮タスク」、無ければ従来の
/// タイトル。どちらも `max` セルに `ellipsize_right` (unicode-width ベース)
/// で収める。
fn tab_label(number: usize, title: &str, task: Option<&str>, max: usize) -> String {
    let raw = match task {
        Some(t) => format!("{number}:{t}"),
        None => title.to_string(),
    };
    ellipsize_right(&raw, max)
}

/// 保留 (Alt+C) のタブのマーカー。絵文字ではなく文字の黒丸: 丸の絵文字に灰色は
/// 無く (⚪ 白 / ⚫ 黒)、文字なら `theme.tab_held` の灰色で塗れる。
/// Windows Terminal で 1 桁。
pub const HELD_MARKER: &str = "\u{25cf}";

/// 純粋関数: タブに出すマーカー。保留のタブは状態にかかわらず [`HELD_MARKER`]
/// (もう一度 Alt+C を押すまで灰色のまま)。それ以外は claude ペインを含むタブ
/// だけに状態のマーカーを出す。
fn tab_marker(held: bool, has_claude: bool, status: ClaudeStatus) -> Option<&'static str> {
    if held {
        Some(HELD_MARKER)
    } else {
        has_claude.then(|| status_marker(status))
    }
}

/// 組の境の仕切り (名前つき │ 小さく寄せた緑 │ 保留)。`│` はステータス
/// バーの区切りと同じ字 (Windows Terminal で 1 桁)。
const TAB_GROUP_DIVIDER: &str = "│";
/// 仕切りが取る桁数 (仕切り 1 桁 + 空き 1 桁)。
const TAB_GROUP_DIVIDER_W: u16 = 2;

/// 右へ小さく寄せたタブ・保留のタブのラベル: 「マーカー + 番号」だけ
/// (`🟢3`・`●5`)。名前は出さない。
/// マーカーの無いタブ (起こらないはず: 寄せるのは claude の緑と保留だけ) は番号だけ。
fn tab_label_small(marker: Option<&str>, number: usize) -> String {
    format!("{}{number}", marker.unwrap_or(""))
}

/// タブが多くて 1 行に入らないとき、名前を縮めてよい下限 (セル)。
/// 「12:」+ 全角 1 文字 + 「…」= 6。
const TAB_LABEL_MIN: usize = 6;

/// 名前の上限の決め方の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabFit {
    /// 名前つきタブの名前をこの桁数までに縮める (入るなら [`TAB_LABEL_MAX`])。
    Cap(usize),
    /// [`TAB_LABEL_MIN`] でも入らない: 左の組も、前面でなければ「マーカー + 番号」。
    Small,
}

/// 純粋関数: 名前つきタブの名前の上限を決める。`naturals` = 名前つきタブそれぞれの
/// 上限 [`TAB_LABEL_MAX`] での名前の桁数、`fixed_total` = 縮めない物の合計 (小さい
/// タブ・入力中のタブ・仕切り・タブの間・各タブの空白とマーカー)。上限を 16 から
/// 1 ずつ下げ、合計が `width` に入る最初の値。短い名前はそれ以上縮まない。
/// (描画は右の組の予備も足す [`fit_tab_cap_spare`] を使う。これは予備なしの形。)
#[cfg(test)]
fn fit_tab_cap(naturals: &[usize], fixed_total: usize, width: usize) -> TabFit {
    fit_tab_cap_spare(naturals, fixed_total, &[], width)
}

/// [`fit_tab_cap`] に、前面になれば名前つきになる右の組のタブの分の予備を足したもの。
/// `spare` = そのタブそれぞれの (名前つきのときの前後の空白とマーカー, 名前の桁数,
/// 小さいときの桁数)。前面になるのは 1 枚だけなので、いちばん大きい 1 枚ぶんだけ空ける
/// (= どれが前面でも上限が変わらず、押してもタブが動かない)。
fn fit_tab_cap_spare(
    naturals: &[usize],
    fixed_total: usize,
    spare: &[(usize, usize, usize)],
    width: usize,
) -> TabFit {
    let total = |cap: usize| {
        let names: usize = naturals.iter().map(|n| (*n).min(cap)).sum();
        let extra = spare
            .iter()
            .map(|(around, n, small)| (around + (*n).min(cap)).saturating_sub(*small))
            .max()
            .unwrap_or(0);
        fixed_total + names + extra
    };
    (TAB_LABEL_MIN..=TAB_LABEL_MAX)
        .rev()
        .find(|cap| total(*cap) <= width)
        .map_or(TabFit::Small, TabFit::Cap)
}

/// タブバーに並べる 1 枚ぶんの材料 (`draw_tabbar` が App から集める)。
#[derive(Debug, Clone)]
struct TabSpec<'a> {
    /// タブ番号 (1 始まり)。
    number: usize,
    group: TabGroup,
    active: bool,
    marker: Option<&'a str>,
    title: &'a str,
    task: Option<&'a str>,
    /// 名前の入力中ならその文字列 (入力中のタブは縮めない)。
    renaming: Option<&'a str>,
}

/// タブバーの並べ方。`labels[k]`・`xs[k]` = `specs[k]` のラベル (前後の空白込み) と
/// 行頭からの桁。`dividers` = 仕切りを描く桁。
#[derive(Debug)]
struct TabRow {
    labels: Vec<String>,
    xs: Vec<u16>,
    dividers: Vec<u16>,
}

/// 名前の入力中のタブのラベル (入力欄 + カーソル)。
fn rename_tab_label(text: &str) -> String {
    format!(" {text}\u{258e} ")
}

/// 純粋関数: タブ 1 枚のラベル (前後の空白込み)。右へ寄せた組・保留の組のタブは
/// 前面でなければ「マーカー + 番号」。`TabFit::Small` では左の組も同じ。
fn tab_row_label(s: &TabSpec, fit: TabFit) -> String {
    if let Some(text) = s.renaming {
        return rename_tab_label(text);
    }
    let cap = match fit {
        TabFit::Cap(cap) => cap,
        TabFit::Small => TAB_LABEL_MIN,
    };
    if !s.active && (s.group != TabGroup::Left || fit == TabFit::Small) {
        format!(" {} ", tab_label_small(s.marker, s.number))
    } else {
        format!(
            " {} ",
            tab_label_marked(s.marker, s.number, s.title, s.task, cap)
        )
    }
}

/// 純粋関数: タブの顔ぶれと名前から、名前の上限を決める。どれが前面かでは
/// 変わらない (左の組は前面でも同じ上限、右の組は前面になったときの 1 枚ぶんを予備に)。
fn tab_row_fit(specs: &[TabSpec], width: usize, grouping: bool) -> TabFit {
    let mut naturals = Vec::with_capacity(specs.len());
    let mut spare = Vec::new();
    let mut fixed = 0usize;
    for (k, s) in specs.iter().enumerate() {
        if k > 0 {
            fixed += 1;
            if grouping && specs[k - 1].group != s.group {
                fixed += TAB_GROUP_DIVIDER_W as usize;
            }
        }
        if let Some(text) = s.renaming {
            fixed += width_of(&rename_tab_label(text));
            continue;
        }
        let natural = width_of(&tab_label(s.number, s.title, s.task, TAB_LABEL_MAX));
        // 前後の空白 2 + マーカーと空白。
        let around = 2 + s.marker.map_or(0, |m| width_of(m) + 1);
        if s.group == TabGroup::Left {
            naturals.push(natural);
            fixed += around;
        } else {
            let small = width_of(&tab_label_small(s.marker, s.number)) + 2;
            fixed += small;
            spare.push((around, natural, small));
        }
    }
    fit_tab_cap_spare(&naturals, fixed, &spare, width)
}

/// 純粋関数: タブを左から並べる (組の境ごとに仕切り、タブの間は 1 桁)。
/// 1 行に入らなければ名前を縮める ([`tab_row_fit`])。
fn layout_tab_row(specs: &[TabSpec], width: usize, grouping: bool) -> TabRow {
    let fit = tab_row_fit(specs, width, grouping);
    let mut row = TabRow {
        labels: Vec::with_capacity(specs.len()),
        xs: Vec::with_capacity(specs.len()),
        dividers: Vec::new(),
    };
    let mut x: u16 = 0;
    let mut prev: Option<TabGroup> = None;
    for s in specs {
        if grouping && prev.is_some_and(|g| g != s.group) {
            row.dividers.push(x);
            x = x.saturating_add(TAB_GROUP_DIVIDER_W);
        }
        prev = Some(s.group);
        let label = tab_row_label(s, fit);
        row.xs.push(x);
        x = x.saturating_add(width_of(&label) as u16).saturating_add(1);
        row.labels.push(label);
    }
    row
}

/// マーカー絵文字付きのタブラベル。マーカーは claude ペインを含むタブのみ
/// (`None` = shell のみのタブで、従来のラベルそのまま)。
fn tab_label_marked(
    marker: Option<&str>,
    number: usize,
    title: &str,
    task: Option<&str>,
    max: usize,
) -> String {
    let label = tab_label(number, title, task, max);
    match marker {
        Some(m) => format!("{m} {label}"),
        None => label,
    }
}

/// ステータスバーの下段のキー案内。幅が足りなければ右端で切れる (Paragraph のまま)。
/// v0.1.67: `Alt+↑↓:tab  Alt+←→:🟨` を足した。v0.1.68: それを末尾へ移した (狭い窓で
/// 右が切れても、前からの `Alt+C:hold`・`Ctrl+C×2:shell`・`Ctrl+Q:quit` が見えるように)。
const STATUS_HINT: &str = "Ctrl+D:┃  Ctrl+E:━  Ctrl+T:tab  Ctrl+W:close  Ctrl+F:files  Alt+F:rename  Alt+C:hold  Ctrl+C×2:shell  Ctrl+Q:quit  Alt+↑↓:tab  Alt+←→:🟨";

fn draw_statusbar(app: &App, frame: &mut Frame<'_>, area: Rect, theme: &theme::Theme) {
    let hint_text = STATUS_HINT;
    let cwd = app
        .status
        .clone()
        .unwrap_or_else(|| format!("cwd: {}", app.focused_pane_cwd().display()));
    // claude が走っていないペインでもセグメントは消さない (消すと右側が
    // フォーカス移動のたびに伸縮してチラつく)。記号マーカーは付けない —
    // ✳ (U+2733) 等は Windows Terminal が絵文字表示にして 2 桁を占め、
    // unicode-width の申告 (1 桁) と食い違って行がはみ出す。
    let model = app
        .focused_model_label()
        .unwrap_or_else(|| "shell".to_string());
    let effort = app.focused_effort_label().unwrap_or_default();
    let branch = app
        .focused_branch()
        .map(|b| format!("⎇ {b}"))
        .unwrap_or_default();
    // 利用制限はアカウント全体の値なので、どのペインにフォーカスしても同じ。
    let usage = app.usage_label().unwrap_or_default();

    // 上段: cwd / status + モデル (+ effort) + ブランチ + 利用制限、下段: ショートカットヒント。
    // 一時的なお知らせ (保留でメモリを空けた等) があるあいだは、下段をお知らせに
    // 替える。上段の cwd の枠は幅が足りないと真っ先に落ちるので、そこには出さない。
    let bottom = match &app.notice {
        Some((text, _)) => Line::from(Span::styled(text.clone(), theme.status_model)),
        None => Line::from(Span::styled(hint_text, theme.hint)),
    };
    let lines = vec![
        status_line(
            &cwd,
            &model,
            &effort,
            &branch,
            &usage,
            area.width as usize,
            theme,
        ),
        bottom,
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

#[allow(clippy::too_many_arguments)]
fn draw_sidebar(
    app: &App,
    frame: &mut Frame<'_>,
    area: Rect,
    theme: &theme::Theme,
    sidebar_file_rect: &mut Option<AppRect>,
    tab_rects: &mut Vec<(AppRect, usize)>,
    sessions_rect: &mut Option<AppRect>,
    group_rects: &mut Vec<(AppRect, String)>,
) {
    let border_style = if app.sidebar_focused {
        theme.border_focused
    } else {
        theme.border_idle
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" ccnest ")
        .border_style(border_style);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let v = LLayout::default()
        .direction(LDir::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(inner);

    // Section tabs line
    let mut spans = Vec::new();
    for sec in Section::all() {
        let style = if sec == app.sidebar.active {
            theme.section_active
        } else {
            theme.section_inactive
        };
        spans.push(Span::styled(
            format!(" {} ({}) ", sec.title(), sec as u8 + 1),
            style,
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), v[0]);

    if app.sidebar.active == Section::Sessions {
        *sessions_rect = Some(AppRect {
            x: v[1].x as i32,
            y: v[1].y as i32,
            w: v[1].width as i32,
            h: v[1].height as i32,
        });
        draw_sessions(app, frame, v[1], theme, tab_rects, group_rects);
        return;
    }

    // Body
    let lines: Vec<Line> = match app.sidebar.active {
        // 上の draw_sessions で描いて戻っている。
        Section::Sessions => Vec::new(),
        Section::FileTree => {
            // クリック→行→ノード対応のため、Files 描画域 (v[1]) を保存。
            *sidebar_file_rect = Some(AppRect {
                x: v[1].x as i32,
                y: v[1].y as i32,
                w: v[1].width as i32,
                h: v[1].height as i32,
            });
            app.sidebar
                .file_tree
                .flatten()
                .into_iter()
                .map(|(depth, node)| file_tree_row(node, depth, theme))
                .collect()
        }
        Section::Claude => claude_ctx::rows(app)
            .into_iter()
            .map(|r| Line::from(Span::raw(r.display())))
            .collect(),
        Section::Git => match app.sidebar.git_info.as_ref() {
            Some(gi) => vec![Line::from(Span::raw(gi.summary_line()))],
            None => vec![Line::from(Span::styled("(not a git repo)", theme.hint))],
        },
        Section::Panes => panelist::rows(app)
            .into_iter()
            // 状態はタブバーと同じマーカー絵文字を行頭に (display 側で付く)。
            .map(|r| Line::from(Span::raw(r.display())))
            .collect(),
    };

    let cursor_idx = app.sidebar.cursor();
    let body: Vec<Line> = lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| {
            if i == cursor_idx && app.sidebar_focused {
                cursor::highlight(line, theme)
            } else {
                line
            }
        })
        .collect();

    frame.render_widget(Paragraph::new(body), v[1]);
}

/// サイドバーの Sessions の節: この窓のタブを 1 本 1 行で、タブバーと同じ順
/// (`App::tab_order`) に上から並べる。描いた行の矩形をタブバーと同じ `tab_rects` に
/// 入れるので、クリック (切り替え・ダブルクリックで名前・中クリックで閉じる) は
/// `event.rs` のタブバーの処理がそのまま効く。行が入りきらなければスクロールする
/// (前面のタブの行が見える位置へ合わせ、ホイールでも動く)。
fn draw_sessions(
    app: &App,
    frame: &mut Frame<'_>,
    area: Rect,
    theme: &theme::Theme,
    tab_rects: &mut Vec<(AppRect, usize)>,
    group_rects: &mut Vec<(AppRect, String)>,
) {
    // 前面が替わったら、そのタブのグループを開く (たたんであっても)。
    if let Some(tab) = app.tabs.get(app.active_tab) {
        let bucket = sessions::bucket_of(tab.topic.as_deref(), tab.held, tab.parent);
        app.sidebar
            .open_group_of_new_front(app.active_tab, bucket.name());
    }
    let entries = app.session_entries();
    let specs: Vec<SessionSpec> = (0..app.tabs.len())
        .map(|i| {
            let tab = &app.tabs[i];
            let (has_claude, status) = app.tab_status(tab);
            SessionSpec {
                tab_idx: i,
                marker: tab_marker(tab.held, has_claude, status),
                name: shown_tab_name(
                    tab.user_title.as_deref(),
                    app.panes.get(&tab.focused).and_then(|p| p.task.as_deref()),
                )
                .unwrap_or(&tab.title),
                renaming: if i == app.active_tab {
                    app.renaming_tab.as_deref()
                } else {
                    None
                },
            }
        })
        .collect();
    let width = area.width as usize;
    let rows = sessions::build_list(&entries, &specs, width);
    let height = area.height as usize;
    let active_row = rows
        .iter()
        .position(|r| matches!(r, SessionRow::Tab { tab_idx, .. } if *tab_idx == app.active_tab));
    // 見出しの上に 1 行あける (v0.1.66)。スクロールは描く行の単位で数える。
    let lines = sessions::visual_lines(&rows);
    let total = lines.last().map_or(0, |l| l + 1);
    let offset = app
        .sidebar
        .sessions_offset(active_row.map(|r| lines[r]), total, height);
    let cursor_row = (app.sidebar_focused).then(|| app.sidebar.cursor());

    for (k, row) in rows.iter().enumerate() {
        let line = lines[k];
        if line < offset || line >= offset + height {
            continue;
        }
        let y = area.y + (line - offset) as u16;
        let rect = Rect {
            x: area.x,
            y,
            width: area.width,
            height: 1,
        };
        let hit = AppRect {
            x: area.x as i32,
            y: y as i32,
            w: area.width as i32,
            h: 1,
        };
        let (tab_idx, label) = match row {
            SessionRow::Tab { tab_idx, label } => (tab_idx, label),
            SessionRow::Header { bucket, label, .. } => {
                // 見出し: 白の太字 (保留は灰色)。当たりの矩形は行全体のまま (名前の上の
                // クリックも見出しで止めるため)。開閉するのは左端の印の上だけ (v0.1.74・
                // event::on_fold_mark)。
                let style = if *bucket == sessions::Bucket::Held {
                    theme.tab_held.add_modifier(Modifier::BOLD)
                } else {
                    theme.session_header
                };
                let pad = width.saturating_sub(width_of(label));
                let line = Line::from(Span::styled(format!("{label}{}", " ".repeat(pad)), style));
                let line = if cursor_row == Some(k) {
                    cursor::highlight(line, theme)
                } else {
                    line
                };
                frame.render_widget(Paragraph::new(line), rect);
                group_rects.push((hit, bucket.name().to_string()));
                continue;
            }
        };
        let tab = &app.tabs[*tab_idx];
        let active = *tab_idx == app.active_tab;
        // 色はタブバーに合わせる (前面 = 白の帯・保留 = 灰色)。前面の帯は行の
        // 端まで伸ばす。名前の入力を始めた直後は選択色の帯。
        let style = if active && app.renaming_tab.is_some() && app.rename_fresh {
            theme.tab_rename_selected
        } else if active {
            theme.tab_active
        } else if tab.held {
            theme.tab_held
        } else {
            theme.tab_inactive
        };
        let pad = width.saturating_sub(width_of(label));
        let line = Line::from(Span::styled(format!("{label}{}", " ".repeat(pad)), style));
        let line = if cursor_row == Some(k) {
            cursor::highlight(line, theme)
        } else {
            line
        };
        frame.render_widget(Paragraph::new(line), rect);
        tab_rects.push((hit, *tab_idx));
    }
}

fn file_tree_row<'a>(node: &filetree::FileNode, depth: usize, theme: &theme::Theme) -> Line<'a> {
    let style = file_entry_style(node.kind, theme);
    let indent = "  ".repeat(depth);
    let chevron = if node.is_dir {
        if node.expanded {
            "▾"
        } else {
            "▸"
        }
    } else {
        " "
    };
    let name = if node.is_dir {
        format!("{}/", node.name)
    } else {
        node.name.clone()
    };
    Line::from(vec![
        Span::raw(indent),
        Span::styled(chevron.to_string(), theme.hint),
        Span::raw(" "),
        Span::styled(filetree::icon_for_kind(node.kind), style),
        Span::raw(" "),
        Span::styled(name, style),
    ])
}

fn file_entry_style(kind: filetree::EntryKind, theme: &theme::Theme) -> Style {
    match kind {
        filetree::EntryKind::Directory => theme.file_directory,
        filetree::EntryKind::Git => theme.file_git,
        filetree::EntryKind::Markdown => theme.file_markdown,
        filetree::EntryKind::Image => theme.file_image,
        filetree::EntryKind::Rust => theme.file_rust,
        filetree::EntryKind::Python => theme.file_python,
        filetree::EntryKind::JavaScript => theme.file_javascript,
        filetree::EntryKind::TypeScript => theme.file_typescript,
        filetree::EntryKind::Web => theme.file_web,
        filetree::EntryKind::Json => theme.file_json,
        filetree::EntryKind::Config => theme.file_config,
        filetree::EntryKind::Shell => theme.file_shell,
        filetree::EntryKind::Lock => theme.file_lock,
        filetree::EntryKind::Dotfile => theme.file_dotfile,
        filetree::EntryKind::Text => theme.file_text,
        filetree::EntryKind::Other => theme.file_other,
    }
}

/// 純粋: ペインの枠線スタイル。シェルペイン (claude が走っていない) は枠線も
/// タイトル行も描かないので None。Claude ペインはフォーカス中がオレンジ
/// (`border_claude`)、非フォーカスが暗いグレー (`border_idle`)。
fn pane_frame_style(claude: bool, is_focus: bool, theme: &theme::Theme) -> Option<Style> {
    if !claude {
        return None;
    }
    Some(if is_focus {
        theme.border_claude
    } else {
        theme.border_idle
    })
}

/// 純粋: ペイン枠のタイトル。spawn した exe 名 (`Pane.command`、実運用では
/// CCNEST_CLAUDE_BIN のシム名 "ccnest-claude-launcher.exe") ではなく、cwd の
/// 最後のフォルダ名 (タブ初期名と同じ `folder_title`) を出す。
fn pane_title(pid: PaneId, cwd: &Path) -> String {
    format!(" [{pid}] {} ", folder_title(cwd))
}

/// 眠っているペイン (保留でメモリを空けた) の枠のタイトルに足す案内。
const ASLEEP_TITLE_NOTE: &str = "保留中: Claude 停止・Alt+C で再開 ";

/// 純粋: 眠っているペインの枠のタイトル。いつものタイトルの後ろに案内を足す
/// (画面は最後の表示のまま動かないので、止まっていることと起こし方を枠に出す)。
fn pane_title_asleep(pid: PaneId, cwd: &Path) -> String {
    format!("{}{ASLEEP_TITLE_NOTE}", pane_title(pid, cwd))
}

/// 純粋: Claude ペインの枠。通常の箱線 (┌ ─ ┐ │ └ ┘) に " [id] フォルダ名 "
/// タイトル。v0.1.17 で試した細線 (1/8 ブロック) は本人の判断で v0.1.18 に撤回。
fn pane_block(title: String, border_style: Style) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .title(title)
        .border_style(border_style)
}

fn draw_panes(
    app: &App,
    frame: &mut Frame<'_>,
    area: Rect,
    pane_rects: &mut HashMap<PaneId, AppRect>,
    theme: &theme::Theme,
) {
    pane_rects.clear();
    let tab = app.current_tab();
    render_layout(
        app,
        &tab.layout,
        tab.focused,
        area,
        frame,
        pane_rects,
        theme,
    );
}

fn render_layout(
    app: &App,
    layout: &Layout,
    focused: PaneId,
    area: Rect,
    frame: &mut Frame<'_>,
    pane_rects: &mut HashMap<PaneId, AppRect>,
    theme: &theme::Theme,
) {
    match layout {
        Layout::Leaf(pid) => {
            let is_focus = *pid == focused;
            let claude = app
                .panes
                .get(pid)
                .map(|p| p.claude_running)
                .unwrap_or(false);
            // シェルペインは枠線もタイトル行も描かず、素の cmd と同じ見た目にする
            // (Ctrl+C×2 でシェルへ戻した後の水色の枠が邪魔、というフィードバック)。
            // Claude ペインは枠 (pane_block) + " [id] フォルダ名 " タイトル
            // (exe 名ではなく cwd の最後のフォルダ名。pane_title 参照)。
            let inner = match pane_frame_style(claude, is_focus, theme) {
                Some(border_style) => {
                    let title = app
                        .panes
                        .get(pid)
                        .map(|p| {
                            if p.asleep() {
                                pane_title_asleep(*pid, &p.cwd)
                            } else {
                                pane_title(*pid, &p.cwd)
                            }
                        })
                        .unwrap_or_else(|| format!(" [{pid}] (gone) "));
                    let block = pane_block(title, border_style);
                    let inner = block.inner(area);
                    frame.render_widget(block, area);
                    inner
                }
                None => area,
            };

            pane_rects.insert(
                *pid,
                AppRect {
                    x: inner.x as i32,
                    y: inner.y as i32,
                    w: inner.width as i32,
                    h: inner.height as i32,
                },
            );

            if let Some(pane) = app.panes.get(pid) {
                let selection = app.selection.filter(|s| s.pane_id == *pid).map(|s| {
                    let (start, end) = normalize_selection(s.anchor, s.cursor);
                    SelectionDraw {
                        start,
                        end,
                        grid: (s.alt, s.grid_gen),
                    }
                });
                let widget = PaneCells {
                    parser: &pane.parser,
                    selection,
                };
                frame.render_widget(widget, inner);

                // フォーカス中ペインのみ、子 vt100 のカーソル位置に実 (ハード
                // ウェア) カーソルを置く。ccnest は従来カーソルを一切描いて
                // おらず、子 (Claude Code 等) が自前で反転ブロックを描いていた
                // 時代はそれで見えていた。だが子が本物のカーソル (DECTCEM 表示)
                // に依存すると、画面上にカーソルが出ず、左右キーで移動しても
                // 見えない / 形が以前と変わったように見える。
                // 非表示 (DECTCEM off) / スクロールバック表示中 / 範囲外では
                // 出さない。サイドバーにフォーカスがあるときも出さない。
                if is_focus && !app.sidebar_focused {
                    if let Ok(parser) = pane.parser.lock() {
                        let screen = parser.screen();
                        if let Some((cx, cy)) = cursor_draw_pos(
                            inner,
                            screen.cursor_position(),
                            screen.hide_cursor(),
                            screen.scrollback(),
                        ) {
                            frame.set_cursor_position((cx, cy));
                        }
                    }
                }
                // PTY / parser のサイズ合わせは描画後にイベントループが
                // `pane_rects` の差分で行う (event.rs `sync_pane_sizes`)。
                // ここで毎フレーム呼ぶと同サイズでも ResizePseudoConsole が走る。
            }
        }
        Layout::Split { dir, ratio, a, b } => {
            let (dir_l, a_size, b_size) = match dir {
                SplitDir::Vertical => {
                    let total = area.width;
                    let a = (total as f32 * ratio).round() as u16;
                    (LDir::Horizontal, a.max(3), total.saturating_sub(a).max(3))
                }
                SplitDir::Horizontal => {
                    let total = area.height;
                    let a = (total as f32 * ratio).round() as u16;
                    (LDir::Vertical, a.max(3), total.saturating_sub(a).max(3))
                }
            };
            let chunks = LLayout::default()
                .direction(dir_l)
                .constraints([Constraint::Length(a_size), Constraint::Length(b_size)])
                .split(area);
            render_layout(app, a, focused, chunks[0], frame, pane_rects, theme);
            render_layout(app, b, focused, chunks[1], frame, pane_rects, theme);
        }
    }
}

/// PaneCells へ渡す選択の描画情報。座標は正規化済みのバッファ絶対座標
/// (start <= end)。描画時に現在の viewport_top_abs を引いて画面座標へ変換する。
/// 変換結果が負 / 画面高以上の行は描画ループの範囲外となり自動的に対象外。
struct SelectionDraw {
    start: (u16, i64),
    end: (u16, i64),
    /// 選択作成時のグリッド識別 (alternate_screen, reset_generation)。
    /// 描画時点の状態と食い違っていたら (validate_selection が破棄する前の
    /// 1 フレーム) 反転を出さない。変換と同一ロック下で判定する。
    grid: (bool, u64),
}

struct PaneCells<'a> {
    parser: &'a std::sync::Mutex<vt100::Parser>,
    selection: Option<SelectionDraw>,
}

impl<'a> Widget for PaneCells<'a> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let Ok(parser) = self.parser.lock() else {
            return;
        };
        let screen = parser.screen();
        // abs -> screen 変換はフレームごとに 1 回。以降は従来どおり画面座標で判定。
        // グリッド識別が食い違う選択 (直前に alt 切替 / RIS が起きた) は描かない。
        let selection = self
            .selection
            .filter(|sel| (screen.alternate_screen(), screen.reset_generation()) == sel.grid)
            .map(|sel| {
                let top = crate::pane::viewport_top_abs(screen);
                (
                    (sel.start.0, sel.start.1 - top),
                    (sel.end.0, sel.end.1 - top),
                )
            });
        // セル内容は 1 本のスクラッチへ書き出して使い回す (`cell.contents()` は
        // セルごとに String を確保していた: 200x50 で 1 万回/フレーム)。
        let mut scratch = String::with_capacity(24);
        for y in 0..area.height {
            for x in 0..area.width {
                if let Some(cell) = screen.cell(y, x) {
                    scratch.clear();
                    cell.write_contents(&mut scratch);
                    let mut style = style_from_cell(cell);
                    if let Some((start, end)) = selection {
                        if selection_contains((x as i64, y as i64), start, end) {
                            style = style.add_modifier(Modifier::REVERSED);
                        }
                    }
                    let bx = area.x + x;
                    let by = area.y + y;
                    let bcell = &mut buf[(bx, by)];
                    // 最終列に全角の 1 桁目だけが来たら (子の画面がまだ前の幅の
                    // とき)、空白にする。置くと右の枠の列まではみ出す。
                    let cut = x == area.width - 1 && cell.is_wide();
                    if scratch.is_empty() || cut {
                        bcell.set_symbol(" ");
                    } else {
                        bcell.set_symbol(&scratch);
                    }
                    bcell.set_style(style);
                }
            }
        }
    }
}

fn selection_contains(pos: (i64, i64), start: (u16, i64), end: (u16, i64)) -> bool {
    let (x, y) = pos;
    if y < start.1 || y > end.1 {
        return false;
    }
    if start.1 == end.1 {
        return x >= start.0 as i64 && x <= end.0 as i64;
    }
    if y == start.1 {
        return x >= start.0 as i64;
    }
    if y == end.1 {
        return x <= end.0 as i64;
    }
    true
}

/// フォーカス中ペインの子 vt100 カーソル状態と描画領域 `inner` から、ratatui に
/// 設定すべき実カーソルの絶対座標 `(x, y)` を返す純粋関数 (IO なし=単体テスト可能)。
///
/// 非表示 (`hidden` = DECTCEM off) / スクロールバック表示中 (`scrollback > 0`、
/// live カーソルが可視領域外を指すため) / 領域外のときは `None` (= カーソルを
/// 出さない)。`cursor` は vt100 の `(row, col)` (0 始まり)。vt100 parser は
/// `sync_pane_sizes` で `inner` と同じサイズへ揃えられるため、通常 row < height /
/// col < width に収まるが、リサイズ直後の 1 フレームずれに備えて範囲チェックする。
fn cursor_draw_pos(
    inner: Rect,
    cursor: (u16, u16),
    hidden: bool,
    scrollback: usize,
) -> Option<(u16, u16)> {
    if hidden || scrollback > 0 {
        return None;
    }
    let (crow, ccol) = cursor;
    if crow >= inner.height || ccol >= inner.width {
        return None;
    }
    Some((inner.x + ccol, inner.y + crow))
}

/// (anchor, cursor) を行優先で昇順に並べ替える。event.rs 側と同一ルール。
pub fn normalize_selection(a: (u16, i64), b: (u16, i64)) -> ((u16, i64), (u16, i64)) {
    if a.1 < b.1 || (a.1 == b.1 && a.0 <= b.0) {
        (a, b)
    } else {
        (b, a)
    }
}

fn style_from_cell(cell: &vt100::Cell) -> Style {
    let mut s = Style::default();
    s = s.fg(color_from(cell.fgcolor()));
    s = s.bg(color_from(cell.bgcolor()));
    let mut m = Modifier::empty();
    if cell.bold() {
        m |= Modifier::BOLD;
    }
    if cell.italic() {
        m |= Modifier::ITALIC;
    }
    if cell.underline() {
        m |= Modifier::UNDERLINED;
    }
    if cell.inverse() {
        m |= Modifier::REVERSED;
    }
    s.add_modifier(m)
}

fn color_from(c: vt100::Color) -> Color {
    match c {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(i) => Color::Indexed(i),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;

    /// 子の画面がまだ前の幅のとき (分割・窓を縮めた直後の 1 フレーム)、ペインの
    /// 最終列に全角の 1 桁目が来ることがある。そのまま置くと端末は右の枠の列まで
    /// 使って描き、ratatui もその列を送らないので、枠線が欠ける。
    #[test]
    fn wide_char_on_the_last_column_does_not_eat_the_border() {
        let mut parser = vt100::Parser::new(2, 20, 0);
        parser.process("abcdefgh\x1b[44m日本\r\n\x1b[mabcdefg日本".as_bytes());
        let parser = std::sync::Mutex::new(parser);
        // 中身 9 桁 + 右の枠 1 桁。
        let frame = Rect::new(0, 0, 10, 2);
        let mut buf = Buffer::empty(frame);
        for y in 0..2 {
            buf[(9, y)].set_symbol("│");
        }
        PaneCells {
            parser: &parser,
            selection: None,
        }
        .render(Rect::new(0, 0, 9, 2), &mut buf);

        assert_eq!(buf[(8, 0)].symbol(), " ");
        assert_eq!(buf[(8, 0)].bg, Color::Indexed(4), "色は残す");
        // 2 桁とも入る全角はそのまま。
        assert_eq!(buf[(7, 1)].symbol(), "日");
        let blank = Buffer::empty(frame);
        let sent = blank.diff(&buf);
        for y in 0..2 {
            assert_eq!(buf[(9, y)].symbol(), "│", "y {y}");
            assert!(
                sent.iter()
                    .any(|(cx, cy, c)| (*cx, *cy) == (9, y) && c.symbol() == "│"),
                "枠の列が端末へ送られる: y {y}"
            );
        }
    }

    /// v0.1.67: キー案内に Alt+↑↓ (全部のタブ) と Alt+←→ (🟨 のタブ) を出す。
    /// v0.1.68: 狭い窓で右が切れても前からの案内が見えるよう、末尾に置く。
    #[test]
    fn status_hint_shows_alt_arrows_at_the_end() {
        assert!(
            STATUS_HINT.ends_with("Ctrl+Q:quit  Alt+↑↓:tab  Alt+←→:🟨"),
            "{STATUS_HINT}"
        );
        assert!(
            STATUS_HINT.contains("Ctrl+F:files  Alt+F:rename  Alt+C:hold  Ctrl+C×2:shell"),
            "{STATUS_HINT}"
        );
    }

    #[test]
    fn border_column_is_the_rightmost_column_from_top_to_bottom() {
        let r = border_column(Rect::new(0, 0, 28, 40));
        assert_eq!((r.x, r.y, r.w, r.h), (27, 0, 1, 40));
    }

    /// 1 回描いて、(バッファ, 枠線の矩形) を返す。
    fn draw_once(app: &App, w: u16, h: u16) -> (Buffer, Option<AppRect>) {
        let backend = ratatui::backend::TestBackend::new(w, h);
        let mut term = ratatui::Terminal::new(backend).unwrap();
        let mut border = None;
        term.draw(|f| {
            draw(
                app,
                f,
                &mut HashMap::new(),
                &mut None,
                &mut Vec::new(),
                &mut None,
                &mut None,
                &mut Vec::new(),
                &mut border,
            )
        })
        .unwrap();
        (term.backend().buffer().clone(), border)
    }

    /// v0.1.68: 覚えた幅で描き、枠線の矩形を返す。引いている間はガイドを重ねる
    /// だけでサイドバーの幅は変えない。窓が狭いと描く幅だけ詰める。
    #[test]
    fn draw_uses_the_remembered_width_and_overlays_the_guide() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::for_test(dir.path().to_path_buf(), None);
        app.sidebar.visible = true;
        let (buf, border) = draw_once(&app, 160, 30);
        assert_eq!(buf[(27, 0)].symbol(), "┐", "既定 28 桁");
        assert_eq!(border.map(|r| (r.x, r.y, r.w, r.h)), Some((27, 0, 1, 30)));

        app.sidebar.width = 40;
        app.sidebar_resize = Some(crate::app::SidebarResize {
            press_x: 39,
            pointer_x: 60,
        });
        let (buf, border) = draw_once(&app, 160, 30);
        assert_eq!(buf[(39, 0)].symbol(), "┐", "覚えた幅 40");
        assert_eq!(border.map(|r| r.x), Some(39));
        for y in 0..30 {
            assert_eq!(buf[(60, y)].symbol(), "│", "ガイド y={y}");
        }
        assert_eq!(
            buf[(60, 5)].fg,
            theme::default_theme().border_claude.fg.unwrap()
        );
        // オレンジ (Claude のペインの枠と同じ色)。
        assert_eq!(buf[(60, 5)].fg, Color::Rgb(255, 140, 0));

        // 窓を狭めたら描く幅だけ詰める (覚えた幅はそのまま)。90 桁未満でも
        // Files の節なら出る (一覧はタブバーに戻る決まりのまま)。
        app.sidebar_resize = None;
        app.sidebar.active = Section::FileTree;
        let (buf, border) = draw_once(&app, 70, 30);
        assert_eq!(border.map(|r| r.x), Some(29), "70 − 40 = 30 桁");
        assert_eq!(buf[(29, 0)].symbol(), "┐");
        let (_, border) = draw_once(&app, 50, 30);
        assert_eq!(
            border.map(|r| r.x),
            Some(15),
            "50 − 40 = 10 は下限 16 が勝つ"
        );
        assert_eq!(app.sidebar.width, 40);
        app.sidebar.active = Section::Sessions;
        let (_, border) = draw_once(&app, 89, 30);
        assert!(
            border.is_none(),
            "一覧は 90 桁未満でタブバーに戻る (枠線も無い)"
        );
    }

    fn inner() -> Rect {
        Rect {
            x: 5,
            y: 2,
            width: 80,
            height: 24,
        }
    }

    #[test]
    fn cursor_draw_pos_maps_to_absolute() {
        // vt100 (row=3, col=4) → 絶対 (x = inner.x + col = 9, y = inner.y + row = 5)。
        assert_eq!(cursor_draw_pos(inner(), (3, 4), false, 0), Some((9, 5)));
    }

    #[test]
    fn cursor_draw_pos_origin() {
        assert_eq!(cursor_draw_pos(inner(), (0, 0), false, 0), Some((5, 2)));
    }

    #[test]
    fn cursor_draw_pos_hidden_is_none() {
        // DECTCEM off (子がカーソルを隠している) → 出さない。
        assert_eq!(cursor_draw_pos(inner(), (3, 4), true, 0), None);
    }

    #[test]
    fn cursor_draw_pos_scrollback_is_none() {
        // スクロールバック表示中は live カーソルが可視外 → 出さない。
        assert_eq!(cursor_draw_pos(inner(), (3, 4), false, 7), None);
    }

    #[test]
    fn cursor_draw_pos_out_of_bounds_is_none() {
        // 行が領域高さ以上 / 列が領域幅以上 → 出さない (リサイズ直後の保険)。
        assert_eq!(cursor_draw_pos(inner(), (24, 0), false, 0), None);
        assert_eq!(cursor_draw_pos(inner(), (0, 80), false, 0), None);
    }

    #[test]
    fn cursor_draw_pos_bottom_right_corner() {
        // 領域内最右下 (row=23, col=79) は有効。
        assert_eq!(cursor_draw_pos(inner(), (23, 79), false, 0), Some((84, 25)));
    }

    #[test]
    fn selection_contains_single_row_span() {
        let (s, e) = ((3u16, 5i64), (7u16, 5i64));
        assert!(selection_contains((3, 5), s, e));
        assert!(selection_contains((7, 5), s, e));
        assert!(!selection_contains((2, 5), s, e));
        assert!(!selection_contains((8, 5), s, e));
        assert!(!selection_contains((5, 4), s, e));
    }

    #[test]
    fn selection_contains_multi_row_rules() {
        // 先頭行は start.0 以降、末尾行は end.0 以前、中間行は全域。
        let (s, e) = ((10u16, 2i64), (4u16, 6i64));
        assert!(!selection_contains((9, 2), s, e));
        assert!(selection_contains((10, 2), s, e));
        assert!(selection_contains((0, 4), s, e));
        assert!(selection_contains((79, 4), s, e));
        assert!(selection_contains((4, 6), s, e));
        assert!(!selection_contains((5, 6), s, e));
    }

    #[test]
    fn context_menu_rect_opens_below_click() {
        // anchor (10,5), 2 項目, 最大ラベル幅 8 → 12x4 がクリック直下に出る。
        assert_eq!(
            context_menu_rect(10, 5, 2, 8, 80, 24),
            Rect {
                x: 10,
                y: 6,
                width: 12,
                height: 4
            }
        );
    }

    #[test]
    fn context_menu_rect_clamps_right_edge() {
        // 右端に収まらない場合は左へ寄せる (80 - 12 = 68)。
        assert_eq!(context_menu_rect(75, 5, 2, 8, 80, 24).x, 68);
    }

    #[test]
    fn context_menu_rect_flips_above_at_bottom() {
        // 下に入らない場合はクリックの上へ反転 (22 - 4 = 18)。
        assert_eq!(context_menu_rect(10, 22, 2, 8, 80, 24).y, 18);
    }

    #[test]
    fn context_menu_rect_fits_tiny_terminal() {
        let r = context_menu_rect(9, 2, 2, 8, 10, 3);
        assert!(r.x + r.width <= 10, "rect must fit horizontally: {r:?}");
        assert!(r.y + r.height <= 3, "rect must fit vertically: {r:?}");
    }

    #[test]
    fn context_menu_rect_zero_terminal_no_panic() {
        let r = context_menu_rect(0, 0, 2, 8, 0, 0);
        assert_eq!((r.width, r.height), (0, 0));
    }

    #[test]
    fn context_menu_rect_clamps_stale_anchor_after_shrink() {
        // メニュー表示中に端末が 24 行 → 10 行へ縮み、アンカー (ay=20) が
        // 端末外に取り残されたケース。矩形は必ず新しい端末内に収まる。
        let r = context_menu_rect(10, 20, 2, 8, 80, 10);
        assert!(r.x + r.width <= 80, "must fit horizontally: {r:?}");
        assert!(r.y + r.height <= 10, "must fit vertically: {r:?}");
    }

    #[test]
    fn selection_contains_rejects_out_of_range_rows() {
        // abs→screen 変換後に負 (可視より上) / 画面高以上 (可視より下) となった
        // 選択行は、描画ループの y (0..h) と一致しないため自動的に対象外。
        let (s, e) = ((0u16, -5i64), (10u16, -2i64));
        for y in 0..24i64 {
            assert!(!selection_contains((5, y), s, e));
        }
    }

    // ---- status bar layout -------------------------------------------------

    /// 実際に描かれる 1 行の表示幅 (セグメント + 区切り) を再現する。
    fn rendered_width(l: &StatusLayout) -> usize {
        let parts: Vec<&str> = l.segments().map(|(s, _)| s).collect();
        if parts.is_empty() {
            return 0;
        }
        // effort はモデル名の後ろに空白 1 つで付く (セグメントは増えない)。
        let effort = if l.effort.is_empty() {
            0
        } else {
            1 + width_of(&l.effort)
        };
        parts.iter().map(|s| width_of(s)).sum::<usize>() + effort + STATUS_SEP_W * (parts.len() - 1)
    }

    const CWD: &str = "cwd: C:\\Users\\mitam\\Desktop\\work\\1_own\\80_tools\\80_ccnest";
    const MODEL: &str = "Opus 4.8";
    const BRANCH: &str = "⎇ feature/threadstoolspro2-note-article";

    #[test]
    fn statusbar_keeps_everything_when_wide() {
        let l = layout_status(CWD, MODEL, "", BRANCH, "", "", 140);
        assert_eq!(l.cwd, CWD);
        assert_eq!(l.model, MODEL);
        assert_eq!(l.branch, BRANCH);
    }

    #[test]
    fn statusbar_truncates_cwd_before_model_and_branch() {
        let l = layout_status(CWD, MODEL, "", BRANCH, "", "", 80);
        // 追加した情報は無傷、cwd だけが削られる。
        assert_eq!(l.model, MODEL);
        assert_eq!(l.branch, BRANCH);
        assert!(l.cwd.starts_with('…'), "cwd は左から詰める: {:?}", l.cwd);
        // 末尾のディレクトリ名は残っている。
        assert!(l.cwd.ends_with("ccnest"), "{:?}", l.cwd);
        assert!(rendered_width(&l) <= 80);
    }

    #[test]
    fn statusbar_drops_cwd_then_truncates_branch() {
        let l = layout_status(CWD, MODEL, "", BRANCH, "", "", 40);
        assert_eq!(l.model, MODEL, "モデル名は最後まで守る");
        assert!(l.cwd.is_empty(), "cwd が先に落ちる: {:?}", l.cwd);
        assert!(
            l.branch.ends_with('…'),
            "ブランチは右から詰める: {:?}",
            l.branch
        );
        assert!(rendered_width(&l) <= 40);
    }

    #[test]
    fn statusbar_model_survives_at_minimum_width() {
        let l = layout_status(CWD, MODEL, "", BRANCH, "", "", 12);
        assert!(l.cwd.is_empty());
        assert!(l.branch.is_empty());
        assert!(!l.model.is_empty(), "モデル名が最後の砦");
        assert!(rendered_width(&l) <= 12);
    }

    #[test]
    fn statusbar_never_exceeds_width_across_the_whole_range() {
        for w in 0..=160usize {
            let l = layout_status(CWD, MODEL, "", BRANCH, "", "", w);
            assert!(
                rendered_width(&l) <= w,
                "width {w} overflowed: {l:?} -> {}",
                rendered_width(&l)
            );
        }
    }

    #[test]
    fn statusbar_handles_multibyte_cwd_width() {
        // 全角は 1 文字 2 桁。バイト長で測っていると必ずはみ出す。
        let cwd = "cwd: C:\\Users\\mitam\\Desktop\\work\\50_ブログ\\記事";
        for w in 0..=120usize {
            let l = layout_status(cwd, MODEL, "", "⎇ main", "", "", w);
            assert!(rendered_width(&l) <= w, "width {w}: {l:?}");
        }
    }

    #[test]
    fn statusbar_without_branch_outside_repo() {
        let l = layout_status(CWD, MODEL, "", "", "", "", 140);
        assert!(l.branch.is_empty());
        assert_eq!(l.cwd, CWD);
        assert_eq!(l.model, MODEL);
    }

    /// ステータスバー 1 行目を端末バッファへ描く。
    fn render_status_buffer(
        cwd: &str,
        model: &str,
        effort: &str,
        branch: &str,
        usage: &UsageLabel,
        width: u16,
    ) -> Buffer {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let theme = theme::default_theme();
        let mut term = Terminal::new(TestBackend::new(width, 1)).unwrap();
        term.draw(|f| {
            let line = status_line(cwd, model, effort, branch, usage, width as usize, &theme);
            f.render_widget(Paragraph::new(vec![line]), f.area());
        })
        .unwrap();
        term.backend().buffer().clone()
    }

    fn label(full: &str, bare: &str, level: UsageLevel) -> UsageLabel {
        UsageLabel {
            full: full.to_string(),
            bare: bare.to_string(),
            level,
        }
    }

    fn row_text(buf: &Buffer, width: u16) -> String {
        (0..width)
            .map(|x| buf[(x, 0)].symbol())
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    /// 実際に端末バッファへ描いた 1 行目の文字列を取り出す (利用制限 % なし)。
    fn render_status_row(cwd: &str, model: &str, branch: &str, width: u16) -> String {
        let buf = render_status_buffer(cwd, model, "", branch, &UsageLabel::default(), width);
        row_text(&buf, width)
    }

    // ---- status bar: usage % + reset countdown ---------------------------------

    /// 残り時間つき (full) と % だけ (bare)。
    const USAGE_FULL: &str = "5h 42% ⏳2h10m · wk 18% · Fable 7% ⏳2d9h";
    const USAGE: &str = "5h 42% · wk 18% · Fable 7%";

    #[test]
    fn statusbar_appends_usage_after_branch() {
        let l = layout_status(CWD, MODEL, "", BRANCH, USAGE_FULL, USAGE, 160);
        assert_eq!(l.usage, USAGE_FULL);
        assert_eq!(l.cwd, CWD);
        let order: Vec<u8> = l.segments().map(|(_, k)| k).collect();
        assert_eq!(
            order,
            vec![0, 1, 2, 3],
            "cwd → モデル → ブランチ → 利用制限"
        );
    }

    #[test]
    fn statusbar_trims_cwd_and_branch_before_usage() {
        // cwd → ブランチの順に削り、利用制限は残り時間ごと残す。
        let l = layout_status(CWD, MODEL, "", BRANCH, USAGE_FULL, USAGE, 70);
        assert_eq!(l.usage, USAGE_FULL);
        assert_eq!(l.model, MODEL);
        assert!(l.cwd.is_empty(), "{l:?}");
        assert!(rendered_width(&l) <= 70);
    }

    #[test]
    fn statusbar_drops_countdown_before_usage() {
        // 残り時間つきが入らなければ % だけに差し替える (途中で切らない)。
        let w = width_of(MODEL) + STATUS_SEP_W + width_of(USAGE_FULL) - 1;
        let l = layout_status(CWD, MODEL, "", BRANCH, USAGE_FULL, USAGE, w);
        assert_eq!(l.usage, USAGE, "{l:?}");
        assert_eq!(l.model, MODEL);
        assert!(rendered_width(&l) <= w);
    }

    #[test]
    fn statusbar_drops_usage_whole_before_model() {
        // % だけでも入らなければ丸ごと落としてモデル名を残す。
        let w = width_of(MODEL) + STATUS_SEP_W + width_of(USAGE) - 1;
        let l = layout_status(CWD, MODEL, "", BRANCH, USAGE_FULL, USAGE, w);
        assert!(l.usage.is_empty(), "{l:?}");
        assert_eq!(l.model, MODEL);
        assert!(rendered_width(&l) <= w);
    }

    #[test]
    fn statusbar_with_usage_never_exceeds_width() {
        for w in 0..=160usize {
            let l = layout_status(CWD, MODEL, "", BRANCH, USAGE_FULL, USAGE, w);
            assert!(
                rendered_width(&l) <= w,
                "width {w} overflowed: {l:?} -> {}",
                rendered_width(&l)
            );
            assert!(
                l.usage.is_empty() || l.usage == USAGE || l.usage == USAGE_FULL,
                "利用制限は詰めない (空 / % だけ / 残り時間つき のどれか): {l:?}"
            );
        }
    }

    #[test]
    fn statusbar_renders_usage_row_and_level_colors() {
        let theme = theme::default_theme();
        let row_with = |level| {
            render_status_buffer(
                "cwd: C:\\tmp",
                "Fable 5.1",
                "",
                "⎇ main",
                &label(USAGE_FULL, USAGE, level),
                100,
            )
        };
        let buf = row_with(UsageLevel::Normal);
        // ⏳ は 2 セル幅なので、バッファ上は後ろに空セルが 1 つ入る。
        assert_eq!(
            row_text(&buf, 100),
            "cwd: C:\\tmp │ Fable 5.1 │ ⎇ main │ 5h 42% ⏳ 2h10m · wk 18% · Fable 7% ⏳ 2d9h"
        );
        // 利用制限の先頭セル ("5") の色が段階どおり。
        let x = width_of("cwd: C:\\tmp │ Fable 5.1 │ ⎇ main │ ") as u16;
        assert_eq!(buf[(x, 0)].symbol(), "5");
        assert_eq!(buf[(x, 0)].fg, theme.status_usage.fg.unwrap());
        let buf = row_with(UsageLevel::Warn);
        assert_eq!(buf[(x, 0)].fg, theme.status_usage_warn.fg.unwrap());
        let buf = row_with(UsageLevel::Crit);
        assert_eq!(buf[(x, 0)].fg, theme.status_usage_crit.fg.unwrap());
    }

    #[test]
    fn statusbar_renders_bare_usage_when_countdown_does_not_fit() {
        // 幅 45: cwd とブランチを落としても残り時間つき (41 桁) は入らず、
        // % だけ (26 桁) になる。2 行目にはみ出さない。
        let buf = render_status_buffer(
            "cwd: C:\\tmp",
            "Fable 5.1",
            "",
            "⎇ main",
            &label(USAGE_FULL, USAGE, UsageLevel::Normal),
            45,
        );
        assert_eq!(row_text(&buf, 45), "Fable 5.1 │ 5h 42% · wk 18% · Fable 7%");
    }

    #[test]
    fn statusbar_renders_expected_row_at_realistic_width() {
        let row = render_status_row(
            "cwd: C:\\Users\\mitam\\Desktop\\work\\1_own\\80_tools\\80_ccnest",
            "Opus 4.8",
            "⎇ main",
            100,
        );
        assert_eq!(
            row,
            "cwd: C:\\Users\\mitam\\Desktop\\work\\1_own\\80_tools\\80_ccnest │ Opus 4.8 │ ⎇ main"
        );
    }

    #[test]
    fn statusbar_renders_shell_pane_placeholder() {
        let row = render_status_row("cwd: C:\\tmp", "shell", "⎇ main", 60);
        assert_eq!(row, "cwd: C:\\tmp │ shell │ ⎇ main");
    }

    #[test]
    fn statusbar_render_never_wraps_to_a_second_cell_row() {
        // 描画バッファ幅を超えないこと = 2 行目 (ヒント行) を押し出さない。
        for w in [20u16, 40, 60, 80, 100, 120] {
            let row = render_status_row(CWD, MODEL, BRANCH, w);
            assert!(width_of(&row) <= w as usize, "w={w}: {row:?}");
        }
    }

    // ---- status bar: effort ----------------------------------------------------

    #[test]
    fn statusbar_renders_effort_right_after_model() {
        let theme = theme::default_theme();
        let buf = render_status_buffer(
            "cwd: C:\\tmp",
            "Opus 5.6",
            "high",
            "⎇ main",
            &label(USAGE_FULL, USAGE, UsageLevel::Normal),
            100,
        );
        assert_eq!(
            row_text(&buf, 100),
            "cwd: C:\\tmp │ Opus 5.6 high │ ⎇ main │ 5h 42% ⏳ 2h10m · wk 18% · Fable 7% ⏳ 2d9h"
        );
        let x = width_of("cwd: C:\\tmp │ ") as u16;
        assert_eq!(buf[(x, 0)].symbol(), "O");
        assert_eq!(buf[(x, 0)].fg, theme.status_model.fg.unwrap());
        let x = x + width_of("Opus 5.6 ") as u16;
        assert_eq!(buf[(x, 0)].symbol(), "h");
        assert_eq!(buf[(x, 0)].fg, theme.status_effort.fg.unwrap());
        assert_ne!(theme.status_effort.fg, theme.status_model.fg);
    }

    #[test]
    fn statusbar_drops_countdown_then_effort_then_usage() {
        let model_w = width_of(MODEL) + 1 + width_of("high");
        // 残り時間つきが入らない → % だけになり、effort は残る。
        let w = model_w + STATUS_SEP_W + width_of(USAGE);
        let l = layout_status(CWD, MODEL, "high", BRANCH, USAGE_FULL, USAGE, w);
        assert_eq!(
            (l.effort.as_str(), l.usage.as_str()),
            ("high", USAGE),
            "{l:?}"
        );
        // さらに 1 桁狭い → effort だけが落ちる。
        let l = layout_status(CWD, MODEL, "high", BRANCH, USAGE_FULL, USAGE, w - 1);
        assert_eq!((l.effort.as_str(), l.usage.as_str()), ("", USAGE), "{l:?}");
        assert_eq!(l.model, MODEL);
    }

    #[test]
    fn statusbar_with_effort_never_exceeds_width() {
        for usage in [("", ""), (USAGE_FULL, USAGE)] {
            for w in 0..=160usize {
                let l = layout_status(CWD, MODEL, "xhigh", BRANCH, usage.0, usage.1, w);
                assert!(rendered_width(&l) <= w, "width {w} overflowed: {l:?}");
                assert!(l.effort.is_empty() || l.effort == "xhigh", "{w}: {l:?}");
                assert!(
                    l.effort.is_empty() || l.model == MODEL,
                    "effort が出ている間、モデル名は詰めない: {w}: {l:?}"
                );
            }
        }
    }

    // ---- main layout ---------------------------------------------------------

    /// メイン列の縦割り: タブバー 1 行 → ペイン領域 → ステータスバー 2 行。ペインの上枠は
    /// タブ行の真下 (空き行は入れない。v0.1.16 の空き行 1 行は本人判断で撤回)。
    #[test]
    fn main_layout_puts_panes_right_below_tabbar() {
        let area = Rect {
            x: 21,
            y: 0,
            width: 100,
            height: 30,
        };
        let (tabbar, panes, status) = main_layout(area, true);
        assert_eq!(
            tabbar,
            Rect {
                x: 21,
                y: 0,
                width: 100,
                height: 1
            }
        );
        assert_eq!(panes.y, 1, "the pane frame starts right below the tab bar");
        assert_eq!((panes.x, panes.width, panes.height), (21, 100, 27));
        assert_eq!(
            status,
            Rect {
                x: 21,
                y: 28,
                width: 100,
                height: 2
            }
        );
    }

    /// 左にセッション一覧を出しているあいだはタブバーが 0 行で、その 1 行は
    /// ペインに回る (ペインの枠が一番上の行から始まる)。
    #[test]
    fn main_layout_without_tabbar_gives_the_row_to_the_panes() {
        let area = Rect {
            x: 28,
            y: 0,
            width: 100,
            height: 30,
        };
        let (tabbar, panes, status) = main_layout(area, false);
        assert_eq!(tabbar.height, 0);
        assert_eq!((panes.y, panes.height), (0, 28));
        assert_eq!((status.y, status.height), (28, 2));
        let (_, with_bar, _) = main_layout(area, true);
        assert_eq!(panes.height, with_bar.height + 1);
    }

    /// 領域は重ならず、上から順に隙間なく並ぶ (空き行なし)。
    #[test]
    fn main_layout_rows_are_contiguous_at_various_heights() {
        for h in [10u16, 24, 30, 60] {
            let area = Rect {
                x: 0,
                y: 0,
                width: 80,
                height: h,
            };
            for bar in [true, false] {
                let (tabbar, panes, status) = main_layout(area, bar);
                assert_eq!(panes.y, tabbar.y + tabbar.height, "h={h}");
                assert_eq!(status.y, panes.y + panes.height, "h={h}");
                assert_eq!(status.y + status.height, h, "h={h}");
            }
        }
    }

    // ---- pane frame ---------------------------------------------------------

    /// シェルペインは枠なし (フォーカス有無によらず None)。Claude ペインはフォーカス中が
    /// border_claude (オレンジ)、非フォーカスが border_idle (暗いグレー)。
    #[test]
    fn pane_frame_style_table() {
        let t = theme::default_theme();
        assert_eq!(
            pane_frame_style(false, true, &t),
            None,
            "フォーカス中のシェルも枠なし"
        );
        assert_eq!(pane_frame_style(false, false, &t), None);
        assert_eq!(pane_frame_style(true, true, &t), Some(t.border_claude));
        assert_eq!(pane_frame_style(true, false, &t), Some(t.border_idle));
    }

    // ペイン枠のタイトルは spawn した exe 名 (Pane.command) ではなく cwd の最後の
    // フォルダ名 (タブ初期名と同じ folder_title)。
    #[test]
    fn pane_title_shows_folder_name_not_exe() {
        let cwd = Path::new(r"C:\Users\mitam\Desktop\work\1_own\20_x\20_XTP3");
        assert_eq!(pane_title(1, cwd), " [1] 20_XTP3 ");
    }

    // ドライブ直下など file_name が無いパスは folder_title のフォールバック (フルパス)。
    #[test]
    fn pane_title_falls_back_to_full_path_at_drive_root() {
        assert_eq!(pane_title(2, Path::new(r"C:\")), r" [2] C:\ ");
    }

    /// 実際に枠を描いた上辺 (0 行目) にフォルダ名のタイトルが載り、exe 名が出ないこと。
    #[test]
    fn pane_frame_renders_folder_title_in_top_border() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let cwd = Path::new(r"C:\Users\mitam\Desktop\work\1_own\20_x\20_XTP3");
        let theme = theme::default_theme();
        let mut term = Terminal::new(TestBackend::new(40, 3)).unwrap();
        term.draw(|f| {
            f.render_widget(
                pane_block(pane_title(1, cwd), theme.border_claude),
                f.area(),
            );
        })
        .unwrap();
        let buf = term.backend().buffer();
        let top: String = (0..40).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(top.contains("[1] 20_XTP3"), "top border: {top:?}");
        assert!(!top.contains(".exe"), "top border: {top:?}");
    }

    /// 枠は通常の箱線 (┌ ─ ┐ │ └ ┘)。v0.1.17 の細線 (1/8 ブロック) は本人判断で撤回。
    #[test]
    fn pane_block_draws_plain_box_lines() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let cwd = Path::new(r"C:\Users\mitam\Desktop\work\1_own\20_x\20_XTP3");
        let theme = theme::default_theme();
        let mut term = Terminal::new(TestBackend::new(24, 4)).unwrap();
        term.draw(|f| {
            f.render_widget(
                pane_block(pane_title(1, cwd), theme.border_claude),
                f.area(),
            );
        })
        .unwrap();
        let buf = term.backend().buffer();
        let row = |y: u16| (0..24).map(|x| buf[(x, y)].symbol()).collect::<String>();
        assert_eq!(row(0), "┌ [1] 20_XTP3 ─────────┐");
        assert_eq!(row(1), "│                      │");
        assert_eq!(row(2), "│                      │");
        assert_eq!(row(3), "└──────────────────────┘");
        // 線もフォルダ名も枠の色 (フォーカス中はオレンジ)。
        assert_eq!(buf[(0, 0)].fg, theme.border_claude.fg.unwrap());
        assert_eq!(buf[(14, 0)].fg, theme.border_claude.fg.unwrap());
        assert_eq!(buf[(2, 0)].fg, theme.border_claude.fg.unwrap());
    }

    // ---- tab label ---------------------------------------------------------

    // タスクがあれば「N:タスク」形式になる
    #[test]
    fn tab_label_uses_task_when_present() {
        assert_eq!(
            tab_label(1, "ccnest", Some("Fix the tab bar"), 20),
            "1:Fix the tab bar"
        );
    }

    // タスクが無ければ従来どおりタイトル
    #[test]
    fn tab_label_falls_back_to_title() {
        assert_eq!(tab_label(2, "ccnest", None, 20), "ccnest");
    }

    // 長いタスクは … で切り詰められ、上限幅を超えない
    #[test]
    fn tab_label_truncates_with_ellipsis() {
        let l = tab_label(1, "t", Some("a very long task description here"), 20);
        assert!(l.ends_with('…'), "{l:?}");
        assert!(width_of(&l) <= 20, "{l:?}");
    }

    // タブの幅は 16 セルまで (2026-11-15 に 20 → 16・ユーザー要望「タブの文字を短く」)。
    // 日本語タブ名の目安 (全角 6 文字) は「N:」を付けても切れない
    #[test]
    fn tab_label_max_fits_a_six_wide_char_name_and_cuts_longer_ones() {
        assert_eq!(TAB_LABEL_MAX, 16);
        assert_eq!(
            tab_label(2, "t", Some("決済GMO移行"), TAB_LABEL_MAX),
            "2:決済GMO移行"
        );
        assert_eq!(
            tab_label(12, "t", Some("ネームギアDNS"), TAB_LABEL_MAX),
            "12:ネームギアDNS"
        );
        let l = tab_label(3, "t", Some("ホワイトニング相談の準備"), TAB_LABEL_MAX);
        assert!(l.ends_with('…'), "{l:?}");
        assert!(width_of(&l) <= 16, "{l:?}");
    }

    // 全幅ループ不変条件: どの幅でもはみ出さない (全角タスク含む)
    #[test]
    fn tab_label_never_exceeds_width_across_the_whole_range() {
        for w in 0..=40usize {
            for task in [
                Some("タブバーの実装をしてください"),
                Some("fix tests"),
                None,
            ] {
                let l = tab_label(3, "タイトル", task, w);
                assert!(width_of(&l) <= w, "w={w} task={task:?}: {l:?}");
            }
        }
    }

    // マーカー付きラベルは「絵文字 + 半角スペース + 従来ラベル」
    #[test]
    fn tab_label_marked_prepends_emoji() {
        assert_eq!(
            tab_label_marked(Some("🟩"), 1, "ccnest", Some("fix tests"), 20),
            "🟩 1:fix tests"
        );
        assert_eq!(
            tab_label_marked(Some("🟨"), 2, "ccnest", None, 20),
            "🟨 ccnest"
        );
    }

    // 手で付けた名前 (ダブルクリック / Alt+F) は Claude のタスク名より優先して
    // 「N:名前」で出る。無ければ今までどおりタスク名、それも無ければタイトル
    #[test]
    fn user_title_wins_over_the_task_name() {
        let name = shown_tab_name(Some("決済まわり"), Some("fix-payment-webhook"));
        assert_eq!(
            tab_label_marked(Some("🟨"), 2, "ccnest", name, TAB_LABEL_MAX),
            "🟨 2:決済まわり"
        );
        // タスク名がまだ無いタブ (起動直後・shell) でも、付けた名前は出る
        assert_eq!(
            tab_label_marked(
                None,
                3,
                "ccnest",
                shown_tab_name(Some("メモ"), None),
                TAB_LABEL_MAX
            ),
            "3:メモ"
        );
        assert_eq!(
            tab_label_marked(
                Some("🟢"),
                1,
                "ccnest",
                shown_tab_name(None, Some("fix tests")),
                TAB_LABEL_MAX
            ),
            "🟢 1:fix tests"
        );
        assert_eq!(
            tab_label_marked(None, 1, "ccnest", shown_tab_name(None, None), TAB_LABEL_MAX),
            "ccnest"
        );
        // 長い名前も 16 セルで切る
        let long = shown_tab_name(Some("とても長いタブの名前を付けてみた"), None);
        let l = tab_label(4, "t", long, TAB_LABEL_MAX);
        assert!(l.ends_with('…') && width_of(&l) <= TAB_LABEL_MAX, "{l:?}");
    }

    // 右へ小さく寄せたタブは「マーカー + 番号」だけ (4〜5 桁)
    #[test]
    fn tab_label_small_is_marker_and_number_only() {
        assert_eq!(tab_label_small(Some("🟢"), 3), "🟢3");
        assert_eq!(tab_label_small(Some("🟢"), 12), "🟢12");
        assert_eq!(tab_label_small(None, 7), "7");
        assert_eq!(width_of(&tab_label_small(Some("🟢"), 3)), 3);
        assert_eq!(width_of(TAB_GROUP_DIVIDER), 1);
    }

    // 保留のタブは「灰色の丸 + 番号」だけ (2〜3 桁)。前面なら名前つき。
    #[test]
    fn held_tab_label_is_grey_dot_and_number() {
        assert_eq!(tab_label_small(Some(HELD_MARKER), 5), "●5");
        assert_eq!(tab_label_small(Some(HELD_MARKER), 12), "●12");
        assert_eq!(width_of(HELD_MARKER), 1, "文字の丸は 1 桁");
        assert_eq!(width_of(&tab_label_small(Some(HELD_MARKER), 5)), 2);
        assert_eq!(
            tab_label_marked(
                Some(HELD_MARKER),
                5,
                "ccnest",
                Some("決済まわり"),
                TAB_LABEL_MAX
            ),
            "● 5:決済まわり"
        );
    }

    // 眠っているペインの枠には、止まっていることと起こし方を出す
    #[test]
    fn asleep_pane_title_says_how_to_wake() {
        let t = pane_title_asleep(3, Path::new(r"C:\work\ccnest"));
        assert!(t.starts_with(" [3] ccnest "), "{t:?}");
        assert!(t.contains("保留中") && t.contains("Alt+C で再開"), "{t:?}");
    }

    // 保留のマーカーは状態で変わらない (実行中でも対応待ちでも、shell だけでも)。
    #[test]
    fn tab_marker_held_ignores_the_status() {
        for status in [
            ClaudeStatus::Busy,
            ClaudeStatus::Background,
            ClaudeStatus::NeedsAttention,
            ClaudeStatus::Idle,
        ] {
            assert_eq!(tab_marker(true, true, status), Some(HELD_MARKER));
            assert_eq!(tab_marker(true, false, status), Some(HELD_MARKER));
            assert_eq!(
                tab_marker(false, true, status),
                Some(status_marker(status)),
                "保留でなければ状態のマーカー"
            );
            assert_eq!(tab_marker(false, false, status), None, "shell だけのタブ");
        }
    }

    // マーカー None (shell のみのタブ) は従来ラベルそのまま
    #[test]
    fn tab_label_marked_none_is_plain() {
        assert_eq!(tab_label_marked(None, 2, "ccnest", None, 20), "ccnest");
    }

    // マーカーを足しても全体幅は「本文上限 + 絵文字2 + 空白1」を超えない
    #[test]
    fn tab_label_marked_width_bound() {
        for w in 0..=40usize {
            for task in [Some("タブバーの実装をしてください"), None] {
                let l = tab_label_marked(Some("🟨"), 3, "タイトル", task, w);
                assert!(width_of(&l) <= w + 3, "w={w} task={task:?}: {l:?}");
            }
        }
    }

    /// タブバー 1 行を TestBackend に描いた結果の文字列を取り出す。
    fn render_tab_row(labels: &[(&str, Style)], width: u16) -> String {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let mut term = Terminal::new(TestBackend::new(width, 1)).unwrap();
        term.draw(|f| {
            let mut spans = Vec::new();
            for (text, style) in labels {
                spans.push(Span::styled(format!(" {text} "), *style));
                spans.push(Span::raw(" "));
            }
            f.render_widget(Paragraph::new(Line::from(spans)), f.area());
        })
        .unwrap();
        let buf = term.backend().buffer();
        (0..width)
            .map(|x| buf[(x, 0)].symbol())
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    fn item(label: &str, x: i32, offset: i32) -> TabItem {
        TabItem {
            label: label.to_string(),
            style: Style::default(),
            x,
            offset,
        }
    }

    /// `render_tab_items` を幅 `width` の 1 行に描いた結果 (バッファごと返す)。
    fn tab_items_buf(items: &[TabItem], floating: Option<(usize, i32)>, width: u16) -> Buffer {
        let area = Rect::new(0, 0, width, 1);
        let mut buf = Buffer::empty(area);
        let lifted = Style::default().bg(Color::Red);
        render_tab_items(&mut buf, area, items, floating, lifted);
        buf
    }

    fn row_of(buf: &Buffer) -> String {
        (0..buf.area.width)
            .map(|x| buf[(x, 0)].symbol())
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    fn abc() -> Vec<TabItem> {
        vec![item(" a ", 0, 0), item(" bb ", 4, 0), item(" c ", 9, 0)]
    }

    /// 止まっているときは、今までの並び (ラベル + 区切り 1 桁) と同じ。
    #[test]
    fn tab_items_at_rest_match_the_plain_row() {
        assert_eq!(row_of(&tab_items_buf(&abc(), None, 20)), " a   bb   c");
    }

    /// すべりの途中のタブは定位置からずれて描かれる。
    #[test]
    fn tab_items_draw_at_the_slide_offset() {
        let items = vec![item(" a ", 0, 0), item(" bb ", 4, 0), item(" c ", 9, 3)];
        assert_eq!(row_of(&tab_items_buf(&items, None, 20)), " a   bb      c");
        let items = vec![item(" a ", 0, 0), item(" bb ", 4, -1), item(" c ", 9, 0)];
        assert_eq!(row_of(&tab_items_buf(&items, None, 20)), " a  bb    c");
    }

    /// 浮いたタブは定位置を空け、指定の位置にほかのタブの上へ重なる (見た目も変える)。
    #[test]
    fn tab_items_floating_tab_overlays_and_leaves_its_slot_empty() {
        let buf = tab_items_buf(&abc(), Some((0, 6)), 20);
        assert_eq!(row_of(&buf), "     b a  c");
        assert_eq!(buf[(7, 0)].bg, Color::Red, "浮いたタブの見た目");
        assert_eq!(buf[(5, 0)].bg, Color::Reset, "下のタブはそのまま");
        // 範囲外の index は何も浮かせない (全部を定位置に描く)。
        assert_eq!(
            row_of(&tab_items_buf(&abc(), Some((9, 6)), 20)),
            " a   bb   c"
        );
    }

    /// 重ねる左端が絵文字の 2 桁目に当たったら、その絵文字は空白に戻す。
    #[test]
    fn tab_items_overlay_blanks_a_split_wide_char() {
        let items = vec![item("\u{1f7e8}x", 0, 0), item(" z ", 3, 0)];
        let buf = tab_items_buf(&items, Some((1, 1)), 10);
        assert_eq!(buf[(0, 0)].symbol(), " ", "割れた絵文字は消す");
        assert_eq!(buf[(2, 0)].symbol(), "z");
        // 割らない位置なら絵文字は残る。
        let buf = tab_items_buf(&items, Some((1, 2)), 10);
        assert_eq!(buf[(0, 0)].symbol(), "\u{1f7e8}");
    }

    /// 右にはみ出た分は切る。左は行の先頭で止める。行の外は描かない。
    #[test]
    fn tab_items_clip_to_the_row() {
        let items = vec![item(" abc ", 7, 0)];
        assert_eq!(row_of(&tab_items_buf(&items, None, 10)), "        ab");
        let items = vec![item(" abc ", 0, -4)];
        assert_eq!(row_of(&tab_items_buf(&items, None, 10)), " abc");
        let items = vec![item(" abc ", 10, 0)];
        assert_eq!(row_of(&tab_items_buf(&items, None, 10)), "");
    }

    // タスク付きラベルが実バッファに期待どおり並ぶ
    // (全角はTestBackendの継続セルが空白になるため、ここではASCIIで検証。
    //  全角の幅不変条件は tab_label_never_exceeds_width... 側で担保)
    #[test]
    fn tabbar_renders_task_labels_in_buffer() {
        let theme = theme::default_theme();
        let l1 = tab_label(1, "ccnest", Some("fix tests"), 20);
        let l2 = tab_label(2, "ccnest", None, 20);
        let row = render_tab_row(&[(&l1, theme.tab_active), (&l2, theme.tab_inactive)], 40);
        assert_eq!(row, " 1:fix tests   ccnest");
    }

    // ---- タブが多いときは名前を縮めて 1 行に収める (v0.1.61) ----

    /// 入るなら上限は今のまま (16)。
    #[test]
    fn fit_tab_cap_keeps_the_max_when_it_fits() {
        assert_eq!(fit_tab_cap(&[16, 16, 16], 30, 78), TabFit::Cap(16));
        assert_eq!(fit_tab_cap(&[16, 16, 16], 30, 200), TabFit::Cap(16));
    }

    /// あふれたら、入る最大の上限 (1 ずつ下げる)。
    #[test]
    fn fit_tab_cap_lowers_the_cap_until_it_fits() {
        // 3 枚 × 16 + 30 = 78。幅 77 → 15 (3×15+30 = 75)。幅 63 → 11 (63)。
        assert_eq!(fit_tab_cap(&[16, 16, 16], 30, 77), TabFit::Cap(15));
        assert_eq!(fit_tab_cap(&[16, 16, 16], 30, 63), TabFit::Cap(11));
        assert_eq!(fit_tab_cap(&[16, 16, 16], 30, 62), TabFit::Cap(10));
    }

    /// 短い名前のタブは縮めない (上限を超えている名前だけが縮む)。
    #[test]
    fn fit_tab_cap_does_not_shrink_short_names() {
        // 4 桁の名前は上限 8 でも 4 のまま: 8 + 4 + 16(固定) = 28。
        assert_eq!(fit_tab_cap(&[16, 4], 16, 28), TabFit::Cap(8));
        // 短い名前だけなら、どれだけ上限を下げても合計は変わらない。
        assert_eq!(fit_tab_cap(&[4, 5], 10, 18), TabFit::Small);
        assert_eq!(fit_tab_cap(&[4, 5], 10, 19), TabFit::Cap(16));
    }

    /// 上限 6 (TAB_LABEL_MIN) でも入らなければ Small。
    #[test]
    fn fit_tab_cap_gives_up_below_the_min() {
        assert_eq!(TAB_LABEL_MIN, 6);
        assert_eq!(fit_tab_cap(&[16, 16], 10, 22), TabFit::Cap(6));
        assert_eq!(fit_tab_cap(&[16, 16], 10, 21), TabFit::Small);
    }

    /// 幅 0・タブ 0 枚。
    #[test]
    fn fit_tab_cap_edge_cases() {
        assert_eq!(fit_tab_cap(&[], 0, 0), TabFit::Cap(TAB_LABEL_MAX));
        assert_eq!(fit_tab_cap(&[], 0, 100), TabFit::Cap(TAB_LABEL_MAX));
        assert_eq!(fit_tab_cap(&[8], 4, 0), TabFit::Small);
        assert_eq!(fit_tab_cap(&[], 5, 0), TabFit::Small);
    }

    /// 前面になれば名前つきになる右の組のタブの分は、いちばん大きい 1 枚ぶんを
    /// 空けておく (どれが前面でも上限が変わらない)。
    #[test]
    fn fit_tab_cap_reserves_room_for_one_spare_tab() {
        // 名前つき 2 枚 (16) + 固定 20。予備 (前置き 5、名前 16、小さいとき 6)。
        // 上限 c の合計 = 20 + 2c + max(0, 5 + c - 6) = 19 + 3c。
        assert_eq!(fit_tab_cap_spare(&[16, 16], 20, &[], 52), TabFit::Cap(16));
        assert_eq!(
            fit_tab_cap_spare(&[16, 16], 20, &[(5, 16, 6)], 52),
            TabFit::Cap(11)
        );
        // 予備は大きいほう 1 枚ぶんだけ (足し合わせない)。
        assert_eq!(
            fit_tab_cap_spare(&[16, 16], 20, &[(5, 16, 6), (5, 3, 6)], 52),
            TabFit::Cap(11)
        );
    }

    fn spec(
        number: usize,
        group: TabGroup,
        marker: Option<&'static str>,
        task: Option<&'static str>,
    ) -> TabSpec<'static> {
        TabSpec {
            number,
            group,
            active: false,
            marker,
            title: "ccnest",
            task,
            renaming: None,
        }
    }

    fn with_active(mut specs: Vec<TabSpec<'static>>, number: usize) -> Vec<TabSpec<'static>> {
        for s in &mut specs {
            s.active = s.number == number;
        }
        specs
    }

    /// 2026-12-05 のスクショに近い 14 タブ: 名前つき 11 (長い日本語の名前)・
    /// 右へ寄せた緑 2・保留 1。並べる順 (tab_order) のまま。
    fn fourteen_tabs() -> Vec<TabSpec<'static>> {
        const NAMES: [&str; 11] = [
            "ホワイトニング相談の準備",
            "決済GMO移行の確認",
            "ネームギアDNSの設定",
            "タブが多いと右が見切れる",
            "ダンススクールの入金待ち",
            "XTP6へ送る動画のサムネ",
            "PC移行の本番で分かったこと",
            "pooh さん Instagram",
            "秘書室の同日ノート",
            "ccnest のタブを縮める",
            "ココナラの返信下書き",
        ];
        let mut v: Vec<TabSpec<'static>> = NAMES
            .iter()
            .enumerate()
            .map(|(k, n)| spec(k + 1, TabGroup::Left, Some("🟨"), Some(n)))
            .collect();
        v.push(spec(
            12,
            TabGroup::Working,
            Some("🟢"),
            Some("緑が続いているタブ"),
        ));
        v.push(spec(
            13,
            TabGroup::Working,
            Some("🟢"),
            Some("もう一つの緑のタブ"),
        ));
        v.push(spec(
            14,
            TabGroup::Held,
            Some(HELD_MARKER),
            Some("保留のタブ"),
        ));
        v
    }

    /// 直す前 (v0.1.60) の並べ方: 名前は 16 桁まで、右の組は前面でなければ小さく。
    fn legacy_row(specs: &[TabSpec], grouping: bool) -> (Vec<String>, Vec<u16>, Vec<u16>) {
        let (mut labels, mut xs, mut dividers) = (Vec::new(), Vec::new(), Vec::new());
        let mut x: u16 = 0;
        let mut prev: Option<TabGroup> = None;
        for s in specs {
            if grouping && prev.is_some_and(|g| g != s.group) {
                dividers.push(x);
                x += TAB_GROUP_DIVIDER_W;
            }
            prev = Some(s.group);
            let label = if let Some(r) = s.renaming {
                format!(" {r}\u{258e} ")
            } else if s.group != TabGroup::Left && !s.active {
                format!(" {} ", tab_label_small(s.marker, s.number))
            } else {
                format!(
                    " {} ",
                    tab_label_marked(s.marker, s.number, s.title, s.task, TAB_LABEL_MAX)
                )
            };
            xs.push(x);
            x += width_of(&label) as u16 + 1;
            labels.push(label);
        }
        (labels, xs, dividers)
    }

    /// 並べた結果の右端 (最後のタブの終わり)。
    fn row_end(row: &TabRow) -> usize {
        row.labels
            .last()
            .zip(row.xs.last())
            .map_or(0, |(l, x)| *x as usize + width_of(l))
    }

    /// 並べた結果を幅 `width` の 1 行に描く。
    fn tab_row_buf(row: &TabRow, width: u16) -> Buffer {
        let items: Vec<TabItem> = row
            .labels
            .iter()
            .zip(&row.xs)
            .map(|(l, x)| item(l, *x as i32, 0))
            .collect();
        tab_items_buf(&items, None, width)
    }

    /// 幅 200 に 14 タブ: 名前を縮めて全部の番号が行に出る (どのタブも行の中)。
    #[test]
    fn tab_row_fits_fourteen_tabs_in_200_cells() {
        let specs = with_active(fourteen_tabs(), 11);
        // 直す前は右へはみ出していた (= 見えない・押せないタブがあった)。
        let (ll, lx, _) = legacy_row(&specs, true);
        assert!(*lx.last().unwrap() as usize + width_of(ll.last().unwrap()) > 200);

        let row = layout_tab_row(&specs, 200, true);
        assert_eq!(row.labels.len(), 14);
        assert!(row_end(&row) <= 200, "end {} > 200", row_end(&row));
        assert!(row.xs.iter().all(|x| *x < 200), "tab_rects に 14 件入る");
        let text = row_of(&tab_row_buf(&row, 200));
        for n in 1..=11 {
            assert!(text.contains(&format!(" {n}:")), "{n}: {text}");
        }
        for n in 12..=14 {
            assert!(text.contains(&format!("{n}")), "{n}: {text}");
        }
        // 名前は縮めたしるしの … で終わる。
        assert!(
            row.labels[0].trim_end().ends_with('…'),
            "{:?}",
            row.labels[0]
        );
        // 縮めても上限 6 は下回らない (= Small ではない)。
        assert!(row.labels[1].contains("2:"), "{:?}", row.labels[1]);
    }

    /// 同じ顔ぶれなら、どれが前面でも各タブの位置は変わらない
    /// (押した瞬間に動くとダブルクリックの 2 回目が隣に当たる)。
    #[test]
    fn tab_row_positions_do_not_depend_on_the_active_tab() {
        let base = layout_tab_row(&with_active(fourteen_tabs(), 1), 200, true);
        for active in 2..=11 {
            let row = layout_tab_row(&with_active(fourteen_tabs(), active), 200, true);
            assert_eq!(row.xs, base.xs, "active = {active}");
            assert_eq!(row.labels, base.labels, "active = {active}");
        }
        // 右の組のタブが前面になっても (名前つきになる)、左の組の位置は動かず、
        // 名前つきになったタブも行の中に入る。
        for active in 12..=14 {
            let row = layout_tab_row(&with_active(fourteen_tabs(), active), 200, true);
            assert_eq!(row.xs[..12], base.xs[..12], "active = {active}");
            assert!(
                row_end(&row) <= 200,
                "active = {active}: end {}",
                row_end(&row)
            );
            let k = active - 1;
            assert!(
                row.labels[k].contains(&format!("{active}:")),
                "前面のタブは名前つき: {:?}",
                row.labels[k]
            );
        }
    }

    /// 前面のタブも同じ上限で縮める (特別扱いしない)。
    #[test]
    fn tab_row_shrinks_the_active_tab_too() {
        let row = layout_tab_row(&with_active(fourteen_tabs(), 3), 200, true);
        assert_eq!(width_of(&row.labels[2]), width_of(&row.labels[3]));
    }

    /// 入るときは直す前と 1 桁も変わらない (幅 200・5 タブ ほか)。
    #[test]
    fn tab_row_is_unchanged_when_everything_fits() {
        let five: Vec<TabSpec<'static>> = fourteen_tabs()
            .into_iter()
            .filter(|s| [1, 2, 3, 12, 14].contains(&s.number))
            .collect();
        for active in [1, 3, 12] {
            let specs = with_active(five.clone(), active);
            let row = layout_tab_row(&specs, 200, true);
            let (l, x, d) = legacy_row(&specs, true);
            assert_eq!((row.labels, row.xs, row.dividers), (l, x, d));
        }
        // 幅を狭めていっても、直す前の並びが入る幅ではずっと同じ。
        let specs = with_active(five, 2);
        let (l, x, d) = legacy_row(&specs, true);
        let need = *x.last().unwrap() as usize + width_of(l.last().unwrap());
        // 右の組の分の予備 (前面になったときの名前) も入る幅から上では同じ。
        let spare = 100;
        assert!(need < spare, "need {need}");
        for w in spare..=220 {
            let row = layout_tab_row(&specs, w, true);
            assert_eq!(
                (row.labels.clone(), row.xs.clone(), row.dividers.clone()),
                (l.clone(), x.clone(), d.clone()),
                "w = {w}"
            );
        }
    }

    /// 名前の入力中のタブは縮めない (打っている文字をそのまま見せる)。
    #[test]
    fn tab_row_keeps_the_rename_input_whole() {
        let mut specs = with_active(fourteen_tabs(), 4);
        specs[3].renaming = Some("新しい名前をここに打っている途中");
        let row = layout_tab_row(&specs, 200, true);
        assert_eq!(row.labels[3], " 新しい名前をここに打っている途中\u{258e} ");
        assert!(row_end(&row) <= 200);
    }

    /// 上限 6 でも入らないときは、左の組も前面でなければ「マーカー + 番号」。
    /// 前面のタブは上限 6 で名前つき。
    #[test]
    fn tab_row_goes_small_when_even_the_min_does_not_fit() {
        let specs = with_active(fourteen_tabs(), 10);
        let row = layout_tab_row(&specs, 100, true);
        assert!(row_end(&row) <= 100, "end {}", row_end(&row));
        assert_eq!(row.labels[0], " 🟨1 ");
        assert_eq!(row.labels[10], " 🟨11 ");
        assert_eq!(
            row.labels[9],
            format!(
                " 🟨 {} ",
                tab_label(10, "", Some("ccnest のタブを縮める"), TAB_LABEL_MIN)
            )
        );
        assert_eq!(row.labels[9], " 🟨 10:cc… ");
        let text = row_of(&tab_row_buf(&row, 100));
        for n in 1..=14 {
            assert!(text.contains(&format!("{n}")), "{n}: {text}");
        }
    }

    /// 並びを変えない設定 (CCNEST_TAB_GROUP=off) でも同じ決まりで縮める。
    #[test]
    fn tab_row_fits_without_grouping() {
        let specs = with_active(fourteen_tabs(), 1);
        let row = layout_tab_row(&specs, 200, false);
        assert!(row.dividers.is_empty());
        assert!(row_end(&row) <= 200);
    }

    /// タブ 0 枚・幅 0 でも落ちない。
    #[test]
    fn tab_row_edge_cases() {
        let row = layout_tab_row(&[], 80, true);
        assert!(row.labels.is_empty() && row.xs.is_empty() && row.dividers.is_empty());
        let row = layout_tab_row(&with_active(fourteen_tabs(), 1), 0, true);
        assert_eq!(row.labels.len(), 14);
    }
}

// Version History
// ver0.1 - 2026-04-25 - Rendered file tree entries with type-specific icons and colors.
// ver0.2 - 2026-06-06 - Render the hardware cursor at the focused pane's child
//                       vt100 cursor position (respecting DECTCEM hide + scrollback),
//                       so apps relying on the real terminal cursor (e.g. Claude
//                       Code) show a visible, correctly-shaped, moving cursor.
// ver0.3 - 2026-07-12 - Selection rows are buffer-absolute; convert to screen rows
//                       once per frame in PaneCells::render so the highlight stays
//                       glued to content across scrolling and streaming output.
// ver0.4 - 2026-07-20 - Status bar line 1 now shows "cwd │ model │ ⎇ branch" with
//                       explicit display-width truncation (cwd shrinks first, the
//                       model name is protected last). Segment assembly lives in
//                       the pure `status_line` so it can be asserted against a
//                       real TestBackend buffer.
// ver0.5 - 2026-08-11 - タブラベルを「N:タスク名」(20 セル上限・ellipsize_right)
//                       に変更し、Claude 状態色 (busy=緑 / attention=黄 /
//                       done-unseen=マゼンタ) を fg 差し替えで適用。サイドバーの
//                       Panes 行にも同じ状態色を反映。
// ver0.6 - 2026-08-11 - タブ先頭に状態マーカー絵文字 (🟢 実行中 / 🟡 こちらの番 =
//                       アイドル+許可待ち / 🟣 未閲覧完了) を追加。claude ペインを
//                       含むタブのみ。文字色だけでは判別しづらいという実使用
//                       フィードバックへの対応。
// ver0.7 - 2026-08-11 - マーカーを四角セット 🟩🟨🟪 に変更 (ユーザー選定)。
// ver0.8 - 2026-09-06 - 描画クロージャから毎フレームの pane.resize を撤去
//                       (同サイズでも ResizePseudoConsole + vt100 set_size が
//                       33 回/秒走っていた)。サイズ合わせは event.rs
//                       sync_pane_sizes が描画後の矩形差分で行う。PaneCells は
//                       cell.contents() のセルごと String 確保をやめ、
//                       Cell::write_contents でスクラッチを使い回す。
// ver0.9 - 2026-09-26 - Shell panes (claude_running == false) are drawn without
//                       the frame and the " [id] command " title row so a pane
//                       restarted as a shell (Ctrl+C x2) looks like a plain
//                       console; pure pane_frame_style() decides (Claude panes
//                       keep border_claude / border_idle).
// ver0.10 - 2026-09-27 - Pane frame title shows the cwd folder name
//                       (" [id] folder ", pure pane_title() via app::folder_title)
//                       instead of the spawned exe name, which in practice was the
//                       CCNEST_CLAUDE_BIN shim ("ccnest-claude-launcher.exe").
// ver0.11 - 2026-09-27 - One blank row (TABBAR_GAP_ROWS) between the tab bar and
//                       the pane area, so the orange top border and its
//                       " [id] folder " title no longer sit right under the tab
//                       row. The vertical split lives in the pure main_layout().
// ver0.12 - 2026-09-27 - Claude pane frame drawn with McGugan one-eighth lines
//                       (border::ONE_EIGHTH_TALL via pure pane_block()): the top
//                       edge ▔ sits on the top of its row, half a row higher than
//                       the old box-drawing ─, with the folder-name title just
//                       below it; sides ▕ ▏ on the inner edges, bottom ▁.
// ver0.13 - 2026-09-27 - Reverted ver0.11 and ver0.12 per user feedback (the gap
//                       and the thin lines looked odd): no blank row under the
//                       tab bar and the plain box-drawing frame again, i.e. the
//                       ver0.10 look with the folder-name title. main_layout() and
//                       pane_block() stay as pure, tested helpers.
// ver0.14 - 2026-10-06 - Status bar row 1 gets a 4th segment after the branch:
//                        plan usage "5h 42% · wk 18% · Fable 7%" (App::usage_label),
//                        coloured by level (sky / yellow ≥70% / bold red ≥90%).
//                        Trim order is cwd → branch → usage (dropped whole, never
//                        ellipsized) → model.
// ver0.15 - 2026-10-10 - Status-bar usage segment carries the reset countdown
//                        (UsageLabel.full, e.g. "5h 42% ⏳2h10m · wk 18% ·
//                        Fable 7% ⏳2d9h"). Trim order is now cwd → branch →
//                        countdowns (swap in UsageLabel.bare) → usage whole →
//                        model; the segment is still never ellipsized.
// ver0.16 - 2026-11-08 - Status is shown by the tab marker only (🟢 running /
//                        🟧 your turn); tab_label_style and the per-status text
//                        tint are removed. Panes rows carry the same marker via
//                        PaneRow::display. Pane frame colours are unchanged.
// ver0.17 - 2026-11-09 - Your-turn marker is 🟨 again (was 🟧 in ver0.16).
// ver0.18 - 2026-11-14 - Third tab marker 🔵 (ClaudeStatus::Background: the reply
//                        ended but a background shell / agent is still running),
//                        via status_marker; a tab folds its panes as
//                        NeedsAttention > Busy > Background > Idle.
// ver0.19 - 2026-11-15 - Tab bar is drawn tab by tab (render_tab_items) instead
//                        of one Paragraph line: a tab that was pushed aside by a
//                        drag, or dropped, is drawn at its slot plus the slide
//                        offset (Tab::slide), and the tab being dragged floats
//                        at the pointer in theme.tab_floating on top of the
//                        others while its slot stays empty. tab_rects still
//                        records the slots, not the animated positions.
// ver0.20 - 2026-11-15 - TAB_LABEL_MAX 20 → 16 cells (user request: shorter tab
//                        text). Fits "NN:" plus a 6-wide-char Japanese name.
// ver0.21 - 2026-11-21 - The tab label shows Tab.user_title (a name given by
//                        hand) ahead of the task name. While a name is being
//                        edited and nothing has been typed yet, the tab is
//                        drawn in theme.tab_rename_selected (the name is
//                        selected as a whole).
// ver0.22 - 2026-11-21 - draw_tabbar draws in App::tab_order(): named tabs on
//                        the left, a divider (TAB_GROUP_DIVIDER), then parked
//                        working tabs as marker + number (tab_label_small).
//                        The active tab keeps its name where it is. The
//                        floating tab index is mapped to its item position.
// ver0.22 - 2026-11-21 - Tabs on hold (Alt+C): drawn at the far right as
//                        HELD_MARKER (a text dot, painted with
//                        theme.tab_held) + number, whatever the status
//                        (pure tab_marker). The front tab keeps its name.
//                        A divider is drawn at every group boundary
//                        (named │ parked green │ on hold). With
//                        CCNEST_TAB_GROUP=off a held tab is drawn small in
//                        place.
// ver0.23 - 2026-11-21 - A sleeping pane (held tab whose Claude was stopped to
//                        free memory) shows a note in its frame title
//                        (pane_title_asleep). While App::notice is set, the
//                        bottom line of the status bar shows it instead of
//                        the key hints.
// ver0.24 - 2026-11-21 - The frame title of a sleeping pane names the key that
//                        wakes it: "Alt+C で再開" (was "キーを押すと続きから再開",
//                        which did not say which key).
// ver0.25 - 2026-12-05 - When the tabs do not fit on one line, the names are
//                        shortened (v0.1.61): fit_tab_cap / fit_tab_cap_spare
//                        lower the name cap from TAB_LABEL_MAX (16) one cell at
//                        a time down to TAB_LABEL_MIN (6); below that every tab
//                        but the active one is marker + number (TabFit::Small).
//                        The cap depends only on the tabs and their names (the
//                        active tab is cut like the others, and room is kept
//                        for one parked / held tab to show its name), so a
//                        click never moves the tabs. draw_tabbar gathers
//                        TabSpec, lays them out with the pure layout_tab_row,
//                        then draws; unchanged while everything fits.
// ver0.26 - 2026-12-12 - The sessions list on the left (v0.1.63 P1): the
//                        sidebar is SIDEBAR_W (28, was 21) wide; while the
//                        Sessions section is shown (sessions_shown: visible,
//                        Sessions, 90 columns or wider) draw_tabbar is not
//                        called and main_layout(area, false) gives the tab-bar
//                        row to the panes. draw_sessions lays out the tabs in
//                        App::tab_order with sidebar::sessions::build_rows,
//                        scrolls with SidebarState::sessions_offset, colours
//                        rows like the tab bar (tab_active / tab_held /
//                        tab_rename_selected) and pushes each row into
//                        tab_rects, so event.rs handles clicks as for tabs.
//                        draw() returns the list's rect (sessions_rect).
//                        width_of / ellipsize_left / ellipsize_right are
//                        pub(crate) for sidebar::sessions.
// ver0.27 - 2026-12-12 - Session groups (v0.1.64 P2): draw() records the terminal width
//                        (SidebarState::term_w) and returns the group headers' rects
//                        (group_rects); draw_sessions draws session_entries() through
//                        sessions::build_list (header rows in theme.session_header, the held
//                        header grey) and opens the front tab's group when the front changes.
//                        Context-menu labels are Cow.
// ver0.28 - 2026-12-12 - v0.1.66: draw_sessions leaves one blank line above each group
//                        header (sessions::visual_lines); the scroll offset counts drawn
//                        lines, the keyboard cursor still counts rows.
// ver0.29 - 2026-12-13 - v0.1.67: the status bar hint (STATUS_HINT) shows
//                        `Alt+↑↓:tab  Alt+←→:🟨` before `Alt+F:rename`.
// ver0.30 - 2026-12-13 - v0.1.68: `Alt+↑↓:tab  Alt+←→:🟨` moved to the end of
//                        STATUS_HINT (after `Ctrl+Q:quit`) so a narrow window still
//                        shows the older hints.
// ver0.31 - 2026-12-13 - v0.1.68: the sidebar is drawn at effective_width(app.sidebar.width,
//                        term width) (SIDEBAR_W moved to sidebar::SIDEBAR_DEFAULT_W); draw()
//                        returns the sidebar's right border column (sidebar_border, 1 cell
//                        wide, full height). While app.sidebar_resize is set, an orange
//                        guide line (theme.border_claude `│`) is drawn at the pointer's column
//                        over the sidebar's height, below the context menu.
// ver0.32 - 2026-12-13 - v0.1.71: the sessions list puts a parent tab in Bucket::Parent
//                        (bucket_of(topic, held, parent)) = the 「親」 header on top.
// ver0.33 - 2026-12-16 - v0.1.74: comment only — group_rects still holds the whole header
//                        row; only its mark (event::on_fold_mark) folds the group.
// ver0.34 - 2027-01-01 - v0.1.84: the status bar shows the effort after the model name
//                        (StatusLayout.effort / model_block); dropped whole after the
//                        countdowns and before the usage part.
// ver0.35 - 2027-01-01 - v0.1.86: PaneCells draws a blank instead of a wide character whose
//                        second half would be outside the pane (it broke the right border).
