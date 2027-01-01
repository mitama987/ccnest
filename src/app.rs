use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Result;
use uuid::Uuid;

use crate::claude::group::{self as auto_group, AutoGrouper};
use crate::claude::haiku::Haiku;
use crate::claude::jp_title::{pick_task, JpTitler};
use crate::claude::launcher::{ResumeExtras, SessionStart};
use crate::claude::usage::{UsageCell, UsageLabel, UsageSnapshot};
use crate::cli::ResumeSpec;
use crate::group_alias::Aliases;
use crate::pane::grid::{Direction, Layout};
use crate::pane::status::{
    aggregate_status, at_empty_prompt, detect_status, displayed_status, has_background_agents,
    is_safe_to_stop, sanitize_task, screen_text, unseen_turn_end, ClaudeStatus,
};
use crate::pane::{Pane, PaneId};
use crate::remote::{
    self, CloseReply, CloseRequest, Inbox, PaneInfo, PaneState, ParentReply, ParentRequest, Reply,
    Request, SendReply, SendRequest, TabInfo,
};
use crate::sidebar::SidebarState;
use crate::wake::{WakeRx, WakeTx};
use crate::window_state;

/// ccnest が終わる理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitReason {
    /// Ctrl+Q (`Action::Quit`) でわざと終えた。
    Quit,
    /// 最後のタブを閉じた。
    NoTabsLeft,
    /// キー入力が切れた (窓が閉じた)。
    InputClosed,
}

impl ExitReason {
    /// 窓ごとの顔ぶれのファイルの扱い。理由が無い終わり方は事故の扱い。
    pub fn finish(reason: Option<Self>) -> window_state::Finish {
        match reason {
            Some(Self::Quit) => window_state::Finish::Quit,
            Some(Self::NoTabsLeft) => window_state::Finish::NoTabsLeft,
            Some(Self::InputClosed) | None => window_state::Finish::Closed,
        }
    }
}

pub struct Tab {
    pub title: String,
    /// 手で付けた名前 (タブをダブルクリック / Alt+F)。あれば Claude のタスク名
    /// (`/rename`・日本語名・端末タイトル・最後の発話) より優先して `N:名前` で出す。
    /// `tab_names` にセッション id ごとに保存する。
    pub user_title: Option<String>,
    /// 緑 (実行中／裏で実行中) が続いているので、タブバーの右側に小さく
    /// (`🟢番号` だけで) 寄せてある。対応が必要 (🟨) になったら左へ戻る。
    /// 2 秒 tick の [`App::refresh_tab_parking`] だけが変える (クリックの瞬間に
    /// タブの位置を動かさないため)。
    pub parked: bool,
    /// 緑が続いている起点。[`PARK_AFTER`] 続いたら `parked` にする。
    pub working_since: Option<Instant>,
    /// 保留 (Alt+C)。タブバーのいちばん右に、灰色のマーカー + 番号だけで出す。
    /// 状態 (🟢／🟨) が変わっても、もう一度 Alt+C を押すまで保留のまま。
    /// `tab_holds` にセッション id ごとに保存する。`parked` は裏で更新し続ける
    /// (保留を外した瞬間に正しい組へ入るように)。
    pub held: bool,
    /// 親タブ (ほかのタブへ指示を配る統括のタブ・v0.1.71)。画面の呼び名は Orchestrator
    /// (v0.1.72)。左の一覧の一番上 (見出し「Orchestrator」)。
    /// 1 つの窓で 1 タブだけ。`tab_parent` にセッション id ごとに保存する (右クリックの
    /// メニューか `ccnest --parent` で付ける)。`topic` は消さない (外せば元のグループへ)。
    pub parent: bool,
    /// 左のセッション一覧のグループ (案件・製品の名前・「雑務」)。None = 未分類。
    /// `tab_groups` にセッション id ごとに保存する (右クリックのメニューで付ける)。
    pub topic: Option<String>,
    pub layout: Layout,
    pub focused: PaneId,
    /// タブバーでの「すべり」の途中 (ドラッグで押しのけられた／離されて収まる)。
    /// 描画は定位置からこのずれだけ離して描く。終わったら None。
    pub slide: Option<TabSlide>,
}

impl Tab {
    /// タブバーでの組 ([`tab_group`])。
    pub fn group(&self) -> TabGroup {
        tab_group(self.held, self.parked)
    }
}

/// タブバーでの組。並べる順でもある (左 → 右)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TabGroup {
    /// 名前つきで左に並ぶ (対応が必要 🟨・緑になったばかり・shell だけのタブ)。
    Left,
    /// 緑が続いていて、右へ小さく寄せてある (`🟢番号`)。
    Working,
    /// 保留。いちばん右に、灰色のマーカー + 番号だけ。
    Held,
}

/// 純粋関数: タブの組。保留は状態より優先 (緑が続いていても保留の組)。
pub fn tab_group(held: bool, parked: bool) -> TabGroup {
    if held {
        TabGroup::Held
    } else if parked {
        TabGroup::Working
    } else {
        TabGroup::Left
    }
}

/// タブがすべる時間。
pub const TAB_SLIDE: Duration = Duration::from_millis(140);

/// タブバーでのすべり 1 回ぶん。`from_offset` = 始まったときの「定位置からのずれ」
/// (桁。+ は右)、`start` から `TAB_SLIDE` かけて 0 へ近づく。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabSlide {
    pub from_offset: i32,
    pub start: Instant,
}

impl TabSlide {
    /// `now` 時点の定位置からのずれ。
    pub fn offset_at(&self, now: Instant) -> i32 {
        slide_offset(
            self.from_offset,
            now.saturating_duration_since(self.start),
            TAB_SLIDE,
        )
    }

    pub fn finished(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) >= TAB_SLIDE
    }
}

/// タブバーで左ボタンを押して引いている最中の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabDrag {
    /// 引いているタブの「今の」位置 (`move_tab` のたびに更新)。
    pub idx: usize,
    /// 押したときのポインタの桁。ここから動いたら浮かせる。
    pub press_x: i32,
    /// 押した桁 − タブの左端。浮いたタブをポインタの下の同じ所に保つ。
    pub grab_dx: i32,
    /// いまのポインタの桁。
    pub pointer_x: i32,
    /// 浮いているか (押した桁から動いた)。クリックだけなら false のまま。
    pub floating: bool,
}

/// 左のサイドバーの右の枠線を左ボタンで押して引いている最中の状態 (v0.1.68)。
/// 引いている間はポインタの桁にガイドの縦線を出すだけで、幅は離したときに決める
/// (幅が変わるたびにペインの大きさを Claude へ送らないため)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidebarResize {
    /// 押したときのポインタの桁。ここで離したら (動かしていない) 何も変えない。
    pub press_x: i32,
    /// いまのポインタの桁 (ガイドの縦線を出す桁)。
    pub pointer_x: i32,
}

/// `CCNEST_TAB_ANIM=off` (または `0`) でタブのアニメーションを止める
/// (浮かせない・すべらせない = v0.1.37 と同じ即時の並べ替え)。初回だけ評価。
pub fn tab_anim_enabled() -> bool {
    use std::sync::OnceLock;
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        !std::env::var("CCNEST_TAB_ANIM").is_ok_and(|v| v.eq_ignore_ascii_case("off") || v == "0")
    })
}

/// 緑になってから右へ寄せるまでの猶予。すぐ終わるターン (緑 → すぐ 🟨) で
/// タブが右へ行って戻るのを避ける。🟨 に変わったときは待たずに左へ戻す。
pub const PARK_AFTER: Duration = Duration::from_secs(4);

/// タブをクリックした直後は並びを変えない時間 (ダブルクリックの 2 回目が
/// 別のタブに当たらないように。ダブルクリックの間隔 500ms より少し長く)。
const PARK_FREEZE_AFTER_CLICK: Duration = Duration::from_millis(600);

/// `CCNEST_TAB_GROUP=off` (または `0`) で「緑のタブを右へ小さく寄せる」を止める
/// (v0.1.45 までと同じ、並び順どおり・全部名前つき)。初回だけ評価。
pub fn tab_group_enabled() -> bool {
    use std::sync::OnceLock;
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        !std::env::var("CCNEST_TAB_GROUP").is_ok_and(|v| v.eq_ignore_ascii_case("off") || v == "0")
    })
}

/// 純粋関数: 1 tick ぶんの「右へ寄せるか」。`prev` = 緑が続いている起点
/// (`Tab::working_since`)、`working` = いま緑か。戻り値は (新しい起点, 寄せるか)。
/// 緑でなくなったら起点ごと消す (= すぐ左へ戻る)。緑が [`PARK_AFTER`] 続いたら寄せる。
pub fn park_step(prev: Option<Instant>, working: bool, now: Instant) -> (Option<Instant>, bool) {
    if !working {
        return (None, false);
    }
    let since = prev.unwrap_or(now);
    (
        Some(since),
        now.saturating_duration_since(since) >= PARK_AFTER,
    )
}

/// 入力を送ってからこの時間は、画面が「止めてよい」形でも Claude を落とさない。
/// 送った直後は、まだスピナー行が画面に出ていないことがある。
pub const SLEEP_QUIET_AFTER_INPUT: Duration = Duration::from_secs(5);

/// 純粋関数: 貼り付けのバイト列。文を bracketed-paste の印 `ESC [200~ ... ESC [201~` で
/// 包む。Claude CLI など bracketed-paste に対応した子は、この区切りを見て「貼り付け」と
/// 認識し、途中の改行を送信の合図にせず `[Pasted text +N lines]` にまとめる。CR は落とす
/// (bracketed-paste の中でも CR を送信扱いにする実装があり得るため)。
pub fn bracketed_paste(text: &str) -> Vec<u8> {
    let mut buf = Vec::with_capacity(text.len() + 12);
    buf.extend_from_slice(b"\x1b[200~");
    for ch in text.chars().filter(|c| *c != '\r') {
        let mut tmp = [0u8; 4];
        buf.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
    }
    buf.extend_from_slice(b"\x1b[201~");
    buf
}

/// `ccnest --send` で貼ってから Enter を書くまでの間 (既定)。
///
/// 間をおくのは、貼り付けと同じ書き込みで続けて `\r` を送ると、Claude Code が
/// 貼り付けの処理を終える前に Enter を読み、送信されない／貼り付けの一部 (改行) として
/// 食われるおそれがあるため (Enter は常に貼り付けとは別の書き込みで、次のループ以降)。
/// 2026-12-13 に本物の claude (sonnet) で測った (`scripts/e2e/send-tab-real.ps1 -EnterMs`):
/// 0・100・300 ms のどれでも、短い文も 5,928 文字・200 行の貼り付けも 1 通で送信され
/// 返事が来た (食われた Enter は 0 回)。300 ms は、重い機械や上限 16,000 文字の貼り付けへの
/// 余裕として残す。送る側は Enter を待たずに戻り、その間タブは `enter_pending` で
/// 次の送信を断るので、遅れは見えない。
pub const SEND_ENTER_DELAY: Duration = Duration::from_millis(300);

/// 貼ってから Enter までの間。`CCNEST_SEND_ENTER_MS=<ミリ秒>` で変えられる (測る用)。
/// 初回だけ評価。
pub fn send_enter_delay() -> Duration {
    use std::sync::OnceLock;
    static DELAY: OnceLock<Duration> = OnceLock::new();
    *DELAY.get_or_init(|| {
        std::env::var("CCNEST_SEND_ENTER_MS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(Duration::from_millis)
            .unwrap_or(SEND_ENTER_DELAY)
    })
}

/// お知らせ (ステータスバーの左) を出しておく時間 ([`App::set_notice`] の既定)。
pub const NOTICE_TTL: Duration = Duration::from_secs(8);

/// 純粋関数: 期限 `deadline` のお知らせが `now` で切れているか。
pub fn notice_expired(deadline: Instant, now: Instant) -> bool {
    now >= deadline
}

/// タブが 2 本以上のとき、Ctrl+Q の 2 回目を受け付ける時間 (1 回目から)。
/// 確認のお知らせもこの時間だけ出す。
pub const QUIT_CONFIRM_WINDOW: Duration = Duration::from_secs(3);

/// `CCNEST_QUIT_CONFIRM=off` (または `0`) で「タブが 2 本以上なら Ctrl+Q は
/// 2 回押しで終える」を止める (v0.1.59 までと同じ、常に 1 回で終える)。初回だけ評価。
pub fn quit_confirm_enabled() -> bool {
    use std::sync::OnceLock;
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        !std::env::var("CCNEST_QUIT_CONFIRM")
            .is_ok_and(|v| v.eq_ignore_ascii_case("off") || v == "0")
    })
}

/// Ctrl+Q を押したときにすること。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitStep {
    /// まだ終えない。お知らせで 2 回目を求める。
    Ask,
    /// 終える。
    Quit,
}

/// 純粋関数: Ctrl+Q を `now` に押したときにすること。`last_press` = 前に「聞いた」
/// 1 回目の時刻、`tab_count` = 開いているタブ + 開き待ちの数。タブが 1 本以下か
/// `enabled` でなければ 1 回で終える。2 本以上なら [`QUIT_CONFIRM_WINDOW`] 以内の
/// 2 回目で終え、それ以外は聞く (時間を過ぎたら 1 回目からやり直し)。あいだに
/// ほかのキーが入っても見ない (判定は時刻だけ)。
pub fn quit_step(
    last_press: Option<Instant>,
    now: Instant,
    tab_count: usize,
    enabled: bool,
) -> QuitStep {
    if !enabled || tab_count < 2 {
        return QuitStep::Quit;
    }
    match last_press {
        Some(at) if now.saturating_duration_since(at) < QUIT_CONFIRM_WINDOW => QuitStep::Quit,
        _ => QuitStep::Ask,
    }
}

/// Ctrl+Q の 1 回目に出すお知らせ。
pub fn quit_confirm_notice(tab_count: usize) -> String {
    format!("もう一度 Ctrl+Q で終了します (タブ {tab_count} 本)")
}

/// `CCNEST_HOLD_SLEEP=off` (または `0`) で「保留にしたタブの Claude を落として
/// メモリを空ける」を止める (v0.1.48 と同じ、保留は見た目だけ)。初回だけ評価。
pub fn hold_sleep_enabled() -> bool {
    use std::sync::OnceLock;
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        !std::env::var("CCNEST_HOLD_SLEEP").is_ok_and(|v| v.eq_ignore_ascii_case("off") || v == "0")
    })
}

/// 保留にしたタブのペイン 1 つを眠らせる (Claude を落とす) かの判定結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepCheck {
    /// 落としてよい。
    Stop,
    /// claude のペインではない (shell) か、もう眠っている。数えない。
    Skip,
    /// 落とさない: 実行中・裏の仕事あり・ダイアログの途中・書きかけの入力あり・
    /// 入力を送った直後・画面を読めなかった、のどれか。
    Keep,
}

/// 純粋関数: ペインを眠らせるか。`safe_screen` = いまの画面が「止めても失う物が
/// 無い」形か ([`is_safe_to_stop`])。画面を読めなかったら None。`since_write` =
/// 最後に入力を送ってからの時間。「落としてよい」と言えるときだけ [`SleepCheck::Stop`]。
pub fn sleep_check(
    claude_running: bool,
    asleep: bool,
    safe_screen: Option<bool>,
    since_write: Option<Duration>,
) -> SleepCheck {
    if !claude_running || asleep {
        return SleepCheck::Skip;
    }
    if since_write.is_some_and(|d| d < SLEEP_QUIET_AFTER_INPUT) {
        return SleepCheck::Keep;
    }
    match safe_screen {
        Some(true) => SleepCheck::Stop,
        _ => SleepCheck::Keep,
    }
}

/// 純粋関数: 保留にしたときのお知らせ。`stopped` = 落としたペインの数、`kept` =
/// 落とさなかった claude のペインの数。どちらも 0 (shell だけのタブ) なら None。
pub fn hold_notice(stopped: usize, kept: usize) -> Option<String> {
    match (stopped, kept) {
        (0, 0) => None,
        (_, 0) => Some(
            "保留: Claude を止めてメモリを空けました (もう一度 Alt+C で続きから再開)".to_string(),
        ),
        (0, _) => Some("保留: 作業中か入力の途中なので Claude は動かしたままです".to_string()),
        (s, k) => Some(format!(
            "保留: Claude を {s} 個止めました ({k} 個は作業中か入力の途中なのでそのまま)"
        )),
    }
}

/// 純粋関数: タブバーに並べる順 (タブ番号の列)。組の順 (名前つき → 緑で小さく
/// 寄せた → 保留) に並べ、どの組の中でも元の順は変えない (🟨 に戻ったタブ・
/// 保留を外したタブは、元いた並びの位置に戻る)。
pub fn display_order(groups: &[TabGroup]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..groups.len()).collect();
    // sort_by_key は安定 = 同じ組の中の順は変わらない。
    order.sort_by_key(|i| groups[*i]);
    order
}

/// 純粋関数: タブ `idx` を保留にしたあと前面に出すタブ (メールのアーカイブと
/// 同じで、保留にしたら次へ進む)。`order`・`groups` は保留にする前のタブバーの
/// 並びと組。同じ組の右隣 → 同じ組の左隣 → 保留でない右のタブ → 保留でない
/// 左のタブ。どれも無ければ (ほかが全部保留) そのまま。
pub fn active_after_hold(order: &[usize], groups: &[TabGroup], idx: usize) -> usize {
    let Some(pos) = order.iter().position(|i| *i == idx) else {
        return idx;
    };
    let Some(own) = groups.get(idx).copied() else {
        return idx;
    };
    let group_of = |i: &usize| groups.get(*i).copied();
    let right = &order[pos + 1..];
    let left = &order[..pos];
    let same = |i: &&usize| group_of(i) == Some(own);
    let open = |i: &&usize| group_of(i).is_some_and(|g| g != TabGroup::Held);
    right
        .iter()
        .find(same)
        .or_else(|| left.iter().rev().find(same))
        .or_else(|| right.iter().find(open))
        .or_else(|| left.iter().rev().find(open))
        .copied()
        .unwrap_or(idx)
}

/// 純粋関数: `order` (タブバーの並び) の上で、`active` の隣 (`dir` = +1 右 / -1 左)。
/// 端は反対側へ回る。`active` が `order` に無ければ動かさない。
pub fn neighbor_in_order(order: &[usize], active: usize, dir: i32) -> usize {
    let Some(pos) = order.iter().position(|i| *i == active) else {
        return active;
    };
    let n = order.len() as i32;
    order[(pos as i32 + dir).rem_euclid(n) as usize]
}

/// 純粋関数: `order` の上で `active` から `dir` (+1 / -1) の向きに 1 つずつ進み
/// (端は反対の端へ回る)、`active` 以外で `pred` が真の最初のタブ。無ければ None。
/// `active` が `order` に無いときも None (v0.1.67 Alt+←→ = 🟨 のタブだけを回る)。
pub fn neighbor_matching(
    order: &[usize],
    active: usize,
    dir: i32,
    pred: impl Fn(usize) -> bool,
) -> Option<usize> {
    let pos = order.iter().position(|i| *i == active)?;
    let n = order.len() as i32;
    (1..n)
        .map(|step| order[(pos as i32 + dir * step).rem_euclid(n) as usize])
        .find(|i| *i != active && pred(*i))
}

/// 閉じたタブの控え (Ctrl+Shift+T で開き直す用)。
pub struct ClosedTab {
    pub title: String,
    /// 手で付けた名前 (開き直したタブに戻す)。
    pub user_title: Option<String>,
    /// 保留だったか (開き直したタブも保留のまま)。
    pub held: bool,
    /// 親タブだったか (開き直したとき、窓にほかの親がいなければ親のまま)。
    pub parent: bool,
    /// グループ (開き直したタブも同じグループ)。
    pub topic: Option<String>,
    /// 閉じる前のタブの位置。
    pub index: usize,
    /// 閉じる前のペイン ID のままの分割の形。
    pub layout: Layout,
    pub focused: PaneId,
    pub panes: Vec<ClosedPane>,
}

pub struct ClosedPane {
    pub old_id: PaneId,
    pub cwd: PathBuf,
    pub session_id: Uuid,
    /// Claude の会話ログ (`~/.claude/projects/<enc>/<id>.jsonl`) がある = `--resume` できる。
    pub resumable: bool,
}

/// 覚えておく閉じたタブの数。
const CLOSED_TABS_MAX: usize = 20;

