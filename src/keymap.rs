use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Quit,
    SplitHorizontal,
    SplitVertical,
    NewTab,
    /// 直前に閉じたタブを開き直す (Ctrl+Shift+T)。
    ReopenClosedTab,
    /// OS クリップボードを貼り付ける (Ctrl+V)。画像なら Claude Code に Alt+V
    /// 相当 (`ESC v`) を送り、文字列なら bracketed-paste で流す。Windows
    /// Terminal が ctrl+v を自分のペーストに束縛していると ccnest まで届かない
    /// ので、WT 側で `{ "id": null, "keys": "ctrl+v" }` と外しておく前提。
    PasteClipboard,
    ClosePane,
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    /// 一覧 (タブバー) の順に次のタブへ (Alt+↓・Ctrl+Tab)。
    NextTab,
    /// 一覧の順に前のタブへ (Alt+↑・Ctrl+Shift+Tab)。
    PrevTab,
    /// 次の 🟨 (対応が必要) のタブへ (Alt+→)。🟢・保留・claude なしは飛ばす。
    NextAttentionTab,
    /// 前の 🟨 のタブへ (Alt+←)。
    PrevAttentionTab,
    ToggleSidebar,
    ToggleFileTree,
    SidebarSection(u8),
    SidebarCursorUp,
    SidebarCursorDown,
    SidebarOpenEntry,
    SidebarCycleSection,
    FocusSidebar,
    FocusContent,
    BeginRenameTab,
    /// 前面のタブの保留を切り替える (Alt+C)。保留のタブはタブバーの右端に
    /// 灰色のマーカー + 番号だけで出る。
    ToggleHoldTab,
    ScrollLineUp,
    ScrollLineDown,
    ScrollPageUp,
    ScrollPageDown,
    PassThrough,
}

