pub mod claude_ctx;
pub mod filetree;
pub mod git;
pub mod panelist;
pub mod sessions;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Sessions = 0,
    FileTree = 1,
    Claude = 2,
    Git = 3,
    Panes = 4,
}

/// 節の数 (`cursors` の数・Ctrl+1..Ctrl+5)。
pub const SECTION_COUNT: usize = 5;

impl Section {
    pub fn all() -> [Section; SECTION_COUNT] {
        [
            Section::Sessions,
            Section::FileTree,
            Section::Claude,
            Section::Git,
            Section::Panes,
        ]
    }
    pub fn title(self) -> &'static str {
        match self {
            Section::Sessions => "Sessions",
            Section::FileTree => "Files",
            Section::Claude => "Claude",
            Section::Git => "Git",
            Section::Panes => "Panes",
        }
    }
}

/// 窓の幅がこれより狭いときは、セッション一覧を閉じた扱いにしてタブバーを出す
/// (サイドバーを取るとペインが狭くなりすぎるため)。
pub const SESSIONS_MIN_TERM_W: u16 = 90;

/// 左のサイドバーの既定の幅 (枠込み)。v0.1.63 でセッション一覧のため 21 → 28。
/// v0.1.68 から右の枠線のドラッグで変えられる (`ui.json` に覚える)。
pub const SIDEBAR_DEFAULT_W: u16 = 28;

/// サイドバーの幅の下限 (枠込み)。
pub const SIDEBAR_MIN_W: u16 = 16;

/// サイドバーを広げても、ペインの側に残す桁数。
pub const PANE_KEEP_W: u16 = 40;

/// 純粋関数: 覚えた幅 `desired` を、幅 `term_w` の窓で描く幅。上は「窓 − 40」、
/// 下は 16 (窓が狭くて両方を守れないときは下限のほうが勝つ)。覚えた幅は変えず、
/// 描く幅だけ詰める。
pub fn effective_width(desired: u16, term_w: u16) -> u16 {
    desired
        .min(term_w.saturating_sub(PANE_KEEP_W))
        .max(SIDEBAR_MIN_W)
}

/// 純粋関数: 枠線を引いて離したポインタの桁 `col` (0 始まり) から、新しい幅
/// (= 桁 + 1 を [`effective_width`] の範囲に収めたもの)。離した桁に枠線が来る。
pub fn width_for_pointer(col: i32, term_w: u16) -> u16 {
    let w = col.saturating_add(1).clamp(0, i32::from(u16::MAX)) as u16;
    effective_width(w, term_w)
}

/// 純粋関数: サイドバーを描くか。`visible` (Ctrl+B で切り替える) が立っていても、
/// セッション一覧の節は窓の幅が [`SESSIONS_MIN_TERM_W`] より狭ければ描かない
/// (タブバーに戻す)。ほかの節 (Files など・自分で開くもの) は今までどおり幅を問わない。
pub fn sidebar_shown(visible: bool, active: Section, term_w: u16) -> bool {
    visible && (active != Section::Sessions || term_w >= SESSIONS_MIN_TERM_W)
}

/// 純粋関数: セッション一覧を出しているか (= 上のタブバーを描かない)。
pub fn sessions_shown(visible: bool, active: Section, term_w: u16) -> bool {
    active == Section::Sessions && sidebar_shown(visible, active, term_w)
}

/// 純粋関数: `CCNEST_SIDEBAR` の値から、起動時にサイドバー (セッション一覧) を
/// 出すか。`off` / `0` なら出さない (v0.1.62 までと同じ・上にタブバー)。
pub fn sidebar_default_from(value: Option<&str>) -> bool {
    !value.is_some_and(|v| v.trim().eq_ignore_ascii_case("off") || v.trim() == "0")
}

/// 起動時にサイドバーを出すか (`CCNEST_SIDEBAR`)。
pub fn sidebar_default_visible() -> bool {
    sidebar_default_from(std::env::var("CCNEST_SIDEBAR").ok().as_deref())
}