pub struct App {
    pub cwd: PathBuf,
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
    pub panes: HashMap<PaneId, Pane>,
    pub next_pane_id: PaneId,
    pub sidebar: SidebarState,
    pub sidebar_focused: bool,
    pub quit: bool,
    /// なぜ終わるか ([`App::exit`] が `quit` と一緒に立てる)。窓ごとの顔ぶれの
    /// ファイル (`window_state`) の扱いを決める。最初に立った理由を残す。
    pub exit_reason: Option<ExitReason>,
    pub status: Option<String>,
    /// 一時的なお知らせ (文面, 消す時刻)。ステータスバーの左に消す時刻まで出す
    /// (`status` と違って時間で消える。既定は出してから [`NOTICE_TTL`])。
    pub notice: Option<(String, Instant)>,
    pub renaming_tab: Option<String>,
    /// 名前の入力を始めてから、まだ何も打っていない (今の名前が丸ごと選ばれて
    /// いる状態。Explorer の名前変更と同じ)。最初の 1 文字・貼り付けは丸ごと
    /// 置き換え、Backspace は全部消す。そのまま Enter なら何も変えない。
    pub rename_fresh: bool,
    /// `renaming_tab` の入力が「新しいグループの名前」(右クリックの「新しいグループ…」)。
    /// 確定すると前面のタブをその名前のグループへ移す (タブの名前は変えない)。
    pub naming_group: bool,
    /// 直近にタブを左クリックした (時刻, タブ番号)。500ms 以内に同じタブを
    /// もう一度押したらダブルクリック = 名前の入力を始める。タブの並びが
    /// 変わったら (並べ替え・閉じる・開き直し) 捨てる。
    pub last_tab_click: Option<(Instant, usize)>,
    /// 直近の Ctrl+C の (ペイン, 押下時刻)。同ペインで閾値内に再度 Ctrl+C が
    /// 来たら claude→shell の再起動をトリガする。
    pub last_ctrl_c: Option<(PaneId, Instant)>,
    /// 直近に「もう一度 Ctrl+Q で終了」と聞いた時刻 (タブが 2 本以上の 1 回目)。
    /// [`QUIT_CONFIRM_WINDOW`] 以内にもう一度 Ctrl+Q が来たら終える ([`quit_step`])。
    pub last_quit_press: Option<Instant>,
    /// マウスドラッグで作られた画面テキスト選択範囲。選択がある状態で Ctrl+C を
    /// 押すとクリップボードへコピーされる。
    pub selection: Option<Selection>,
    /// 入力欄で反転させた所を消している途中 (v0.1.76・`crate::cut`)。
    /// イベントループが毎周 `step` を進める。
    pub cut_job: Option<crate::cut::CutJob>,
    /// 切り取りの途中に届いたキー・貼り付け。終わってから順に流す (順番を保つ)。
    pub cut_held: Vec<crate::cut::Held>,
    /// 直近の左クリックの (押下時刻, ペイン, ペイン内 row)。閾値内に同じペインの
    /// 同じ行で再クリックされたらダブルクリックと判定し、その行を全選択する。
    pub last_left_click: Option<(Instant, PaneId, u16)>,
    /// 直近に修飾キーなしで左クリックした位置。選択が無いときに Alt / Shift +
    /// 左クリックすると、ここからクリック位置までを選ぶ (ブラウザの Shift+クリック)。
    pub click_anchor: Option<ClickAnchor>,
    /// 直近のマウスホイールイベント時刻。Windows ConPTY がホイール 1 回転を
    /// Mouse(ScrollUp/Down) と plain な Up/Down KeyEvent の両方として
    /// (順不同・別バッチで) 配信するため、後者「ファントム矢印」を相殺する
    /// 突き合わせに使う。process_batch でホイールを見たら更新する。
    pub last_wheel_at: Option<Instant>,
    /// 非隣接で届いた plain Up/Down の保留。直後に対のホイールが来れば
    /// ファントムとして破棄し、`PAIR_WINDOW` を超えても来なければ実キーとして
    /// 子へフラッシュする。これによりホイールとファントムが別バッチ・逆順で
    /// 来てもジェスチャ端で取りこぼさない (決定論的コアレス)。
    pub pending_arrow: Option<(crossterm::event::KeyEvent, Instant)>,
    /// マウスモード ON のペインで左ボタンを押した直後の保留状態。
    /// 「クリック (= アプリへ転送)」か「ドラッグ (= ccnest ローカル選択)」かを
    /// 次イベントで判定するまで Down を転送せずここに溜める。
    pub pending_mouse: Option<PendingMouse>,
    /// マウスモード ON のペインで素ドラッグによる ccnest ローカル選択が進行中。
    /// この間 Drag/Up は転送せず既存ローカル選択アームへ流す。
    /// もう 1 つの用途: コンテキストメニューが Down(Left) を消費した直後に立てる
    /// ことで、対の Up(Left) が press なしの release としてマウスモードの子へ
    /// 転送されるのを防ぐ (Up はローカルの無害なアームで消化される)。
    pub mouse_local_drag: bool,
    /// 右クリックで開くコンテキストメニュー。開いている間はキー/マウス入力を
    /// モーダルに横取りする (renaming_tab と同じ Option モーダルパターン)。
    pub context_menu: Option<ContextMenu>,
    /// タブバーで左ボタンを押して引いている最中の状態。引くと `move_tab` で
    /// タブがついてくるので、動かすたびに `idx` も更新する。
    /// ボタンを離すか、別の操作でタブの並びが変わったら None。
    pub tab_drag: Option<TabDrag>,
    /// 左のサイドバーの右の枠線を引いている最中の状態 (`tab_drag` と同じ持ち方)。
    /// 離すか、別のボタン・ホイール・窓のリサイズが来たら None。
    pub sidebar_resize: Option<SidebarResize>,
    /// 見た目の覚え書き (`ui.json`・サイドバーの幅) の置き場。起動時に
    /// [`crate::ui_prefs::store_path`] で決める (テストは一時フォルダ)。
    pub ui_prefs_path: Option<PathBuf>,
    /// 親タブの印 (`tab-parent.json`) の置き場 (v0.1.71)。起動時に
    /// [`crate::tab_parent::store_path`] で決める (テストは一時フォルダ)。
    pub tab_parent_path: Option<PathBuf>,
    /// cwd -> (ブランチ名, 最終探索時刻)。複数ペインが同じ cwd を共有しがちなので、
    /// リポジトリ探索の重複を避けるため App 側に持つ。`refresh_pane_state` が
    /// 現存ペインの cwd だけで作り直すので、ペインを閉じてもエントリが残らない。
    /// 探索は `BRANCH_TTL` ごと (毎 tick ではない)。
    pub branch_cache: BranchCache,
    /// `CCNEST_LATENCY_TRACE` 用: 直近にフォーカスペインへキーを書き込んだ時刻
    /// (`wake::now_us`)。エコーが描画されたら None に戻す。無効時は常に None。
    pub last_key_write_us: Option<u64>,
    /// `CCNEST_LATENCY_TRACE` 用: 直近バッチのペースト判定待ち (us)。
    pub last_burst_wait_us: u64,
    /// 直近にフォーカスペインへキー/ペーストを書いた時刻。書き込み直後に届く
    /// 最初の PTY 出力 (= エコー) は出力フレーム cap を待たずに描くための印。
    /// ストリーミング中は cap が常に温まっているので、これが無いとエコーだけ
    /// 0〜8ms (タイマー分解能込みで最大 16ms) 余計に遅れる。
    pub echo_pending: Option<Instant>,
    /// 直近に子へ転送したマウス移動 (pane, col, row)。同じセル内の Moved は
    /// 子へ再送しない (AnyMotion モードの子にポインタ移動の洪水を流さない)。
    pub last_forwarded_move: Option<(PaneId, u16, u16)>,
    /// 利用制限ポーラー (`claude::usage::spawn_usage_poller`) が最新値を置く所。
    pub usage_cell: UsageCell,
    /// 描画用の利用制限。`refresh_pane_state` が `usage_cell` からコピーする
    /// (描画パスではロックを取らない)。
    pub usage: Option<UsageSnapshot>,
    /// 英語の ai-title を日本語の短いタブ名にする係 (`claude::jp_title`)。
    pub jp_titler: JpTitler,
    /// 左の一覧のグループを AI で付ける係 (`claude::group`)。タブ名と同じ列で頼む。
    pub auto_grouper: AutoGrouper,
    /// グループ名の別名の表 (`group_alias`)。起動時に 1 回読む。
    pub group_aliases: Aliases,
    /// `--resume` で渡され、まだタブを開いていないセッション。
    pub pending_resumes: VecDeque<ResumeSpec>,
    /// 起動の段取りが済んだら Orchestrator を自動で開く設定 (v0.1.80・
    /// [`crate::auto_orchestrator`])。Some = 入っていて、この窓でまだ判断していない。
    /// 判断したら (開いても開かなくても) None にする (後の `--add` では開かない)。
    pub auto_orchestrator: Option<crate::auto_orchestrator::Settings>,
    /// 閉じたタブ (新しいものが末尾)。Ctrl+Shift+T で末尾から開き直す。
    pub closed_tabs: Vec<ClosedTab>,
    /// `ccnest --add` の依頼が届くフォルダ (`remote::Inbox`)。作れなかったら
    /// None (依頼を受けないだけ)。App と一緒に drop されてフォルダが消える。
    inbox: Option<Inbox>,
    /// `ccnest --close` で予約された「このペインのあるタブを閉じる」(ペイン, 期限)。
    /// 2 秒 tick の `process_pending_closes` が期限の来たものを閉じる。
    pending_closes: Vec<(PaneId, Instant)>,
    /// `ccnest --send` で文を貼ったペインと、Enter (`\r`) を書く期限 (v0.1.70)。
    /// イベントループが毎周 [`App::process_pending_sends`] で期限を見る (2 秒 tick では粗い)。
    pending_sends: Vec<(PaneId, Instant)>,
    /// イベントループを起こすチャネルの送信側。ペイン生成時に reader へ配る。
    wake_tx: WakeTx,
    /// 受信側。`run_event_loop` が起動時に `take_wake_rx` で持っていく。
    wake_rx: Option<WakeRx>,
}

/// cwd -> (ブランチ名, 最終探索時刻)。`plan_branch_refresh` と共用する型。
pub type BranchCache = HashMap<PathBuf, (Option<String>, Instant)>;

/// git ブランチ再探索の間隔。`Repository::discover` は親ディレクトリ walk を伴い
/// イベントループ tick には重いため、TTL を切って引き直す。外部での `git switch`
/// が表示に反映されるまで最大 TTL+tick 遅れるが、ステータスバー表示専用なので許容。
const BRANCH_TTL: Duration = Duration::from_secs(10);

/// ペインの claude を起動してから日本語タブ名の生成を頼むまでの猶予。
/// 起動直後の claude と `claude -p` が同時に `~/.claude.json` を書かないように。
const JP_TITLE_REQUEST_AFTER: Duration = Duration::from_secs(10);

/// 左 Down 押下の保留 (press/drag 判定待ち)。座標はペインローカル (0 始まり)。
#[derive(Debug, Clone, Copy)]
pub struct PendingMouse {
    pub pid: PaneId,
    pub lx: u16,
    pub ly: u16,
    pub at: Instant,
}

/// ペイン内のテキスト選択範囲。anchor/cursor は (col, バッファ絶対 row)。
///
/// row はバッファ絶対座標:
/// `abs = viewport_top_abs + screen_y`（`viewport_top_abs = total_scrolled_off - scrollback_offset`）。
/// コンテンツがスクロールバックへ流れても・ホイールで表示位置が変わっても、
/// 同じ内容行は同じ abs を保つため、選択は構造的に内容へ張り付く（描画時に
/// 現在の viewport_top を引いて画面座標へ変換する）。表示範囲より上の行は
/// 変換結果が負になるだけで、値そのものは常に非負とは限らない i64 で持つ。
///
/// 例外はドラッグ中の cursor のみ: マウス直下に留まる必要があるため、
/// ビューポートが動いたら明示的に補正する（scroll_pane_with_selection /
/// advance_drag_auto_scroll）。マウス静止中にストリーミング出力で内容が
/// 流れた場合の cursor は内容側へ張り付いたままとなり、次の Drag イベントで
/// 自然に補正される（意図的なトレードオフ）。
#[derive(Debug, Clone, Copy)]
pub struct Selection {
    pub pane_id: PaneId,
    pub anchor: (u16, i64),
    pub cursor: (u16, i64),
    /// マウスボタン押下中。false になっても選択は残し続け、Ctrl+C か
    /// 新規クリックでクリアされる。
    pub dragging: bool,
    /// drag 中にペイン端を超えたときの auto-scroll 方向。
    /// `-1` = 上端外 (古い行へ), `+1` = 下端外 (新しい行へ), `0` = ペイン内。
    /// イベントループの tick で参照され、1 行/tick で scroll_by に反映される。
    pub auto_scroll: i32,
    /// 選択作成時に子アプリが alternate screen だったか。現在の状態と食い違ったら
    /// (グリッドが入れ替わったら) その選択は無効 → validate_selection が破棄する。
    pub alt: bool,
    /// 選択作成時の vt100 reset 世代 (RIS = ESC c で増える)。RIS はグリッドと
    /// total_scrolled_off を作り直し abs 座標の連続性が切れるため、世代が
    /// 食い違った選択は無効 → validate_selection / 抽出ガードが破棄する。
    pub grid_gen: u64,
}

/// 修飾キーなしの左クリックで控える「選択を伸ばすときの始点」。
///
/// `pos` は `Selection` と同じ (col, バッファ絶対 row) なので、クリックのあとに
/// ホイールで履歴を動かしても同じ内容を指し続ける。指す内容が変わり得る場面
/// では使わない: 別のペイン、alternate screen の出入り (`alt`)、RIS
/// (`grid_gen`)、ペインの大きさの変化 (`size` = クリック時の (幅, 高さ)。
/// 幅が変わると行の折り返しが変わる)。alt 画面の子へホイールを流したときは
/// 子が中身を動かすので、その場で捨てる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClickAnchor {
    pub pane_id: PaneId,
    pub pos: (u16, i64),
    pub alt: bool,
    pub grid_gen: u64,
    pub size: (i32, i32),
}

/// 右クリックで開くコンテキストメニュー。
#[derive(Debug, Clone)]
pub struct ContextMenu {
    /// 右クリックされた物 (ペイン / 左の一覧のタブの行)。コピー/貼り付けは
    /// 右クリックされたペインを対象にする (フォーカス中ペインではない点に注意)。
    pub target: MenuTarget,
    /// 右クリックされたスクリーンセル (端末絶対座標)。描画時にここを基準に
    /// 端末内へクランプしたメニュー矩形を組み立てる。
    pub anchor: (u16, u16),
    pub items: Vec<MenuItem>,
    /// ハイライト中の項目 index (items への添字)。
    pub highlighted: usize,
}

/// メニューを開いた相手。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuTarget {
    /// ペイン (コピー / 貼り付け)。
    Pane(PaneId),
    /// 左のセッション一覧のタブの行 (グループへ移す)。値はタブ番号。
    Tab(usize),
}

#[derive(Debug, Clone)]
pub struct MenuItem {
    pub label: std::borrow::Cow<'static, str>,
    pub action: MenuAction,
    /// false = 淡色表示・実行不可 (例: 選択が無いペインでのコピー)。
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    Copy,
    Paste,
    /// タブを今あるグループ (名前) へ移す。
    MoveToGroup(String),
    /// 新しいグループの名前を入れて、タブをそこへ移す。
    NewGroup,
    /// グループから外す (未分類へ)。
    Ungroup,
    /// 記録を消して AI にグループを付け直させる (`CCNEST_AUTO_GROUP=off` では出さない)。
    Regroup,
    /// 親タブにする (true)・親タブを外す (false)。v0.1.71。
    SetParent(bool),
}

/// 純粋関数: 左の一覧のタブの行を右クリックしたときのメニュー。`groups` = 今ある
/// グループの名前 (一覧の順・未分類と保留は含めない)、`current` = そのタブの
/// グループ。今いるグループへの「移す」は出さない。「グループから外す」は
/// グループに入っているときだけ押せる。`regroup` = 「グループを付け直す」
/// (None = 自動のグループが無効なので出さない／Some(押せるか))。`parent` = そのタブが
/// 親タブか: いちばん下に「親タブにする」(親なら「親タブを外す」) を出す (v0.1.71)。
pub fn tab_menu_items(
    groups: &[String],
    current: Option<&str>,
    regroup: Option<bool>,
    parent: bool,
) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = groups
        .iter()
        .filter(|g| Some(g.as_str()) != current)
        .map(|g| MenuItem {
            label: format!("{g} へ移す").into(),
            action: MenuAction::MoveToGroup(g.clone()),
            enabled: true,
        })
        .collect();
    items.push(MenuItem {
        label: "新しいグループ…".into(),
        action: MenuAction::NewGroup,
        enabled: true,
    });
    items.push(MenuItem {
        label: "グループから外す".into(),
        action: MenuAction::Ungroup,
        enabled: current.is_some(),
    });
    if let Some(enabled) = regroup {
        items.push(MenuItem {
            label: "グループを付け直す".into(),
            action: MenuAction::Regroup,
            enabled,
        });
    }
    items.push(MenuItem {
        label: if parent {
            "Orchestrator を外す"
        } else {
            "Orchestrator にする"
        }
        .into(),
        action: MenuAction::SetParent(!parent),
        enabled: true,
    });
    items
}

/// 純粋関数: タブ `idx` を親にする (`on`)／外したあとの、各タブの親の印と、印が
/// 外れたほかのタブ (タブ番号)。1 つの窓で親は 1 タブだけなので、親にするときは
/// ほかのタブの印を全部外す。外すときはそのタブだけ。
pub fn parent_flags_after(current: &[bool], idx: usize, on: bool) -> (Vec<bool>, Vec<usize>) {
    let mut cleared = Vec::new();
    let flags = current
        .iter()
        .enumerate()
        .map(|(i, &was)| {
            if i == idx {
                on
            } else if on && was {
                cleared.push(i);
                false
            } else {
                was
            }
        })
        .collect();
    (flags, cleared)
}

/// [`App::set_parent_tab`] の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentChange {
    /// 付け替えたあとのそのタブの番号 (親にしたら先頭 = 0)。
    pub idx: usize,
    /// 何か変わったか (もう親だった／もともと親でなかったら false)。
    pub changed: bool,
    /// 印が外れたほかのタブの名前 (前の親)。
    pub cleared: Vec<String>,
}

/// 純粋関数: 親の印を付け替えたときのお知らせ (ステータスバー・右クリックと
/// `--parent` で共用)。
pub fn parent_notice(title: &str, on: bool, change: &ParentChange) -> String {
    match (on, change.changed) {
        (true, true) if change.cleared.is_empty() => {
            format!("タブ「{title}」を Orchestrator にしました")
        }
        (true, true) => format!(
            "タブ「{title}」を Orchestrator にしました (前の Orchestrator「{}」の印は外しました)",
            change.cleared.join("」「")
        ),
        (true, false) => format!("タブ「{title}」はもう Orchestrator です"),
        (false, true) => format!("タブ「{title}」の Orchestrator の印を外しました"),
        (false, false) => format!("タブ「{title}」は Orchestrator ではありません"),
    }
}

/// タブに出す名前 (番号・マーカー抜き): 手で付けた名前があればそれ、無ければ
/// フォーカスペインのタスク名。どちらも無ければ None (呼び出し側がタブの
/// タイトルを出す)。描画 (`ui::draw_tabbar`) と名前の入力の初期値で共用。
pub fn shown_tab_name<'a>(user_title: Option<&'a str>, task: Option<&'a str>) -> Option<&'a str> {
    user_title.or(task)
}

/// セッション `id` に手で付けて保存してある名前 (`tab_names`)。
fn saved_tab_name(session_id: &Uuid) -> Option<String> {
    let path = crate::tab_names::store_path()?;
    crate::tab_names::lookup(&path, &session_id.to_string())
}

/// セッション `id` のグループ (`tab_groups`)。無い・手で外した = None。
fn saved_tab_topic(session_id: &Uuid, aliases: &Aliases) -> Option<String> {
    let path = crate::tab_groups::store_path()?;
    saved_tab_topic_at(&path, session_id, aliases)
}

/// [`saved_tab_topic`] の置き場を渡す版。別名の表で短い綴りにそろえて返す
/// (ファイルは書き戻さない)。
fn saved_tab_topic_at(path: &Path, session_id: &Uuid, aliases: &Aliases) -> Option<String> {
    crate::tab_groups::topic_of(path, &session_id.to_string())
        .map(|name| crate::group_alias::canon(&name, aliases))
}

/// セッション `id` が保留として保存してあるか (`tab_holds`)。
fn saved_tab_hold(session_id: &Uuid) -> bool {
    crate::tab_holds::store_path()
        .is_some_and(|path| crate::tab_holds::is_held(&path, &session_id.to_string()))
}

/// セッション `id` に親タブの印が保存してあるか (`tab_parent`・置き場は `path`)。
fn saved_tab_parent(path: Option<&Path>, session_id: &Uuid) -> bool {
    path.is_some_and(|p| crate::tab_parent::is_parent(p, &session_id.to_string()))
}

/// Derive a tab title from the pane cwd (final path component).
pub fn folder_title(cwd: &Path) -> String {
    cwd.file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cwd.display().to_string())
}

impl App {
    pub fn new(cwd: PathBuf) -> Result<Self> {
        Self::with_resumes(cwd, Vec::new())
    }

    /// `resumes` が空なら [`App::new`] と同じ (新規 1 ペイン)。あれば先頭の
    /// セッションで最初のタブを開き、残りは `pending_resumes` に積んで
    /// 2 秒 tick ごとに 1 タブずつ開く ([`App::spawn_next_resume`])。
    pub fn with_resumes(cwd: PathBuf, resumes: Vec<ResumeSpec>) -> Result<Self> {
        let mut pending_resumes: VecDeque<ResumeSpec> = resumes.into();
        let (session_id, start, title, extras) = match pending_resumes.pop_front() {
            Some(r) => {
                let extras = resume_extras(&r);
                (r.session_id, SessionStart::Resume, r.title, extras)
            }
            None => (
                Uuid::new_v4(),
                SessionStart::New,
                None,
                ResumeExtras::default(),
            ),
        };
        let mut panes = HashMap::new();
        let first_id = 1 as PaneId;
        let (wake_tx, wake_rx) = std::sync::mpsc::channel();
        let held = saved_tab_hold(&session_id);
        // 最初のタブも 2 本目以降 (spawn_next_resume) と同じく、保留で最初の一言の
        // 無い再開セッションは眠ったまま開く (閉じた窓を戻すとき、保留のタブの
        // claude を起こさない)。
        let first = if start == SessionStart::Resume
            && opens_dormant(held, extras.prompt.is_some(), hold_sleep_enabled())
        {
            Pane::dormant(first_id, &cwd, session_id, wake_tx.clone())
        } else {
            Pane::spawn_with(first_id, &cwd, session_id, start, &extras, wake_tx.clone())?
        };
        panes.insert(first_id, first);

        let tab_parent_path = crate::tab_parent::store_path();
        let group_aliases = crate::group_alias::load_default();
        let tab = Tab {
            title: title.unwrap_or_else(|| folder_title(&cwd)),
            user_title: saved_tab_name(&session_id),
            parked: false,
            working_since: None,
            held,
            parent: saved_tab_parent(tab_parent_path.as_deref(), &session_id),
            topic: saved_tab_topic(&session_id, &group_aliases),
            layout: Layout::Leaf(first_id),
            focused: first_id,
            slide: None,
        };

        // タブ名とグループの頼みは同じ 1 本の列 (claude を同時に 2 つ起こさない)。
        let haiku = Haiku::from_env();
        // サイドバーの幅は、前に枠線を引いて離したときに覚えた幅で始める。
        let ui_prefs_path = crate::ui_prefs::store_path();
        let mut sidebar = SidebarState::new(cwd.clone());
        if let Some(p) = ui_prefs_path.as_deref() {
            sidebar.width = crate::ui_prefs::load_sidebar_width(p);
        }
        let auto_orchestrator = crate::auto_orchestrator::load_settings(ui_prefs_path.as_deref());
        Ok(Self {
            cwd: cwd.clone(),
            tabs: vec![tab],
            active_tab: 0,
            panes,
            next_pane_id: first_id + 1,
            sidebar,
            sidebar_focused: false,
            quit: false,
            exit_reason: None,
            status: None,
            notice: None,
            renaming_tab: None,
            rename_fresh: false,
            naming_group: false,
            last_tab_click: None,
            last_ctrl_c: None,
            last_quit_press: None,
            selection: None,
            cut_job: None,
            cut_held: Vec::new(),
            last_left_click: None,
            click_anchor: None,
            last_wheel_at: None,
            pending_arrow: None,
            pending_mouse: None,
            mouse_local_drag: false,
            context_menu: None,
            tab_drag: None,
            sidebar_resize: None,
            ui_prefs_path,
            tab_parent_path,
            branch_cache: HashMap::new(),
            last_key_write_us: None,
            last_burst_wait_us: 0,
            echo_pending: None,
            last_forwarded_move: None,
            usage_cell: UsageCell::default(),
            usage: None,
            jp_titler: JpTitler::from_env(&haiku),
            auto_grouper: AutoGrouper::from_env(&haiku),
            group_aliases,
            pending_resumes,
            auto_orchestrator,
            closed_tabs: Vec::new(),
            inbox: Inbox::open_own(),
            pending_closes: Vec::new(),
            pending_sends: Vec::new(),
            wake_tx,
            wake_rx: Some(wake_rx),
        })
    }

    /// テスト用: プロセスを起こさない (眠ったペイン 1 つの) 窓。claude の頼み・
    /// 窓どうしの受け口は持たない。`ui_prefs_path` は呼ぶ側が一時フォルダを渡す
    /// (本物の `ui.json` を読み書きしない)。
    #[cfg(test)]
    pub(crate) fn for_test(cwd: PathBuf, ui_prefs_path: Option<PathBuf>) -> Self {
        let first_id = 1 as PaneId;
        let (wake_tx, wake_rx) = std::sync::mpsc::channel();
        let mut panes = HashMap::new();
        panes.insert(
            first_id,
            Pane::dormant(first_id, &cwd, Uuid::nil(), wake_tx.clone()),
        );
        let tab = Tab {
            title: folder_title(&cwd),
            user_title: None,
            parked: false,
            working_since: None,
            held: false,
            parent: false,
            topic: None,
            layout: Layout::Leaf(first_id),
            focused: first_id,
            slide: None,
        };
        // 親の印も `ui.json` と同じ一時フォルダに置く (本物の tab-parent.json に触らない)。
        let tab_parent_path = ui_prefs_path
            .as_ref()
            .map(|p| p.with_file_name("tab-parent.json"));
        Self {
            cwd: cwd.clone(),
            tabs: vec![tab],
            active_tab: 0,
            panes,
            next_pane_id: first_id + 1,
            sidebar: SidebarState::new(cwd),
            sidebar_focused: false,
            quit: false,
            exit_reason: None,
            status: None,
            notice: None,
            renaming_tab: None,
            rename_fresh: false,
            naming_group: false,
            last_tab_click: None,
            last_ctrl_c: None,
            last_quit_press: None,
            selection: None,
            cut_job: None,
            cut_held: Vec::new(),
            last_left_click: None,
            click_anchor: None,
            last_wheel_at: None,
            pending_arrow: None,
            pending_mouse: None,
            mouse_local_drag: false,
            context_menu: None,
            tab_drag: None,
            sidebar_resize: None,
            ui_prefs_path,
            tab_parent_path,
            branch_cache: HashMap::new(),
            last_key_write_us: None,
            last_burst_wait_us: 0,
            echo_pending: None,
            last_forwarded_move: None,
            usage_cell: UsageCell::default(),
            usage: None,
            jp_titler: JpTitler::disabled(),
            auto_grouper: AutoGrouper::disabled(),
            group_aliases: Aliases::default(),
            pending_resumes: VecDeque::new(),
            auto_orchestrator: None,
            closed_tabs: Vec::new(),
            inbox: None,
            pending_closes: Vec::new(),
            pending_sends: Vec::new(),
            wake_tx,
            wake_rx: Some(wake_rx),
        }
    }