pub fn resolve(ev: &KeyEvent, sidebar_focused: bool) -> Action {
    let ctrl = ev.modifiers.contains(KeyModifiers::CONTROL);
    let alt = ev.modifiers.contains(KeyModifiers::ALT);
    let shift = ev.modifiers.contains(KeyModifiers::SHIFT);

    // Alt+F → begin rename. (Ctrl+F は ToggleFileTree なので衝突しない。)
    if alt && matches!(ev.code, KeyCode::Char('f') | KeyCode::Char('F')) {
        return Action::BeginRenameTab;
    }

    // Alt+C → 保留の切り替え。Ctrl 付き (Ctrl+C = 中断・コピー、AltGr 相当の
    // Ctrl+Alt+C) は取らない: 保留のつもりで作業を止めないため、Ctrl+C とは
    // 別のキーにしてある。
    if alt && !ctrl && matches!(ev.code, KeyCode::Char('c') | KeyCode::Char('C')) {
        return Action::ToggleHoldTab;
    }

    // Global multiplexer hotkeys (prefix-less) — claimed before pass-through.
    if ctrl {
        // Ctrl+Shift+T は Ctrl+T (新しいタブ) より先に見る。
        if shift && matches!(ev.code, KeyCode::Char('t') | KeyCode::Char('T')) {
            return Action::ReopenClosedTab;
        }
        match ev.code {
            // Split: D = vertical (right), E = horizontal (down).
            KeyCode::Char('d') | KeyCode::Char('D') => return Action::SplitVertical,
            KeyCode::Char('e') | KeyCode::Char('E') => return Action::SplitHorizontal,
            KeyCode::Char('t') | KeyCode::Char('T') => return Action::NewTab,
            KeyCode::Char('w') | KeyCode::Char('W') => return Action::ClosePane,
            KeyCode::Char('b') | KeyCode::Char('B') => return Action::ToggleSidebar,
            KeyCode::Char('f') | KeyCode::Char('F') => return Action::ToggleFileTree,
            KeyCode::Char('q') | KeyCode::Char('Q') => return Action::Quit,
            // Ctrl+V = 貼り付け。Ctrl+Shift+V は WT の文字ペースト (逃げ道) に
            // 残すため ccnest は取らない。
            KeyCode::Char('v') | KeyCode::Char('V') if !shift => return Action::PasteClipboard,
            KeyCode::Char('1') => return Action::SidebarSection(0),
            KeyCode::Char('2') => return Action::SidebarSection(1),
            KeyCode::Char('3') => return Action::SidebarSection(2),
            KeyCode::Char('4') => return Action::SidebarSection(3),
            KeyCode::Char('5') => return Action::SidebarSection(4),
            // Pane focus on Ctrl+arrow.
            KeyCode::Left => return Action::FocusLeft,
            KeyCode::Right => return Action::FocusRight,
            KeyCode::Up => return Action::FocusUp,
            KeyCode::Down => return Action::FocusDown,
            // Legacy alias for tab switching.
            KeyCode::Tab => {
                return if shift {
                    Action::PrevTab
                } else {
                    Action::NextTab
                };
            }
            _ => {}
        }
    }
    if alt {
        match ev.code {
            // v0.1.67: Alt+↑↓ = 全部のタブ、Alt+←→ = 🟨 のタブだけ。
            KeyCode::Up => return Action::PrevTab,
            KeyCode::Down => return Action::NextTab,
            KeyCode::Left => return Action::PrevAttentionTab,
            KeyCode::Right => return Action::NextAttentionTab,
            _ => {}
        }
    }

    if shift && !ctrl && !alt {
        match ev.code {
            KeyCode::PageUp => return Action::ScrollPageUp,
            KeyCode::PageDown => return Action::ScrollPageDown,
            KeyCode::Up => return Action::ScrollLineUp,
            KeyCode::Down => return Action::ScrollLineDown,
            _ => {}
        }
    }

    // Sidebar-local navigation takes precedence when focus is in sidebar.
    if sidebar_focused {
        match ev.code {
            KeyCode::Up | KeyCode::Char('k') => return Action::SidebarCursorUp,
            KeyCode::Down | KeyCode::Char('j') => return Action::SidebarCursorDown,
            KeyCode::Enter => return Action::SidebarOpenEntry,
            KeyCode::Tab => return Action::SidebarCycleSection,
            KeyCode::Esc => return Action::FocusContent,
            _ => {}
        }
    }

    Action::PassThrough
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ctrl+V は ccnest の貼り付け (画像なら Claude に Alt+V 相当)。
    /// Ctrl+Shift+V は Windows Terminal の文字ペーストに残すので取らない。
    #[test]
    fn ctrl_v_is_paste_clipboard_but_ctrl_shift_v_passes_through() {
        for c in ['v', 'V'] {
            assert_eq!(
                resolve(
                    &KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL),
                    false
                ),
                Action::PasteClipboard
            );
        }
        let cs = KeyModifiers::CONTROL | KeyModifiers::SHIFT;
        assert_eq!(
            resolve(&KeyEvent::new(KeyCode::Char('V'), cs), false),
            Action::PassThrough
        );
        // サイドバーにフォーカス中でもキーの意味は同じ (無視は handle_key 側)。
        assert_eq!(
            resolve(
                &KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL),
                true
            ),
            Action::PasteClipboard
        );
        // Alt+V はそのまま子へ通す (Claude Code の画像ペースト)。
        assert_eq!(
            resolve(&KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT), false),
            Action::PassThrough
        );
    }

    /// Ctrl+1..Ctrl+5 = サイドバーの節 (Sessions / Files / Claude / Git / Panes)。
    #[test]
    fn ctrl_digits_jump_to_the_five_sidebar_sections() {
        for (c, idx) in [('1', 0), ('2', 1), ('3', 2), ('4', 3), ('5', 4)] {
            assert_eq!(
                resolve(
                    &KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL),
                    false
                ),
                Action::SidebarSection(idx)
            );
            assert_eq!(
                crate::sidebar::Section::all()[idx as usize] as u8,
                idx,
                "{c}"
            );
        }
        assert_eq!(
            resolve(
                &KeyEvent::new(KeyCode::Char('6'), KeyModifiers::CONTROL),
                false
            ),
            Action::PassThrough
        );
    }

    /// Ctrl+Shift+T は直前に閉じたタブを開き直す。Windows の crossterm は
    /// 小文字 't' + CONTROL|SHIFT で渡すことがあるので大小どちらも。
    #[test]
    fn ctrl_shift_t_reopens_closed_tab() {
        let cs = KeyModifiers::CONTROL | KeyModifiers::SHIFT;
        assert_eq!(
            resolve(&KeyEvent::new(KeyCode::Char('T'), cs), false),
            Action::ReopenClosedTab
        );
        assert_eq!(
            resolve(&KeyEvent::new(KeyCode::Char('t'), cs), false),
            Action::ReopenClosedTab
        );
        // Ctrl+T は新しいタブのまま、Ctrl+Shift+Tab は前のタブのまま。
        assert_eq!(
            resolve(
                &KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL),
                false
            ),
            Action::NewTab
        );
        assert_eq!(
            resolve(&KeyEvent::new(KeyCode::Tab, cs), false),
            Action::PrevTab
        );
    }

    fn key(code: KeyCode, mods: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, mods)
    }

    #[test]
    fn ctrl_d_is_split_vertical() {
        assert_eq!(
            resolve(&key(KeyCode::Char('d'), KeyModifiers::CONTROL), false),
            Action::SplitVertical
        );
    }

    #[test]
    fn ctrl_e_is_split_horizontal() {
        assert_eq!(
            resolve(&key(KeyCode::Char('e'), KeyModifiers::CONTROL), false),
            Action::SplitHorizontal
        );
    }

    #[test]
    fn ctrl_t_is_new_tab() {
        assert_eq!(
            resolve(&key(KeyCode::Char('t'), KeyModifiers::CONTROL), false),
            Action::NewTab
        );
    }

    #[test]
    fn plain_letter_passes_through() {
        assert_eq!(
            resolve(&key(KeyCode::Char('a'), KeyModifiers::NONE), false),
            Action::PassThrough
        );
    }

    #[test]
    fn arrow_in_sidebar_navigates() {
        assert_eq!(
            resolve(&key(KeyCode::Up, KeyModifiers::NONE), true),
            Action::SidebarCursorUp
        );
    }

    #[test]
    fn ctrl_arrow_moves_pane_focus() {
        assert_eq!(
            resolve(&key(KeyCode::Left, KeyModifiers::CONTROL), false),
            Action::FocusLeft
        );
        assert_eq!(
            resolve(&key(KeyCode::Right, KeyModifiers::CONTROL), false),
            Action::FocusRight
        );
        assert_eq!(
            resolve(&key(KeyCode::Up, KeyModifiers::CONTROL), false),
            Action::FocusUp
        );
        assert_eq!(
            resolve(&key(KeyCode::Down, KeyModifiers::CONTROL), false),
            Action::FocusDown
        );
    }

    /// v0.1.67: Alt+↑↓ = 全部のタブを一覧の順に回る。Alt+←→ = 🟨 のタブだけ。
    /// サイドバーにフォーカスがあっても同じ。
    #[test]
    fn alt_up_down_switch_tabs_and_alt_left_right_jump_to_attention_tabs() {
        for focused in [false, true] {
            assert_eq!(
                resolve(&key(KeyCode::Down, KeyModifiers::ALT), focused),
                Action::NextTab
            );
            assert_eq!(
                resolve(&key(KeyCode::Up, KeyModifiers::ALT), focused),
                Action::PrevTab
            );
            assert_eq!(
                resolve(&key(KeyCode::Right, KeyModifiers::ALT), focused),
                Action::NextAttentionTab
            );
            assert_eq!(
                resolve(&key(KeyCode::Left, KeyModifiers::ALT), focused),
                Action::PrevAttentionTab
            );
        }
        // Ctrl+Tab / Ctrl+Shift+Tab は全部のタブのまま。
        assert_eq!(
            resolve(&key(KeyCode::Tab, KeyModifiers::CONTROL), false),
            Action::NextTab
        );
        assert_eq!(
            resolve(
                &key(KeyCode::Tab, KeyModifiers::CONTROL | KeyModifiers::SHIFT),
                false
            ),
            Action::PrevTab
        );
    }

    #[test]
    fn ctrl_f_toggles_file_tree() {
        assert_eq!(
            resolve(&key(KeyCode::Char('f'), KeyModifiers::CONTROL), false),
            Action::ToggleFileTree
        );
    }

    #[test]
    fn alt_f_begins_rename() {
        assert_eq!(
            resolve(&key(KeyCode::Char('f'), KeyModifiers::ALT), false),
            Action::BeginRenameTab
        );
        assert_eq!(
            resolve(&key(KeyCode::Char('F'), KeyModifiers::ALT), false),
            Action::BeginRenameTab
        );
    }

    #[test]
    fn alt_c_toggles_hold() {
        assert_eq!(
            resolve(&key(KeyCode::Char('c'), KeyModifiers::ALT), false),
            Action::ToggleHoldTab
        );
        assert_eq!(
            resolve(&key(KeyCode::Char('C'), KeyModifiers::ALT), false),
            Action::ToggleHoldTab
        );
        assert_eq!(
            resolve(&key(KeyCode::Char('c'), KeyModifiers::ALT), true),
            Action::ToggleHoldTab,
            "サイドバーにフォーカスがあっても同じ"
        );
    }

    /// Ctrl+C (中断・コピー) と Ctrl+Alt+C は保留にしない。
    #[test]
    fn ctrl_c_is_not_hold() {
        assert_ne!(
            resolve(&key(KeyCode::Char('c'), KeyModifiers::CONTROL), false),
            Action::ToggleHoldTab
        );
        assert_ne!(
            resolve(
                &key(
                    KeyCode::Char('c'),
                    KeyModifiers::CONTROL | KeyModifiers::ALT
                ),
                false
            ),
            Action::ToggleHoldTab
        );
        assert_ne!(
            resolve(&key(KeyCode::Char('c'), KeyModifiers::NONE), false),
            Action::ToggleHoldTab
        );
    }

    #[test]
    fn shift_pageup_scrolls() {
        assert_eq!(
            resolve(&key(KeyCode::PageUp, KeyModifiers::SHIFT), false),
            Action::ScrollPageUp,
        );
        assert_eq!(
            resolve(&key(KeyCode::PageDown, KeyModifiers::SHIFT), false),
            Action::ScrollPageDown,
        );
    }

    #[test]
    fn shift_arrow_scrolls_one_line() {
        assert_eq!(
            resolve(&key(KeyCode::Up, KeyModifiers::SHIFT), false),
            Action::ScrollLineUp,
        );
        assert_eq!(
            resolve(&key(KeyCode::Down, KeyModifiers::SHIFT), false),
            Action::ScrollLineDown,
        );
    }

    /// v0.1.75: Ctrl+Z (Claude のペインでは「元に戻す」) と Ctrl＋記号は ccnest が
    /// 取らずにペインへ通す。送るバイトは event.rs の `pane_key_bytes` が決める。
    /// 素通しなので、眠っているペインでは今までどおり起こすキーになる。
    #[test]
    fn ctrl_z_and_ctrl_symbols_pass_through() {
        let c = KeyModifiers::CONTROL;
        let cs = KeyModifiers::CONTROL | KeyModifiers::SHIFT;
        for k in [
            key(KeyCode::Char('z'), c),
            key(KeyCode::Char('Z'), c),
            key(KeyCode::Char('Z'), cs),
            key(KeyCode::Char('-'), cs),
            key(KeyCode::Char('_'), c),
            key(KeyCode::Char('['), c),
            key(KeyCode::Char('\\'), c),
            key(KeyCode::Char(']'), c),
            key(KeyCode::Char('6'), cs),
        ] {
            assert_eq!(resolve(&k, false), Action::PassThrough, "{k:?}");
        }
    }

    #[test]
    fn plain_pageup_still_passes_through() {
        assert_eq!(
            resolve(&key(KeyCode::PageUp, KeyModifiers::NONE), false),
            Action::PassThrough,
        );
    }
}