pub struct SidebarState {
    pub visible: bool,
    pub active: Section,
    pub cursors: [usize; SECTION_COUNT],
    pub cwd: PathBuf,
    pub file_tree: filetree::FileTree,
    pub git_info: Option<git::GitInfo>,
    /// Ctrl+F で Files を開く前にセッション一覧を出していたか (もう一度 Ctrl+F で
    /// Files を閉じたとき、サイドバーごと閉じずに一覧へ戻す)。
    pub files_from_sessions: bool,
    /// セッション一覧のスクロール位置 (先頭に出す行)。描画 (`&App`) が前面の
    /// タブの行を見せるために動かすので `Cell`。ホイールは `scroll_sessions`。
    pub sessions_scroll: Cell<usize>,
    /// 最後にスクロール位置を前面のタブへ合わせたときの (前面のタブ, 行の数)。
    /// 変わったときだけ合わせ直す (ホイールで動かした位置を毎回戻さない)。
    pub sessions_follow: Cell<Option<(usize, usize)>>,
    /// 最後に描いた窓の幅 (桁)。一覧を出しているか ([`sessions_shown`]) を描画の
    /// 外 (並び順・キー操作) でも同じに決めるため、描画が毎回入れる。描く前は 0
    /// (= 一覧は出ていない扱い)。
    pub term_w: Cell<u16>,
    /// たたんだグループ (見出しの名前)。窓ごとに覚える (保存しない)。描画が
    /// 「前面のタブのグループを開く」ために書き換えるので `RefCell`。
    pub folded: RefCell<HashSet<String>>,
    /// 最後に見た前面のタブ (前面が替わったら、そのタブのグループを開く)。
    pub fold_seen_active: Cell<Option<usize>>,
    /// 覚えた幅 (枠込み)。右の枠線をドラッグして離したときに替わる。描く幅は
    /// [`effective_width`] で窓に合わせて詰める (これ自体は変えない)。
    pub width: u16,
}

impl SidebarState {
    pub fn new(cwd: PathBuf) -> Self {
        let file_tree = filetree::FileTree::new(cwd.clone());
        let git_info = git::load(&cwd).ok();
        Self {
            visible: sidebar_default_visible(),
            active: Section::Sessions,
            cursors: [0; SECTION_COUNT],
            cwd,
            file_tree,
            git_info,
            files_from_sessions: false,
            sessions_scroll: Cell::new(0),
            sessions_follow: Cell::new(None),
            term_w: Cell::new(0),
            folded: RefCell::new(HashSet::new()),
            fold_seen_active: Cell::new(None),
            width: SIDEBAR_DEFAULT_W,
        }
    }

    /// 左にセッション一覧を出しているか (最後に描いた窓の幅で決める)。
    pub fn sessions_list_shown(&self) -> bool {
        sessions_shown(self.visible, self.active, self.term_w.get())
    }

    /// グループ `name` がたたんであるか。
    pub fn is_folded(&self, name: &str) -> bool {
        self.folded.borrow().contains(name)
    }

    /// グループ `name` の開閉を切り替える (見出しのクリック)。たたんだら true。
    pub fn toggle_fold(&self, name: &str) -> bool {
        let mut f = self.folded.borrow_mut();
        if f.remove(name) {
            false
        } else {
            f.insert(name.to_string());
            true
        }
    }

    /// グループ `name` を開く (たたんでいなければ何もしない)。
    pub fn unfold(&self, name: &str) {
        self.folded.borrow_mut().remove(name);
    }

    /// 前面のタブ `active` (そのグループ `name`) が前に見たときから替わっていたら、
    /// そのグループを開く (切り替えで前面になったら開く)。見出しを押して前面の
    /// タブのグループをたたんだときは、前面が替わるまでたたんだまま。
    pub fn open_group_of_new_front(&self, active: usize, name: &str) {
        if self.fold_seen_active.get() != Some(active) {
            self.unfold(name);
            self.fold_seen_active.set(Some(active));
        }
    }

    pub fn refresh(&mut self) {
        self.file_tree.refresh();
        self.git_info = git::load(&self.cwd).ok();
    }

    /// 2 秒 tick でファイルの木と git を読み直す必要があるか。セッション一覧は
    /// それを使わないので、出していても読まない (git status の全走査を止める)。
    pub fn wants_data(&self) -> bool {
        self.visible && self.active != Section::Sessions
    }