    /// サイドバーの右の枠線を引いて離したときの新しい幅 `width` を入れる。
    /// 覚えた幅と同じなら何もしない (false)。替わったら、ペインの折り返しが
    /// 変わるので選択を捨て (Ctrl+ホイールと同じ)、`ui.json` に保存して true。
    /// ペインの大きさは次の描画の `sync_pane_sizes` が 1 回だけ送る。
    pub fn set_sidebar_width(&mut self, width: u16) -> bool {
        if self.sidebar.width == width {
            return false;
        }
        self.sidebar.width = width;
        self.selection = None;
        if let Some(p) = self.ui_prefs_path.as_deref() {
            crate::ui_prefs::save_sidebar_width(p, width);
        }
        true
    }

    /// 開き待ちの再開セッションを 1 つだけ新しいタブで開く。アクティブタブは
    /// 変えない (開いている間に操作中のタブを奪わない)。開いたら true。
    /// 一度に全部 spawn しないのは、並行起動した claude が `~/.claude.json` を
    /// 同時に書いて壊すのを避けるため。
    pub fn spawn_next_resume(&mut self) -> Result<bool> {
        let Some(spec) = self.pending_resumes.pop_front() else {
            return Ok(false);
        };
        let cwd = self.cwd.clone();
        let new_id = self.next_pane_id;
        self.next_pane_id += 1;
        let held = saved_tab_hold(&spec.session_id);
        // 保留のセッションは claude を起こさず、眠ったまま開く (再起動後の復元で
        // 保留のタブにまでメモリを使わない)。最初の一言がある (続きを頼まれて
        // いる) セッションは、保留でも起こす。
        let pane = if opens_dormant(held, spec.prompt.is_some(), hold_sleep_enabled()) {
            Pane::dormant(new_id, &cwd, spec.session_id, self.wake_tx.clone())
        } else {
            Pane::spawn_with(
                new_id,
                &cwd,
                spec.session_id,
                SessionStart::Resume,
                &resume_extras(&spec),
                self.wake_tx.clone(),
            )?
        };
        self.panes.insert(new_id, pane);
        // 1 つの窓で親は 1 タブだけ: もう親のタブがあれば、印があっても親にしない。
        let parent = crate::tab_parent::opens_as_parent(
            saved_tab_parent(self.tab_parent_path.as_deref(), &spec.session_id),
            self.tabs.iter().any(|t| t.parent),
        );
        self.tabs.push(Tab {
            title: spec.title.unwrap_or_else(|| folder_title(&cwd)),
            user_title: saved_tab_name(&spec.session_id),
            parked: false,
            working_since: None,
            held,
            parent,
            topic: saved_tab_topic(&spec.session_id, &self.group_aliases),
            layout: Layout::Leaf(new_id),
            focused: new_id,
            slide: None,
        });
        Ok(true)
    }

    /// 自動の Orchestrator (v0.1.80) を今開くなら、その設定を返す。起動の段取り
    /// (`pending_resumes`) が済んでいれば、開くかどうかに関わらず判断を済ませる
    /// (`auto_orchestrator` を None にする＝この窓ではもう開かない)。
    pub(crate) fn take_auto_orchestrator(&mut self) -> Option<crate::auto_orchestrator::Settings> {
        use crate::auto_orchestrator::{decides_now, should_open};
        let armed = self.auto_orchestrator.is_some();
        let startup_done = self.pending_resumes.is_empty();
        let has_parent = self.tabs.iter().any(|t| t.parent);
        let open = should_open(armed, startup_done, has_parent);
        if !decides_now(armed, startup_done) {
            return None;
        }
        let settings = self.auto_orchestrator.take();
        settings.filter(|_| open)
    }

    /// 設定が入っていて、起動の段取りが済み、窓に Orchestrator がまだ無ければ、
    /// Orchestrator のタブを 1 つ開く (新しいセッション・タブ名 `Orchestrator`・承認なし・
    /// 設定のモデル・最初の一言は `first-message.md`)。末尾に足して親の印を付ける
    /// (左の一覧では見出し「Orchestrator」の下の一番上・上のタブバーでは番号 1 へ)。
    /// アクティブなタブは変えない。開いたら true。2 秒 tick で、再開の残りが無いときに呼ぶ。
    pub fn open_auto_orchestrator(&mut self) -> Result<bool> {
        let Some(settings) = self.take_auto_orchestrator() else {
            return Ok(false);
        };
        let prompt = crate::auto_orchestrator::prompt_path()
            .and_then(|p| crate::auto_orchestrator::read_prompt(&p));
        let has_prompt = prompt.is_some();
        let extras = crate::auto_orchestrator::extras(&settings, prompt);
        let cwd = self.cwd.clone();
        let new_id = self.next_pane_id;
        self.next_pane_id += 1;
        let pane = Pane::spawn_with(
            new_id,
            &cwd,
            Uuid::new_v4(),
            SessionStart::New,
            &extras,
            self.wake_tx.clone(),
        )?;
        self.panes.insert(new_id, pane);
        let name = crate::auto_orchestrator::TAB_NAME.to_string();
        self.tabs.push(Tab {
            title: name.clone(),
            user_title: None,
            parked: false,
            working_since: None,
            held: false,
            parent: false,
            topic: None,
            layout: Layout::Leaf(new_id),
            focused: new_id,
            slide: None,
        });
        let idx = self.tabs.len() - 1;
        // 名前と親の印はセッション id ごとに保存する (窓を戻しても Orchestrator のまま)。
        self.set_tab_user_title(idx, Some(name));
        self.set_parent_tab(idx, true);
        self.set_notice(if has_prompt {
            format!("Orchestrator を開きました ({})", settings.model)
        } else {
            format!(
                "Orchestrator を開きました ({}・最初の一言なし: first-message.md がありません)",
                settings.model
            )
        });
        Ok(true)
    }

    /// `ccnest --add` で届いた依頼を拾い、開けるセッションを `pending_resumes`
    /// に積む (実際に開くのは [`App::spawn_next_resume`] が 1 tick 1 タブ)。
    /// 結果は依頼ごとに `.done` で返す。1 件でも受け取ったら true。
    /// イベントループの 2 秒 tick からのみ呼ぶ。
    pub fn accept_remote_requests(&mut self) -> bool {
        let Some(dir) = self.inbox.as_ref().map(|i| i.dir().to_path_buf()) else {
            return false;
        };
        let incoming = remote::take_requests(&dir);
        if incoming.is_empty() {
            return false;
        }
        let mut added = 0;
        for inc in incoming {
            let reply = match inc.request {
                Ok(Request {
                    close: Some(close), ..
                }) => self.accept_close(close),
                Ok(Request {
                    send: Some(send), ..
                }) => self.accept_send(send),
                Ok(Request {
                    parent: Some(parent),
                    ..
                }) => self.accept_parent(parent),
                Ok(Request {
                    list: true, last, ..
                }) => Reply {
                    tabs: Some(self.list_tabs_for(last)),
                    ..Reply::default()
                },
                Ok(req) => {
                    // シェルに切り戻したペインのセッションは「開いている」に数えない。
                    let open: HashSet<Uuid> = self
                        .panes
                        .values()
                        .filter(|p| p.claude_running)
                        .map(|p| p.session_id)
                        .chain(self.pending_resumes.iter().map(|r| r.session_id))
                        .collect();
                    let cwd = &self.cwd;
                    let (accepted, skipped) = remote::plan_requests(req.resumes, &open, |id| {
                        crate::claude::session::session_path(cwd, &id.to_string())
                            .is_some_and(|path| path.is_file())
                    });
                    added += accepted.len();
                    let reply = Reply {
                        accepted: accepted.iter().map(|r| r.session_id).collect(),
                        skipped,
                        ..Reply::default()
                    };
                    self.pending_resumes.extend(accepted);
                    reply
                }
                Err(e) => Reply {
                    error: Some(e),
                    ..Reply::default()
                },
            };
            // 返事を書けなくても、積んだタブは開く (送る側が時間切れになるだけ)。
            let _ = remote::write_reply(&inc.reply_path, &reply);
        }
        if added > 0 {
            self.status = Some(format!("タブを追加: {added} 件"));
        }
        true
    }

    /// `ccnest --close` の依頼 1 件を受け付ける。閉じるタブはセッションで決め、候補が
    /// 無い依頼だけペインで決める ([`remote::pick_close_pane`])。そのタブが窓にあり、閉じても
    /// 窓にタブが残るなら期限を積み、返事に秒数・タブ名・決め方を入れる。断るときは
    /// `error` に理由 (何も閉じない)。
    fn accept_close(&mut self, close: CloseRequest) -> Reply {
        let panes = self.session_panes();
        let pick = match remote::pick_close_pane(&close, &panes) {
            Ok(pick) => pick,
            Err(e) => {
                return Reply {
                    error: Some(e),
                    ..Reply::default()
                }
            }
        };
        let idx = self.tab_index_of_pane(pick.pane);
        let parent = idx.is_some_and(|i| self.tabs[i].parent);
        if let Err(e) = remote::check_close(idx.is_some(), self.tabs.len(), parent) {
            // Orchestrator の断りは窓のお知らせにも同じ文を出す (v0.1.81)。
            if parent && self.tabs.len() > 1 {
                self.set_notice(e.clone());
            }
            return Reply {
                error: Some(e),
                ..Reply::default()
            };
        }
        let Some(idx) = idx else {
            return Reply::default();
        };
        let tab_title = self.tab_display_name(idx);
        remote::schedule_close(
            &mut self.pending_closes,
            pick.pane,
            Instant::now() + Duration::from_secs(close.after_secs),
        );
        self.set_notice(format!(
            "{} 秒後にタブ「{tab_title}」を閉じます",
            close.after_secs
        ));
        Reply {
            close: Some(CloseReply {
                after_secs: close.after_secs,
                tab_title,
                session: pick.session,
                pane: Some(pick.pane),
            }),
            ..Reply::default()
        }
    }

    /// 期限の来た `--close` の予約を実行する (タブバー中クリックと同じ [`App::close_tab`]
    /// なので、子プロセス木ごと終了し、Ctrl+Shift+T で開き直せる)。ペインがもう無い
    /// (手で閉じた) 予約は捨てる。最後のタブは閉じない。予約のあとで Orchestrator に
    /// したタブも閉じない (v0.1.81・お知らせは [`App::close_tab`] が出す)。閉じたら true。
    /// イベントループの 2 秒 tick からのみ呼ぶ。
    pub fn process_pending_closes(&mut self, now: Instant) -> bool {
        let mut closed = false;
        for pane in remote::take_due_closes(&mut self.pending_closes, now) {
            let Some(idx) = self.tab_index_of_pane(pane) else {
                continue;
            };
            if self.tabs.len() <= 1 {
                self.set_notice("最後のタブなので閉じませんでした".to_string());
                continue;
            }
            let title = self.tab_display_name(idx);
            if !self.close_tab(idx) {
                continue;
            }
            self.set_notice(format!(
                "タブ「{title}」を閉じました (Ctrl+Shift+T で開き直せます)"
            ));
            closed = true;
        }
        closed
    }

    /// 窓の全ペインの (タブ番号, ペイン id, セッション id)。タブの順・タブの中は分割の順。
    fn session_panes(&self) -> Vec<(usize, PaneId, Uuid)> {
        let all = &self.panes;
        self.tabs
            .iter()
            .enumerate()
            .flat_map(|(i, t)| {
                t.layout
                    .leaves()
                    .into_iter()
                    .filter_map(move |p| Some((i, p, all.get(&p)?.session_id)))
            })
            .collect()
    }

    /// ペイン `pid` の今の画面 (履歴を見ている途中でも最下部)。`refresh_pane_state` と
    /// 違ってロックを待つ (送る／一覧の依頼のときだけ・画面を読むのは一瞬)。
    fn pane_screen_text(&self, pid: PaneId) -> Option<String> {
        let pane = self.panes.get(&pid)?;
        let mut p = pane.parser.lock().ok()?;
        Some(live_screen_text(&mut p))
    }

    /// ペイン `pid` へ今送ってよいか ([`remote::send_check`])。画面はその場で読む。
    /// 送れるなら Ok(読んだ画面)。
    fn pane_send_check(&self, pid: PaneId) -> Result<String, remote::NotSendable> {
        let Some(pane) = self.panes.get(&pid) else {
            return Err(remote::NotSendable::Shell);
        };
        let enter_pending = self.pending_sends.iter().any(|(p, _)| *p == pid);
        // シェル・眠りは画面を読むまでもない。
        remote::send_check(pane.claude_running, pane.asleep(), enter_pending, true)?;
        let text = self.pane_screen_text(pid).unwrap_or_default();
        remote::send_check(true, false, false, at_empty_prompt(&text))?;
        Ok(text)
    }

    /// `ccnest --send` の依頼 1 件 (v0.1.70)。セッションのタブがちょうど 1 つで、そのペインが
    /// 送ってよい画面 ([`App::pane_send_check`]) なら、文を貼って Enter を
    /// [`send_enter_delay`] 後に予約し、記録 (`sends.log`) とお知らせを出す。断るときは
    /// `error` に理由 (何も書かない)。
    fn accept_send(&mut self, send: SendRequest) -> Reply {
        let refuse = |e: String| Reply {
            error: Some(e),
            ..Reply::default()
        };
        // 送る側でも整えているが、窓側でも同じ決まりで守る (古い／別の送り手)。
        let text = match remote::check_send_text(&send.text) {
            Ok(t) => t,
            Err(e) => return refuse(e.to_string()),
        };
        let pane = match remote::pick_send_pane(send.session, &self.session_panes()) {
            Ok(p) => p,
            Err(e) => return refuse(e),
        };
        let screen = match self.pane_send_check(pane) {
            Ok(s) => s,
            Err(n) => return refuse(n.message().to_string()),
        };
        let status = PaneState::of(true, detect_status(&screen));
        let Some(idx) = self.tab_index_of_pane(pane) else {
            return refuse("そのペインはこの窓にありません".to_string());
        };
        let tab_title = self.tab_display_name(idx);
        self.paste_to_pane(pane, &text);
        self.pending_sends
            .push((pane, Instant::now() + send_enter_delay()));
        if let Some(path) = remote::sends_log_path() {
            let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
            let line = remote::sends_log_line(&time, &tab_title, send.session, &text);
            let _ = remote::append_sends_log(&path, &line);
        }
        self.set_notice(format!("タブ「{tab_title}」へ送信しました"));
        Reply {
            send: Some(SendReply {
                tab_title,
                session: send.session,
                chars: text.chars().count(),
                status,
            }),
            ..Reply::default()
        }
    }

    /// 期限の来た `--send` の Enter を書く (`\r` を 1 回)。ペインがもう無い・眠った
    /// 予約は捨てる (眠ったペインへの write は何もしない)。書いたら true。
    /// イベントループが毎周呼ぶ (期限を比べるだけなので軽い)。
    pub fn process_pending_sends(&mut self, now: Instant) -> bool {
        if self.pending_sends.is_empty() {
            return false;
        }
        let mut wrote = false;
        for pid in remote::take_due_closes(&mut self.pending_sends, now) {
            if let Some(pane) = self.panes.get(&pid) {
                pane.write(b"\r");
                wrote = true;
            }
        }
        wrote
    }

    /// `ccnest --parent [--off]` の依頼 1 件 (v0.1.71)。タブはセッションで決める (ちょうど
    /// 1 タブのときだけ・[`remote::pick_parent_pane`])。親にする／外して、返事にタブ名と
    /// 前の親の名前を入れる。断るときは `error` に理由 (何も変えない)。
    fn accept_parent(&mut self, req: ParentRequest) -> Reply {
        let refuse = |e: String| Reply {
            error: Some(e),
            ..Reply::default()
        };
        let (pane, session) = match remote::pick_parent_pane(&req.sessions, &self.session_panes()) {
            Ok(p) => p,
            Err(e) => return refuse(e),
        };
        let Some(idx) = self.tab_index_of_pane(pane) else {
            return refuse("そのペインはこの窓にありません".to_string());
        };
        let tab_title = self.tab_display_name(idx);
        let Some(change) = self.set_parent_tab(idx, req.on) else {
            return refuse("そのタブはこの窓にありません".to_string());
        };
        self.set_notice(parent_notice(&tab_title, req.on, &change));
        Reply {
            parent: Some(ParentReply {
                tab_title,
                session,
                on: req.on,
                changed: change.changed,
                cleared: change.cleared,
            }),
            ..Reply::default()
        }
    }

    /// タブ `idx` を親タブにする (`on`)／外す (v0.1.71)。親にするときは、この窓のほかの
    /// タブの印を外し ([`parent_flags_after`])、上のタブバーを出しているときはそのタブを
    /// 先頭 (番号 1) へ動かす ([`App::move_tab`])。印はタブの全ペインの
    /// セッション id で保存する (ほかのタブの分は同じ書き込みで消す)。グループ
    /// (`topic`) は変えない。タブが無ければ None。
    pub fn set_parent_tab(&mut self, idx: usize, on: bool) -> Option<ParentChange> {
        if idx >= self.tabs.len() {
            return None;
        }
        let current: Vec<bool> = self.tabs.iter().map(|t| t.parent).collect();
        let (flags, cleared_idx) = parent_flags_after(&current, idx, on);
        let changed = current[idx] != on || !cleared_idx.is_empty();
        let cleared: Vec<String> = cleared_idx
            .iter()
            .map(|i| self.tab_display_name(*i))
            .collect();
        for (t, f) in self.tabs.iter_mut().zip(flags) {
            if t.parent != f {
                t.parent = f;
                t.slide = None;
            }
        }
        if let Some(path) = self.tab_parent_path.clone() {
            let mine = self.tab_session_ids(idx);
            if on {
                let others: Vec<String> = (0..self.tabs.len())
                    .filter(|i| *i != idx)
                    .flat_map(|i| self.tab_session_ids(i))
                    .collect();
                crate::tab_parent::set_parent(
                    &path,
                    &mine,
                    &others,
                    chrono::Utc::now().timestamp(),
                );
            } else {
                crate::tab_parent::remove(&path, &mine);
            }
        }
        // 並びが変わるので、引いている最中の並べ替えとダブルクリックの 1 回目は捨てる。
        self.tab_drag = None;
        self.last_tab_click = None;
        // 上のタブバーのとき (左の一覧を出していない) だけ、先頭 (番号 1) へ動かす。
        // 一覧では見出し「Orchestrator」が一番上に出るので動かさない (ほかのタブの番号と
        // グループの並びを変えない)。
        let mut at = idx;
        if on && idx != 0 && !self.sidebar.sessions_list_shown() && self.move_tab(idx, 0) {
            at = 0;
        }
        let t = &self.tabs[at];
        let bucket = crate::sidebar::sessions::bucket_of(t.topic.as_deref(), t.held, t.parent);
        self.sidebar.unfold(bucket.name());
        Some(ParentChange {
            idx: at,
            changed,
            cleared,
        })
    }

    /// `ccnest --list` の答え (v0.1.70): タブの順に、番号・名前・グループ・保留・前面か・
    /// 各ペインの状態 (2 秒 tick のキャッシュ)・眠り・送れるか (画面はその場で読む)。
    pub fn list_tabs(&self) -> Vec<TabInfo> {
        self.list_tabs_for(false)
    }