// Version History
// ver0.1 - 2026-10-31 - Ctrl+Shift+T (t or T) resolves to Action::ReopenClosedTab,
//                       checked before Ctrl+T (NewTab).
// ver0.2 - 2026-11-21 - Alt+C (c or C, without Ctrl) resolves to
//                       Action::ToggleHoldTab: put the front tab on hold / take
//                       it off hold.
// ver0.3 - 2026-12-12 - Ctrl+5 resolves to Action::SidebarSection(4): the
//                       sidebar gained Sessions as its first section (v0.1.63),
//                       so Ctrl+1..Ctrl+5 = Sessions / Files / Claude / Git / Panes.
// ver0.4 - 2026-12-13 - v0.1.67: Alt+Up / Alt+Down = PrevTab / NextTab (every tab in
//                       list order, what Alt+Left/Right used to do). Alt+Left /
//                       Alt+Right = new PrevAttentionTab / NextAttentionTab (only
//                       the tabs that need you, 🟨). Ctrl+Tab stays NextTab.
// ver0.5 - 2026-12-16 - v0.1.75: test only. Ctrl+Z, Ctrl+Shift+Z and Ctrl + symbols
//                       (Ctrl+Shift+-, Ctrl+_, Ctrl+[ \ ], Ctrl+Shift+6) stay PassThrough;
//                       event.rs pane_key_bytes decides the bytes (Ctrl+Z = undo 0x1f in a
//                       Claude pane).