    pub fn cursor(&self) -> usize {
        self.cursors[self.active as usize]
    }

    pub fn set_cursor(&mut self, v: usize) {
        self.cursors[self.active as usize] = v;
    }

    pub fn move_cursor(&mut self, delta: i32, max: usize) {
        if max == 0 {
            self.set_cursor(0);
            return;
        }
        let cur = self.cursor() as i32;
        let next = (cur + delta).clamp(0, (max as i32).saturating_sub(1));
        self.set_cursor(next as usize);
    }

    pub fn cycle_section(&mut self) {
        let idx = self.active as usize;
        let next = (idx + 1) % SECTION_COUNT;
        self.active = Section::all()[next];
    }

    pub fn jump_section(&mut self, idx: u8) {
        if (idx as usize) < SECTION_COUNT {
            self.active = Section::all()[idx as usize];
        }
    }

    /// セッション一覧をホイールで `delta` 行動かす (上 = 負)。行の数に収めるのは
    /// 描画 (`sessions::clamp_scroll`)。
    pub fn scroll_sessions(&self, delta: i32) {
        let cur = self.sessions_scroll.get() as i64;
        self.sessions_scroll
            .set((cur + delta as i64).max(0) as usize);
    }

    /// 描画用: セッション一覧の先頭に出す行。前面のタブ (`active_row` 行目) か
    /// 行の数が前回から変わったときだけ前面の行が見える位置へ合わせ、そのあと
    /// 行の数に収める。結果は覚えておく。
    pub fn sessions_offset(&self, active_row: Option<usize>, rows: usize, height: usize) -> usize {
        let mut offset = self.sessions_scroll.get();
        let key = active_row.map(|r| (r, rows));
        if key != self.sessions_follow.get() {
            if let Some(r) = active_row {
                offset = sessions::scroll_for(r, offset, height);
            }
            self.sessions_follow.set(key);
        }
        let offset = sessions::clamp_scroll(offset, rows, height);
        self.sessions_scroll.set(offset);
        offset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> SidebarState {
        SidebarState {
            visible: true,
            active: Section::Sessions,
            cursors: [0; SECTION_COUNT],
            cwd: PathBuf::from("."),
            file_tree: filetree::FileTree::new(PathBuf::from("does-not-exist-ccnest")),
            git_info: None,
            files_from_sessions: false,
            sessions_scroll: Cell::new(0),
            sessions_follow: Cell::new(None),
            term_w: Cell::new(0),
            folded: RefCell::new(HashSet::new()),
            fold_seen_active: Cell::new(None),
            width: SIDEBAR_DEFAULT_W,
        }
    }

    #[test]
    fn sessions_list_is_shown_only_after_a_wide_enough_draw() {
        let s = state();
        assert!(!s.sessions_list_shown(), "描く前 (幅 0) は出ていない扱い");
        s.term_w.set(120);
        assert!(s.sessions_list_shown());
        s.term_w.set(80);
        assert!(!s.sessions_list_shown(), "90 桁未満");
    }

    #[test]
    fn toggle_fold_folds_and_opens() {
        let s = state();
        assert!(!s.is_folded("雑務"));
        assert!(s.toggle_fold("雑務"));
        assert!(s.is_folded("雑務"));
        assert!(!s.toggle_fold("雑務"));
        assert!(!s.is_folded("雑務"));
    }

    /// 前面が替わったら、そのタブのグループを開く。替わらないあいだは、
    /// 前面のタブのグループを手でたたんでもそのまま。
    #[test]
    fn a_new_front_tab_opens_its_group_once() {
        let s = state();
        s.toggle_fold("Spike");
        s.open_group_of_new_front(3, "Spike");
        assert!(!s.is_folded("Spike"), "前面になったら開く");
        s.toggle_fold("Spike");
        s.open_group_of_new_front(3, "Spike");
        assert!(s.is_folded("Spike"), "前面が同じなら手でたたんだまま");
        s.open_group_of_new_front(5, "雑務");
        assert!(s.is_folded("Spike"), "ほかのグループはそのまま");
        s.open_group_of_new_front(3, "Spike");
        assert!(!s.is_folded("Spike"), "また前面になったら開く");
    }

    #[test]
    fn sessions_is_the_first_section_and_the_others_move_back_one() {
        assert_eq!(Section::all()[0], Section::Sessions);
        assert_eq!(Section::Sessions as usize, 0);
        assert_eq!(Section::FileTree as usize, 1);
        assert_eq!(Section::Claude as usize, 2);
        assert_eq!(Section::Git as usize, 3);
        assert_eq!(Section::Panes as usize, 4);
        for (i, s) in Section::all().iter().enumerate() {
            assert_eq!(*s as usize, i);
        }
    }

    #[test]
    fn sidebar_is_shown_only_when_visible() {
        assert!(sidebar_shown(true, Section::Sessions, 200));
        assert!(!sidebar_shown(false, Section::Sessions, 200));
        assert!(!sidebar_shown(false, Section::FileTree, 200));
    }

    #[test]
    fn sessions_list_closes_below_90_columns() {
        assert!(sidebar_shown(true, Section::Sessions, 90));
        assert!(!sidebar_shown(true, Section::Sessions, 89));
        assert!(!sidebar_shown(true, Section::Sessions, 0));
        assert!(sessions_shown(true, Section::Sessions, 90));
        assert!(!sessions_shown(true, Section::Sessions, 89));
    }

    #[test]
    fn other_sections_stay_open_in_a_narrow_window() {
        for s in [
            Section::FileTree,
            Section::Claude,
            Section::Git,
            Section::Panes,
        ] {
            assert!(sidebar_shown(true, s, 60), "{s:?}");
            // ほかの節を開いているあいだは一覧ではない = タブバーを出す。
            assert!(!sessions_shown(true, s, 200), "{s:?}");
        }
    }

    #[test]
    fn sidebar_env_off_turns_the_default_off() {
        assert!(sidebar_default_from(None));
        assert!(sidebar_default_from(Some("")));
        assert!(sidebar_default_from(Some("on")));
        assert!(sidebar_default_from(Some("1")));
        assert!(!sidebar_default_from(Some("off")));
        assert!(!sidebar_default_from(Some("OFF")));
        assert!(!sidebar_default_from(Some(" off ")));
        assert!(!sidebar_default_from(Some("0")));
    }

    #[test]
    fn cycle_and_jump_cover_all_five_sections() {
        let mut s = state();
        let mut seen = vec![s.active];
        for _ in 0..SECTION_COUNT {
            s.cycle_section();
            seen.push(s.active);
        }
        assert_eq!(seen[SECTION_COUNT], Section::Sessions);
        assert_eq!(&seen[..SECTION_COUNT], &Section::all());
        s.jump_section(4);
        assert_eq!(s.active, Section::Panes);
        s.jump_section(5);
        assert_eq!(s.active, Section::Panes, "範囲外は無視");
        s.jump_section(0);
        assert_eq!(s.active, Section::Sessions);
    }

    #[test]
    fn data_is_read_only_for_sections_that_use_it() {
        let mut s = state();
        assert!(!s.wants_data(), "セッション一覧は木も git も使わない");
        s.active = Section::FileTree;
        assert!(s.wants_data());
        s.visible = false;
        assert!(!s.wants_data());
    }

    #[test]
    fn offset_follows_the_active_row_and_keeps_wheel_moves() {
        let s = state();
        // 13 行を 5 行で見る。前面は 10 行目 → 見える位置へ。
        assert_eq!(s.sessions_offset(Some(10), 13, 5), 6);
        // ホイールで上へ 3 行: 前面が変わらないあいだは戻さない。
        s.scroll_sessions(-3);
        assert_eq!(s.sessions_offset(Some(10), 13, 5), 3);
        // 前面が替わったら、その行が見える位置へ合わせ直す。
        assert_eq!(s.sessions_offset(Some(12), 13, 5), 8);
        // 下へ回しすぎても最後の行の下に空きは作らない。
        s.scroll_sessions(10);
        assert_eq!(s.sessions_offset(Some(12), 13, 5), 8);
        // 上へ回しすぎても 0 で止まる。
        s.scroll_sessions(-50);
        assert_eq!(s.sessions_offset(Some(12), 13, 5), 0);
    }

    #[test]
    fn effective_width_keeps_a_width_that_fits() {
        assert_eq!(effective_width(SIDEBAR_DEFAULT_W, 160), 28);
        assert_eq!(effective_width(40, 160), 40);
        assert_eq!(effective_width(120, 160), 120, "ちょうど窓 − 40");
    }

    #[test]
    fn effective_width_never_goes_below_16() {
        assert_eq!(effective_width(3, 160), SIDEBAR_MIN_W);
        assert_eq!(effective_width(0, 160), 16);
        assert_eq!(effective_width(15, 160), 16);
        assert_eq!(effective_width(16, 160), 16);
    }

    #[test]
    fn effective_width_leaves_40_columns_to_the_panes() {
        assert_eq!(effective_width(130, 160), 120);
        assert_eq!(effective_width(u16::MAX, 100), 60);
    }

    /// 窓を狭めたときは描く幅だけ詰める (覚えた幅は呼ぶ側がそのまま持つ)。
    /// 狭すぎて「窓 − 40」が 16 を切るときは 16 (下限のほうが勝つ)。
    #[test]
    fn effective_width_in_a_narrow_window_lets_the_minimum_win() {
        assert_eq!(effective_width(60, 90), 50);
        assert_eq!(effective_width(60, 50), 16);
        assert_eq!(effective_width(28, 30), 16);
        assert_eq!(effective_width(28, 0), 16, "描く前 (幅 0)");
    }

    /// ポインタの桁 (0 始まり) → 幅 = 桁 + 1 を範囲に収めたもの。
    #[test]
    fn width_for_pointer_is_column_plus_one_within_the_range() {
        assert_eq!(width_for_pointer(27, 160), 28);
        assert_eq!(width_for_pointer(39, 160), 40);
        assert_eq!(width_for_pointer(3, 160), 16, "左へ引きすぎ");
        assert_eq!(width_for_pointer(-5, 160), 16, "窓の外 (左)");
        assert_eq!(width_for_pointer(159, 160), 120, "右へ引きすぎ = 窓 − 40");
        assert_eq!(width_for_pointer(5000, 160), 120);
    }

    #[test]
    fn a_new_sidebar_starts_at_the_default_width() {
        assert_eq!(SIDEBAR_DEFAULT_W, 28);
        assert_eq!(state().width, 28);
    }

    #[test]
    fn offset_is_zero_when_everything_fits() {
        let s = state();
        s.scroll_sessions(4);
        assert_eq!(s.sessions_offset(Some(2), 3, 10), 0);
    }
}

// Version History
// ver0.4 - 2026-12-13 - v0.1.68: SidebarState.width (覚えた幅・既定 28 = SIDEBAR_DEFAULT_W を
//                       ui/mod.rs の SIDEBAR_W から移した)・SIDEBAR_MIN_W (16)・PANE_KEEP_W (40)・
//                       effective_width (描く幅 = 覚えた幅を 16〜窓 − 40 に詰める・下限が勝つ)・
//                       width_for_pointer (枠線を離した桁 + 1 を範囲に収める)。
// ver0.3 -2026-12-12 - v0.1.64 P2: term_w (最後に描いた窓の幅・sessions_list_shown)・
//                       たたんだグループ (folded・窓ごと・保存しない)・toggle_fold /
//                       unfold・open_group_of_new_front (前面が替わったらそのグループを開く)。
// ver0.2 - 2026-12-12 - v0.1.63 P1: Section::Sessions を先頭 (既定の節) に足した
//                       (Files 1 → 2 …・cursors は 5 個)。sidebar_shown /
//                       sessions_shown (一覧は窓の幅 90 桁未満で閉じた扱い)・
//                       CCNEST_SIDEBAR=off (sidebar_default_from)・起動時から表示・
//                       wants_data (一覧のあいだは木と git を読まない)・一覧の
//                       スクロール位置 (sessions_scroll / sessions_offset)。
// ver0.1 - 初版 (Files / Claude / Git / Panes の 4 節)