    /// [`App::list_tabs`] に、`last` (`--list --last`・v0.1.72) なら最後の返答を読むペイン
    /// ([`remote::wants_last_reply`]) の起動フォルダを付けたもの。会話ログはここでは
    /// 読まない (読むのは送る側・窓が固まらないように)。
    pub fn list_tabs_for(&self, last: bool) -> Vec<TabInfo> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(i, tab)| TabInfo {
                number: i + 1,
                title: self.tab_display_name(i),
                group: tab.topic.clone(),
                held: tab.held,
                parent: tab.parent,
                active: i == self.active_tab,
                panes: tab
                    .layout
                    .leaves()
                    .into_iter()
                    .filter_map(|pid| {
                        let pane = self.panes.get(&pid)?;
                        let check = self.pane_send_check(pid);
                        let status = PaneState::of(pane.claude_running, pane.status);
                        let asleep = pane.asleep();
                        Some(PaneInfo {
                            session_id: pane.session_id,
                            status,
                            asleep,
                            sendable: check.is_ok(),
                            not_sendable: check.err().map(|n| n.code().to_string()),
                            cwd: (last && remote::wants_last_reply(status, asleep))
                                .then(|| pane.cwd.clone()),
                            last_reply: None,
                            waiting: None,
                        })
                    })
                    .collect(),
            })
            .collect()
    }

    /// 文を bracketed-paste ([`bracketed_paste`]) で `pid` のペインへ貼る (Ctrl+V・
    /// 右クリックの「貼り付け」・ターミナルからの貼り付け・`ccnest --send` の共通経路)。
    /// 履歴を見ていたら最下部へ戻す。
    pub fn paste_to_pane(&self, pid: PaneId, text: &str) {
        let Some(pane) = self.panes.get(&pid) else {
            return;
        };
        pane.scroll_to_bottom();
        pane.write(&bracketed_paste(text));
    }

    /// `pane` が属するタブの番号。どのタブにも無ければ None。
    fn tab_index_of_pane(&self, pane: PaneId) -> Option<usize> {
        self.tabs
            .iter()
            .position(|t| t.layout.leaves().contains(&pane))
    }

    /// 入力ポンプスレッドなどに配る送信側。
    pub fn wake_tx(&self) -> WakeTx {
        self.wake_tx.clone()
    }

    /// 受信側を取り出す (1 回だけ)。
    pub fn take_wake_rx(&mut self) -> Option<WakeRx> {
        self.wake_rx.take()
    }

    /// `pid` がアクティブタブに表示されているか。非表示タブの出力では
    /// 再描画しない (タブ切替時の描画で自然に反映される)。
    pub fn pane_visible(&self, pid: PaneId) -> bool {
        self.current_tab().layout.leaves().contains(&pid)
    }

    /// ペイン由来の状態 (Claude セッション / 実行状態 / タスク名 / git ブランチ)
    /// をまとめて更新する。イベントループの定期 tick からのみ呼ぶ。描画パスでは
    /// 呼ばない (描画側はここで作ったキャッシュを読むだけ)。
    pub fn refresh_pane_state(&mut self) {
        // 日本語タブ名の生成 (claude -p) は、再開待ちのタブを開き終えてから。
        // claude を並行起動して ~/.claude.json を同時に書かないため。
        let resumes_done = self.pending_resumes.is_empty();
        // 開発用 (CCNEST_STATUS_TRACE): 判定結果と、判定に使った画面テキストを控える。
        let mut trace = status_trace_path().map(|_| String::new());
        // 今見ているタブのペイン (「返答が終わったのを見たか」の判定用)。
        let viewing: HashSet<PaneId> = self
            .tabs
            .get(self.active_tab)
            .map(|t| t.layout.leaves().into_iter().collect())
            .unwrap_or_default();
        for (id, pane) in self.panes.iter_mut() {
            // 眠っているペイン (プロセスなし) は、最後の状態・タスク名のまま据え置く。
            if pane.asleep() {
                continue;
            }
            pane.session.refresh();
            if !pane.claude_running {
                // shell ペインに状態色・タスク名は出さない
                // (focused_model_label と同じゲート)。
                pane.status = ClaudeStatus::Idle;
                pane.detected = ClaudeStatus::Idle;
                pane.unseen_turn_end = false;
                pane.task = None;
                continue;
            }
            // PTY reader スレッドはストリーミング中、チャンク処理のたびに parser
            // ロックを保持する。ここはイベントループスレッドなので lock() で
            // 待つと 1 周が PAIR_WINDOW (70ms) を超えて停滞し、ファントム矢印
            // 抑止の前提を崩す (ホイールで Claude 履歴が開く回帰の一因)。
            // try_lock で取れなければ前回の status / task を据え置き、次 tick
            // (2 秒後) に再試行する (表示専用なので staleness は無害)。
            let Ok(mut p) = pane.parser.try_lock() else {
                continue;
            };
            // 履歴を見ている途中でも最下部の画面で判定する (live_screen_text)。
            // 画面の文字は行ごとに取る (contents() は最終列まで埋まった行を
            // 次の行とつなぐ。status::screen_text 参照)。
            let scroll = p.screen().scrollback();
            let text = live_screen_text(&mut p);
            let detected = detect_status(&text);
            // 返答が終わった瞬間に見ていなかったタブは、裏にシェルが残って
            // いても開くまで 🟨 (status::unseen_turn_end)。担当 (エージェント・
            // workflow) が動いている間だけは、開かなくても 🟢。
            let agents = has_background_agents(&text);
            pane.unseen_turn_end = unseen_turn_end(
                pane.detected,
                detected,
                pane.unseen_turn_end,
                viewing.contains(id),
            );
            pane.detected = detected;
            pane.status = displayed_status(detected, pane.unseen_turn_end, agents);
            if let Some(t) = trace.as_mut() {
                t.push_str(&format!(
                    "=== pane {id} status={:?} detected={:?} unseen={} scroll={scroll} agents={agents} ===\n{text}\n",
                    pane.status, detected, pane.unseen_turn_end
                ));
            }
            let title_task = sanitize_task(p.screen().title());
            drop(p);
            // 人が付けた名前 > 日本語の名前 > OSC タイトル (英語) > 最後の
            // ユーザー発話 (claude::jp_title::pick_task)。
            let info = pane.session.info();
            let allow_request = resumes_done && pane.created_at.elapsed() >= JP_TITLE_REQUEST_AFTER;
            let jp = info.ai_title.as_deref().and_then(|ai| {
                self.jp_titler.lookup(
                    &pane.session_id.to_string(),
                    ai,
                    info.task.as_deref(),
                    allow_request,
                )
            });
            pane.task = pick_task(
                info.custom_title.as_deref(),
                jp,
                title_task,
                info.task.as_deref(),
            );
        }
        if let (Some(path), Some(text)) = (status_trace_path(), trace) {
            write_status_trace(path, &text);
        }
        // ブランチは TTL キャッシュ。現存ペインの cwd だけで作り直す = 閉じた
        // ペインの分は自然に落ちる。TTL 内のエントリは引き継ぎ、切れた分だけ
        // ここで引き直す (探索自体は純粋関数の外)。
        let now = Instant::now();
        let cwds: Vec<PathBuf> = self.panes.values().map(|p| p.cwd.clone()).collect();
        let (mut next, stale) = plan_branch_refresh(&cwds, &self.branch_cache, BRANCH_TTL, now);
        for cwd in stale {
            let branch = crate::sidebar::git::branch_of(&cwd);
            next.insert(cwd, (branch, now));
        }
        self.branch_cache = next;
        // ポーラーが書き込み中なら前回値のまま、次 tick で拾う (parser と同じ)。
        if let Ok(slot) = self.usage_cell.try_lock() {
            self.usage = slot.clone();
        }
    }

    /// ステータスバーに出す利用制限: 残り時間つき (`5h 42% ⏳2h10m · wk 18% ·
    /// Fable 7% ⏳2d9h`)、% だけ (`5h 42% · wk 18% · Fable 7%`)、色の段階。
    /// アカウント全体の値なので、フォーカス中のペインが shell でも出す。
    /// 未取得・古すぎる値は None。
    pub fn usage_label(&self) -> Option<UsageLabel> {
        crate::claude::usage::status_label(self.usage.as_ref()?, chrono::Utc::now())
    }

    /// フォーカス中ペインのモデル名 (短縮表記)。claude が走っていなければ None。
    pub fn focused_model_label(&self) -> Option<String> {
        let pane = self.panes.get(&self.current_tab().focused)?;
        if !pane.claude_running {
            return None;
        }
        Some(
            pane.session
                .info()
                .model
                .as_deref()
                .map(crate::claude::session::pretty_model)
                // まだ assistant ターンが 1 回も無く、モデルが確定していない。
                .unwrap_or_else(|| "Claude …".to_string()),
        )
    }

    /// フォーカス中ペインの最後の返答の effort (`high` / `xhigh` …)。claude が
    /// 走っていない・ログに無いときは None。
    pub fn focused_effort_label(&self) -> Option<String> {
        let pane = self.panes.get(&self.current_tab().focused)?;
        if !pane.claude_running {
            return None;
        }
        pane.session.info().effort.clone()
    }

    /// フォーカス中ペインの cwd のブランチ名。
    pub fn focused_branch(&self) -> Option<&str> {
        let cwd = self
            .panes
            .get(&self.current_tab().focused)
            .map(|p| p.cwd.as_path())
            .unwrap_or(self.cwd.as_path());
        self.branch_cache.get(cwd)?.0.as_deref()
    }

    pub fn current_tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active_tab]
    }

    pub fn current_tab(&self) -> &Tab {
        &self.tabs[self.active_tab]
    }

    pub fn focused_pane_cwd(&self) -> PathBuf {
        self.panes
            .get(&self.current_tab().focused)
            .map(|p| p.cwd.clone())
            .unwrap_or_else(|| self.cwd.clone())
    }

    pub fn split(&mut self, dir: Direction) -> Result<()> {
        let cwd = self.focused_pane_cwd();
        let new_id = self.next_pane_id;
        self.next_pane_id += 1;
        let pane = Pane::spawn(
            new_id,
            &cwd,
            Uuid::new_v4(),
            SessionStart::New,
            self.wake_tx.clone(),
        )?;
        self.panes.insert(new_id, pane);
        let focused = self.current_tab().focused;
        let layout = std::mem::replace(&mut self.current_tab_mut().layout, Layout::Leaf(focused));
        let new_layout = layout.split(focused, dir, new_id);
        self.current_tab_mut().layout = new_layout;
        self.current_tab_mut().focused = new_id;
        Ok(())
    }

    pub fn new_tab(&mut self) -> Result<()> {
        let cwd = self.focused_pane_cwd();
        let new_id = self.next_pane_id;
        self.next_pane_id += 1;
        let pane = Pane::spawn(
            new_id,
            &cwd,
            Uuid::new_v4(),
            SessionStart::New,
            self.wake_tx.clone(),
        )?;
        self.panes.insert(new_id, pane);
        self.tabs.push(Tab {
            title: folder_title(&cwd),
            user_title: None,
            parked: false,
            working_since: None,
            held: false,
            parent: false,
            topic: None,
            layout: Layout::Leaf(new_id),
            focused: new_id,
            slide: None,
        });
        self.active_tab = self.tabs.len() - 1;
        Ok(())
    }

    /// Ctrl+W: フォーカス中の 1 ペインを閉じる。最後の 1 ペインならタブごと消える。
    /// Orchestrator のタブが消えるとき (最後の 1 ペイン) だけは閉じずにお知らせを出す
    /// (v0.1.81・分割中の 1 ペインは閉じてよい)。閉じたら true。
    pub fn close_focused_pane(&mut self) -> bool {
        let focused = self.current_tab().focused;
        let removes_tab = self.current_tab().layout.leaves() == [focused];
        if let Some(why) = crate::tab_parent::refuses_close(self.current_tab().parent, removes_tab)
        {
            self.set_notice(why.to_string());
            return false;
        }
        // タブ最後のペインならタブごと消えるので、閉じる前に控えを取る。
        let snapshot = removes_tab.then(|| self.snapshot_tab(self.active_tab));
        if let Some(p) = self.panes.remove(&focused) {
            p.terminate();
        }
        let layout = std::mem::replace(&mut self.current_tab_mut().layout, Layout::Leaf(focused));
        match layout.close(focused) {
            Some(new_layout) => {
                if let Some(new_focus) = new_layout.first_leaf() {
                    self.current_tab_mut().focused = new_focus;
                }
                self.current_tab_mut().layout = new_layout;
            }
            None => {
                // Tab is empty — remove it. ペインはもう panes から抜いてあるので、
                // 控えは抜く前に取った `snapshot` を使う。
                if let Some(s) = snapshot {
                    push_closed(&mut self.closed_tabs, s);
                }
                self.remove_tab(self.active_tab);
            }
        }
        true
    }

    /// タブ `idx` を配下の全ペインごと閉じる (確認なし。タブバーの中クリック用)。
    /// Ctrl+W (`close_focused_pane`) はフォーカス中の 1 ペインだけを閉じるのに対し、
    /// こちらは分割中のペインもまとめて terminate する。`idx` が範囲外
    /// (描画後に閉じられた古い矩形からのヒットなど) なら何もしない。Orchestrator の
    /// タブは閉じずにお知らせを出す (v0.1.81・控えも取らない)。閉じたら true。
    pub fn close_tab(&mut self, idx: usize) -> bool {
        if idx >= self.tabs.len() {
            return false;
        }
        if let Some(why) = crate::tab_parent::refuses_close(self.tabs[idx].parent, true) {
            self.set_notice(why.to_string());
            return false;
        }
        let snapshot = self.snapshot_tab(idx);
        push_closed(&mut self.closed_tabs, snapshot);
        for pid in self.tabs[idx].layout.leaves() {
            if let Some(p) = self.panes.remove(&pid) {
                p.terminate();
            }
        }
        self.remove_tab(idx);
        true
    }

    /// タブ `idx` の控え (タブ名・分割の形・各ペインのセッション) を取る。
    fn snapshot_tab(&self, idx: usize) -> ClosedTab {
        let tab = &self.tabs[idx];
        let panes = tab
            .layout
            .leaves()
            .into_iter()
            .filter_map(|pid| self.panes.get(&pid))
            .map(|p| ClosedPane {
                old_id: p.id,
                cwd: p.cwd.clone(),
                session_id: p.session_id,
                resumable: crate::claude::session::session_path(&p.cwd, &p.session_id.to_string())
                    .is_some_and(|path| path.is_file()),
            })
            .collect();
        ClosedTab {
            title: tab.title.clone(),
            user_title: tab.user_title.clone(),
            held: tab.held,
            parent: tab.parent,
            topic: tab.topic.clone(),
            index: idx,
            layout: tab.layout.clone(),
            focused: tab.focused,
            panes,
        }
    }

    /// 直前に閉じたタブを元の位置に開き直して前面に出す。会話ログのある
    /// ペインは `--resume`、無いペインは新しい claude。開き直すタブが無ければ
    /// false。途中で起動に失敗したら、作ったペインを閉じて控えを戻す。
    pub fn reopen_closed_tab(&mut self) -> Result<bool> {
        let Some(closed) = self.closed_tabs.pop() else {
            return Ok(false);
        };
        let mut spawned: Vec<(PaneId, PaneId, Pane)> = Vec::new();
        for cp in &closed.panes {
            let new_id = self.next_pane_id;
            match Pane::spawn(
                new_id,
                &cp.cwd,
                cp.session_id,
                start_for(cp.resumable),
                self.wake_tx.clone(),
            ) {
                Ok(p) => {
                    self.next_pane_id += 1;
                    spawned.push((cp.old_id, new_id, p));
                }
                Err(e) => {
                    for (_, _, p) in spawned {
                        p.terminate();
                    }
                    self.closed_tabs.push(closed);
                    return Err(e);
                }
            }
        }
        let Some(fallback) = spawned.first().map(|(_, n, _)| *n) else {
            return Ok(false);
        };
        let map: HashMap<PaneId, PaneId> = spawned.iter().map(|(o, n, _)| (*o, *n)).collect();
        // 控えに無い葉 (起こらないはず) は最初のペインへ寄せる。
        let layout = closed
            .layout
            .remap(&|id| map.get(&id).copied().unwrap_or(fallback));
        let focused = map.get(&closed.focused).copied().unwrap_or(fallback);
        for (_, new_id, p) in spawned {
            self.panes.insert(new_id, p);
        }
        let at = reopen_index(closed.index, self.tabs.len());
        let parent =
            crate::tab_parent::opens_as_parent(closed.parent, self.tabs.iter().any(|t| t.parent));
        self.tabs.insert(
            at,
            Tab {
                title: closed.title,
                user_title: closed.user_title,
                parked: false,
                working_since: None,
                held: closed.held,
                parent,
                topic: closed.topic,
                layout,
                focused,
                slide: None,
            },
        );
        self.active_tab = at;
        // 位置がずれるので、引いている最中の並べ替えは打ち切る。
        self.tab_drag = None;
        self.last_tab_click = None;
        Ok(true)
    }

    /// `tabs[idx]` を取り除き、`active_tab` / `quit` を更新する。
    /// `close_focused_pane` の「最後のペインを閉じた」分岐と `close_tab` で共用。
    fn remove_tab(&mut self, idx: usize) {
        self.tabs.remove(idx);
        // 位置がずれるので、引いている最中の並べ替えは打ち切る。
        self.tab_drag = None;
        // 名前の入力は前面のタブに確定する。タブが減ると前面がずれて別のタブに
        // 名前が付きかねないので、入力は取り消す。ダブルクリックの 1 回目も捨てる。
        self.renaming_tab = None;
        self.rename_fresh = false;
        self.naming_group = false;
        self.last_tab_click = None;
        match active_after_close(self.active_tab, idx, self.tabs.len()) {
            Some(active) => self.active_tab = active,
            None => self.exit(ExitReason::NoTabsLeft),
        }
    }

    /// ループを終わらせる。理由は最初に立ったものを残す。
    pub fn exit(&mut self, reason: ExitReason) {
        self.quit = true;
        self.exit_reason.get_or_insert(reason);
    }

    /// 窓のタブの顔ぶれ (`window_state` に書く分)。タブバーの並び順のあとに
    /// 開き待ち (`pending_resumes`) を続ける。開き待ちの名前は渡されたタブ名か
    /// フォルダ名 (開くときと同じ・手で付けた名前は読まない)。
    pub fn window_tabs(&self) -> Vec<window_state::TabEntry> {
        let open = (0..self.tabs.len()).map(|idx| {
            let tab = &self.tabs[idx];
            window_state::TabEntry {
                title: self.tab_display_name(idx),
                held: tab.held,
                pending: false,
                panes: tab
                    .layout
                    .leaves()
                    .into_iter()
                    .filter_map(|pid| self.panes.get(&pid))
                    .map(|p| window_state::PaneEntry {
                        session_id: p.session_id,
                        status: Some(window_state::status_name(p.detected).to_string()),
                        asleep: p.asleep(),
                        claude: p.claude_running,
                    })
                    .collect(),
            }
        });
        let pending = self.pending_resumes.iter().map(|r| {
            window_state::pending_tab(
                r.title.clone().unwrap_or_else(|| folder_title(&self.cwd)),
                r.session_id,
            )
        });
        open.chain(pending).collect()
    }

    /// タブ `from` を `to` の位置へ動かす (タブバーのドラッグ並べ替え用)。
    /// 間のタブは 1 つずつ寄る。アクティブタブは同じタブを指し続ける。
    /// 範囲外・同じ位置なら何もせず false。
    pub fn move_tab(&mut self, from: usize, to: usize) -> bool {
        if !move_in_vec(&mut self.tabs, from, to) {
            return false;
        }
        self.active_tab = active_after_move(self.active_tab, from, to);
        // 番号がずれるので、ダブルクリックの 1 回目は捨てる。
        self.last_tab_click = None;
        true
    }

    /// タブ `idx` に今出ている名前 (番号・マーカー抜き)。名前の入力の初期値。
    /// 手で付けた名前 > フォーカスペインのタスク名 > タブのタイトル (フォルダ名)。
    pub fn tab_display_name(&self, idx: usize) -> String {
        let Some(tab) = self.tabs.get(idx) else {
            return String::new();
        };
        let task = self.panes.get(&tab.focused).and_then(|p| p.task.as_deref());
        shown_tab_name(tab.user_title.as_deref(), task)
            .unwrap_or(&tab.title)
            .to_string()
    }

    /// 前面のタブの名前の入力を始める (Alt+F / タブのダブルクリック)。
    /// 今出ている名前が丸ごと選ばれた状態 (`rename_fresh`) で始まる。
    pub fn begin_rename_tab(&mut self) {
        self.renaming_tab = Some(self.tab_display_name(self.active_tab));
        self.rename_fresh = true;
        self.naming_group = false;
    }

    /// タブ `idx` を前面にして、新しいグループの名前の入力を始める (右クリックの
    /// 「新しいグループ…」)。入力は名前の入力と同じ仕組み (`renaming_tab`) で、
    /// 空から始める。確定すると [`App::set_tab_topic`] で前面のタブを移す。
    pub fn begin_new_group(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        self.active_tab = idx;
        self.renaming_tab = Some(String::new());
        self.rename_fresh = false;
        self.naming_group = true;
        self.set_notice("新しいグループの名前 (Enter で決定・Esc でやめる)".to_string());
    }

    /// 名前の入力をやめる (確定・取り消しのどちらでも呼ぶ)。
    pub fn end_rename_tab(&mut self) {
        self.renaming_tab = None;
        self.rename_fresh = false;
        if self.naming_group {
            self.naming_group = false;
            self.notice = None;
        }
    }

    /// タブ `idx` をグループ `topic` へ移す (`None` = グループから外す = 未分類)。
    /// 手で移したものとして (`by: "user"`)、そのタブの全ペインのセッション id に
    /// 保存する。外したときも「外した」ことを保存する (自動で付け直さないため)。
    /// 移した先のグループがたたんであれば開く (どこへ行ったか見えるように)。
    pub fn set_tab_topic(&mut self, idx: usize, topic: Option<&str>) {
        // 打った名前は、別名の表と、ほかのタブに今ある綴りにそろえる。このタブ自身の
        // 今の名前には寄せない (1 本だけのグループの綴りを打ち直せるように)。
        let others: Vec<String> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != idx)
            .filter_map(|(_, t)| t.topic.clone())
            .collect();
        let topic = topic
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| auto_group::settle_typed(t, &others, &self.group_aliases));
        let topic = topic.as_deref();
        let Some(tab) = self.tabs.get_mut(idx) else {
            return;
        };
        tab.topic = topic.map(str::to_string);
        // 並びが変わるので、引いている最中の並べ替えとダブルクリックの 1 回目は捨てる。
        self.tab_drag = None;
        self.last_tab_click = None;
        let t = &self.tabs[idx];
        let bucket = crate::sidebar::sessions::bucket_of(topic, t.held, t.parent);
        self.sidebar.unfold(bucket.name());
        let ids = self.tab_session_ids(idx);
        if let Some(path) = crate::tab_groups::store_path() {
            crate::tab_groups::set(
                &path,
                &ids,
                topic.unwrap_or(""),
                crate::tab_groups::By::User,
                chrono::Utc::now().timestamp(),
            );
        }
    }

    /// タブ `idx` のグループを決めるペイン: フォーカス中のペインが Claude ならそれ、
    /// でなければ最初の Claude のペイン、どちらも無ければフォーカス中のペイン。
    fn group_pane(&self, idx: usize) -> Option<&Pane> {
        let tab = self.tabs.get(idx)?;
        let focused = self.panes.get(&tab.focused);
        if focused.is_some_and(|p| p.claude_running) {
            return focused;
        }
        tab.layout
            .leaves()
            .into_iter()
            .filter_map(|pid| self.panes.get(&pid))
            .find(|p| p.claude_running)
            .or(focused)
    }

    /// 右クリックの「グループを付け直す」が押せるか (Claude のタブで保留でも親でもない。
    /// 親は自動のグループ分けに頼まない・v0.1.71)。
    pub fn can_regroup(&self, idx: usize) -> bool {
        self.tabs.get(idx).is_some_and(|t| !t.held && !t.parent)
            && self.group_pane(idx).is_some_and(|p| p.claude_running)
    }

    /// 右クリックの「グループを付け直す」: タブ `idx` の記録 (手で付けた／外した
    /// ものも) を消し、未分類にして、次の 2 秒 tick で AI に頼み直す
    /// ([`App::refresh_auto_groups`])。返ってきたら `by: "ai"`。頼めないときは false。
    pub fn regroup_tab(&mut self, idx: usize) -> bool {
        if !self.auto_grouper.enabled() || !self.can_regroup(idx) {
            return false;
        }
        let ids = self.tab_session_ids(idx);
        if let Some(path) = crate::tab_groups::store_path() {
            crate::tab_groups::remove(&path, &ids);
        }
        for id in &ids {
            self.auto_grouper.forget(id);
        }
        self.tabs[idx].topic = None;
        self.tabs[idx].slide = None;
        self.tab_drag = None;
        self.last_tab_click = None;
        let bucket = crate::sidebar::sessions::bucket_of(None, self.tabs[idx].held, false);
        self.sidebar.unfold(bucket.name());
        self.set_notice("グループを付け直しています (決まるまで未分類)".to_string());
        true
    }

    /// AI のグループ (`claude::group`)。2 秒 tick から [`App::refresh_tab_parking`]
    /// の後で呼ぶ: 届いた返事をタブに当て (行が動くのはこの tick だけ)、記録の無い
    /// タブのグループを頼む。タブを引いている最中・名前の入力中・タブをクリック
    /// した直後は返事を当てずに次の tick へ回す (並びを変えない)。
    pub fn refresh_auto_groups(&mut self, now: Instant) {
        if !self.auto_grouper.enabled() {
            return;
        }
        let replies = self.auto_grouper.take_replies();
        let just_clicked = self
            .last_tab_click
            .is_some_and(|(t, _)| now.saturating_duration_since(t) <= PARK_FREEZE_AFTER_CLICK);
        if self.tab_drag.is_some() || self.renaming_tab.is_some() || just_clicked {
            self.auto_grouper.put_back(replies);
        } else {
            for reply in replies {
                self.apply_group_reply(reply, now);
            }
        }
        // 失敗した頼みは、待ちのあとでもう一度頼む (回数の上限まで)。
        self.auto_grouper.release_retries(now);
        self.request_auto_groups();
    }

    /// 返事 1 件をタブに当てる。名前にならない返事 (空・失敗・長文・未分類) は
    /// 未分類のまま、あとで頼み直す ([`auto_group::RETRY_AFTER`]・回数の上限まで)。待っているあいだに手で移した／外した (記録ができた) タブは
    /// そのまま。当てたら `by: "ai"` で保存する。
    fn apply_group_reply(&mut self, reply: auto_group::Reply, now: Instant) {
        if crate::event::input_trace_enabled() {
            let raw: String = reply
                .raw
                .as_deref()
                .unwrap_or("<failed>")
                .chars()
                .take(60)
                .collect();
            crate::event::trace_append_line(&format!(
                "group_reply sid={} raw={raw:?}",
                reply.session_id
            ));
        }
        let Some(idx) = self.tabs.iter().position(|t| {
            t.layout.leaves().into_iter().any(|pid| {
                self.panes
                    .get(&pid)
                    .is_some_and(|p| p.session_id.to_string() == reply.session_id)
            })
        }) else {
            return;
        };
        let Some(group) = reply
            .raw
            .as_deref()
            .and_then(|raw| auto_group::settle(raw, &self.group_names(), &self.group_aliases))
        else {
            crate::event::trace_append_line(&format!(
                "group_retry_later sid={} (no usable name)",
                reply.session_id
            ));
            self.auto_grouper.note_failure(&reply.session_id, now);
            return;
        };
        let Some(path) = crate::tab_groups::store_path() else {
            return;
        };
        let ids = self.tab_session_ids(idx);
        if crate::tab_groups::has_any(&path, &ids) {
            crate::event::trace_append_line(&format!(
                "group_reply_dropped sid={} (an entry appeared meanwhile)",
                reply.session_id
            ));
            return;
        }
        crate::event::trace_append_line(&format!(
            "group_set sid={} group={group}",
            reply.session_id
        ));
        crate::tab_groups::set(
            &path,
            &ids,
            &group,
            crate::tab_groups::By::Ai,
            chrono::Utc::now().timestamp(),
        );
        let tab = &mut self.tabs[idx];
        tab.topic = Some(group);
        tab.slide = None;
        self.last_tab_click = None;
    }

    /// 記録の無いタブのグループを頼む ([`auto_group::wants_group`] の候補だけ、
    /// `tab-groups.json` を 1 回読んで記録の有無を見る)。
    fn request_auto_groups(&mut self) {
        let resumes_done = self.pending_resumes.is_empty();
        let mut wanted = Vec::new();
        for idx in 0..self.tabs.len() {
            let Some(pane) = self.group_pane(idx) else {
                continue;
            };
            let tab = &self.tabs[idx];
            let sid = pane.session_id.to_string();
            let info = pane.session.info();
            let custom = info
                .custom_title
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty());
            let jp_ready = info
                .ai_title
                .as_deref()
                .is_some_and(|ai| self.jp_titler.settled(&sid, ai));
            let c = auto_group::Candidate {
                enabled: true,
                claude: pane.claude_running,
                held: tab.held,
                parent: tab.parent,
                asleep: pane.asleep(),
                name_settled: tab.user_title.is_some() || custom || jp_ready,
                handled: self.auto_grouper.is_handled(&sid),
                allow: resumes_done && pane.created_at.elapsed() >= JP_TITLE_REQUEST_AFTER,
            };
            if auto_group::wants_group(&c) {
                wanted.push((idx, sid, info.ai_title.clone(), info.task.clone()));
            }
        }
        if wanted.is_empty() {
            return;
        }
        let Some(path) = crate::tab_groups::store_path() else {
            return;
        };
        let store = crate::tab_groups::load(&path);
        for (idx, sid, ai_title, last_user) in wanted {
            let ids = self.tab_session_ids(idx);
            if ids.iter().any(|id| store.contains_key(id)) {
                crate::event::trace_append_line(&format!("group_has_entry sid={sid}"));
                self.auto_grouper.mark_handled(&sid);
                continue;
            }
            let input = auto_group::build_input(
                &self.group_names(),
                &self.tab_display_name(idx),
                ai_title.as_deref(),
                last_user.as_deref(),
            );
            crate::event::trace_append_line(&format!(
                "group_ask sid={sid} input={:?}",
                input.chars().take(120).collect::<String>()
            ));
            self.auto_grouper.request(&sid, input);
        }
    }

    /// タブ `idx` の全ペインのセッション id。
    fn tab_session_ids(&self, idx: usize) -> Vec<String> {
        self.tabs
            .get(idx)
            .map(|tab| {
                tab.layout
                    .leaves()
                    .into_iter()
                    .filter_map(|pid| self.panes.get(&pid))
                    .map(|p| p.session_id.to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// タブ `idx` に手で名前を付ける (`None` = 外して自動の名前に戻す)。
    /// そのタブの全ペインのセッション id に保存する (どのペインにフォーカスが
    /// あっても、どのペインのセッションを後で開き直しても同じ名前になるように)。
    pub fn set_tab_user_title(&mut self, idx: usize, name: Option<String>) {
        let Some(tab) = self.tabs.get_mut(idx) else {
            return;
        };
        tab.user_title = name.clone();
        let ids: Vec<String> = tab
            .layout
            .leaves()
            .into_iter()
            .filter_map(|pid| self.panes.get(&pid))
            .map(|p| p.session_id.to_string())
            .collect();
        let Some(path) = crate::tab_names::store_path() else {
            return;
        };
        match name {
            Some(n) => crate::tab_names::set(&path, &ids, &n, chrono::Utc::now().timestamp()),
            None => crate::tab_names::remove(&path, &ids),
        }
    }

    /// すべりの途中のタブがあるか (あるあいだだけイベントループが描き続ける)。
    pub fn has_tab_slides(&self) -> bool {
        self.tabs.iter().any(|t| t.slide.is_some())
    }

    /// 終わったすべりを片付ける。
    pub fn expire_tab_slides(&mut self, now: Instant) {
        for t in &mut self.tabs {
            if t.slide.is_some_and(|s| s.finished(now)) {
                t.slide = None;
            }
        }
    }

    /// `move_tab(from, to)` の直後に呼ぶ: 押しのけられたタブを、元いた位置から
    /// 新しい定位置へすべらせる。`shift` は動いた桁数 (引いたタブの幅 + 区切り 1)。
    /// すべりの途中でまた押しのけられたら、今いる所から続ける。
    pub fn slide_displaced(&mut self, from: usize, to: usize, shift: i32, now: Instant) {
        let (range, sign) = displaced_after_move(from, to);
        for i in range {
            let Some(tab) = self.tabs.get_mut(i) else {
                continue;
            };
            let current = tab.slide.map_or(0, |s| s.offset_at(now));
            tab.slide = start_slide(current + sign * shift, now);
        }
    }

    /// タブ `idx` を「定位置から `from_offset` 桁ずれた所」から定位置へすべらせる
    /// (ドラッグを離したとき、浮いていた位置からすき間へ収まる動き)。
    pub fn settle_tab(&mut self, idx: usize, from_offset: i32, now: Instant) {
        if let Some(tab) = self.tabs.get_mut(idx) {
            tab.slide = start_slide(from_offset, now);
        }
    }

    /// タブバーで右隣のタブへ (見えている並びの順。右端からは左端へ回る)。
    pub fn next_tab(&mut self) {
        if self.tabs.is_empty() {
            return;
        }
        self.active_tab = neighbor_in_order(&self.tab_order(), self.active_tab, 1);
    }

    /// タブバーで左隣のタブへ。
    pub fn prev_tab(&mut self) {
        if self.tabs.is_empty() {
            return;
        }
        self.active_tab = neighbor_in_order(&self.tab_order(), self.active_tab, -1);
    }

    /// 一覧の順で `dir` (+1 次 / -1 前) の向きにある、次の 🟨 のタブへ
    /// ([`App::tab_needs_attention`]・保留と claude なしは飛ばす)。動けたら true。
    /// 今いるタブ以外に 🟨 が無ければ動かず false (v0.1.67 Alt+←→)。
    pub fn next_attention_tab(&mut self, dir: i32) -> bool {
        let target = neighbor_matching(&self.tab_order(), self.active_tab, dir, |i| {
            self.tab_needs_attention(i)
        });
        match target {
            Some(i) => {
                self.active_tab = i;
                true
            }
            None => false,
        }
    }

    /// タブの状態 = (claude ペインがあるか, 配下の全ペインの状態の畳み込み)。
    /// タブバーのマーカーと「右へ寄せるか」で共用。
    pub fn tab_status(&self, tab: &Tab) -> (bool, ClaudeStatus) {
        let panes = || {
            tab.layout
                .leaves()
                .into_iter()
                .filter_map(|pid| self.panes.get(&pid))
        };
        (
            panes().any(|p| p.claude_running),
            aggregate_status(panes().map(|p| p.status)),
        )
    }

    /// タブバー・左の一覧に並べる順 (タブ番号の列)。Alt+←→・Ctrl+Tab もこの順。
    /// 左にセッション一覧を出しているあいだはグループの順 → グループの中は
    /// 🟨 → 🟢 ([`crate::sidebar::sessions::grouped`])。タブバーのときは
    /// [`display_order`] (`CCNEST_TAB_GROUP=off` なら並び順どおり)。
    pub fn tab_order(&self) -> Vec<usize> {
        if self.sidebar.sessions_list_shown() {
            return crate::sidebar::sessions::flatten(&self.session_groups());
        }
        if !tab_group_enabled() {
            return (0..self.tabs.len()).collect();
        }
        display_order(&self.tab_groups())
    }

    /// 左の一覧のグループごとのタブ ([`crate::sidebar::sessions::grouped`])。
    /// `CCNEST_TAB_GROUP=off` なら緑のタブも下げない (`parked` が立たないので同じ)。
    pub fn session_groups(&self) -> Vec<(crate::sidebar::sessions::Bucket, Vec<usize>)> {
        let slots: Vec<_> = self
            .tabs
            .iter()
            .map(|t| {
                (
                    crate::sidebar::sessions::bucket_of(t.topic.as_deref(), t.held, t.parent),
                    t.group(),
                )
            })
            .collect();
        crate::sidebar::sessions::grouped(&slots)
    }

    /// 左の一覧の行の並び (見出し + タブ)。たたんだグループは見出しだけ。
    pub fn session_entries(&self) -> Vec<crate::sidebar::sessions::Entry> {
        crate::sidebar::sessions::entries(&self.session_groups(), |b| {
            self.sidebar.is_folded(b.name())
        })
    }

    /// タブ `idx` が 🟨 (対応が必要) か。保留のタブは数えない (灰色の ●)。
    pub fn tab_needs_attention(&self, idx: usize) -> bool {
        self.tabs.get(idx).is_some_and(|t| {
            let (has_claude, status) = self.tab_status(t);
            !t.held && has_claude && status == ClaudeStatus::NeedsAttention
        })
    }

    /// 今ある (名前の付いた) グループの名前 (一覧の順・「雑務」を含む・未分類と
    /// 保留は含めない)。右クリックの「<グループ名> へ移す」に使う。保留・親のタブの
    /// グループも含める (保留・親の印を外せば戻る所)。
    pub fn group_names(&self) -> Vec<String> {
        use crate::sidebar::sessions::{bucket_of, family_order, Bucket};
        let mut seen: Vec<Bucket> = Vec::new();
        for t in &self.tabs {
            let b = bucket_of(t.topic.as_deref(), false, false);
            if b != Bucket::Ungrouped && !seen.contains(&b) {
                seen.push(b);
            }
        }
        // 一覧と同じ順 (名前の付いたものは最初に出た順・同じ系列は隣 → 雑務)。
        family_order(seen, |b| b)
            .iter()
            .map(|b| b.name().to_string())
            .collect()
    }

    /// 各タブの組 (タブ番号の順)。
    fn tab_groups(&self) -> Vec<TabGroup> {
        self.tabs.iter().map(Tab::group).collect()
    }

    /// タブ `idx` の保留を切り替える (Alt+C)。保留にしたタブはタブバーの右端へ
    /// 行き、灰色のマーカー + 番号だけになる。もう一度呼ぶと元の組へ戻る。
    /// 保留にしたときだけ前面を隣のタブへ移す ([`active_after_hold`])。
    /// そのタブの全ペインのセッション id で保存する。戻り値は切り替えたあとの
    /// 保留かどうか (タブが無ければ None)。
    ///
    /// 緑のタブを寄せるとき ([`App::refresh_tab_parking`]) と違い、押した瞬間に
    /// 位置を変える: 自分で押したキーなので、動くことが返事になる。
    pub fn toggle_hold_tab(&mut self, idx: usize) -> Option<bool> {
        let held = !self.tabs.get(idx)?.held;
        // 隣は保留にする前の並びで決める。CCNEST_TAB_GROUP=off では位置が
        // 変わらないので、並び順の隣になる。
        let next = held.then(|| active_after_hold(&self.tab_order(), &self.tab_groups(), idx));
        let tab = &mut self.tabs[idx];
        tab.held = held;
        // 組が変わる = 定位置が変わるので、途中のすべりは捨てる。
        tab.slide = None;
        let ids: Vec<String> = tab
            .layout
            .leaves()
            .into_iter()
            .filter_map(|pid| self.panes.get(&pid))
            .map(|p| p.session_id.to_string())
            .collect();
        // 位置がずれるので、引いている最中の並べ替えとダブルクリックの 1 回目は捨てる。
        self.tab_drag = None;
        self.last_tab_click = None;
        if let Some(next) = next {
            if idx == self.active_tab {
                self.active_tab = next;
            }
        }
        if let Some(path) = crate::tab_holds::store_path() {
            if held {
                crate::tab_holds::set(&path, &ids, chrono::Utc::now().timestamp());
            } else {
                crate::tab_holds::remove(&path, &ids);
            }
        }
        Some(held)
    }

    /// 保留にしたタブ `idx` の Claude を落としてメモリを空ける。落とすのは、
    /// いまの画面が「止めても失う物が無い」形のペインだけ ([`sleep_check`]):
    /// 実行中・裏の仕事あり・ダイアログの途中・書きかけの入力あり・入力を送った
    /// 直後のペインは動かしたまま。画面はその場で読み直す (2 秒 tick の状態は
    /// 古いことがある)。戻り値は (落とした数, 落とさなかった claude のペインの数)。
    /// `CCNEST_HOLD_SLEEP=off` なら何もしない。
    pub fn sleep_held_tab(&mut self, idx: usize) -> (usize, usize) {
        if !hold_sleep_enabled() {
            return (0, 0);
        }
        let Some(tab) = self.tabs.get(idx) else {
            return (0, 0);
        };
        let (mut stopped, mut kept) = (0, 0);
        for pid in tab.layout.leaves() {
            let Some(pane) = self.panes.get_mut(&pid) else {
                continue;
            };
            // 履歴を見ている途中だと過去の画面が返るので、最下部へ戻してから読む。
            pane.scroll_to_bottom();
            let safe = pane.parser.try_lock().ok().map(|p| {
                let screen = p.screen();
                let (_, cols) = screen.size();
                is_safe_to_stop(&screen_text(screen.rows(0, cols)))
            });
            match sleep_check(
                pane.claude_running,
                pane.asleep(),
                safe,
                pane.since_last_write(),
            ) {
                SleepCheck::Stop => {
                    pane.sleep();
                    pane.status = ClaudeStatus::NeedsAttention;
                    stopped += 1;
                }
                SleepCheck::Keep => kept += 1,
                SleepCheck::Skip => {}
            }
        }
        (stopped, kept)
    }

    /// 眠っているペイン `pid` を起こす: 同じ id・フォルダ・セッション id で claude を
    /// 起動し直して差し替える (会話ログがあれば `--resume`、無ければ新しい
    /// セッション)。眠っていなければ何もせず false。
    pub fn wake_pane(&mut self, pid: PaneId) -> Result<bool> {
        let Some(old) = self.panes.get(&pid).filter(|p| p.asleep()) else {
            return Ok(false);
        };
        let (cwd, session_id) = (old.cwd.clone(), old.session_id);
        let resumable = crate::claude::session::session_path(&cwd, &session_id.to_string())
            .is_some_and(|path| path.is_file());
        let pane = Pane::spawn(
            pid,
            &cwd,
            session_id,
            start_for(resumable),
            self.wake_tx.clone(),
        )?;
        // 古いペイン (プロセスなし) は差し替えで捨てる。
        self.panes.insert(pid, pane);
        Ok(true)
    }

    /// タブ `idx` の眠っているペインを全部起こす (保留を外したとき)。起こした数。
    pub fn wake_tab(&mut self, idx: usize) -> Result<usize> {
        let Some(tab) = self.tabs.get(idx) else {
            return Ok(0);
        };
        let mut woken = 0;
        for pid in tab.layout.leaves() {
            if self.wake_pane(pid)? {
                woken += 1;
            }
        }
        Ok(woken)
    }

    /// お知らせを出す (ステータスバーの左に [`NOTICE_TTL`] のあいだ)。
    pub fn set_notice(&mut self, text: String) {
        self.set_notice_until(text, Instant::now() + NOTICE_TTL);
    }

    /// お知らせを `deadline` まで出す (期限を自分で決めるお知らせ用)。
    pub fn set_notice_until(&mut self, text: String, deadline: Instant) {
        self.notice = Some((text, deadline));
    }

    /// 期限の切れたお知らせを片付ける。片付けたら true (描き直しが要る)。
    /// イベントループが毎周呼ぶ (比べるだけなので軽い)。
    pub fn expire_notice(&mut self, now: Instant) -> bool {
        let expired = self
            .notice
            .as_ref()
            .is_some_and(|(_, deadline)| notice_expired(*deadline, now));
        if expired {
            self.notice = None;
        }
        expired
    }

    /// Ctrl+Q (`Action::Quit`)。タブ (開いている + 開き待ち) が 2 本以上なら、
    /// 1 回目はお知らせで聞くだけにして、[`QUIT_CONFIRM_WINDOW`] 以内の 2 回目で
    /// 終える。1 本以下・`CCNEST_QUIT_CONFIRM=off` なら 1 回で終える。
    pub fn press_quit(&mut self, now: Instant) {
        let tab_count = self.tabs.len() + self.pending_resumes.len();
        match quit_step(self.last_quit_press, now, tab_count, quit_confirm_enabled()) {
            QuitStep::Quit => {
                self.last_quit_press = None;
                self.exit(ExitReason::Quit);
            }
            QuitStep::Ask => {
                self.last_quit_press = Some(now);
                self.set_notice_until(quit_confirm_notice(tab_count), now + QUIT_CONFIRM_WINDOW);
            }
        }
    }

    /// 緑 (実行中／裏で実行中) が続いているタブを右へ小さく寄せ、🟨 に変わった
    /// タブを左へ戻す。2 秒 tick から `refresh_pane_state` の直後に呼ぶ。
    ///
    /// 位置が動くのはこの tick だけ: クリックした瞬間には動かさない。さらに、
    /// タブを引いている最中・名前の入力中・タブをクリックした直後 (ダブル
    /// クリックの途中かもしれない) は並びを変えず、次の tick へ回す。
    pub fn refresh_tab_parking(&mut self, now: Instant) {
        if !tab_group_enabled() {
            return;
        }
        let just_clicked = self
            .last_tab_click
            .is_some_and(|(t, _)| now.saturating_duration_since(t) <= PARK_FREEZE_AFTER_CLICK);
        if self.tab_drag.is_some() || self.renaming_tab.is_some() || just_clicked {
            return;
        }
        let working: Vec<bool> = self
            .tabs
            .iter()
            .map(|t| {
                let (has_claude, status) = self.tab_status(t);
                has_claude && matches!(status, ClaudeStatus::Busy | ClaudeStatus::Background)
            })
            .collect();
        for (tab, working) in self.tabs.iter_mut().zip(working) {
            let (since, parked) = park_step(tab.working_since, working, now);
            if parked != tab.parked {
                // 組が変わる = 定位置が変わるので、途中のすべりは捨てる。
                tab.slide = None;
            }
            tab.working_since = since;
            tab.parked = parked;
        }
    }

    /// `move_tab` の直後に呼ぶ: 引いたタブ `moved` と違う組 (名前つき／寄せた緑／保留)
    /// のタブのすべりを取り消す。`slide_displaced` はタブ番号の範囲で動かすが、
    /// 違う組のタブはタブバーの上では動いていない。
    pub fn cancel_slides_outside_group(&mut self, moved: usize) {
        let Some(group) = self.tabs.get(moved).map(Tab::group) else {
            return;
        };
        for t in &mut self.tabs {
            if t.group() != group {
                t.slide = None;
            }
        }
    }

    pub fn focus_neighbor(&mut self, dir: Direction, pane_rects: &HashMap<PaneId, Rect>) {
        let current = self.current_tab().focused;
        let Some(cur_rect) = pane_rects.get(&current).copied() else {
            return;
        };
        let mut best: Option<(PaneId, i64)> = None;
        for (pid, rect) in pane_rects.iter() {
            if *pid == current {
                continue;
            }
            let score = direction_score(&cur_rect, rect, dir);
            if let Some(s) = score {
                if best.map(|b| s < b.1).unwrap_or(true) {
                    best = Some((*pid, s));
                }
            }
        }
        if let Some((pid, _)) = best {
            self.current_tab_mut().focused = pid;
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn cx(&self) -> i32 {
        self.x + self.w / 2
    }
    pub fn cy(&self) -> i32 {
        self.y + self.h / 2
    }
}

fn direction_score(from: &Rect, to: &Rect, dir: Direction) -> Option<i64> {
    let dx = to.cx() - from.cx();
    let dy = to.cy() - from.cy();
    let ok = match dir {
        Direction::Left => dx < 0 && dx.abs() >= dy.abs(),
        Direction::Right => dx > 0 && dx.abs() >= dy.abs(),
        Direction::Up => dy < 0 && dy.abs() >= dx.abs(),
        Direction::Down => dy > 0 && dy.abs() >= dx.abs(),
    };
    if !ok {
        return None;
    }
    Some((dx.pow(2) + dy.pow(2)) as i64)
}

/// 純粋: 現存ペインの cwd 列と既存キャッシュから、(TTL 内で引き継ぐエントリ,
/// 再探索すべき cwd 列) を決める。閉じたペインの cwd は引き継がれず自然に落ち、
/// 重複 cwd は 1 回だけ再探索する。`App` 非依存 (実 PTY spawn なし) で単体テスト
/// 可能にするため探索そのもの (`git::branch_of`) は呼び出し側で行う。
/// 開発用: `CCNEST_STATUS_TRACE=<path>` のとき、2 秒 tick ごとに Claude ペインの
/// 判定結果と、判定に使った画面テキスト (vt100 の行を status::screen_text で
/// つないだもの) を `<path>` に書く。
/// 状態判定のテスト文字列を実物から起こすため (v0.1.31〜33 は conhost 越しに
/// 読んで空白が潰れた文字列でテストを書き、実物に一度も当たらなかった)。
/// 未設定なら OnceLock の判定だけ。
/// 状態の判定に使う「最下部の」画面の文字。上へスクロールして履歴を見ている
/// 途中でも、判定のときだけ同じロックの中で最下部へ戻して読み、すぐ元の位置へ
/// 戻す (ロックの中なので描画に途中の位置は出ない)。
///
/// v0.1.52 までは履歴を見ている間は判定せず前回の状態を据え置いていたので、
/// 返答中にスクロールしたタブは返答が終わっても 🟢 のままだった
/// (2026-11-23 ゆうさん「スクロールの途中だと緑・最後まで見たらオレンジ」)。
fn live_screen_text(parser: &mut vt100::Parser) -> String {
    let saved = parser.screen().scrollback();
    if saved != 0 {
        parser.set_scrollback(0);
    }
    let screen = parser.screen();
    let (_, cols) = screen.size();
    let text = screen_text(screen.rows(0, cols));
    if saved != 0 {
        parser.set_scrollback(saved);
    }
    text
}

fn status_trace_path() -> Option<&'static Path> {
    use std::sync::OnceLock;
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        std::env::var_os("CCNEST_STATUS_TRACE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    })
    .as_deref()
}

/// 読む側が書きかけを見ないよう、隣の一時ファイルに書いてから置き換える。
fn write_status_trace(path: &Path, text: &str) {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn plan_branch_refresh(
    cwds: &[PathBuf],
    cache: &BranchCache,
    ttl: Duration,
    now: Instant,
) -> (BranchCache, Vec<PathBuf>) {
    let mut next = BranchCache::new();
    let mut stale: Vec<PathBuf> = Vec::new();
    for cwd in cwds {
        if next.contains_key(cwd) || stale.contains(cwd) {
            continue;
        }
        match cache.get(cwd) {
            Some((branch, at)) if now.saturating_duration_since(*at) < ttl => {
                next.insert(cwd.clone(), (branch.clone(), *at));
            }
            _ => stale.push(cwd.clone()),
        }
    }
    (next, stale)
}

/// 純粋: 閉じたタブを積む。上限を超えたら古いもの (先頭) から捨てる。
fn push_closed(stack: &mut Vec<ClosedTab>, tab: ClosedTab) {
    stack.push(tab);
    if stack.len() > CLOSED_TABS_MAX {
        let extra = stack.len() - CLOSED_TABS_MAX;
        stack.drain(..extra);
    }
}

/// 純粋: 開き直すタブの位置。元の位置、今のタブ数を超えるなら末尾。
fn reopen_index(index: usize, len: usize) -> usize {
    index.min(len)
}

/// 純粋: 会話ログがあれば `--resume`、無ければ新しいセッション。
/// 純粋: `--resume` 1 つ分の指定から、そのセッションだけに付ける起動指定を取り出す。
fn resume_extras(spec: &ResumeSpec) -> ResumeExtras {
    ResumeExtras {
        prompt: spec.prompt.clone(),
        permission_mode: spec.permission_mode.clone(),
        model: spec.model.clone(),
    }
}

/// 純粋: `--resume` / `--add` で開くセッションを、claude を起こさず眠ったまま
/// 開くか。保留として保存されていて、最初の一言 (続きの指示) が無く、
/// メモリを空ける機能が有効なとき。
fn opens_dormant(held: bool, has_prompt: bool, sleep_enabled: bool) -> bool {
    held && !has_prompt && sleep_enabled
}

fn start_for(resumable: bool) -> SessionStart {
    if resumable {
        SessionStart::Resume
    } else {
        SessionStart::New
    }
}

/// 純粋: `v[from]` を `to` の位置へ移す (間の要素は 1 つずつ寄る)。
/// 範囲外・同じ位置なら何もせず false。
fn move_in_vec<T>(v: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from == to || from >= v.len() || to >= v.len() {
        return false;
    }
    let item = v.remove(from);
    v.insert(to, item);
    true
}

/// 純粋: ずれ 0 ならすべらせない。
fn start_slide(from_offset: i32, now: Instant) -> Option<TabSlide> {
    (from_offset != 0).then_some(TabSlide {
        from_offset,
        start: now,
    })
}

/// 純粋: すべりの途中のずれ。始まりは `from_offset`、`total` 経ったら 0。
/// ease-out (3 乗) = 動き出しが速く、止まり際がゆっくり。向きは変わらない。
pub fn slide_offset(from_offset: i32, elapsed: Duration, total: Duration) -> i32 {
    if total.is_zero() || elapsed >= total {
        return 0;
    }
    let left = 1.0 - elapsed.as_secs_f32() / total.as_secs_f32();
    (from_offset as f32 * left * left * left).round() as i32
}

/// 純粋: `move_tab(from, to)` のあと、押しのけられたタブが今いる位置の範囲と、
/// すべり始めのずれの向き。右へ動かした (`from < to`) なら間のタブは左へ寄ったので
/// 元の位置は右 = +1。左へ動かしたなら -1。
fn displaced_after_move(from: usize, to: usize) -> (std::ops::Range<usize>, i32) {
    match from.cmp(&to) {
        std::cmp::Ordering::Less => (from..to, 1),
        std::cmp::Ordering::Greater => (to + 1..from + 1, -1),
        std::cmp::Ordering::Equal => (from..from, 0),
    }
}

/// 純粋: 浮いたタブを描く桁と、その定位置 (すき間) の桁 `(float_x, slot_x)`。
/// 浮いたタブは「ポインタ − 押したときのタブ内の位置」に置き、見えているタブの帯
/// (先頭タブの左端〜末尾タブの右端) からはみ出さない。`tab_rects` は描画が記録した
/// 定位置の矩形。引いているタブが描かれていなければ None。
/// 描画 (浮かせる位置) とイベント (離したときの収まり始め) が同じ値を使う。
pub fn float_in_strip(tab_rects: &[(Rect, usize)], drag: &TabDrag) -> Option<(i32, i32)> {
    let slot = tab_rects.iter().find(|(_, i)| *i == drag.idx)?.0;
    let start = tab_rects.iter().map(|(r, _)| r.x).min()?;
    let end = tab_rects.iter().map(|(r, _)| r.x + r.w).max()?;
    let x = (drag.pointer_x - drag.grab_dx).clamp(start, (end - slot.w).max(start));
    Some((x, slot.x))
}

/// 純粋: タブ `from` を `to` へ動かした後のアクティブ index (同じタブを指し続ける)。
/// 動かしたタブ自身なら `to`。アクティブをまたいで右へ動いたら 1 つ左へ、
/// 左へ動いたら 1 つ右へ。またがなければそのまま。
fn active_after_move(active: usize, from: usize, to: usize) -> usize {
    if active == from {
        to
    } else if from < active && active <= to {
        active - 1
    } else if to <= active && active < from {
        active + 1
    } else {
        active
    }
}

/// 純粋: タブ `closed` を取り除いた後 (残り `remaining` 枚) のアクティブ index。
/// `closed < active` なら 1 つ左へ、`closed == active` なら同 index (右隣が滑り込む)、
/// 末尾を超えたら末尾へクランプ。`remaining == 0` なら None (= quit)。
fn active_after_close(active: usize, closed: usize, remaining: usize) -> Option<usize> {
    if remaining == 0 {
        return None;
    }
    let next = if closed < active { active - 1 } else { active };
    Some(next.min(remaining - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 終わり方 → 顔ぶれのファイルの扱い。理由が無い終わり方は事故の扱い。
    #[test]
    fn exit_reason_maps_to_window_state_finish() {
        use window_state::Finish;
        assert_eq!(ExitReason::finish(Some(ExitReason::Quit)), Finish::Quit);
        assert_eq!(
            ExitReason::finish(Some(ExitReason::NoTabsLeft)),
            Finish::NoTabsLeft
        );
        assert_eq!(
            ExitReason::finish(Some(ExitReason::InputClosed)),
            Finish::Closed
        );
        assert_eq!(ExitReason::finish(None), Finish::Closed);
    }

    /// Ctrl+Q: タブ 1 本なら 1 回で終える。
    #[test]
    fn quit_step_single_tab_quits_at_once() {
        let now = Instant::now();
        assert_eq!(quit_step(None, now, 1, true), QuitStep::Quit);
        assert_eq!(quit_step(None, now, 0, true), QuitStep::Quit);
    }

    /// Ctrl+Q: タブ 2 本以上の 1 回目は聞くだけ。3 秒以内の 2 回目で終える。
    #[test]
    fn quit_step_many_tabs_needs_second_press_within_window() {
        let first = Instant::now();
        assert_eq!(quit_step(None, first, 2, true), QuitStep::Ask);
        assert_eq!(quit_step(None, first, 13, true), QuitStep::Ask);
        let soon = first + Duration::from_millis(500);
        assert_eq!(quit_step(Some(first), soon, 2, true), QuitStep::Quit);
        let just_in = first + QUIT_CONFIRM_WINDOW - Duration::from_millis(1);
        assert_eq!(quit_step(Some(first), just_in, 2, true), QuitStep::Quit);
    }

    /// Ctrl+Q: 3 秒を過ぎたら 1 回目からやり直し (= また聞く)。
    #[test]
    fn quit_step_after_window_asks_again() {
        let first = Instant::now();
        assert_eq!(
            quit_step(Some(first), first + QUIT_CONFIRM_WINDOW, 2, true),
            QuitStep::Ask
        );
        assert_eq!(
            quit_step(Some(first), first + Duration::from_secs(4), 5, true),
            QuitStep::Ask
        );
    }

    /// `CCNEST_QUIT_CONFIRM=off` なら何本でも 1 回で終える。
    #[test]
    fn quit_step_disabled_quits_at_once() {
        let now = Instant::now();
        assert_eq!(quit_step(None, now, 13, false), QuitStep::Quit);
        assert_eq!(
            quit_step(Some(now), now + Duration::from_secs(10), 2, false),
            QuitStep::Quit
        );
    }

    /// 受け付ける時間はお知らせの既定の時間より短い (文面が残っているのに 2 回目が
    /// 効かない時間を作らないため、確認のお知らせは自分の期限で消す)。
    #[test]
    fn quit_confirm_window_is_three_seconds() {
        assert_eq!(QUIT_CONFIRM_WINDOW, Duration::from_secs(3));
        assert!(QUIT_CONFIRM_WINDOW < NOTICE_TTL);
        assert_eq!(
            quit_confirm_notice(13),
            "もう一度 Ctrl+Q で終了します (タブ 13 本)"
        );
    }

    /// お知らせはそれぞれの期限で消える。
    #[test]
    fn notice_expires_at_its_own_deadline() {
        let now = Instant::now();
        let deadline = now + QUIT_CONFIRM_WINDOW;
        assert!(!notice_expired(deadline, now));
        assert!(!notice_expired(
            deadline,
            deadline - Duration::from_millis(1)
        ));
        assert!(notice_expired(deadline, deadline));
        assert!(notice_expired(deadline, deadline + Duration::from_secs(1)));
    }

    fn menu_labels(items: &[MenuItem]) -> Vec<(String, bool)> {
        items
            .iter()
            .map(|i| (i.label.to_string(), i.enabled))
            .collect()
    }

    /// 右クリックのメニュー: 今あるグループへ移す (今いるグループは出さない)・
    /// 新しいグループ…・グループから外す (グループに入っているときだけ押せる)。
    #[test]
    fn tab_menu_lists_other_groups_new_and_ungroup() {
        let groups = vec![
            "Spike".to_string(),
            "ダンス".to_string(),
            "雑務".to_string(),
        ];
        let items = tab_menu_items(&groups, Some("ダンス"), None, false);
        assert_eq!(
            menu_labels(&items),
            vec![
                ("Spike へ移す".to_string(), true),
                ("雑務 へ移す".to_string(), true),
                ("新しいグループ…".to_string(), true),
                ("グループから外す".to_string(), true),
                ("Orchestrator にする".to_string(), true),
            ]
        );
        assert_eq!(
            items[0].action,
            MenuAction::MoveToGroup("Spike".to_string())
        );
        assert_eq!(items[2].action, MenuAction::NewGroup);
        assert_eq!(items[3].action, MenuAction::Ungroup);
        assert_eq!(items[4].action, MenuAction::SetParent(true));
    }

    #[test]
    fn tab_menu_without_groups_offers_new_and_a_disabled_ungroup() {
        let items = tab_menu_items(&[], None, None, false);
        assert_eq!(
            menu_labels(&items),
            vec![
                ("新しいグループ…".to_string(), true),
                ("グループから外す".to_string(), false),
                ("Orchestrator にする".to_string(), true),
            ]
        );
    }

    /// v0.1.71: いちばん下に「Orchestrator にする」。親の行では「Orchestrator を外す」
    /// (v0.1.72 で呼び名を「親タブ」から変えた)。
    #[test]
    fn tab_menu_offers_to_set_or_take_off_the_parent() {
        let items = tab_menu_items(&[], None, Some(false), true);
        let last = items.last().unwrap();
        assert_eq!(
            (last.label.as_ref(), &last.action, last.enabled),
            ("Orchestrator を外す", &MenuAction::SetParent(false), true)
        );
        let items = tab_menu_items(&["Spike".to_string()], None, None, false);
        let last = items.last().unwrap();
        assert_eq!(
            (last.label.as_ref(), &last.action),
            ("Orchestrator にする", &MenuAction::SetParent(true))
        );
        assert!(
            items.iter().all(|i| !i.label.contains('親')),
            "画面の文に「親」を残さない"
        );
    }

    /// 親は 1 つの窓で 1 タブだけ: 親にすると前の親の印が外れる。外すのはそのタブだけ。
    #[test]
    fn parent_flags_after_keeps_one_parent_per_window() {
        let (f, c) = parent_flags_after(&[false, true, false], 2, true);
        assert_eq!((f, c), (vec![false, false, true], vec![1]));
        let (f, c) = parent_flags_after(&[false, true, false], 1, true);
        assert_eq!((f, c), (vec![false, true, false], vec![]), "もう親");
        let (f, c) = parent_flags_after(&[true, false], 0, false);
        assert_eq!((f, c), (vec![false, false], vec![]));
        let (f, c) = parent_flags_after(&[true, true, false], 2, false);
        assert_eq!(
            (f, c),
            (vec![true, true, false], vec![]),
            "外すときはほかに触らない"
        );
        let (f, c) = parent_flags_after(&[true, true, false], 2, true);
        assert_eq!((f, c), (vec![false, false, true], vec![0, 1]));
    }

    #[test]
    fn parent_notice_says_what_changed() {
        let ch = |changed, cleared: &[&str]| ParentChange {
            idx: 0,
            changed,
            cleared: cleared.iter().map(|s| s.to_string()).collect(),
        };
        assert_eq!(
            parent_notice("統括", true, &ch(true, &[])),
            "タブ「統括」を Orchestrator にしました"
        );
        assert_eq!(
            parent_notice("統括", true, &ch(true, &["前"])),
            "タブ「統括」を Orchestrator にしました (前の Orchestrator「前」の印は外しました)"
        );
        assert_eq!(
            parent_notice("a", true, &ch(false, &[])),
            "タブ「a」はもう Orchestrator です"
        );
        assert_eq!(
            parent_notice("a", false, &ch(true, &[])),
            "タブ「a」の Orchestrator の印を外しました"
        );
        assert_eq!(
            parent_notice("a", false, &ch(false, &[])),
            "タブ「a」は Orchestrator ではありません"
        );
    }

    /// 自動のグループが有効なら、いちばん下に「グループを付け直す」(Claude のタブで
    /// 保留でないときだけ押せる)。無効 (None) なら出さない (上のテスト)。
    #[test]
    fn tab_menu_offers_regroup_when_auto_grouping_is_on() {
        let groups = vec!["Spike".to_string()];
        let items = tab_menu_items(&groups, Some("Spike"), Some(true), false);
        assert_eq!(
            menu_labels(&items),
            vec![
                ("新しいグループ…".to_string(), true),
                ("グループから外す".to_string(), true),
                ("グループを付け直す".to_string(), true),
                ("Orchestrator にする".to_string(), true),
            ]
        );
        assert_eq!(items[2].action, MenuAction::Regroup);
        let items = tab_menu_items(&[], None, Some(false), false);
        let regroup = &items[items.len() - 2];
        assert_eq!(regroup.action, MenuAction::Regroup);
        assert!(!regroup.enabled);
    }

    fn closed(title: &str) -> ClosedTab {
        ClosedTab {
            title: title.to_string(),
            user_title: None,
            held: false,
            parent: false,
            topic: None,
            index: 0,
            layout: Layout::Leaf(1),
            focused: 1,
            panes: Vec::new(),
        }
    }

    /// 上へスクロールして履歴を見ている途中でも、判定には最下部の画面を使い、
    /// スクロール位置は元のまま (2026-11-23: 途中だと 🟢 のままだった)。
    #[test]
    fn live_screen_text_reads_bottom_and_keeps_scroll_position() {
        let mut parser = vt100::Parser::new(6, 40, 100);
        for i in 0..30 {
            parser.process(format!("old line {i}\r\n").as_bytes());
        }
        parser.process(b"done reply\r\n");
        parser.set_scrollback(10);
        let shown = screen_text(parser.screen().rows(0, 40));
        assert!(!shown.contains("done reply"), "前提: 履歴の画面が出ている");

        let text = live_screen_text(&mut parser);
        assert!(text.contains("done reply"), "最下部を読む: {text}");
        assert_eq!(parser.screen().scrollback(), 10, "スクロール位置は戻す");

        parser.set_scrollback(0);
        assert_eq!(live_screen_text(&mut parser), text, "最下部なら同じ");
        assert_eq!(parser.screen().scrollback(), 0);
    }

    /// 閉じたタブは新しい順に取り出せ、上限を超えたら古いものから捨てる。
    #[test]
    fn push_closed_caps_and_pops_newest_first() {
        let mut stack = Vec::new();
        for i in 0..(CLOSED_TABS_MAX + 3) {
            push_closed(&mut stack, closed(&format!("t{i}")));
        }
        assert_eq!(stack.len(), CLOSED_TABS_MAX);
        assert_eq!(stack.first().unwrap().title, "t3");
        assert_eq!(
            stack.pop().unwrap().title,
            format!("t{}", CLOSED_TABS_MAX + 2)
        );
    }

    /// 開き直す位置は元の位置。今のタブ数を超えるなら末尾。
    #[test]
    fn reopen_index_clamps_to_end() {
        assert_eq!(reopen_index(1, 3), 1);
        assert_eq!(reopen_index(3, 3), 3);
        assert_eq!(reopen_index(5, 2), 2);
        assert_eq!(reopen_index(0, 0), 0);
    }

    /// 会話ログがあれば --resume、無ければ新しいセッション。
    #[test]
    fn start_for_resumable() {
        assert_eq!(start_for(true), SessionStart::Resume);
        assert_eq!(start_for(false), SessionStart::New);
    }

    const TTL: Duration = Duration::from_secs(10);

    /// タブ名とウィンドウタイトル (タスクバー) はフォルダ名。ドライブ直下はパスのまま。
    #[test]
    fn folder_title_is_last_component() {
        assert_eq!(
            folder_title(Path::new(r"C:\work\ClaudeCompany")),
            "ClaudeCompany"
        );
        assert_eq!(folder_title(Path::new(r"C:\work\26_XTP3\")), "26_XTP3");
        assert_eq!(folder_title(Path::new("/")), "/");
    }

    fn cache_with(cwd: &str, branch: Option<&str>, at: Instant) -> BranchCache {
        let mut c = BranchCache::new();
        c.insert(PathBuf::from(cwd), (branch.map(str::to_string), at));
        c
    }

    /// タブ削除後のアクティブ index: 左が消えたら 1 つ左へ、自身が消えたら右隣が
    /// 滑り込む (同 index)、末尾超えはクランプ、右が消えても不変、0 枚なら quit。
    #[test]
    fn active_after_close_table() {
        assert_eq!(
            active_after_close(2, 0, 2),
            Some(1),
            "左が消えたら 1 つ左へ"
        );
        assert_eq!(
            active_after_close(1, 1, 2),
            Some(1),
            "自身が消えたら右隣が同 index に"
        );
        assert_eq!(
            active_after_close(2, 2, 2),
            Some(1),
            "末尾のアクティブは末尾へクランプ"
        );
        assert_eq!(active_after_close(0, 1, 1), Some(0), "右が消えても不変");
        assert_eq!(active_after_close(0, 0, 0), None, "最後の 1 枚 → quit");
    }

    /// タブ移動後のアクティブ index: 動かしたタブがアクティブならついていく。
    /// アクティブをまたいで右へ動いたら 1 つ左へ、左へ動いたら 1 つ右へ。
    /// またがない移動では不変。
    /// 緑が 4 秒続いたら右へ寄せる。緑でなくなったらすぐ戻す (起点も消す)。
    #[test]
    fn park_step_parks_after_the_grace_and_unparks_at_once() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        assert_eq!(park_step(None, false, t0), (None, false));
        assert_eq!(
            park_step(None, true, t0),
            (Some(t0), false),
            "緑になった最初の tick"
        );
        assert_eq!(
            park_step(Some(t0), true, s(2)),
            (Some(t0), false),
            "2 秒ではまだ"
        );
        assert_eq!(
            park_step(Some(t0), true, s(4)),
            (Some(t0), true),
            "4 秒続いたら寄せる"
        );
        assert_eq!(park_step(Some(t0), true, s(600)), (Some(t0), true));
        assert_eq!(
            park_step(Some(t0), false, s(601)),
            (None, false),
            "🟨 に変わったら待たずに戻す"
        );
        assert_eq!(
            park_step(None, true, s(602)),
            (Some(s(602)), false),
            "また緑になったら数え直す"
        );
    }

    /// 落とすのは「止めてよい画面」で、入力を送った直後でない claude のペインだけ。
    #[test]
    fn sleep_check_stops_only_when_it_is_known_to_be_safe() {
        let long_ago = Some(Duration::from_secs(60));
        assert_eq!(sleep_check(true, false, Some(true), None), SleepCheck::Stop);
        assert_eq!(
            sleep_check(true, false, Some(true), long_ago),
            SleepCheck::Stop
        );
        assert_eq!(
            sleep_check(true, false, Some(false), long_ago),
            SleepCheck::Keep,
            "実行中・ダイアログ・書きかけ"
        );
        assert_eq!(
            sleep_check(true, false, None, long_ago),
            SleepCheck::Keep,
            "画面を読めなかったら落とさない"
        );
        assert_eq!(
            sleep_check(true, false, Some(true), Some(Duration::from_secs(2))),
            SleepCheck::Keep,
            "入力を送った直後は、画面が空の入力欄でも落とさない"
        );
        assert_eq!(
            sleep_check(true, false, Some(true), Some(SLEEP_QUIET_AFTER_INPUT)),
            SleepCheck::Stop
        );
        assert_eq!(
            sleep_check(false, false, Some(true), None),
            SleepCheck::Skip,
            "shell のペインは落とさない (数えない)"
        );
        assert_eq!(
            sleep_check(true, true, Some(true), None),
            SleepCheck::Skip,
            "もう眠っている"
        );
    }

    #[test]
    fn hold_notice_says_what_happened() {
        assert_eq!(hold_notice(0, 0), None, "shell だけのタブ");
        assert!(hold_notice(1, 0).unwrap().contains("メモリを空けました"));
        assert!(hold_notice(2, 0).unwrap().contains("メモリを空けました"));
        // 起こし方は「もう一度 Alt+C」と名指しする (v0.1.50)
        assert!(hold_notice(1, 0).unwrap().contains("Alt+C"));
        assert!(hold_notice(0, 1).unwrap().contains("動かしたまま"));
        let mixed = hold_notice(1, 2).unwrap();
        assert!(
            mixed.contains("1 個止めました") && mixed.contains("2 個"),
            "{mixed}"
        );
    }

    /// 眠ったまま開くのは、保留として保存されていて、最初の一言が無いときだけ。
    #[test]
    fn opens_dormant_only_for_a_held_session_without_a_prompt() {
        assert!(opens_dormant(true, false, true));
        assert!(!opens_dormant(false, false, true), "保留でない");
        assert!(!opens_dormant(true, true, true), "続きの指示がある");
        assert!(!opens_dormant(true, false, false), "CCNEST_HOLD_SLEEP=off");
    }

    const L: TabGroup = TabGroup::Left;
    const W: TabGroup = TabGroup::Working;
    const H: TabGroup = TabGroup::Held;

    /// 寄せていないタブが左・寄せたタブが右。どちらも元の並びの順。
    #[test]
    fn display_order_keeps_each_group_in_tab_order() {
        assert_eq!(display_order(&[W, L, W, W, L]), [1, 4, 0, 2, 3]);
        assert_eq!(display_order(&[L, L, L]), [0, 1, 2]);
        assert_eq!(display_order(&[W, W]), [0, 1]);
        assert!(display_order(&[]).is_empty());
    }

    /// 保留はいちばん右 (緑で寄せた組よりも右)。組の中は元の並びの順。
    #[test]
    fn display_order_puts_held_tabs_last() {
        assert_eq!(display_order(&[H, L, W, H, L, W]), [1, 4, 2, 5, 0, 3]);
        assert_eq!(display_order(&[H, L]), [1, 0]);
        assert_eq!(display_order(&[H, H]), [0, 1]);
    }

    /// 保留は状態より優先: 緑が続いて寄せてあっても保留の組。
    #[test]
    fn tab_group_held_wins_over_parked() {
        assert_eq!(tab_group(false, false), L);
        assert_eq!(tab_group(false, true), W);
        assert_eq!(tab_group(true, false), H);
        assert_eq!(tab_group(true, true), H);
    }

    /// 保留にしたら次へ進む: 同じ組の右隣 → 左隣 → 保留でないタブ → そのまま。
    #[test]
    fn active_after_hold_moves_to_the_neighbour() {
        // タブバーの並び: 0, 1, 2 (名前つき) │ 3 (緑) │ 4 (保留)。
        let groups = [L, L, L, W, H];
        let order = display_order(&groups);
        assert_eq!(active_after_hold(&order, &groups, 0), 1, "同じ組の右隣");
        assert_eq!(active_after_hold(&order, &groups, 1), 2);
        assert_eq!(
            active_after_hold(&order, &groups, 2),
            1,
            "組の右端なら左隣 (緑の組へは行かない)"
        );
        assert_eq!(
            active_after_hold(&order, &groups, 3),
            2,
            "緑の組に 1 枚だけなら、名前つきの組のいちばん近いタブ"
        );
        // 名前つきが 1 枚だけ: 右の緑へ。
        let groups = [W, L, H];
        let order = display_order(&groups);
        assert_eq!(order, [1, 0, 2]);
        assert_eq!(active_after_hold(&order, &groups, 1), 0);
        // ほかが全部保留: そのまま。
        let groups = [H, L, H];
        let order = display_order(&groups);
        assert_eq!(active_after_hold(&order, &groups, 1), 1);
        assert_eq!(active_after_hold(&[0], &[L], 0), 0, "1 枚だけ");
        assert_eq!(
            active_after_hold(&order, &groups, 9),
            9,
            "無いタブは動かさない"
        );
    }

    /// 並びを変えない設定 (CCNEST_TAB_GROUP=off) では、並び順の隣へ進む。
    #[test]
    fn active_after_hold_in_plain_tab_order() {
        let groups = [L, H, L, L];
        let order = [0, 1, 2, 3];
        assert_eq!(
            active_after_hold(&order, &groups, 0),
            2,
            "保留を飛ばして右へ"
        );
        assert_eq!(active_after_hold(&order, &groups, 3), 2, "右端なら左へ");
    }

    /// 隣のタブ = タブバーに見えている並びの隣。端は回る。
    #[test]
    fn neighbor_in_order_follows_the_tab_bar() {
        let order = [1, 4, 0, 2, 3];
        assert_eq!(neighbor_in_order(&order, 1, 1), 4);
        assert_eq!(neighbor_in_order(&order, 4, 1), 0, "左の組の端から右の組へ");
        assert_eq!(neighbor_in_order(&order, 3, 1), 1, "右端から左端へ回る");
        assert_eq!(neighbor_in_order(&order, 1, -1), 3, "左端から右端へ回る");
        assert_eq!(neighbor_in_order(&order, 0, -1), 4);
        assert_eq!(
            neighbor_in_order(&order, 9, 1),
            9,
            "並びに無ければ動かさない"
        );
        assert_eq!(neighbor_in_order(&[0], 0, 1), 0);
    }

    /// v0.1.67 Alt+←→: 並びの上で `pred` が真の次のタブ (自分は除く・端は回る)。
    #[test]
    fn neighbor_matching_skips_tabs_that_do_not_match_and_wraps() {
        let order = [1, 4, 0, 2, 3];
        let yellow = |i: usize| (1..=3).contains(&i);
        assert_eq!(
            neighbor_matching(&order, 1, 1, yellow),
            Some(2),
            "4, 0 を飛ばす"
        );
        assert_eq!(neighbor_matching(&order, 2, 1, yellow), Some(3));
        assert_eq!(
            neighbor_matching(&order, 3, 1, yellow),
            Some(1),
            "右端から左端へ回る"
        );
        assert_eq!(
            neighbor_matching(&order, 1, -1, yellow),
            Some(3),
            "左端から右端へ回る"
        );
        assert_eq!(
            neighbor_matching(&order, 2, -1, yellow),
            Some(1),
            "0, 4 を飛ばす"
        );
        // 自分が 🟨 でなくても、次の 🟨 へ飛ぶ。
        assert_eq!(neighbor_matching(&order, 4, 1, yellow), Some(2));
        assert_eq!(neighbor_matching(&order, 4, -1, yellow), Some(1));
    }

    #[test]
    fn neighbor_matching_is_none_without_another_match() {
        let order = [1, 4, 0, 2, 3];
        assert_eq!(
            neighbor_matching(&order, 2, 1, |i| i == 2),
            None,
            "自分だけ"
        );
        assert_eq!(neighbor_matching(&order, 2, -1, |_| false), None);
        assert_eq!(
            neighbor_matching(&order, 9, 1, |_| true),
            None,
            "並びに無い"
        );
        assert_eq!(neighbor_matching(&[0], 0, 1, |_| true), None);
        assert_eq!(neighbor_matching(&[], 0, 1, |_| true), None);
    }

    #[test]
    fn active_after_move_table() {
        assert_eq!(active_after_move(0, 0, 2), 2, "動かしたタブについていく");
        assert_eq!(active_after_move(2, 2, 0), 0, "左へ動かしてもついていく");
        assert_eq!(
            active_after_move(1, 0, 2),
            0,
            "左のタブが右へまたいだら 1 つ左へ"
        );
        assert_eq!(active_after_move(2, 0, 2), 1, "移動先の位置にいたら左へ");
        assert_eq!(
            active_after_move(1, 2, 0),
            2,
            "右のタブが左へまたいだら 1 つ右へ"
        );
        assert_eq!(active_after_move(0, 2, 0), 1, "移動先の位置にいたら右へ");
        assert_eq!(active_after_move(3, 0, 2), 3, "移動範囲の右外は不変");
        assert_eq!(active_after_move(0, 1, 3), 0, "移動範囲の左外は不変");
        assert_eq!(active_after_move(1, 2, 2), 1, "同じ位置への移動は不変");
    }

    /// `move_in_vec` は from の要素を to の位置へ移し、間の要素を 1 つずつ寄せる。
    /// 範囲外・同じ位置は何もせず false。
    #[test]
    fn move_in_vec_rotates_between_from_and_to() {
        let mut v = vec!['a', 'b', 'c', 'd'];
        assert!(move_in_vec(&mut v, 0, 2));
        assert_eq!(v, vec!['b', 'c', 'a', 'd']);
        assert!(move_in_vec(&mut v, 3, 0));
        assert_eq!(v, vec!['d', 'b', 'c', 'a']);
        assert!(!move_in_vec(&mut v, 1, 1), "同じ位置");
        assert!(!move_in_vec(&mut v, 4, 0), "from が範囲外");
        assert!(!move_in_vec(&mut v, 0, 4), "to が範囲外");
        assert_eq!(v, vec!['d', 'b', 'c', 'a']);
    }

    /// すべりのずれは、始まりで元のずれ・終わりで 0。途中は元の向きのまま縮む。
    #[test]
    fn slide_offset_eases_to_zero() {
        let total = Duration::from_millis(140);
        let at = |from: i32, ms: u64| slide_offset(from, Duration::from_millis(ms), total);
        assert_eq!(at(12, 0), 12, "始まりは元のずれ");
        assert_eq!(at(12, 140), 0, "終わりは 0");
        assert_eq!(at(12, 999), 0, "過ぎても 0");
        assert_eq!(at(-12, 0), -12);
        assert_eq!(at(-12, 140), 0);
        assert_eq!(at(0, 50), 0, "ずれが無ければ動かない");
        // 途中は単調に縮み、向きは変わらない。ease-out = 前半で大きく動く。
        let mut prev = 12;
        for ms in (0..=140).step_by(10) {
            let v = at(12, ms);
            assert!((0..=prev).contains(&v), "ms={ms} v={v} prev={prev}");
            assert_eq!(at(-12, ms), -v, "左右対称 ms={ms}");
            prev = v;
        }
        assert!(
            at(12, 70) <= 3,
            "半分の時間で 3/4 以上進んでいる: {}",
            at(12, 70)
        );
        assert_eq!(
            slide_offset(12, Duration::ZERO, Duration::ZERO),
            0,
            "時間 0"
        );
    }

    /// `move_tab(from, to)` のあと、押しのけられたタブの位置と、ずらす向き。
    #[test]
    fn displaced_after_move_ranges() {
        // 0 → 2: 今 0, 1 にいるタブは左へ寄った → 元の位置 (右) から滑らせる = +。
        assert_eq!(displaced_after_move(0, 2), (0..2, 1));
        // 2 → 0: 今 1, 2 にいるタブは右へ寄った → 元の位置 (左) から = -。
        assert_eq!(displaced_after_move(2, 0), (1..3, -1));
        assert_eq!(displaced_after_move(1, 2), (1..2, 1));
        assert_eq!(displaced_after_move(1, 1), (1..1, 0), "動かない");
    }

    fn rects3() -> Vec<(Rect, usize)> {
        let r = |x: i32, w: i32| Rect { x, y: 0, w, h: 1 };
        // サイドバーの右 (x=20) から: 幅 10 / 20 / 6。帯は 20..58。
        vec![(r(20, 10), 0usize), (r(31, 20), 1usize), (r(52, 6), 2usize)]
    }

    fn drag(idx: usize, press_x: i32, grab_dx: i32, pointer_x: i32) -> TabDrag {
        TabDrag {
            idx,
            press_x,
            grab_dx,
            pointer_x,
            floating: true,
        }
    }

    /// 浮いたタブは「ポインタ − 押したときのタブ内の位置」に来る。タブの帯の外へは出ない。
    #[test]
    fn float_in_strip_follows_pointer_and_clamps() {
        let rects = rects3();
        // タブ 0 (x=20) の 3 桁目を押して 5 桁右へ → 25。すき間は 20 のまま。
        assert_eq!(float_in_strip(&rects, &drag(0, 23, 3, 28)), Some((25, 20)));
        // 左へ引いても帯の左端 (20) で止まる。
        assert_eq!(float_in_strip(&rects, &drag(0, 23, 3, 2)), Some((20, 20)));
        // 右は「帯の右端 − 自分の幅」= 58 − 10 = 48 で止まる。
        assert_eq!(float_in_strip(&rects, &drag(0, 23, 3, 200)), Some((48, 20)));
        // タブ 2 (x=52・幅 6) を左へ。
        assert_eq!(float_in_strip(&rects, &drag(2, 54, 2, 40)), Some((38, 52)));
        // 描かれていないタブ・空の矩形は None。
        assert_eq!(float_in_strip(&rects, &drag(7, 0, 0, 0)), None);
        assert_eq!(float_in_strip(&[], &drag(0, 0, 0, 0)), None);
    }

    /// TTL 内のエントリは再探索リストへ入れず、値と時刻ごと引き継ぐ。
    #[test]
    fn plan_branch_refresh_carries_fresh_entry_without_rediscovery() {
        let now = Instant::now();
        let cache = cache_with("C:/repo", Some("main"), now);
        let (next, stale) = plan_branch_refresh(&[PathBuf::from("C:/repo")], &cache, TTL, now);
        assert!(stale.is_empty(), "stale: {stale:?}");
        assert_eq!(
            next.get(Path::new("C:/repo")).unwrap().0.as_deref(),
            Some("main")
        );
    }

    /// 経過 >= TTL のエントリは再探索リストへ (境界は再探索側に倒す)。
    #[test]
    fn plan_branch_refresh_lists_stale_entry() {
        let now = Instant::now();
        let cache = cache_with("C:/repo", Some("main"), now - TTL);
        let (next, stale) = plan_branch_refresh(&[PathBuf::from("C:/repo")], &cache, TTL, now);
        assert!(next.is_empty(), "next: {next:?}");
        assert_eq!(stale, vec![PathBuf::from("C:/repo")]);
    }

    /// キャッシュに無い cwd は再探索リストへ。
    #[test]
    fn plan_branch_refresh_lists_uncached_cwd() {
        let now = Instant::now();
        let cache = BranchCache::new();
        let (next, stale) = plan_branch_refresh(&[PathBuf::from("C:/new")], &cache, TTL, now);
        assert!(next.is_empty());
        assert_eq!(stale, vec![PathBuf::from("C:/new")]);
    }

    /// 閉じたペインの cwd (cwds に現存しないキャッシュ) は引き継がず自然に落ちる。
    #[test]
    fn plan_branch_refresh_drops_closed_pane_cwd() {
        let now = Instant::now();
        let cache = cache_with("C:/closed", Some("main"), now);
        let (next, stale) = plan_branch_refresh(&[PathBuf::from("C:/alive")], &cache, TTL, now);
        assert!(!next.contains_key(Path::new("C:/closed")));
        assert_eq!(stale, vec![PathBuf::from("C:/alive")]);
    }

    /// 同一 cwd を共有する複数ペインでも再探索は 1 回だけ。
    #[test]
    fn plan_branch_refresh_dedupes_shared_cwd() {
        let now = Instant::now();
        let cache = BranchCache::new();
        let cwds = [PathBuf::from("C:/repo"), PathBuf::from("C:/repo")];
        let (next, stale) = plan_branch_refresh(&cwds, &cache, TTL, now);
        assert!(next.is_empty());
        assert_eq!(stale, vec![PathBuf::from("C:/repo")]);
    }

    /// 貼り付けのバイト列: 印で包み、CR を落とし、LF と日本語はそのまま。
    #[test]
    fn bracketed_paste_wraps_and_drops_cr() {
        assert_eq!(
            bracketed_paste("a\r\nb"),
            b"\x1b[200~a\nb\x1b[201~".to_vec()
        );
        assert_eq!(bracketed_paste(""), b"\x1b[200~\x1b[201~".to_vec());
        let jp = bracketed_paste("あ");
        assert_eq!(&jp[6..9], "あ".as_bytes());
    }

    fn test_app() -> (App, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let app = App::for_test(tmp.path().to_path_buf(), Some(tmp.path().join("ui.json")));
        (app, tmp)
    }

    /// `--list`: 1 始まりの番号・名前・グループ (無ければ None)・前面・ペインの状態。
    /// 眠っているペインは「asleep」で送れない。
    #[test]
    fn list_tabs_describes_each_tab_and_pane() {
        let (mut app, _tmp) = test_app();
        app.tabs[0].topic = Some("ccnest".to_string());
        app.tabs[0].user_title = Some("統括".to_string());
        let tabs = app.list_tabs();
        assert_eq!(tabs.len(), 1);
        let t = &tabs[0];
        assert_eq!(
            (t.number, t.title.as_str(), t.group.as_deref()),
            (1, "統括", Some("ccnest"))
        );
        assert!(t.active && !t.held && !t.parent);
        assert_eq!(t.panes.len(), 1);
        let p = &t.panes[0];
        assert_eq!(p.session_id, Uuid::nil());
        assert_eq!(p.status, PaneState::Attention, "眠ったペインの最後の状態");
        assert!(p.asleep && !p.sendable);
        assert_eq!(p.not_sendable.as_deref(), Some("asleep"));
        assert!(p.cwd.is_none() && p.last_reply.is_none() && p.waiting.is_none());
        // `--list --last` でも、眠っているペインには起動フォルダを付けない (読まない)。
        let p = &app.list_tabs_for(true)[0].panes[0];
        assert!(p.asleep && p.cwd.is_none());
    }

    /// `--send`: 知らないセッション・眠っているペイン・空の文は断り、何も予約しない。
    #[test]
    fn accept_send_refuses_without_writing() {
        let (mut app, _tmp) = test_app();
        let other = Uuid::parse_str("7f460491-997d-48bd-9118-497e59f4bc95").unwrap();
        let send = |session, text: &str| SendRequest {
            session,
            text: text.to_string(),
        };
        let r = app.accept_send(send(other, "hi"));
        assert!(r.send.is_none());
        assert!(r.error.unwrap().contains("ありません"));
        let r = app.accept_send(send(Uuid::nil(), "hi"));
        assert!(r.send.is_none());
        assert!(r.error.unwrap().contains("保留"), "眠っているペイン");
        let r = app.accept_send(send(Uuid::nil(), "  \n"));
        assert!(r.error.unwrap().contains("空"));
        assert!(app.pending_sends.is_empty());
        assert!(app.notice.is_none());
    }

    /// 同じセッションが 2 タブにあると断る。
    #[test]
    fn accept_send_refuses_a_session_open_in_two_tabs() {
        let (mut app, _tmp) = test_app();
        let (tx, _rx) = std::sync::mpsc::channel();
        app.panes
            .insert(2, Pane::dormant(2, &app.cwd.clone(), Uuid::nil(), tx));
        app.tabs.push(Tab {
            title: "b".to_string(),
            user_title: None,
            parked: false,
            working_since: None,
            held: false,
            parent: false,
            topic: None,
            layout: Layout::Leaf(2),
            focused: 2,
            slide: None,
        });
        let r = app.accept_send(SendRequest {
            session: Uuid::nil(),
            text: "hi".to_string(),
        });
        assert!(r.error.unwrap().contains("2 個"));
        assert_eq!(app.list_tabs()[1].number, 2);
        assert!(!app.list_tabs()[1].active);
    }

    /// 眠ったペイン 1 つのタブを足す (セッション `sid`・名前 `title`)。
    fn push_tab(app: &mut App, sid: Uuid, title: &str, topic: Option<&str>) {
        let (tx, _rx) = std::sync::mpsc::channel();
        let pid = app.next_pane_id;
        app.next_pane_id += 1;
        app.panes
            .insert(pid, Pane::dormant(pid, &app.cwd.clone(), sid, tx));
        app.tabs.push(Tab {
            title: title.to_string(),
            user_title: None,
            parked: false,
            working_since: None,
            held: false,
            parent: false,
            topic: topic.map(str::to_string),
            layout: Layout::Leaf(pid),
            focused: pid,
            slide: None,
        });
    }

    /// v0.1.85: 保存済みの長い綴りは、読むときに短い綴りにそろえる。ファイルは変えない。
    #[test]
    fn a_saved_group_is_read_in_the_short_spelling() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("tab-groups.json");
        crate::tab_groups::set(
            &path,
            &[sid(1).to_string()],
            "XToolsPro6",
            crate::tab_groups::By::Ai,
            1,
        );
        let before = std::fs::read(&path).unwrap();
        let t = Aliases::from_pairs([("XToolsPro", "XTP")]);
        assert_eq!(
            saved_tab_topic_at(&path, &sid(1), &t).as_deref(),
            Some("XTP6")
        );
        assert_eq!(
            saved_tab_topic_at(&path, &sid(1), &Aliases::default()).as_deref(),
            Some("XToolsPro6"),
            "表が無ければ今までどおり"
        );
        assert_eq!(saved_tab_topic_at(&path, &sid(2), &t), None);
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    /// 右クリックの「<グループ> へ移す」も一覧と同じ順 (同じ系列は隣)。
    #[test]
    fn group_names_keep_a_family_together() {
        let (mut app, _tmp) = test_app();
        for (n, g) in [(2, "XTP6"), (3, "雑務"), (4, "Spike"), (5, "XTP3")] {
            push_tab(&mut app, sid(n), "t", Some(g));
        }
        assert_eq!(app.group_names(), ["XTP3", "XTP6", "Spike", "雑務"]);
    }

    fn sid(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn orchestrator_on() -> Option<crate::auto_orchestrator::Settings> {
        Some(crate::auto_orchestrator::Settings {
            model: "sonnet".into(),
        })
    }

    fn resume_spec(n: u128) -> ResumeSpec {
        ResumeSpec {
            session_id: sid(n),
            title: None,
            prompt: None,
            permission_mode: None,
            model: None,
        }
    }

    /// 自動の Orchestrator (v0.1.80): 入っていて、戻すタブが開き終わり、窓に Orchestrator が
    /// 無いときに 1 回だけ。開いたらもう開かない (後の `--add` でも)。
    #[test]
    fn auto_orchestrator_opens_once_after_the_startup() {
        let (mut app, _tmp) = test_app();
        app.auto_orchestrator = orchestrator_on();
        app.pending_resumes.push_back(resume_spec(7));
        assert!(
            app.take_auto_orchestrator().is_none(),
            "戻すタブがまだ開き待ち"
        );
        assert!(app.auto_orchestrator.is_some(), "まだ判断していない");
        app.pending_resumes.clear();
        let s = app.take_auto_orchestrator().expect("段取りが済んだら開く");
        assert_eq!(s.model, "sonnet");
        assert!(app.auto_orchestrator.is_none(), "判断は 1 回だけ");
        // 後から `--add` で足したタブ (開き待ち → 開いた) でも開かない。
        app.pending_resumes.push_back(resume_spec(8));
        assert!(app.take_auto_orchestrator().is_none());
        app.pending_resumes.clear();
        assert!(app.take_auto_orchestrator().is_none());
    }

    /// 戻したタブがもう Orchestrator なら開かない (判断は済ませる)。
    #[test]
    fn auto_orchestrator_skips_a_window_that_already_has_one() {
        let (mut app, _tmp) = test_app();
        app.auto_orchestrator = orchestrator_on();
        push_tab(&mut app, sid(2), "Orchestrator", None);
        app.tabs[1].parent = true;
        assert!(app.take_auto_orchestrator().is_none());
        assert!(app.auto_orchestrator.is_none(), "判断は済んだ");
        // あとで印を外しても、この窓ではもう開かない。
        app.tabs[1].parent = false;
        assert!(app.take_auto_orchestrator().is_none());
    }

    /// 設定が切 (既定) なら開かない。
    #[test]
    fn auto_orchestrator_off_never_opens() {
        let (mut app, _tmp) = test_app();
        assert!(app.auto_orchestrator.is_none(), "テストの窓は切");
        assert!(app.take_auto_orchestrator().is_none());
    }

    /// 窓 (先頭は test_app のタブ) に b (sid 2)・c (sid 3) を足し、b を Orchestrator にする。
    fn app_with_orchestrator() -> (App, tempfile::TempDir) {
        let (mut app, tmp) = test_app();
        push_tab(&mut app, sid(2), "b", None);
        push_tab(&mut app, sid(3), "c", None);
        app.tabs[1].parent = true;
        (app, tmp)
    }

    fn tab_idx(app: &App, title: &str) -> usize {
        app.tabs.iter().position(|t| t.title == title).unwrap()
    }

    fn notice_text(app: &App) -> String {
        app.notice
            .as_ref()
            .map(|(t, _)| t.clone())
            .unwrap_or_default()
    }

    /// v0.1.81: 中クリック (close_tab) は Orchestrator のタブを閉じない。控えも取らず、
    /// ペインも止めず、お知らせを出す。印を外したあとは今までどおり閉じる。
    #[test]
    fn close_tab_refuses_the_orchestrator_tab() {
        let (mut app, _tmp) = app_with_orchestrator();
        assert!(!app.close_tab(1));
        assert_eq!(app.tabs.len(), 3);
        assert_eq!(app.panes.len(), 3);
        assert!(app.closed_tabs.is_empty(), "控えは取らない");
        let n = notice_text(&app);
        assert!(
            n.contains("Orchestrator") && n.contains("閉じません"),
            "{n}"
        );

        // 印の無いタブは閉じる。
        assert!(app.close_tab(tab_idx(&app, "c")));
        assert_eq!(app.tabs.len(), 2);

        // 印を外せば閉じられる。
        let b = tab_idx(&app, "b");
        app.set_parent_tab(b, false);
        let b = tab_idx(&app, "b");
        assert!(!app.tabs[b].parent);
        assert!(app.close_tab(b));
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.closed_tabs.len(), 2);
    }

    /// v0.1.81: Ctrl+W (close_focused_pane) は、Orchestrator のタブが消える最後の 1 ペイン
    /// だけ断る。分割中の 1 ペインは閉じてよい (タブと印は残る)。
    #[test]
    fn close_focused_pane_keeps_the_last_pane_of_the_orchestrator_tab() {
        let (mut app, _tmp) = app_with_orchestrator();
        app.active_tab = 1;
        assert!(!app.close_focused_pane(), "1 ペインの Orchestrator は断る");
        assert_eq!(app.tabs.len(), 3);
        assert_eq!(app.panes.len(), 3);
        assert!(app.closed_tabs.is_empty());
        assert!(notice_text(&app).contains("Orchestrator"));

        // 2 ペインに分割: 1 つは閉じられて、タブは残る。
        let (tx, _rx) = std::sync::mpsc::channel();
        let extra = app.next_pane_id;
        app.next_pane_id += 1;
        app.panes
            .insert(extra, Pane::dormant(extra, &app.cwd.clone(), sid(9), tx));
        let first = app.tabs[1].focused;
        let layout = std::mem::replace(&mut app.tabs[1].layout, Layout::Leaf(first));
        app.tabs[1].layout = layout.split(first, Direction::Right, extra);
        app.tabs[1].focused = extra;
        app.notice = None;
        assert!(app.close_focused_pane(), "分割中の 1 ペインは閉じる");
        assert_eq!(app.tabs.len(), 3);
        assert!(app.tabs[1].parent);
        assert_eq!(app.tabs[1].layout.leaves(), vec![first]);
        assert!(!app.panes.contains_key(&extra));
        // 残った 1 ペインは断る。
        assert!(!app.close_focused_pane());
        assert_eq!(app.tabs.len(), 3);
        assert!(app.panes.contains_key(&first));

        // 印の無いタブは今までどおり閉じる (控えも取る)。
        app.active_tab = tab_idx(&app, "c");
        assert!(app.close_focused_pane());
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.closed_tabs.len(), 1);
    }

    fn close_by_session(n: u128, after_secs: u64) -> CloseRequest {
        CloseRequest {
            pane: None,
            sessions: vec![sid(n)],
            after_secs,
        }
    }

    /// v0.1.81: `ccnest --close` は Orchestrator のセッションを指すと断る (予約しない・
    /// お知らせにも同じ文)。印を外すと受け付ける。
    #[test]
    fn accept_close_refuses_the_orchestrator_tab() {
        let (mut app, _tmp) = app_with_orchestrator();
        let r = app.accept_close(close_by_session(2, 0));
        let e = r.error.expect("断る");
        assert!(e.contains("Orchestrator") && e.contains("外す"), "{e}");
        assert!(r.close.is_none());
        assert!(app.pending_closes.is_empty());
        assert!(notice_text(&app).contains("Orchestrator"));

        app.set_parent_tab(tab_idx(&app, "b"), false);
        let r = app.accept_close(close_by_session(2, 0));
        assert!(r.error.is_none(), "{:?}", r.error);
        assert!(r.close.is_some());
        assert_eq!(app.pending_closes.len(), 1);
    }

    /// v0.1.81: 予約したあとで Orchestrator にしたタブは、期限が来ても閉じない。
    #[test]
    fn process_pending_closes_skips_a_tab_made_orchestrator_later() {
        let (mut app, _tmp) = app_with_orchestrator();
        let r = app.accept_close(close_by_session(3, 0));
        assert!(r.close.is_some());
        let c = tab_idx(&app, "c");
        app.tabs[1].parent = false;
        app.tabs[c].parent = true;
        app.notice = None;
        assert!(!app.process_pending_closes(Instant::now() + Duration::from_secs(1)));
        assert_eq!(app.tabs.len(), 3);
        assert!(app.closed_tabs.is_empty());
        let n = notice_text(&app);
        assert!(
            n.contains("Orchestrator") && !n.contains("閉じました"),
            "{n}"
        );
        assert!(app.pending_closes.is_empty(), "予約は捨てる");
    }

    /// 左の一覧を出しているときは、親にしてもタブを動かさない (見出し「Orchestrator」が一番上・
    /// ほかのタブの番号を変えない)。
    #[test]
    fn set_parent_tab_keeps_the_position_while_the_sessions_list_is_shown() {
        use crate::sidebar::sessions::Bucket;
        let (mut app, _tmp) = test_app();
        push_tab(&mut app, sid(2), "b", None);
        push_tab(&mut app, sid(3), "c", None);
        app.sidebar.term_w.set(120);
        assert!(app.sidebar.sessions_list_shown());
        let ch = app.set_parent_tab(2, true).unwrap();
        assert_eq!(ch.idx, 2);
        assert_eq!(app.tabs[2].title, "c");
        assert!(app.tabs[2].parent);
        assert_eq!(app.session_groups()[0], (Bucket::Parent, vec![2]));
        assert_eq!(app.tab_order()[0], 2, "一覧の順では一番上");
    }

    /// v0.1.71: (上のタブバーのとき) 親にすると先頭 (番号 1) へ動き、前の親の印は外れ、
    /// tab-parent.json に残るのはそのタブのセッションだけ。グループは消さない。外すと元のグループへ戻る
    /// (位置は先頭のまま)。前面のタブは同じタブを指し続ける。
    #[test]
    fn set_parent_tab_moves_it_first_and_keeps_one_parent() {
        use crate::sidebar::sessions::Bucket;
        let (mut app, _tmp) = test_app();
        push_tab(&mut app, sid(2), "b", Some("Spike"));
        push_tab(&mut app, sid(3), "c", None);
        app.active_tab = 1;
        let path = app.tab_parent_path.clone().unwrap();

        let ch = app.set_parent_tab(2, true).unwrap();
        assert_eq!(
            ch,
            ParentChange {
                idx: 0,
                changed: true,
                cleared: vec![]
            }
        );
        let titles: Vec<&str> = app.tabs.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles[0], "c", "親は先頭へ");
        assert!(app.tabs[0].parent && !app.tabs[1].parent && !app.tabs[2].parent);
        assert_eq!(app.tabs[app.active_tab].title, "b", "前面は同じタブのまま");
        assert!(crate::tab_parent::is_parent(&path, &sid(3).to_string()));
        assert_eq!(app.session_groups()[0].0, Bucket::Parent);
        assert_eq!(app.session_groups()[0].1, vec![0]);

        // 別のタブ (グループ Spike の b) を親にすると、c の印は外れる。
        let b = app.tabs.iter().position(|t| t.title == "b").unwrap();
        let ch = app.set_parent_tab(b, true).unwrap();
        assert_eq!(ch.idx, 0);
        assert!(ch.changed);
        assert_eq!(ch.cleared, vec!["c".to_string()]);
        assert_eq!(app.tabs.iter().filter(|t| t.parent).count(), 1);
        assert_eq!(app.tabs[0].title, "b");
        assert_eq!(
            app.tabs[0].topic.as_deref(),
            Some("Spike"),
            "グループは消さない"
        );
        let stored = crate::tab_parent::load(&path);
        assert_eq!(stored.len(), 1);
        assert!(stored.contains_key(&sid(2).to_string()));

        // もう親なら変わらない。
        let ch = app.set_parent_tab(0, true).unwrap();
        assert!(!ch.changed && ch.cleared.is_empty());

        // 外すと元のグループ (Spike) へ戻る。
        let ch = app.set_parent_tab(0, false).unwrap();
        assert!(ch.changed);
        assert!(!app.tabs.iter().any(|t| t.parent));
        assert!(crate::tab_parent::load(&path).is_empty());
        let groups = app.session_groups();
        assert_eq!(groups[0].0, Bucket::Named("Spike".to_string()));
        assert!(app.set_parent_tab(0, false).is_some_and(|c| !c.changed));
        assert!(app.set_parent_tab(9, true).is_none());
    }

    /// `--parent` の依頼: セッションで決めたタブを親にして、返事にタブ名と前の親を入れる。
    /// `--list` の parent も付く。知らないセッションは断って何も変えない。
    #[test]
    fn accept_parent_sets_the_mark_and_list_tabs_shows_it() {
        let (mut app, _tmp) = test_app();
        push_tab(&mut app, sid(2), "b", None);
        push_tab(&mut app, sid(3), "c", None);
        let r = app.accept_parent(ParentRequest {
            sessions: vec![sid(2)],
            on: true,
        });
        let p = r.parent.unwrap();
        assert_eq!(
            (p.tab_title.as_str(), p.session, p.on, p.changed),
            ("b", sid(2), true, true)
        );
        assert!(app
            .notice
            .as_ref()
            .unwrap()
            .0
            .contains("Orchestrator にしました"));
        let tabs = app.list_tabs();
        assert!(tabs[0].parent && tabs[0].title == "b" && tabs[0].number == 1);
        assert_eq!(tabs.iter().filter(|t| t.parent).count(), 1);

        let r = app.accept_parent(ParentRequest {
            sessions: vec![sid(3)],
            on: true,
        });
        assert_eq!(r.parent.unwrap().cleared, vec!["b".to_string()]);
        assert!(app.list_tabs()[0].title == "c" && app.list_tabs()[0].parent);

        let r = app.accept_parent(ParentRequest {
            sessions: vec![sid(99)],
            on: true,
        });
        assert!(r.parent.is_none() && r.error.unwrap().contains("ありません"));
        assert!(app.list_tabs()[0].parent, "断ったら何も変えない");

        let r = app.accept_parent(ParentRequest {
            sessions: vec![sid(3)],
            on: false,
        });
        assert!(r.parent.is_some_and(|p| !p.on && p.changed));
        assert!(!app.list_tabs().iter().any(|t| t.parent));
    }

    /// 親は自動のグループ分けに頼まない (付け直しも押せない)。
    #[test]
    fn a_parent_tab_cannot_be_regrouped() {
        let (mut app, _tmp) = test_app();
        app.tabs[0].parent = true;
        assert!(!app.can_regroup(0));
    }

    /// Enter の予約: 期限が来たものだけ取り出す。ペインが無い予約は捨てる。
    #[test]
    fn process_pending_sends_takes_only_due_entries() {
        let (mut app, _tmp) = test_app();
        let t0 = Instant::now();
        assert!(!app.process_pending_sends(t0));
        app.pending_sends.push((1, t0 + Duration::from_millis(300)));
        app.pending_sends.push((99, t0));
        assert!(
            !app.process_pending_sends(t0),
            "ペイン 99 は無いので書かない"
        );
        assert_eq!(app.pending_sends.len(), 1);
        assert!(app.process_pending_sends(t0 + Duration::from_millis(300)));
        assert!(app.pending_sends.is_empty());
    }

    /// Enter 待ちのペインへは続けて送らない (1 通に混ざらない)。
    #[test]
    fn a_pane_with_a_pending_enter_is_not_sendable() {
        let (mut app, _tmp) = test_app();
        // 眠りより先に Enter 待ちを見ることはない (眠りが先) ので、起きているかは
        // send_check の順で決まる。ここでは Enter 待ちの印が判定に入ることだけ見る。
        app.pending_sends.push((1, Instant::now()));
        assert!(app.pending_sends.iter().any(|(p, _)| *p == 1));
        assert_eq!(
            app.pane_send_check(1).unwrap_err(),
            remote::NotSendable::Asleep
        );
    }
}

// Version History
// ver0.1 - 2026-08-11 - refresh_pane_state: parser.lock() → try_lock() (skip on
//                       contention, keep previous status/task) so the 2s tick
//                       never blocks the event loop behind the PTY reader
//                       thread; git branch discovery moved to a 10s TTL cache
//                       (branch_cache now stores (branch, discovered_at);
//                       pure plan_branch_refresh() decides carry-over vs
//                       re-discovery). Both stalls broke the PAIR_WINDOW
//                       assumption of the phantom-arrow coalescer (wheel
//                       reopened Claude prompt history).
// ver0.2 - 2026-09-06 - Own the wake channel (WakeTx handed to every Pane's
//                       reader, WakeRx taken by run_event_loop), pane_visible()
//                       for output-driven redraw gating, and the
//                       CCNEST_LATENCY_TRACE bookkeeping fields.
// ver0.3 - 2026-09-07 - Hold echo_pending (last key write to the focused pane,
//                       so the echo frame can skip the output cap) and
//                       last_forwarded_move (cell-granularity dedupe of motion
//                       reports sent to a mouse-tracking child).
// ver0.4 - 2026-09-26 - close_tab(idx) terminates every pane of a tab (tab-bar
//                       middle-click); remove_tab() + pure active_after_close()
//                       are shared with close_focused_pane, which now also marks
//                       the newly active tab seen.
// ver0.5 - 2026-10-06 - usage_cell (filled by the usage poller thread) is copied
//                       into usage on the 2 s tick with try_lock; usage_label()
//                       gives the status-bar text and level, None when missing
//                       or older than 30 minutes.
// ver0.6 - 2026-10-10 - usage_label() returns UsageLabel { full, bare, level }:
//                       the status-bar text with the countdown to each reset
//                       and the %-only fallback for narrow rows.
// ver0.7 - 2026-10-19 - with_resumes(cwd, resumes): the first saved session
//                       opens in the first tab, the rest queue in
//                       pending_resumes and spawn_next_resume() opens one tab
//                       per 2 s tick without stealing the active tab.
// ver0.8 - 2026-10-24 - refresh_pane_state: pane.task = pick_task(custom-title,
//                       日本語タブ名 (jp_titler), OSC タイトル, 最後の発話)。
//                       生成の依頼は --resume のタブを開き終え、claude 起動から
//                       10 秒 (JP_TITLE_REQUEST_AFTER) 経ってから。
// ver0.9 - 2026-10-31 - Ctrl+Shift+T reopens closed tabs: close_tab and
//                       close_focused_pane (when the tab becomes empty) push a
//                       ClosedTab (title, index, layout, focused, panes with
//                       session id / cwd / resumable = the session log exists)
//                       onto closed_tabs (max 20). reopen_closed_tab respawns
//                       each pane (--resume when resumable), remaps the layout
//                       to the new pane ids and inserts the tab at its old index.
// ver0.10 - 2026-11-08 - Two-state status: refresh_pane_state calls
//                        detect_status(screen) only (no prev / tab_active);
//                        mark_active_tab_seen and the DoneUnseen bookkeeping
//                        are gone (idle and finished both mean "your turn").
// ver0.11 - 2026-11-11 - `ccnest --add`: App owns a remote::Inbox (per-pid
//                        request folder, removed on drop) and
//                        accept_remote_requests() queues the requested
//                        sessions into pending_resumes on the 2 s tick,
//                        skipping ones already open here or without a
//                        session log in this window's folder, and writes
//                        the reply file.
// ver0.13 - 2026-11-14 - detect_status can return Background (🔵). Dev aid
//                        CCNEST_STATUS_TRACE=<path>: every 2 s tick writes each
//                        Claude pane's status and the screen text it was judged
//                        from (source of the real strings in status.rs tests).
// ver0.14 - 2026-11-15 - Drag a tab to reorder: tab_drag holds the dragged
//                        tab's current index, move_tab(from, to) rotates the
//                        tabs between the two positions (pure move_in_vec) and
//                        keeps active_tab on the same tab (pure
//                        active_after_move). remove_tab / reopen_closed_tab
//                        drop tab_drag because they shift the indexes.
// ver0.15 - 2026-11-15 - Floating tab drag: tab_drag is a TabDrag (index, press
//                        column, grab offset, pointer column, floating) and
//                        Tab::slide a TabSlide (offset from the slot easing to
//                        0 over TAB_SLIDE = 140 ms, pure slide_offset).
//                        slide_displaced() starts the slide of the tabs pushed
//                        aside by move_tab, settle_tab() the drop; pure
//                        float_in_strip() gives the floating tab's column for
//                        both the draw and the drop. CCNEST_TAB_ANIM=off
//                        disables it (tab_anim_enabled).
// ver0.16 - 2026-11-15 - refresh_pane_state judges the status from the screen
//                        taken row by row (Screen::rows via status::screen_text)
//                        instead of Screen::contents(), which glues a row that
//                        is filled to the last column onto the next one (a
//                        heading and its first item became one line).
// ver0.17 - 2026-11-18 - App::click_anchor (ClickAnchor): the last plain left
//                        click in a pane, in buffer coordinates, with the
//                        pane's alt-screen flag, reset generation and size at
//                        that moment. It is the start point when Alt / Shift +
//                        click extends a selection and nothing is selected.
// ver0.18 - 2026-11-21 - Tab.user_title: a name given by hand (double-click a
//                        tab / Alt+F). It is shown ahead of the Claude task
//                        name (shown_tab_name), kept in ClosedTab, saved per
//                        session id through tab_names (set_tab_user_title)
//                        and looked up when a tab is opened with --resume /
//                        --add. rename_fresh / last_tab_click hold the input
//                        and double-click state; move_tab / remove_tab /
//                        reopen_closed_tab drop last_tab_click and remove_tab
//                        cancels a rename in progress.
// ver0.19 - 2026-11-21 - with_resumes / spawn_next_resume pass each ResumeSpec's
//                        prompt and permission mode to the pane (resume_extras,
//                        Pane::spawn_with): `--resume-prompt-file` /
//                        `--resume-permission-mode`.
// ver0.20 - 2026-11-21 - Tab.parked / working_since: a tab that has been
//                        working (🟢) for PARK_AFTER (4 s) is parked on the
//                        right of the tab bar and drawn small; it returns as
//                        soon as it needs attention. Pure park_step /
//                        display_order / neighbor_in_order; tab_order() is
//                        the tab-bar order (next_tab / prev_tab follow it).
//                        refresh_tab_parking() changes groups only on the
//                        2 s tick and never during a tab drag, a rename or
//                        within 600 ms of a tab click. tab_status() is
//                        shared with the tab marker. CCNEST_TAB_GROUP=off.
// ver0.21 - 2026-11-21 - Tab.held (Alt+C): a tab on hold sits at the far right
//                        of the tab bar as a grey marker + number until Alt+C
//                        is pressed again, whatever its status. TabGroup
//                        { Left, Working, Held } / pure tab_group (held wins
//                        over parked); display_order takes the groups.
//                        toggle_hold_tab() flips it at once, moves the front
//                        to the neighbour when a tab is put on hold (pure
//                        active_after_hold) and saves it per session id
//                        through tab_holds; ClosedTab keeps it and tabs opened
//                        with --resume / --add look it up.
// ver0.22 - 2026-11-21 - A tab put on hold frees its memory: sleep_held_tab()
//                        kills the Claude of every pane whose screen is safe
//                        to stop right now (status::is_safe_to_stop, read
//                        fresh; pure sleep_check also keeps a pane that was
//                        sent input in the last 5 s). wake_pane() / wake_tab()
//                        respawn with --resume in the same pane id.
//                        refresh_pane_state skips sleeping panes. A held
//                        session opened with --resume / --add (no first
//                        prompt) starts dormant, without a process
//                        (opens_dormant). App::notice is a status-bar
//                        message that expires (NOTICE_TTL).
//                        CCNEST_HOLD_SLEEP=off turns the feature off.
// ver0.23 - 2026-11-21 - hold_notice names the key that wakes the stopped
//                        Claude ("もう一度 Alt+C で続きから再開").
// ver0.24 - 2026-11-23 - `ccnest --close`: accept_remote_requests() hands a close request to
//                        accept_close() (pane must be in the window and not its last tab),
//                        which queues it in pending_closes; process_pending_closes() (2 s tick)
//                        closes the tab with close_tab() once the deadline passes.
// ver0.25 - 2026-12-02 - accept_close() decides the tab by session id first
//                        (remote::pick_close_pane over every pane's session_id: exactly one
//                        tab or refuse) and by pane only when the request has no session;
//                        the reply names the matched session / pane.
// ver0.26 - 2026-12-05 - Window lineup (v0.1.58): ExitReason (Quit / NoTabsLeft /
//                        InputClosed) and App::exit() set quit and the first reason;
//                        remove_tab() uses it. window_tabs() builds the lineup for
//                        window_state (tab-bar order, then pending_resumes).
// ver0.27 - 2026-12-05 - with_resumes() opens the first resumed session dormant too when it
//                        is held and has no first prompt (opens_dormant), like
//                        spawn_next_resume(): restoring a closed window does not wake a held tab.
// ver0.28 - 2026-12-05 - Ctrl+Q confirm (v0.1.60): quit_step() (pure: Ask / Quit from the
//                        last asked press, now, tab count, enabled), QUIT_CONFIRM_WINDOW 3 s,
//                        quit_confirm_enabled() (CCNEST_QUIT_CONFIRM=off), App::press_quit()
//                        and last_quit_press. A notice now stores its deadline
//                        (set_notice = now + NOTICE_TTL, set_notice_until, notice_expired).
// ver0.29 - 2026-12-12 - Session groups (v0.1.64 P2): Tab.topic / ClosedTab.topic (read from
//                        tab_groups on open, --resume, --add, carried by Ctrl+Shift+T);
//                        tab_order() follows the grouped order (sidebar::sessions::grouped)
//                        while the sessions list is shown; session_groups / session_entries /
//                        tab_needs_attention / group_names; set_tab_topic (saves by "user");
//                        begin_new_group + naming_group; ContextMenu.target (MenuTarget::Pane /
//                        Tab), MenuItem.label Cow, MenuAction MoveToGroup / NewGroup / Ungroup
//                        and tab_menu_items().
// ver0.30 - 2026-12-12 - Automatic groups (v0.1.65 P3): App.auto_grouper (claude::group) shares
//                        one Haiku queue with jp_titler (Haiku::from_env in with_resumes).
//                        refresh_auto_groups (2 s tick, after refresh_tab_parking): applies
//                        the answers (settle onto existing spellings, saved by "ai", skipped
//                        when an entry appeared meanwhile; deferred while dragging, renaming or
//                        right after a tab click) and asks for Claude tabs whose name is
//                        settled and whose session has no entry (wants_group, one load of
//                        tab-groups.json). regroup_tab / can_regroup; group_pane;
//                        tab_menu_items gets the 「グループを付け直す」 item (MenuAction::Regroup).
//                        CCNEST_INPUT_TRACE logs group_ask / group_reply / group_set /
//                        group_reply_dropped / group_has_entry.
//                        A reply that gives no name (failed / empty / prose) is noted
//                        (group_retry_later) and asked again after the wait, up to 3
//                        times (AutoGrouper::note_failure / release_retries).
// ver0.31 - 2026-12-13 - v0.1.67: pure neighbor_matching (next tab in the order, either way,
//                        wrapping, that passes pred; None when none / active not in order) and
//                        App::next_attention_tab(dir) for Alt+Left/Right (tab_needs_attention:
//                        held and claude-less tabs are skipped). session_entries no longer
//                        counts attention (headers show no 🟨 count).
// ver0.32 - 2026-12-13 - v0.1.68: SidebarResize (press_x / pointer_x) and App.sidebar_resize
//                        while the sidebar's right border is dragged; App.ui_prefs_path
//                        (ui_prefs::store_path at start) and the sidebar starts at the width
//                        stored in ui.json; set_sidebar_width (no-op when unchanged; else
//                        clears the selection and saves). App::for_test (cfg(test): one
//                        dormant pane, no claude helpers) for handle_mouse / draw tests.
// ver0.33 - 2026-12-13 - v0.1.70 `--send` / `--list`: accept_remote_requests() hands a send
//                        request to accept_send() (exactly one tab by session via
//                        remote::pick_send_pane; refuses a shell / sleeping pane, a pending
//                        Enter and a screen that is not at an empty prompt, writing nothing;
//                        pastes, queues Enter in pending_sends after send_enter_delay(),
//                        appends sends.log and sets a notice) and answers a list request with
//                        list_tabs(). paste_to_pane moved here from event.rs (pure
//                        bracketed_paste); process_pending_sends() writes the due Enters
//                        (every loop turn).
// ver0.34 - 2026-12-13 - v0.1.71 (親タブ P2): Tab.parent / ClosedTab.parent and
//                        App.tab_parent_path (tab_parent::store_path; for_test puts it next to
//                        ui.json). A tab opened with a saved mark is the parent unless the
//                        window already has one (tab_parent::opens_as_parent). set_parent_tab
//                        (one parent per window via pure parent_flags_after, saves the mark
//                        and clears the other tabs' in one write, moves the tab to the front
//                        with move_tab only while the tab bar is shown (the sessions list puts
//                        it under 親 on top without moving it), keeps its topic), parent_notice, accept_parent for
//                        `ccnest --parent [--off]` (remote::pick_parent_pane), list_tabs fills
//                        parent. The parent is never asked for an AI group (Candidate.parent,
//                        can_regroup false) and goes to Bucket::Parent in session_groups.
//                        tab_menu_items gets the parent item (MenuAction::SetParent).
// ver0.35 - 2026-12-13 - v0.1.72 (P4) `--list --last`: list_tabs_for(last) adds the start folder
//                        (PaneInfo.cwd) of the panes remote::wants_last_reply picks; the window
//                        never reads a session log (the command does).
// ver0.36 - 2026-12-13 - v0.1.72: the on-screen name of the parent tab is "Orchestrator":
//                        tab_menu_items (「Orchestrator にする」/「Orchestrator を外す」) and
//                        parent_notice (「タブ「…」を Orchestrator にしました」 etc.). Inner names
//                        (parent, SetParent, tab-parent.json) are unchanged.
// ver0.37 - 2026-12-16 - v0.1.76: App.cut_job (a running selection cut, crate::cut) and
//                        App.cut_held (keys / pastes held while it runs).
// ver0.38 - 2026-12-21 - v0.1.80: App.auto_orchestrator (auto_orchestrator::load_settings at
//                        start; None in for_test). take_auto_orchestrator decides once, on the
//                        first tick with no pending resumes (should_open / decides_now), and
//                        open_auto_orchestrator opens a new session tab named Orchestrator
//                        (bypassPermissions, the set model, first-message.md if present) at the
//                        end, names it (tab_names) and marks it parent (set_parent_tab). The
//                        active tab does not change.
// ver0.39 - 2026-12-22 - v0.1.81: the Orchestrator tab is not closed. close_tab(idx) -> bool and
//                        close_focused_pane() -> bool refuse (notice, no snapshot, no terminate)
//                        when tab_parent::refuses_close says so (Ctrl+W on a split pane still
//                        closes that pane). accept_close passes the parent flag to check_close and
//                        shows the same text as a notice; process_pending_closes skips a refusal.
// ver0.40 - 2026-12-22 - v0.1.82: refresh_pane_state passes has_background_agents to
//                        displayed_status, so a tab whose reply ended unseen stays green while
//                        agents / workflows run (a shell alone is still yellow until opened).
//                        CCNEST_STATUS_TRACE headers end with agents=.
// ver0.41 - 2027-01-01 - v0.1.84: focused_effort_label (the effort of the focused pane's last
//                        reply; None for a shell pane).
// ver0.42 - 2027-01-01 - v0.1.85: App.group_aliases (group_alias::load_default once at start; empty in
//                        for_test). saved_tab_topic reads the group in the short spelling
//                        (saved_tab_topic_at; the file is not rewritten), apply_group_reply and
//                        set_tab_topic settle the name with the table. group_names in
//                        sessions::family_order (the order of the list).
