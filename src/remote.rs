//! 動いている ccnest の窓へ「このセッションをタブで開いて」を届ける口
//! (`ccnest --add [--to <pid>] --resume <uuid>[=<タブ名>] ...`)。
//!
//! パイプやソケットは使わず、依頼ファイルの受け渡しにしている。窓側は
//! 既に「`pending_resumes` を 2 秒 tick で 1 タブずつ開く」流れを持っている
//! ので、そこへ積むだけで済む (新しいスレッドも依存も要らない)。
//!
//! - 窓側 ([`Inbox`]): 起動時に `<data_dir>/ccnest/requests/<自分の pid>/` を作り、
//!   2 秒 tick ごとに [`take_requests`] で `*.json` を拾う。検査 ([`plan_requests`])
//!   の結果を `<同名>.done` に書いて依頼を消す。終了時にフォルダを消す。
//! - 送る側 ([`send`]): 依頼を `.json.tmp` に書いてから `.json` へ rename し
//!   (書きかけを読ませない)、`.done` を待って結果を返す。
//! - 宛先 ([`resolve_target`]): `--to <pid>` → 環境変数 [`PID_ENV`]。ccnest は
//!   ペインの子へ `CCNEST_PID=<自分の pid>` を渡すので、タブの中から打てば
//!   「この窓」に届く。
//!
//! `ccnest --close [--after <秒>]` も同じ依頼ファイルで届く ([`CloseRequest`])。
//! 宛先の窓は `CCNEST_PID`。タブはセッション id で決める (`--session <uuid>` か、
//! 親プロセスをたどって拾ったもの・[`crate::ancestry`])。候補が無いときだけ、ペインの
//! 子へ渡す `CCNEST_PANE=<ペイン id>` ([`PANE_ENV`]) で決める (裏のジョブに移った
//! セッションでは `CCNEST_PANE` が古く、別のタブを指すことがあるため)。窓はそのタブを
//! `after` 秒後に閉じる。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cli::ResumeSpec;
use crate::pane::PaneId;

/// ccnest がペインの子プロセスへ渡す「この窓の pid」。
pub const PID_ENV: &str = "CCNEST_PID";

/// ccnest がペインの子プロセスへ渡す「このペインの id」。`ccnest --close` が
/// 「どのペインから打たれたか」を知る目印 (v0.1.51 から)。
pub const PANE_ENV: &str = "CCNEST_PANE";

/// 送る側が受け取らなかった `.done` を窓側が片付けるまでの時間。
const STALE_REPLY: Duration = Duration::from_secs(60);

/// 「このタブを `after_secs` 秒後に閉じて」(`ccnest --close`)。タブの決め方は 2 通り:
/// - `sessions` が空でない: そのセッションを持つタブ (ちょうど 1 つのときだけ)。
///   このとき `pane` は送らない。v0.1.54 以前の窓は `pane` の無い依頼を読めずに
///   断る (古い `CCNEST_PANE` で別のタブを閉じさせない)。
/// - `sessions` が空: `pane` のあるタブ (v0.1.51〜 の形と同じ JSON)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<PaneId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<Uuid>,
    pub after_secs: u64,
}

/// 「このセッションのタブの入力欄に文を貼って Enter」(`ccnest --send`・v0.1.70)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendRequest {
    /// 送り先のセッション (そのセッションを持つタブがちょうど 1 つのときだけ送る)。
    pub session: Uuid,
    /// 送る文 ([`check_send_text`] 済み)。複数行のまま 1 通で届ける。
    pub text: String,
}

/// 依頼 1 件 (= 依頼ファイル 1 つ)。`resumes` (タブを足す)・`close` (タブを閉じる)・
/// `send` (文を送る)・`list` (タブの一覧) のどれか。
///
/// `send` / `list` は v0.1.70 から。足す／閉じる依頼の JSON には出さない (古い窓へ
/// 余計な項目を送らない)。逆に v0.1.70 以前の窓は `send` / `list` を知らずに「空の
/// 足す依頼」として読み、`send` も `tabs` も無い返事を返す ([`format_send_reply`] /
/// [`format_list_reply`] が「古い版」と言う)。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Request {
    #[serde(default)]
    pub resumes: Vec<ResumeSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close: Option<CloseRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send: Option<SendRequest>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub list: bool,
    /// `--list --last` (v0.1.72): 最後の返答を読むペイン ([`wants_last_reply`]) に起動
    /// フォルダ (`PaneInfo.cwd`) を付けて返す。会話ログを読むのは送る側
    /// ([`fill_last_replies`])。v0.1.71 以前の窓はこれを知らずに `cwd` の無い一覧を返す
    /// (送る側が `~/.claude/projects/*/<id>.jsonl` を探す)。
    #[serde(default, skip_serializing_if = "is_false")]
    pub last: bool,
    /// 親タブにする／外す (v0.1.71)。v0.1.70 以前の窓はこれを知らずに「空の足す依頼」と
    /// して読み、`parent` の無い返事を返す ([`format_parent_reply`] が「古い版」と言う)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ParentRequest>,
}

/// 「このセッションのタブを親タブにして／外して」(`ccnest --parent [--off]`・v0.1.71)。
/// 画面の呼び名は Orchestrator (v0.1.72。依頼・返事の項目名は parent のまま)。
/// タブはセッションで決める (`--close` と同じ: 候補のどれかを持つタブがちょうど 1 つの
/// ときだけ)。候補が無い依頼は送らない ([`parent_request`]・`CCNEST_PANE` では決めない)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParentRequest {
    pub sessions: Vec<Uuid>,
    /// true = 親にする、false = 外す (`--off`)。
    pub on: bool,
}

/// `--parent` を受け付けたときの返事 (v0.1.71)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParentReply {
    /// そのタブの表示名。
    pub tab_title: String,
    /// 一致したセッション。
    pub session: Uuid,
    /// 親にした (true)・外した (false)。
    pub on: bool,
    /// 何か変わったか (もう親だった／もともと親でなかったら false)。
    pub changed: bool,
    /// 印が外れたほかのタブ (前の親) の名前。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cleared: Vec<String>,
}

/// 純粋 (送る側): `--parent` の依頼を組む。セッションの候補 (`--session` か、親プロセスを
/// たどって拾ったもの) が無ければ断る (どのタブか決められない)。
pub fn parent_request(sessions: Vec<Uuid>, on: bool) -> Result<ParentRequest> {
    if sessions.is_empty() {
        return Err(anyhow!(
            "どのタブか分かりません。--session <uuid> を付けるか、ccnest のタブの中の claude から打ってください (何も変えていません)"
        ));
    }
    Ok(ParentRequest { sessions, on })
}

/// 純粋 (窓側): `--parent` のタブ。セッションの候補のどれかを持つタブがちょうど 1 つの
/// ときだけ、その (ペイン, 一致したセッション)。
pub fn pick_parent_pane(
    sessions: &[Uuid],
    panes: &[(usize, PaneId, Uuid)],
) -> Result<(PaneId, Uuid), String> {
    if sessions.is_empty() {
        return Err("どのタブか決める目印 (セッション) がありません".to_string());
    }
    match pick_session_pane(sessions, panes) {
        SessionPick::One { pane, session } => Ok((pane, session)),
        SessionPick::NoTab => Err(format!(
            "セッション {} のタブはこの窓にありません",
            short_ids(sessions)
        )),
        SessionPick::ManyTabs(n) => Err(format!(
            "セッション {} のタブがこの窓に {n} 個あります (どれか決められません)",
            short_ids(sessions)
        )),
    }
}

/// `--parent` の返事の表示: 1 行 (どのタブを親にした／外した)。断られた・古い窓は Err。
pub fn format_parent_reply(pid: u32, reply: &Reply) -> Result<String> {
    if let Some(e) = &reply.error {
        return Err(anyhow!(
            "ccnest {pid}: Orchestrator を変えられません: {e} (何も変えていません)"
        ));
    }
    let Some(p) = &reply.parent else {
        if old_window_reply(reply) {
            return Err(anyhow!(
                "ccnest {pid}: この窓は古い版で --parent を読めません。窓を開き直してください (何も変えていません)"
            ));
        }
        return Err(anyhow!(
            "ccnest {pid}: 返事に Orchestrator の結果がありません (何も変えていません)"
        ));
    };
    let sid = &p.session.to_string()[..8];
    let text = match (p.on, p.changed) {
        (true, true) if p.cleared.is_empty() => {
            format!("タブ「{}」を Orchestrator にしました", p.tab_title)
        }
        (true, true) => format!(
            "タブ「{}」を Orchestrator にしました (前の Orchestrator「{}」の印は外しました)",
            p.tab_title,
            p.cleared.join("」「")
        ),
        (true, false) => format!(
            "タブ「{}」はもう Orchestrator です (何も変えていません)",
            p.tab_title
        ),
        (false, true) => format!("タブ「{}」の Orchestrator の印を外しました", p.tab_title),
        (false, false) => format!(
            "タブ「{}」は Orchestrator ではありません (何も変えていません)",
            p.tab_title
        ),
    };
    Ok(format!("ccnest {pid}: {text} (セッション {sid})"))
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// `--list` に出すペインの状態 (窓が 2 秒 tick でキャッシュしている判定)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneState {
    /// 実行中 (🟢)。
    Busy,
    /// 返答は終わったが裏で何かが動いている (表示は 🟢)。
    Background,
    /// 自分の対応が必要 (🟨)。
    Attention,
    /// claude が動いていない (シェルに戻ったペイン)。
    Shell,
}

impl PaneState {
    /// 純粋: ペインの状態の語。claude が動いていなければ `Shell`。`Idle` (起動直後で
    /// まだ判定していない) は 🟨 と同じ `Attention` にする (タブの描画と同じ扱い)。
    pub fn of(claude_running: bool, status: crate::pane::status::ClaudeStatus) -> Self {
        use crate::pane::status::ClaudeStatus;
        if !claude_running {
            return Self::Shell;
        }
        match status {
            ClaudeStatus::Busy => Self::Busy,
            ClaudeStatus::Background => Self::Background,
            ClaudeStatus::NeedsAttention | ClaudeStatus::Idle => Self::Attention,
        }
    }

    /// 実行中 (🟢) か。送った文は今の作業のあとに読まれる。
    pub fn working(self) -> bool {
        matches!(self, Self::Busy | Self::Background)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Busy => "実行中",
            Self::Background => "裏で実行中",
            Self::Attention => "入力待ち",
            Self::Shell => "シェル",
        }
    }
}

/// 送れない理由 ([`send_check`])。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotSendable {
    /// claude が動いていない (シェルに戻ったペイン)。
    Shell,
    /// 眠っている (保留で Claude を止めた)。
    Asleep,
    /// 直前に送った文の Enter がまだ (同じペインへ続けて送ると 1 通に混ざる)。
    EnterPending,
    /// 入力欄が空で出ていない (許可・質問・計画承認のダイアログ中か、書きかけがある)。
    NotAtPrompt,
}

impl NotSendable {
    /// `--list` の `not_sendable` に出す短い語。
    pub fn code(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Asleep => "asleep",
            Self::EnterPending => "enter_pending",
            Self::NotAtPrompt => "dialog_or_draft",
        }
    }

    /// 送る側に返す理由 (ゆうさんに伝わる日本語)。
    pub fn message(self) -> &'static str {
        match self {
            Self::Shell => "そのタブでは Claude が動いていません (シェルに戻っています)",
            Self::Asleep => "そのタブは保留で Claude を止めています (Alt+C で保留を外すか、開いて文字を打つと再開します)",
            Self::EnterPending => "そのタブへ直前に送った文がまだ送信されていません (少しおいてから送ってください)",
            Self::NotAtPrompt => "そのタブはダイアログ中か、入力欄に書きかけがあります",
        }
    }
}

/// 純粋 (窓側): そのペインへ送ってよいか。`at_empty_prompt` は今の画面が
/// [`crate::pane::status::at_empty_prompt`] を満たすか。`enter_pending` は同じペインへの
/// Enter がまだ残っているか。理由は「シェル → 眠り → Enter 待ち → 画面」の順に見る。
pub fn send_check(
    claude_running: bool,
    asleep: bool,
    enter_pending: bool,
    at_empty_prompt: bool,
) -> Result<(), NotSendable> {
    if !claude_running {
        Err(NotSendable::Shell)
    } else if asleep {
        Err(NotSendable::Asleep)
    } else if enter_pending {
        Err(NotSendable::EnterPending)
    } else if !at_empty_prompt {
        Err(NotSendable::NotAtPrompt)
    } else {
        Ok(())
    }
}

/// 送る文の上限 (文字数)。
pub const MAX_SEND_CHARS: usize = 16_000;

/// 純粋: 送る文を整える。BOM と前後の空白・改行を外す (末尾の改行が入力欄に空行を
/// 足さないように)。CRLF・CR は LF にする。空 (空白だけ) と [`MAX_SEND_CHARS`] 超えは
/// 断る。途中の改行はそのまま (1 通の中の改行として届く)。
pub fn check_send_text(raw: &str) -> Result<String> {
    // 改行は LF にそろえる (貼り付けは CR を落とすので、文字数を届く文と合わせる)。
    let text = raw
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let text = text.trim();
    if text.is_empty() {
        return Err(anyhow!("送る文が空です (何も送っていません)"));
    }
    let chars = text.chars().count();
    if chars > MAX_SEND_CHARS {
        return Err(anyhow!(
            "送る文が長すぎます ({chars} 文字・上限 {MAX_SEND_CHARS} 文字。何も送っていません)"
        ));
    }
    Ok(text.to_string())
}

/// 純粋 (送る側): 自分自身のタブ宛てを断る。`own` は送り手のセッション (親プロセスを
/// たどって拾ったもの・[`crate::ancestry`])。
pub fn check_not_self(own: &[Uuid], target: Uuid) -> Result<()> {
    if own.contains(&target) {
        return Err(anyhow!(
            "セッション {} はこのコマンドを打ったタブ自身です (自分には送りません・何も送っていません)",
            &target.to_string()[..8]
        ));
    }
    Ok(())
}

/// `--send` を受け付けたときの返事。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendReply {
    /// 送ったタブの表示名。
    pub tab_title: String,
    pub session: Uuid,
    /// 送った文字数。
    pub chars: usize,
    /// 送った時点のペインの状態 (画面をその場で読んだ判定)。
    pub status: PaneState,
}

/// `--list` の 1 ペイン。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneInfo {
    pub session_id: Uuid,
    pub status: PaneState,
    pub asleep: bool,
    pub sendable: bool,
    /// 送れない理由の短い語 ([`NotSendable::code`])。送れるなら出さない。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_sendable: Option<String>,
    /// ペインの起動フォルダ (会話ログの場所を決める)。`--list --last` のときだけ、
    /// 窓が [`wants_last_reply`] のペインに付ける (v0.1.72)。表示の前に外す。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// 最後の返答の本文の末尾 ([`crate::claude::session::LAST_REPLY_MAX_CHARS`] 文字・
    /// 切ったら先頭に `…`)。`--list --last` で、送る側が会話ログから読んで付ける
    /// (v0.1.72)。読めなければ出さない。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_reply: Option<String>,
    /// 最後の返答の「判断待ち」の節の今答えられる項目 (原文のまま・
    /// [`crate::pane::status::waiting_items`])。`last_reply` を付けたときだけ (節が無ければ
    /// 空の配列)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<Vec<String>>,
}

/// 純粋: `--list --last` で最後の返答を読むペインか: claude が動いていて、こちらの番
/// (🟨 `attention`)。保留で眠っているペインは読まない。
pub fn wants_last_reply(status: PaneState, asleep: bool) -> bool {
    status == PaneState::Attention && !asleep
}

/// 純粋 (送る側): `--list --last` の一覧に最後の返答を付ける。[`wants_last_reply`] の
/// ペインごとに `read(セッション, 起動フォルダ)` (会話ログの最後の返答の本文・切らずに
/// 全部) を呼び、読めたら `last_reply` (末尾だけ) と `waiting` (本文全体から) を付ける。
/// 窓が付けた `cwd` は全部のペインから外す (出力には出さない)。
pub fn fill_last_replies(
    tabs: &mut [TabInfo],
    read: impl Fn(&Uuid, Option<&Path>) -> Option<String>,
) {
    for pane in tabs.iter_mut().flat_map(|t| t.panes.iter_mut()) {
        let cwd = pane.cwd.take();
        if !wants_last_reply(pane.status, pane.asleep) {
            continue;
        }
        if let Some(body) = read(&pane.session_id, cwd.as_deref()) {
            pane.waiting = Some(crate::pane::status::waiting_items(&body));
            pane.last_reply = Some(crate::claude::session::tail_chars(
                &body,
                crate::claude::session::LAST_REPLY_MAX_CHARS,
            ));
        }
    }
}

/// `--list` の 1 タブ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabInfo {
    /// タブバーの番号 (1 始まり・`N:名前` の N)。
    pub number: usize,
    pub title: String,
    /// 左の一覧のグループ。無ければ null。
    pub group: Option<String>,
    pub held: bool,
    /// 親タブか (v0.1.71 から。それより前の窓は常に false)。
    pub parent: bool,
    /// 今前面のタブか。
    pub active: bool,
    pub panes: Vec<PaneInfo>,
}

/// 純粋 (窓側): セッションで決めたタブの結果。`--close` と `--send` で共用
/// ([`pick_session_pane`])。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionPick {
    /// 候補のどれかを持つタブがちょうど 1 つ。そのタブの (一致した) ペインとセッション。
    One { pane: PaneId, session: Uuid },
    /// 当たるタブが無い。
    NoTab,
    /// 当たるタブが 2 つ以上 (数)。
    ManyTabs(usize),
}

/// 純粋 (窓側): セッションの候補 `sessions` のどれかを持つタブを決める。`panes` は窓の
/// 全ペインの (タブ番号, ペイン id, セッション id)。同じタブの 2 ペインが当たっても
/// 1 タブと数え、最初に当たったペインを返す。
pub fn pick_session_pane(sessions: &[Uuid], panes: &[(usize, PaneId, Uuid)]) -> SessionPick {
    let hits: Vec<&(usize, PaneId, Uuid)> = panes
        .iter()
        .filter(|(_, _, sid)| sessions.contains(sid))
        .collect();
    let mut tabs: Vec<usize> = hits.iter().map(|(tab, _, _)| *tab).collect();
    tabs.sort_unstable();
    tabs.dedup();
    match tabs.len() {
        0 => SessionPick::NoTab,
        1 => SessionPick::One {
            pane: hits[0].1,
            session: hits[0].2,
        },
        n => SessionPick::ManyTabs(n),
    }
}

/// セッション id の先頭 8 文字 (`, ` 区切り)。断りの文に使う。
fn short_ids(ids: &[Uuid]) -> String {
    ids.iter()
        .map(|id| id.to_string()[..8].to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// 純粋 (窓側): `--send` の宛先のペイン。ちょうど 1 タブのときだけ。
pub fn pick_send_pane(session: Uuid, panes: &[(usize, PaneId, Uuid)]) -> Result<PaneId, String> {
    match pick_session_pane(&[session], panes) {
        SessionPick::One { pane, .. } => Ok(pane),
        SessionPick::NoTab => Err(format!(
            "セッション {} のタブはこの窓にありません",
            short_ids(&[session])
        )),
        SessionPick::ManyTabs(n) => Err(format!(
            "セッション {} のタブがこの窓に {n} 個あります (どれか決められません)",
            short_ids(&[session])
        )),
    }
}

/// 閉じる予約を受け付けたときの返事。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseReply {
    /// 何秒後に閉じるか (実際は 2 秒 tick の粒度で、最大 2 秒遅れる)。
    pub after_secs: u64,
    /// 閉じるタブの表示名。
    pub tab_title: String,
    /// セッションで決めたときの、一致したセッション (v0.1.55 から)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Uuid>,
    /// 閉じるタブのペイン (v0.1.55 から)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<PaneId>,
}

/// 開かなかった理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    /// その窓ですでに開いている (開き待ちを含む)。
    AlreadyOpen,
    /// その窓のフォルダに会話ログが無い (開いてもすぐ終わる)。
    NoSessionLog,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    pub session_id: Uuid,
    pub reason: SkipReason,
}

/// 窓側の返事 (`.done` の中身)。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Reply {
    #[serde(default)]
    pub accepted: Vec<Uuid>,
    #[serde(default)]
    pub skipped: Vec<Skipped>,
    /// 依頼そのものが読めなかった (壊れた JSON など)・閉じられなかった (理由つき)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// `--close` を受け付けた。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close: Option<CloseReply>,
    /// `--send` で送った (v0.1.70 から)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send: Option<SendReply>,
    /// `--list` の答え (v0.1.70 から)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tabs: Option<Vec<TabInfo>>,
    /// `--parent` を受け付けた (v0.1.71 から)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ParentReply>,
}

impl Reply {
    /// 頼んだセッションがすべて「その窓のタブにある (開いた／開いていた)」か。
    /// 送る側の終了コードに使う。
    pub fn all_present(&self) -> bool {
        self.error.is_none()
            && self
                .skipped
                .iter()
                .all(|s| s.reason == SkipReason::AlreadyOpen)
    }
}

/// 窓側が拾った依頼 1 件。
#[derive(Debug)]
pub struct Incoming {
    /// 返事を書く先 (`<依頼と同名>.done`)。
    pub reply_path: PathBuf,
    /// 読めなかった依頼は理由つきの Err (送る側へそのまま返す)。
    pub request: Result<Request, String>,
}

/// 依頼フォルダの根 (`<data_dir>/ccnest/requests`)。
pub fn requests_root() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("ccnest").join("requests"))
}

/// pid ごとの依頼フォルダ。
pub fn inbox_dir(root: &Path, pid: u32) -> PathBuf {
    root.join(pid.to_string())
}

/// 純粋: 宛先の pid。`--to` が最優先、無ければ環境変数 [`PID_ENV`] の値。
pub fn resolve_target(to: Option<u32>, env: Option<&str>) -> Result<u32> {
    if let Some(pid) = to {
        return Ok(pid);
    }
    let raw = env.map(str::trim).filter(|v| !v.is_empty()).ok_or_else(|| {
        anyhow!(
            "宛先の ccnest が分かりません。ccnest のタブの中から実行するか、--to <pid> を付けてください"
        )
    })?;
    raw.parse::<u32>()
        .map_err(|e| anyhow!("{PID_ENV} が pid ではありません ({raw:?}): {e}"))
}

/// 純粋: `--close` の宛先 (窓の pid, ペイン id)。環境変数 [`PID_ENV`] と
/// [`PANE_ENV`] の両方が要る (`--to` は無い＝別の窓のペイン id と取り違えない)。
/// 片方でも無いのは、v0.1.51 より前の窓／ccnest の外から打たれた場合。
pub fn resolve_close_target(
    pid_env: Option<&str>,
    pane_env: Option<&str>,
) -> Result<(u32, PaneId)> {
    let present = |v: Option<&str>| {
        v.map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let (Some(pid), Some(pane)) = (present(pid_env), present(pane_env)) else {
        return Err(anyhow!(
            "このペインには目印 ({PANE_ENV}) がありません。ccnest v0.1.51 以降で開いた窓のタブの中から打ってください (それより古い窓は開き直してください)"
        ));
    };
    let pid = pid
        .parse::<u32>()
        .map_err(|e| anyhow!("{PID_ENV} が pid ではありません ({pid:?}): {e}"))?;
    let pane = pane
        .parse::<PaneId>()
        .map_err(|e| anyhow!("{PANE_ENV} がペイン id ではありません ({pane:?}): {e}"))?;
    Ok((pid, pane))
}

/// 純粋 (送る側): `--close` の依頼を組む。セッションの候補 (`--session` か、親を
/// たどって拾ったもの) があればセッションで決める依頼 (`pane` は送らない)、無ければ
/// 今までどおり [`PANE_ENV`] で決める依頼。宛先の窓はどちらも [`PID_ENV`]。
pub fn close_request(
    pid_env: Option<&str>,
    pane_env: Option<&str>,
    sessions: Vec<Uuid>,
    after_secs: u64,
) -> Result<(u32, CloseRequest)> {
    if sessions.is_empty() {
        let (pid, pane) = resolve_close_target(pid_env, pane_env)?;
        return Ok((
            pid,
            CloseRequest {
                pane: Some(pane),
                sessions,
                after_secs,
            },
        ));
    }
    let pid = pid_env
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            anyhow!(
                "宛先の窓の目印 ({PID_ENV}) がありません。ccnest の窓のタブの中 (またはそこから移った裏のジョブ) から打ってください"
            )
        })?;
    let pid = pid
        .parse::<u32>()
        .map_err(|e| anyhow!("{PID_ENV} が pid ではありません ({pid:?}): {e}"))?;
    Ok((
        pid,
        CloseRequest {
            pane: None,
            sessions,
            after_secs,
        },
    ))
}

/// 窓側が決めた「閉じるタブ」。`pane` はそのタブのペイン (予約はペインで持つ)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClosePick {
    pub pane: PaneId,
    /// セッションで決めたときの、一致したセッション。ペインで決めたら None。
    pub session: Option<Uuid>,
}

/// 純粋 (窓側): 閉じるタブを決める。`panes` は窓の全ペインの (タブ番号, ペイン id,
/// セッション id)。
/// - セッションの候補があるとき: 候補のどれかを持つタブが**ちょうど 1 つ**ならそのタブ
///   (`pane` が別のペインを指していても見ない)。0 個・2 個以上は断る (何も閉じない)。
/// - 候補が無いとき: `pane` (ペインがあるかは後の [`check_close`] が見る)。
pub fn pick_close_pane(
    close: &CloseRequest,
    panes: &[(usize, PaneId, Uuid)],
) -> Result<ClosePick, String> {
    if close.sessions.is_empty() {
        return close
            .pane
            .map(|pane| ClosePick {
                pane,
                session: None,
            })
            .ok_or_else(|| "閉じるタブの目印 (セッションもペインも) がありません".to_string());
    }
    match pick_session_pane(&close.sessions, panes) {
        SessionPick::One { pane, session } => Ok(ClosePick {
            pane,
            session: Some(session),
        }),
        SessionPick::NoTab => Err(format!(
            "セッション {} のタブはこの窓にありません (何も閉じません)",
            short_ids(&close.sessions)
        )),
        SessionPick::ManyTabs(n) => Err(format!(
            "セッション {} のタブがこの窓に {n} 個あります (どれか決められないので何も閉じません)",
            short_ids(&close.sessions)
        )),
    }
}

/// 純粋 (窓側): 閉じる予約を受け付けてよいか。`pane_exists` はそのペインが窓に
/// あるか、`tab_count` は窓のタブ数、`parent` はそのタブが Orchestrator か。最後の 1 タブは
/// 閉じない (閉じると ccnest 自体が終わる)。Orchestrator のタブも閉じない (v0.1.81・先に
/// 印を外す)。理由は「ペイン無し → 最後のタブ → Orchestrator」の順に見る。
pub fn check_close(pane_exists: bool, tab_count: usize, parent: bool) -> Result<(), String> {
    if !pane_exists {
        return Err(
            "そのペインはこの窓にありません (すでに閉じたか、別の窓のペインです)".to_string(),
        );
    }
    if tab_count <= 1 {
        return Err("この窓の最後のタブです (閉じると ccnest が終わるので閉じません)".to_string());
    }
    if let Some(why) = crate::tab_parent::refuses_close(parent, true) {
        return Err(why.to_string());
    }
    Ok(())
}

/// 純粋 (窓側): 閉じる予約を積む。同じペインへの 2 回目は期限を置き換える (後の指定が勝つ)。
pub fn schedule_close(pending: &mut Vec<(PaneId, Instant)>, pane: PaneId, due: Instant) {
    match pending.iter_mut().find(|(p, _)| *p == pane) {
        Some(entry) => entry.1 = due,
        None => pending.push((pane, due)),
    }
}

/// 純粋 (窓側): 期限が来た予約を `pending` から取り出して返す。
pub fn take_due_closes(pending: &mut Vec<(PaneId, Instant)>, now: Instant) -> Vec<PaneId> {
    let (due, rest): (Vec<_>, Vec<_>) = pending.drain(..).partition(|(_, at)| *at <= now);
    *pending = rest;
    due.into_iter().map(|(p, _)| p).collect()
}

/// 純粋: 依頼されたセッションを「開く」と「開かない (理由つき)」に分ける。
/// `open` はその窓で開いている／開き待ちのセッション、`has_log` は会話ログの有無。
/// 同じ依頼の中の重複は 2 つ目以降を `AlreadyOpen` にする。
pub fn plan_requests(
    specs: Vec<ResumeSpec>,
    open: &HashSet<Uuid>,
    has_log: impl Fn(&Uuid) -> bool,
) -> (Vec<ResumeSpec>, Vec<Skipped>) {
    let mut seen = open.clone();
    let mut accepted = Vec::new();
    let mut skipped = Vec::new();
    for spec in specs {
        let reason = if seen.contains(&spec.session_id) {
            Some(SkipReason::AlreadyOpen)
        } else if !has_log(&spec.session_id) {
            Some(SkipReason::NoSessionLog)
        } else {
            None
        };
        match reason {
            Some(reason) => skipped.push(Skipped {
                session_id: spec.session_id,
                reason,
            }),
            None => {
                seen.insert(spec.session_id);
                accepted.push(spec);
            }
        }
    }
    (accepted, skipped)
}

/// 依頼フォルダの `*.json` を名前順 (= 届いた順) に読み、依頼ファイルを消して返す。
/// 書きかけ (`.json.tmp`) は読まない。古い `.done` もここで片付ける。
pub fn take_requests(dir: &Path) -> Vec<Incoming> {
    take_requests_with(dir, STALE_REPLY)
}

fn take_requests_with(dir: &Path, stale_reply: Duration) -> Vec<Incoming> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut requests: Vec<PathBuf> = Vec::new();
    for path in entries.flatten().map(|e| e.path()) {
        match path.extension().and_then(|e| e.to_str()) {
            Some("json") => requests.push(path),
            Some("done") => {
                let age = fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok());
                if age.is_some_and(|a| a >= stale_reply) {
                    let _ = fs::remove_file(&path);
                }
            }
            _ => {}
        }
    }
    requests.sort();
    requests
        .into_iter()
        .map(|path| {
            let request = fs::read_to_string(&path)
                .map_err(|e| format!("依頼を読めません: {e}"))
                .and_then(|text| {
                    serde_json::from_str::<Request>(&text)
                        .map_err(|e| format!("依頼の形式が違います: {e}"))
                });
            // 読めても読めなくても消す (壊れた依頼を毎 tick 読み直さない)。
            let _ = fs::remove_file(&path);
            Incoming {
                reply_path: path.with_extension("done"),
                request,
            }
        })
        .collect()
}

/// 返事を書く (`.tmp` → rename。送る側に書きかけを読ませない)。
pub fn write_reply(path: &Path, reply: &Reply) -> Result<()> {
    let tmp = path.with_extension("done.tmp");
    fs::write(&tmp, serde_json::to_vec(reply)?)
        .with_context(|| format!("write {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("rename to {}", path.display()))
}

/// 送る側: 依頼を置いて返事を待つ。`dir` が無い (その pid の ccnest が動いて
/// いない／この機能より前の版) なら即エラー。`timeout` までに返事が無ければ
/// 依頼を回収してエラー。
pub fn send(dir: &Path, specs: &[ResumeSpec], timeout: Duration) -> Result<Reply> {
    send_request(
        dir,
        &Request {
            resumes: specs.to_vec(),
            ..Request::default()
        },
        timeout,
    )
}

/// [`send`] の本体。依頼 1 件 (タブを足す／閉じる) を置いて返事を待つ。
pub fn send_request(dir: &Path, request_body: &Request, timeout: Duration) -> Result<Reply> {
    if !dir.is_dir() {
        return Err(anyhow!(
            "宛先の ccnest が見つかりません (動いていないか、--add に対応していない古い版です): {}",
            dir.display()
        ));
    }
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    // 名前順 = 届いた順になるよう、先頭をゼロ埋めの時刻にする。
    let stem = format!(
        "{millis:013}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let request = dir.join(format!("{stem}.json"));
    let tmp = dir.join(format!("{stem}.json.tmp"));
    let done = dir.join(format!("{stem}.done"));
    let body = serde_json::to_vec(request_body)?;
    fs::write(&tmp, body).with_context(|| format!("write {}", tmp.display()))?;
    fs::rename(&tmp, &request).with_context(|| format!("rename to {}", request.display()))?;

    let started = Instant::now();
    loop {
        if let Ok(text) = fs::read_to_string(&done) {
            let _ = fs::remove_file(&done);
            return serde_json::from_str(&text).context("ccnest からの返事を読めません");
        }
        if started.elapsed() >= timeout {
            // 置きっぱなしにしない (後から開かれて驚かせない)。
            let _ = fs::remove_file(&request);
            let _ = fs::remove_file(&done);
            return Err(anyhow!(
                "ccnest から {} 秒以内に返事がありませんでした (依頼は取り消しました)",
                timeout.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// 送る側の表示 (1 行目が要約、以降 1 セッション 1 行)。
pub fn format_reply(pid: u32, specs: &[ResumeSpec], reply: &Reply) -> String {
    let title_of = |id: &Uuid| {
        specs
            .iter()
            .find(|s| s.session_id == *id)
            .and_then(|s| s.title.clone())
    };
    let mut out = match &reply.error {
        Some(e) => format!("ccnest {pid}: 依頼を受け付けられませんでした: {e}"),
        None => format!(
            "ccnest {pid} にタブを追加します: {} 件 (2 秒ごとに 1 つずつ開きます)",
            reply.accepted.len()
        ),
    };
    for id in &reply.accepted {
        match title_of(id) {
            Some(t) => out.push_str(&format!("\n  開く      {id}  {t}")),
            None => out.push_str(&format!("\n  開く      {id}")),
        }
    }
    for s in &reply.skipped {
        let why = match s.reason {
            SkipReason::AlreadyOpen => "すでに開いています",
            SkipReason::NoSessionLog => "この窓のフォルダに会話ログがありません",
        };
        out.push_str(&format!("\n  スキップ  {}  ({why})", s.session_id));
    }
    out
}

/// `--close` の返事の表示。受け付けたら 1 行 (どのタブを・何で決めて・何秒後に)、
/// 断られたら理由 (Err 側で返す)。`request` は送った依頼。
pub fn format_close_reply(pid: u32, request: &CloseRequest, reply: &Reply) -> Result<String> {
    if let Some(e) = &reply.error {
        // v0.1.54 以前の窓は、セッションで決める依頼 (pane なし) を読めずに断る。
        if !request.sessions.is_empty() && e.contains("missing field `pane`") {
            return Err(anyhow!(
                "ccnest {pid}: この窓は v0.1.55 より前の古い版で、セッションでタブを決める --close を読めません (何も閉じていません)。窓を開き直してから打ってください"
            ));
        }
        return Err(anyhow!("ccnest {pid}: タブを閉じられません: {e}"));
    }
    let Some(close) = &reply.close else {
        return Err(anyhow!(
            "ccnest {pid}: 返事に閉じる予約がありません (--close に対応していない古い版かもしれません)"
        ));
    };
    let by = match (close.session, request.pane) {
        (Some(sid), _) => format!("セッション {} で決定", &sid.to_string()[..8]),
        (None, Some(pane)) => format!("ペイン {} で決定", close.pane.unwrap_or(pane)),
        (None, None) => "決め方不明".to_string(),
    };
    Ok(format!(
        "ccnest {pid}: タブ「{}」を {} 秒後に閉じます ({by}・Ctrl+Shift+T で開き直せます)",
        close.tab_title, close.after_secs
    ))
}

/// 古い窓が `send` / `list` (v0.1.70 より前) や `parent` (v0.1.71 より前) の依頼に返す
/// 返事か: `send` も `tabs` も `close` も `parent` も無く、断りも無い (空の足す依頼として読んだ)。
fn old_window_reply(reply: &Reply) -> bool {
    reply.error.is_none()
        && reply.send.is_none()
        && reply.tabs.is_none()
        && reply.close.is_none()
        && reply.parent.is_none()
}

/// `--send` の返事の表示。送れたら 1 行 (どのタブへ・何文字・状態)、断られたら理由
/// (Err 側で返す)。
pub fn format_send_reply(pid: u32, reply: &Reply) -> Result<String> {
    if let Some(e) = &reply.error {
        return Err(anyhow!(
            "ccnest {pid}: 送れません: {e} (何も送っていません)"
        ));
    }
    let Some(send) = &reply.send else {
        if old_window_reply(reply) {
            return Err(anyhow!(
                "ccnest {pid}: この窓は古い版で --send／--list を読めません。窓を開き直してください (何も送っていません)"
            ));
        }
        return Err(anyhow!(
            "ccnest {pid}: 返事に送信の結果がありません (何も送っていません)"
        ));
    };
    let mut line = format!(
        "ccnest {pid}: タブ「{}」へ送信しました ({} 文字・セッション {}・状態: {})",
        send.tab_title,
        send.chars,
        &send.session.to_string()[..8],
        send.status.label()
    );
    if send.status.working() {
        line.push_str("・実行中なので、今の作業のあとに読まれます");
    }
    Ok(line)
}

/// `--list` の返事の表示: タブの JSON の配列 (整形・ASCII だけ＝日本語は `\uXXXX`。
/// `--closed-windows` と同じ流儀)。断られた・古い窓は Err。
pub fn format_list_reply(pid: u32, reply: &Reply) -> Result<String> {
    if let Some(e) = &reply.error {
        return Err(anyhow!("ccnest {pid}: 一覧を取れません: {e}"));
    }
    let Some(tabs) = &reply.tabs else {
        return Err(anyhow!(
            "ccnest {pid}: この窓は古い版で --send／--list を読めません。窓を開き直してください"
        ));
    };
    Ok(crate::restore::ascii_json(&serde_json::to_string_pretty(
        tabs,
    )?))
}

/// 送った記録 (`sends.log`) の置き場を変える環境変数 (E2E 用)。
pub const SENDS_LOG_ENV: &str = "CCNEST_SENDS_LOG";

/// 送った記録の置き場: [`SENDS_LOG_ENV`] → `<data_dir>/ccnest/sends.log`。
pub fn sends_log_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(SENDS_LOG_ENV).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    Some(dirs::data_dir()?.join("ccnest").join("sends.log"))
}

/// 記録に残す文の先頭の文字数。
pub const SENDS_LOG_HEAD_CHARS: usize = 80;

/// 純粋: 送った記録の 1 行 (タブ区切り: 時刻・タブ名・セッション id・文字数・文の
/// 先頭 80 字)。タブ名と文の先頭は、改行・タブを含む空白の並びを 1 つの空白に畳む。
pub fn sends_log_line(time: &str, tab_title: &str, session: Uuid, text: &str) -> String {
    let fold = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let head: String = fold(text).chars().take(SENDS_LOG_HEAD_CHARS).collect();
    format!(
        "{time}\t{}\t{session}\t{}\t{head}\n",
        fold(tab_title),
        text.chars().count()
    )
}

/// 送った記録を 1 行足す (フォルダが無ければ作る)。書けなくても送信は止めない。
pub fn append_sends_log(path: &Path, line: &str) -> Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("open {}", path.display()))?;
    f.write_all(line.as_bytes())
        .with_context(|| format!("write {}", path.display()))
}

/// その pid のプロセスが動いているか。Windows 以外は調べず true
/// (片付けをしないだけで、動作は変わらない)。
pub fn pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        };
        // SAFETY: OpenProcess は失敗時 0 を返す。得たハンドルは必ず CloseHandle する。
        // 待ち時間 0 の WaitForSingleObject は「終了済みか」を見るだけで待たない。
        unsafe {
            let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if handle == 0 {
                // いない pid は開けない。権限で開けないだけの他人のプロセスも
                // 「自分の ccnest ではない」ので false でよい。
                return false;
            }
            let alive = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
            CloseHandle(handle);
            alive
        }
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        true
    }
}

/// 窓側の依頼フォルダ。Drop で消す。
#[derive(Debug)]
pub struct Inbox {
    dir: PathBuf,
}

impl Inbox {
    /// `root/<pid>/` を空で作る。ついでに、もう動いていない pid のフォルダを消す
    /// (窓を × で閉じると Drop が走らず残るため)。
    pub fn open(root: &Path, pid: u32, alive: impl Fn(u32) -> bool) -> Result<Self> {
        fs::create_dir_all(root).with_context(|| format!("create {}", root.display()))?;
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                let other = entry.file_name().to_string_lossy().parse::<u32>().ok();
                if other.is_some_and(|p| p != pid && !alive(p)) {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
        let dir = inbox_dir(root, pid);
        // pid の使い回しで前の持ち主の依頼が残っていたら捨てる。
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        Ok(Self { dir })
    }

    /// この ccnest 自身の依頼フォルダ。作れなければ None (機能が無効になるだけ)。
    pub fn open_own() -> Option<Self> {
        let root = requests_root()?;
        Self::open(&root, std::process::id(), pid_alive).ok()
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const A: &str = "7f460491-997d-48bd-9118-497e59f4bc95";
    const B: &str = "d86c5a88-97f6-4d96-a6c1-5433ec41d932";
    const C: &str = "0b0c3f0e-6a55-4b61-9d0a-2f1f3b8f7a11";
    const D: &str = "1e2d3c4b-5a69-4788-97a6-b5c4d3e2f1a0";

    fn id(s: &str) -> Uuid {
        Uuid::parse_str(s).unwrap()
    }

    fn spec(s: &str, title: Option<&str>) -> ResumeSpec {
        ResumeSpec {
            session_id: id(s),
            title: title.map(str::to_string),
            prompt: None,
            permission_mode: None,
            model: None,
        }
    }

    /// 宛先は --to が最優先。無ければ CCNEST_PID。どちらも無い／数字でないはエラー。
    #[test]
    fn resolve_target_prefers_to_then_env() {
        assert_eq!(resolve_target(Some(10), Some("20")).unwrap(), 10);
        assert_eq!(resolve_target(None, Some(" 20 ")).unwrap(), 20);
        assert!(resolve_target(None, None).is_err());
        assert!(resolve_target(None, Some("")).is_err());
        assert!(resolve_target(None, Some("abc")).is_err());
    }

    /// 開く／すでに開いている／会話ログが無い、の 3 分岐。
    #[test]
    fn plan_requests_splits_three_ways() {
        let open: HashSet<Uuid> = [id(B)].into_iter().collect();
        let (accepted, skipped) = plan_requests(
            vec![spec(A, Some("a")), spec(B, None), spec(C, None)],
            &open,
            |u| *u != id(C),
        );
        assert_eq!(accepted, vec![spec(A, Some("a"))]);
        assert_eq!(
            skipped,
            vec![
                Skipped {
                    session_id: id(B),
                    reason: SkipReason::AlreadyOpen
                },
                Skipped {
                    session_id: id(C),
                    reason: SkipReason::NoSessionLog
                },
            ]
        );
    }

    /// 同じ依頼の中で同じセッションを 2 回頼まれたら、開くのは 1 回だけ。
    #[test]
    fn plan_requests_dedupes_within_one_request() {
        let (accepted, skipped) =
            plan_requests(vec![spec(A, None), spec(A, None)], &HashSet::new(), |_| {
                true
            });
        assert_eq!(accepted, vec![spec(A, None)]);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].reason, SkipReason::AlreadyOpen);
    }

    /// 開いていて、かつ会話ログも無いなら「すでに開いている」を先に返す。
    #[test]
    fn plan_requests_already_open_wins_over_missing_log() {
        let open: HashSet<Uuid> = [id(A)].into_iter().collect();
        let (accepted, skipped) = plan_requests(vec![spec(A, None)], &open, |_| false);
        assert!(accepted.is_empty());
        assert_eq!(skipped[0].reason, SkipReason::AlreadyOpen);
    }

    #[test]
    fn reply_all_present() {
        let mut r = Reply {
            accepted: vec![id(A)],
            ..Reply::default()
        };
        assert!(r.all_present());
        r.skipped.push(Skipped {
            session_id: id(B),
            reason: SkipReason::AlreadyOpen,
        });
        assert!(r.all_present(), "すでに開いているのは成功扱い");
        r.skipped.push(Skipped {
            session_id: id(C),
            reason: SkipReason::NoSessionLog,
        });
        assert!(!r.all_present());
        let broken = Reply {
            error: Some("x".to_string()),
            ..Reply::default()
        };
        assert!(!broken.all_present());
    }

    /// 依頼は名前順に読まれて消える。書きかけ (.tmp) は読まず、残す。
    #[test]
    fn take_requests_reads_json_in_order_and_skips_tmp() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let req = |s: &str| {
            serde_json::to_string(&Request {
                resumes: vec![spec(s, None)],
                ..Request::default()
            })
            .unwrap()
        };
        fs::write(d.join("0002-1-0.json"), req(B)).unwrap();
        fs::write(d.join("0001-1-0.json"), req(A)).unwrap();
        fs::write(d.join("0003-1-0.json.tmp"), req(C)).unwrap();

        let got = take_requests(d);
        assert_eq!(got.len(), 2);
        assert_eq!(
            got[0].request.as_ref().unwrap().resumes[0].session_id,
            id(A)
        );
        assert_eq!(
            got[1].request.as_ref().unwrap().resumes[0].session_id,
            id(B)
        );
        assert_eq!(got[0].reply_path, d.join("0001-1-0.done"));
        assert!(!d.join("0001-1-0.json").exists(), "読んだ依頼は消す");
        assert!(!d.join("0002-1-0.json").exists());
        assert!(d.join("0003-1-0.json.tmp").exists(), "書きかけは触らない");
        assert!(take_requests(d).is_empty(), "2 回目は空");
    }

    /// 壊れた依頼は Err で返して消す (毎 tick 読み直さない)。
    #[test]
    fn take_requests_reports_broken_json_and_removes_it() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        fs::write(d.join("0001-1-0.json"), "{not json").unwrap();
        let got = take_requests(d);
        assert_eq!(got.len(), 1);
        assert!(got[0].request.is_err());
        assert!(!d.join("0001-1-0.json").exists());
    }

    /// 無いフォルダは空 (窓側はフォルダを作れなくても落ちない)。
    #[test]
    fn take_requests_on_missing_dir_is_empty() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(take_requests(&tmp.path().join("nope")).is_empty());
    }

    /// 受け取られなかった古い .done は片付ける。新しい .done は残す。
    #[test]
    fn take_requests_removes_stale_replies_only() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        fs::write(d.join("0001-1-0.done"), "{}").unwrap();
        assert!(take_requests_with(d, Duration::from_secs(3600)).is_empty());
        assert!(d.join("0001-1-0.done").exists());
        assert!(take_requests_with(d, Duration::ZERO).is_empty());
        assert!(!d.join("0001-1-0.done").exists());
    }

    /// 送る → 窓側が拾って返事 → 送る側が返事を受け取り、フォルダは空に戻る。
    #[test]
    fn send_round_trips_with_a_polling_server() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().to_path_buf();
        let server_dir = d.clone();
        let server = std::thread::spawn(move || {
            for _ in 0..200 {
                if let Some(inc) = take_requests(&server_dir).into_iter().next() {
                    let req = inc.request.unwrap();
                    let reply = Reply {
                        accepted: req.resumes.iter().map(|r| r.session_id).collect(),
                        ..Reply::default()
                    };
                    write_reply(&inc.reply_path, &reply).unwrap();
                    return req;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("server saw no request");
        });
        let specs = [spec(A, Some("日本語 タブ")), spec(B, None)];
        let reply = send(&d, &specs, Duration::from_secs(5)).unwrap();
        let seen = server.join().unwrap();
        assert_eq!(seen.resumes, specs, "タブ名ごと届く");
        assert_eq!(reply.accepted, vec![id(A), id(B)]);
        assert_eq!(fs::read_dir(&d).unwrap().count(), 0, "後始末して空に戻る");
    }

    /// 依頼フォルダが無い = その pid の ccnest が動いていない → 即エラー。
    #[test]
    fn send_fails_fast_without_inbox() {
        let tmp = tempfile::tempdir().unwrap();
        let started = std::time::Instant::now();
        let err = send(
            &tmp.path().join("4242"),
            &[spec(A, None)],
            Duration::from_secs(5),
        );
        assert!(err.is_err());
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    /// 返事が来なければ依頼を回収してエラー (置きっぱなしにしない)。
    #[test]
    fn send_times_out_and_withdraws_the_request() {
        let tmp = tempfile::tempdir().unwrap();
        let err = send(tmp.path(), &[spec(A, None)], Duration::from_millis(200));
        assert!(err.is_err());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    /// 起動時: 動いていない pid のフォルダを消し、自分のフォルダは空で作り直す。
    /// 終了時 (Drop): 自分のフォルダを消す。
    #[test]
    fn inbox_open_prunes_dead_pids_and_drop_removes_own() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("requests");
        fs::create_dir_all(root.join("111")).unwrap(); // 死んでいる
        fs::create_dir_all(root.join("222")).unwrap(); // 生きている
        fs::create_dir_all(root.join("not-a-pid")).unwrap(); // 触らない
        fs::create_dir_all(root.join("333")).unwrap(); // 自分 (pid 再利用の残り)
        fs::write(root.join("333").join("old.json"), "{}").unwrap();

        let inbox = Inbox::open(&root, 333, |pid| pid == 222).unwrap();
        assert_eq!(inbox.dir(), inbox_dir(&root, 333));
        assert!(!root.join("111").exists());
        assert!(root.join("222").exists());
        assert!(root.join("not-a-pid").exists());
        assert!(root.join("333").is_dir());
        assert_eq!(fs::read_dir(root.join("333")).unwrap().count(), 0);

        drop(inbox);
        assert!(!root.join("333").exists());
    }

    /// 根のフォルダが無くても作る (初回起動)。
    #[test]
    fn inbox_open_creates_missing_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("a").join("requests");
        let inbox = Inbox::open(&root, 7, |_| true).unwrap();
        assert!(inbox.dir().is_dir());
    }

    #[test]
    fn pid_alive_knows_this_process() {
        assert!(pid_alive(std::process::id()));
    }

    /// Windows では、いない pid を「動いていない」と判定できる。
    #[cfg(windows)]
    #[test]
    fn pid_alive_is_false_for_an_exited_process() {
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "exit", "0"])
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!pid_alive(pid));
    }

    /// 表示: 1 行目に件数、開いたタブはタブ名つき、開かなかったものは理由つき。
    #[test]
    fn format_reply_lists_each_session() {
        let specs = [spec(A, Some("v4.25")), spec(B, None), spec(C, None)];
        let reply = Reply {
            accepted: vec![id(A)],
            skipped: vec![
                Skipped {
                    session_id: id(B),
                    reason: SkipReason::AlreadyOpen,
                },
                Skipped {
                    session_id: id(C),
                    reason: SkipReason::NoSessionLog,
                },
            ],
            ..Reply::default()
        };
        let text = format_reply(15416, &specs, &reply);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].contains("15416") && lines[0].contains("1 件"));
        assert!(lines[1].contains(A) && lines[1].contains("v4.25"));
        assert!(lines[2].contains(B) && lines[2].contains("すでに開いています"));
        assert!(lines[3].contains(C) && lines[3].contains("会話ログがありません"));
    }

    /// `--close` の宛先は環境変数 2 つの組。どちらか欠ける・数字でないはエラーで、
    /// 欠けたときのメッセージは「目印」と版を伝える。
    #[test]
    fn resolve_close_target_needs_both_envs() {
        assert_eq!(
            resolve_close_target(Some("100"), Some("7")).unwrap(),
            (100, 7)
        );
        assert_eq!(
            resolve_close_target(Some(" 100 "), Some(" 7 ")).unwrap(),
            (100, 7)
        );
        for (pid, pane) in [
            (None, None),
            (Some("100"), None),
            (None, Some("7")),
            (Some("100"), Some("")),
            (Some(""), Some("7")),
        ] {
            let msg = resolve_close_target(pid, pane).unwrap_err().to_string();
            assert!(msg.contains("目印") && msg.contains("v0.1.51"), "{msg}");
        }
        assert!(resolve_close_target(Some("abc"), Some("7")).is_err());
        assert!(resolve_close_target(Some("100"), Some("x")).is_err());
        assert!(resolve_close_target(Some("100"), Some("-1")).is_err());
    }

    /// 窓側の判定: ペインが無い・最後の 1 タブ・Orchestrator のタブ (v0.1.81) は断る。
    #[test]
    fn check_close_refuses_unknown_pane_and_last_tab() {
        assert!(check_close(true, 2, false).is_ok());
        assert!(check_close(false, 3, false)
            .unwrap_err()
            .contains("この窓にありません"));
        assert!(check_close(true, 1, false)
            .unwrap_err()
            .contains("最後のタブ"));
        assert!(check_close(true, 0, false).is_err());
        // ペインが無いことを先に言う。
        assert!(check_close(false, 1, false)
            .unwrap_err()
            .contains("この窓にありません"));
        // Orchestrator のタブは閉じない。
        let e = check_close(true, 2, true).unwrap_err();
        assert!(e.contains("Orchestrator") && e.contains("外す"), "{e}");
        // 順番は「ペイン無し → 最後のタブ → Orchestrator」。
        assert!(check_close(true, 1, true)
            .unwrap_err()
            .contains("最後のタブ"));
        assert!(check_close(false, 2, true)
            .unwrap_err()
            .contains("この窓にありません"));
    }

    /// 予約: 同じペインへの 2 回目は期限を置き換える (後の指定が勝つ)。
    #[test]
    fn schedule_close_replaces_the_deadline_for_the_same_pane() {
        let t0 = Instant::now();
        let mut pending = Vec::new();
        schedule_close(&mut pending, 3, t0 + Duration::from_secs(8));
        schedule_close(&mut pending, 4, t0 + Duration::from_secs(5));
        schedule_close(&mut pending, 3, t0 + Duration::from_secs(2));
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[0], (3, t0 + Duration::from_secs(2)));
    }

    /// 期限が来たものだけ取り出し、残りは残す。
    #[test]
    fn take_due_closes_returns_only_due_panes() {
        let t0 = Instant::now();
        let mut pending = vec![
            (1, t0 + Duration::from_secs(5)),
            (2, t0 + Duration::from_secs(1)),
            (3, t0 + Duration::from_secs(9)),
        ];
        assert!(take_due_closes(&mut pending, t0).is_empty());
        assert_eq!(pending.len(), 3);
        let due = take_due_closes(&mut pending, t0 + Duration::from_secs(5));
        assert_eq!(due, vec![1, 2]);
        assert_eq!(pending, vec![(3, t0 + Duration::from_secs(9))]);
    }

    fn by_pane(pane: PaneId, after_secs: u64) -> CloseRequest {
        CloseRequest {
            pane: Some(pane),
            sessions: Vec::new(),
            after_secs,
        }
    }

    fn by_sessions(ids: &[&str], after_secs: u64) -> CloseRequest {
        CloseRequest {
            pane: None,
            sessions: ids.iter().map(|s| id(s)).collect(),
            after_secs,
        }
    }

    fn reply_ok(title: &str, after_secs: u64) -> CloseReply {
        CloseReply {
            after_secs,
            tab_title: title.to_string(),
            session: None,
            pane: None,
        }
    }

    /// 閉じる依頼・返事の JSON は往復でき、足す依頼 (旧形式) も欠けた項目を既定値で読める。
    #[test]
    fn close_request_and_reply_json_round_trip() {
        for close in [by_pane(12, 5), by_sessions(&[A, B], 5)] {
            let req = Request {
                close: Some(close),
                ..Request::default()
            };
            let text = serde_json::to_string(&req).unwrap();
            assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), req);
        }
        // ペインで決める依頼の JSON は v0.1.51〜v0.1.54 と同じ形 (古い窓もそのまま読める)。
        let text = serde_json::to_string(&Request {
            close: Some(by_pane(12, 5)),
            ..Request::default()
        })
        .unwrap();
        assert_eq!(text, r#"{"resumes":[],"close":{"pane":12,"after_secs":5}}"#);
        // 旧形式 (resumes だけ) は close 無しで読める。
        let old: Request =
            serde_json::from_str(&format!(r#"{{"resumes":[{{"session_id":"{A}"}}]}}"#)).unwrap();
        assert_eq!(old.close, None);
        assert_eq!(old.resumes.len(), 1);
        // 足す依頼を JSON にしても close は出ない (古い窓へ余計な項目を送らない)。
        let add = serde_json::to_string(&Request {
            resumes: vec![spec(A, None)],
            ..Request::default()
        })
        .unwrap();
        assert!(!add.contains("close"));

        let reply = Reply {
            close: Some(CloseReply {
                session: Some(id(A)),
                pane: Some(3),
                ..reply_ok("Affilia P1", 5)
            }),
            ..Reply::default()
        };
        let back: Reply = serde_json::from_str(&serde_json::to_string(&reply).unwrap()).unwrap();
        assert_eq!(back, reply);
        // 古い窓の返事 (session / pane なし) も読める。
        let old: Reply = serde_json::from_str(
            r#"{"accepted":[],"skipped":[],"close":{"after_secs":5,"tab_title":"t"}}"#,
        )
        .unwrap();
        assert_eq!(old.close, Some(reply_ok("t", 5)));
    }

    /// 古い窓 (v0.1.51〜v0.1.54) の依頼の形。セッションで決める依頼はここで読めずに
    /// 断られる＝古い窓が `CCNEST_PANE` で別のタブを閉じることは無い。
    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct OldCloseRequest {
        pane: PaneId,
        after_secs: u64,
    }
    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct OldRequest {
        #[serde(default)]
        resumes: Vec<ResumeSpec>,
        #[serde(default)]
        close: Option<OldCloseRequest>,
    }

    #[test]
    fn old_windows_refuse_a_close_by_session() {
        let by_session = serde_json::to_string(&Request {
            close: Some(by_sessions(&[A], 5)),
            ..Request::default()
        })
        .unwrap();
        assert!(!by_session.contains("pane"), "{by_session}");
        let err = serde_json::from_str::<OldRequest>(&by_session).unwrap_err();
        assert!(err.to_string().contains("missing field `pane`"), "{err}");
        // ペインで決める依頼は古い窓でも今までどおり読める。
        let by_pane_json = serde_json::to_string(&Request {
            close: Some(by_pane(7, 5)),
            ..Request::default()
        })
        .unwrap();
        let old: OldRequest = serde_json::from_str(&by_pane_json).unwrap();
        assert_eq!(old.close.unwrap().pane, 7);
        // 古い窓が返す断りの文は「古い版・何も閉じていない」と言い換える。
        let refused = Reply {
            error: Some(format!("依頼の形式が違います: {err}")),
            ..Reply::default()
        };
        let msg = format_close_reply(16096, &by_sessions(&[A], 5), &refused)
            .unwrap_err()
            .to_string();
        assert!(
            msg.contains("古い版") && msg.contains("何も閉じていません"),
            "{msg}"
        );
    }

    /// 送る側: セッションの候補があればペインを送らない依頼、無ければペインの依頼。
    #[test]
    fn close_request_prefers_sessions_and_falls_back_to_the_pane() {
        let (pid, req) = close_request(Some("16096"), Some("7"), vec![id(A)], 5).unwrap();
        assert_eq!(pid, 16096);
        assert_eq!(req, by_sessions(&[A], 5), "古い CCNEST_PANE は送らない");
        let (pid, req) = close_request(Some("16096"), None, vec![id(A)], 5).unwrap();
        assert_eq!(
            (pid, req.pane),
            (16096, None),
            "セッションならペインは要らない"
        );
        let (_, req) = close_request(Some("16096"), Some("7"), Vec::new(), 3).unwrap();
        assert_eq!(req, by_pane(7, 3), "候補なし → ペイン");
        assert!(close_request(Some("16096"), None, Vec::new(), 3)
            .unwrap_err()
            .to_string()
            .contains("CCNEST_PANE"));
        assert!(close_request(None, Some("7"), vec![id(A)], 5)
            .unwrap_err()
            .to_string()
            .contains("CCNEST_PID"));
        assert!(close_request(Some("x"), None, vec![id(A)], 5).is_err());
    }

    /// 窓側の決め方: セッション一致 1 つ／0／2 つ以上・古いペイン番号・候補なし。
    #[test]
    fn pick_close_pane_by_session_or_pane() {
        // タブ 0: ペイン 1 (C)。タブ 1: ペイン 7 (A)。タブ 2: ペイン 9 (B)・10 (C2)。
        const C2: &str = "5d0c8f3e-2b1a-4c9d-8e7f-6a5b4c3d2e1f";
        let panes = [(0, 1, id(C)), (1, 7, id(A)), (2, 9, id(B)), (2, 10, id(C2))];
        // 一致 1 つ → そのタブ
        let pick = pick_close_pane(&by_sessions(&[B], 5), &panes).unwrap();
        assert_eq!(
            pick,
            ClosePick {
                pane: 9,
                session: Some(id(B))
            }
        );
        // 候補のうち 1 つだけ窓にある (裏のジョブ: 新しい id は窓に無く、元の id がある)
        let pick = pick_close_pane(&by_sessions(&[D, A], 5), &panes).unwrap();
        assert_eq!(
            pick,
            ClosePick {
                pane: 7,
                session: Some(id(A))
            }
        );
        // 古いペイン番号が別の生きているタブ (ペイン 7 = A) を指していても、セッションを信じる
        let mut stale = by_sessions(&[B], 5);
        stale.pane = Some(7);
        assert_eq!(pick_close_pane(&stale, &panes).unwrap().pane, 9);
        // 同じタブの 2 ペインが候補に合っても 1 タブ
        let pick = pick_close_pane(&by_sessions(&[B, C2], 5), &panes).unwrap();
        assert_eq!(pick.pane, 9);
        // 0 個 → 断る
        let e = pick_close_pane(&by_sessions(&[D], 5), &panes).unwrap_err();
        assert!(e.contains("ありません") && e.contains(&D[..8]), "{e}");
        // 2 タブ以上 → 断る
        let e = pick_close_pane(&by_sessions(&[A, B], 5), &panes).unwrap_err();
        assert!(e.contains("2 個"), "{e}");
        // 候補なし → ペイン (あるかどうかは check_close が見る)
        assert_eq!(
            pick_close_pane(&by_pane(7, 5), &panes).unwrap(),
            ClosePick {
                pane: 7,
                session: None
            }
        );
        assert_eq!(pick_close_pane(&by_pane(99, 5), &panes).unwrap().pane, 99);
        // どちらも無い依頼
        let empty = CloseRequest {
            pane: None,
            sessions: Vec::new(),
            after_secs: 5,
        };
        assert!(pick_close_pane(&empty, &panes).is_err());
    }

    /// 送る → 窓側が close 依頼を拾って返事 → 返事が届く (`send_request`)。
    #[test]
    fn send_request_round_trips_a_close_request() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().to_path_buf();
        let server_dir = d.clone();
        let server = std::thread::spawn(move || {
            for _ in 0..200 {
                if let Some(inc) = take_requests(&server_dir).into_iter().next() {
                    let req = inc.request.unwrap();
                    let close = req.close.unwrap();
                    let reply = Reply {
                        close: Some(reply_ok("t", close.after_secs)),
                        ..Reply::default()
                    };
                    write_reply(&inc.reply_path, &reply).unwrap();
                    return close;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("server saw no request");
        });
        let reply = send_request(
            &d,
            &Request {
                close: Some(by_sessions(&[A], 4)),
                ..Request::default()
            },
            Duration::from_secs(5),
        )
        .unwrap();
        let seen = server.join().unwrap();
        assert_eq!(seen, by_sessions(&[A], 4));
        assert_eq!(reply.close.unwrap().after_secs, 4);
        assert_eq!(fs::read_dir(&d).unwrap().count(), 0);
    }

    /// 返事の表示: 受け付けたら 1 行 (タブ名・決め方・秒数)、断られたら理由つきエラー。
    #[test]
    fn format_close_reply_shows_the_plan_or_the_refusal() {
        let ok = Reply {
            close: Some(CloseReply {
                session: Some(id(A)),
                pane: Some(9),
                ..reply_ok("Affilia P1", 10)
            }),
            ..Reply::default()
        };
        let text = format_close_reply(15416, &by_sessions(&[A], 10), &ok).unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(text.contains("15416") && text.contains("10 秒後") && text.contains("Affilia P1"));
        assert!(text.contains(&format!("セッション {}", &A[..8])), "{text}");
        assert!(text.contains("Ctrl+Shift+T"));
        // ペインで決めた (古い窓の返事でも依頼のペインを出す)
        let old = Reply {
            close: Some(reply_ok("x", 5)),
            ..Reply::default()
        };
        let text = format_close_reply(1, &by_pane(7, 5), &old).unwrap();
        assert!(text.contains("ペイン 7 で決定"), "{text}");
        let refused = Reply {
            error: Some("この窓の最後のタブです".to_string()),
            ..Reply::default()
        };
        assert!(format_close_reply(1, &by_pane(7, 5), &refused)
            .unwrap_err()
            .to_string()
            .contains("最後のタブ"));
        assert!(format_close_reply(1, &by_pane(7, 5), &Reply::default()).is_err());
        // v0.1.81: Orchestrator の断りも Err (exit 1) で、理由をそのまま見せる。
        let orchestrator = Reply {
            error: Some(check_close(true, 3, true).unwrap_err()),
            ..Reply::default()
        };
        let e = format_close_reply(1, &by_sessions(&[A], 0), &orchestrator)
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("タブを閉じられません") && e.contains("Orchestrator"),
            "{e}"
        );
    }

    /// 返事の JSON は欠けた項目を既定値で読める (版が違っても落ちない)。
    #[test]
    fn reply_json_tolerates_missing_fields() {
        let r: Reply = serde_json::from_str("{}").unwrap();
        assert_eq!(r, Reply::default());
        let s = serde_json::to_string(&Reply::default()).unwrap();
        assert!(!s.contains("error"));
        assert!(!s.contains("send") && !s.contains("tabs"), "{s}");
    }

    // ---- v0.1.70: --send / --list ----

    fn send_req(s: &str, text: &str) -> Request {
        Request {
            send: Some(SendRequest {
                session: id(s),
                text: text.to_string(),
            }),
            ..Request::default()
        }
    }

    fn tab_info(number: usize) -> TabInfo {
        TabInfo {
            number,
            title: "日本語のタブ".to_string(),
            group: None,
            held: false,
            parent: false,
            active: number == 1,
            panes: vec![
                PaneInfo {
                    session_id: id(A),
                    status: PaneState::Attention,
                    asleep: false,
                    sendable: true,
                    not_sendable: None,
                    cwd: None,
                    last_reply: None,
                    waiting: None,
                },
                PaneInfo {
                    session_id: id(B),
                    status: PaneState::Shell,
                    asleep: false,
                    sendable: false,
                    not_sendable: Some(NotSendable::Shell.code().to_string()),
                    cwd: None,
                    last_reply: None,
                    waiting: None,
                },
            ],
        }
    }

    // ---- v0.1.72: --list --last ----

    /// v0.1.71 の `--list` の 1 ペイン・1 タブの形 (出力が変わっていないことの物差し)。
    #[derive(Serialize)]
    struct V171PaneInfo {
        session_id: Uuid,
        status: PaneState,
        asleep: bool,
        sendable: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        not_sendable: Option<String>,
    }
    #[derive(Serialize)]
    struct V171TabInfo {
        number: usize,
        title: String,
        group: Option<String>,
        held: bool,
        parent: bool,
        active: bool,
        panes: Vec<V171PaneInfo>,
    }

    /// `--last` なしの `--list` の出力は v0.1.71 と 1 バイトも変わらない。
    #[test]
    fn list_without_last_prints_the_same_bytes_as_v171() {
        let tabs = vec![tab_info(1), tab_info(2)];
        let old: Vec<V171TabInfo> = tabs
            .iter()
            .map(|t| V171TabInfo {
                number: t.number,
                title: t.title.clone(),
                group: t.group.clone(),
                held: t.held,
                parent: t.parent,
                active: t.active,
                panes: t
                    .panes
                    .iter()
                    .map(|p| V171PaneInfo {
                        session_id: p.session_id,
                        status: p.status,
                        asleep: p.asleep,
                        sendable: p.sendable,
                        not_sendable: p.not_sendable.clone(),
                    })
                    .collect(),
            })
            .collect();
        let expected = crate::restore::ascii_json(&serde_json::to_string_pretty(&old).unwrap());
        let reply = Reply {
            tabs: Some(tabs),
            ..Reply::default()
        };
        assert_eq!(format_list_reply(7, &reply).unwrap(), expected);
    }

    /// `last` は頼んだときだけ JSON に出る。古い窓 (v0.1.70 / v0.1.71) は `last` を知らずに
    /// ふつうの `--list` として読む。
    #[test]
    fn last_request_json_and_old_windows() {
        let req = Request {
            list: true,
            last: true,
            ..Request::default()
        };
        let text = serde_json::to_string(&req).unwrap();
        assert_eq!(text, r#"{"resumes":[],"list":true,"last":true}"#);
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), req);
        let old: V170Request = serde_json::from_str(&text).unwrap();
        assert!(old.list && old.resumes.is_empty() && old.send.is_none());
        // 古い窓の返事 (cwd も last_reply も無い) も読める。
        let old_reply = r#"{"accepted":[],"skipped":[],"tabs":[{"number":1,"title":"t","group":null,"held":false,"parent":false,"active":true,"panes":[{"session_id":"7f460491-997d-48bd-9118-497e59f4bc95","status":"attention","asleep":false,"sendable":true}]}]}"#;
        let reply: Reply = serde_json::from_str(old_reply).unwrap();
        let pane = &reply.tabs.unwrap()[0].panes[0];
        assert!(pane.cwd.is_none() && pane.last_reply.is_none() && pane.waiting.is_none());
    }

    #[test]
    fn wants_last_reply_only_attention_and_awake() {
        assert!(wants_last_reply(PaneState::Attention, false));
        assert!(
            !wants_last_reply(PaneState::Attention, true),
            "保留で眠っている"
        );
        for s in [PaneState::Busy, PaneState::Background, PaneState::Shell] {
            assert!(!wants_last_reply(s, false), "{s:?}");
        }
    }

    fn pane(sid: &str, status: PaneState, asleep: bool, cwd: Option<&str>) -> PaneInfo {
        PaneInfo {
            session_id: id(sid),
            status,
            asleep,
            sendable: false,
            not_sendable: None,
            cwd: cwd.map(PathBuf::from),
            last_reply: None,
            waiting: None,
        }
    }

    /// 🟨 で起きているペインだけ読む・読めたら last_reply (末尾) と waiting (本文全体から)・
    /// 読めなければ何も付けない・cwd は全部外す。
    #[test]
    fn fill_last_replies_reads_only_attention_panes() {
        const C: &str = "0d0be5c2-3071-4259-9b93-a49d8a60a7cf";
        const D: &str = "110172ed-ad21-422c-9276-15af36f96a66";
        let mut tabs = vec![tab_info(1)];
        tabs[0].panes = vec![
            pane(A, PaneState::Attention, false, Some(r"C:\w")),
            pane(B, PaneState::Busy, false, Some(r"C:\w")),
            pane(C, PaneState::Attention, true, None),
            pane(D, PaneState::Attention, false, None),
        ];
        let long = format!(
            "{}\n\n▼ ゆうさんの判断待ち\n・A か B か\n・見本ができたら、色",
            "前置き".repeat(2000)
        );
        let calls = std::cell::RefCell::new(Vec::new());
        fill_last_replies(&mut tabs, |sid, cwd| {
            calls
                .borrow_mut()
                .push((*sid, cwd.map(|p| p.display().to_string())));
            (*sid == id(A)).then(|| long.clone())
        });
        assert_eq!(
            calls.into_inner(),
            vec![(id(A), Some(r"C:\w".to_string())), (id(D), None)],
            "読むのは起きている 🟨 のペインだけ (cwd が無ければ None で)"
        );
        let p = &tabs[0].panes;
        let reply = p[0].last_reply.as_deref().unwrap();
        assert!(reply.starts_with('…') && reply.ends_with("・見本ができたら、色"));
        assert_eq!(
            reply.chars().count(),
            crate::claude::session::LAST_REPLY_MAX_CHARS + 1
        );
        assert_eq!(p[0].waiting, Some(vec!["A か B か".to_string()]));
        for q in &p[1..] {
            assert!(q.last_reply.is_none() && q.waiting.is_none());
        }
        assert!(p.iter().all(|q| q.cwd.is_none()), "cwd は出力に出さない");
        // 節の無い返答は空の配列。出力は ASCII で cwd が無い。
        let mut tabs = vec![tab_info(1)];
        tabs[0].panes[0].cwd = Some(PathBuf::from(r"C:\w"));
        fill_last_replies(&mut tabs, |_, _| Some("了解、進めるね。".to_string()));
        let text = format_list_reply(
            7,
            &Reply {
                tabs: Some(tabs),
                ..Reply::default()
            },
        )
        .unwrap();
        assert!(text.is_ascii() && !text.contains("cwd"), "{text}");
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v[0]["panes"][0]["last_reply"], "了解、進めるね。");
        assert_eq!(v[0]["panes"][0]["waiting"], serde_json::json!([]));
        assert!(v[0]["panes"][1].get("last_reply").is_none());
        assert!(v[0]["panes"][1].get("waiting").is_none());
    }

    /// 送る／一覧の依頼と返事の JSON は往復できる。足す・閉じる依頼には send / list が
    /// 出ない (古い窓へ余計な項目を送らない)。
    #[test]
    fn send_and_list_json_round_trip() {
        for req in [
            send_req(A, "一行目\n二行目"),
            Request {
                list: true,
                ..Request::default()
            },
        ] {
            let text = serde_json::to_string(&req).unwrap();
            assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), req);
        }
        let list = serde_json::to_string(&Request {
            list: true,
            ..Request::default()
        })
        .unwrap();
        assert_eq!(list, r#"{"resumes":[],"list":true}"#);
        for req in [
            Request {
                resumes: vec![spec(A, None)],
                ..Request::default()
            },
            Request {
                close: Some(by_pane(3, 5)),
                ..Request::default()
            },
        ] {
            let text = serde_json::to_string(&req).unwrap();
            assert!(!text.contains("send") && !text.contains("list"), "{text}");
        }
        let reply = Reply {
            send: Some(SendReply {
                tab_title: "t".to_string(),
                session: id(A),
                chars: 3,
                status: PaneState::Busy,
            }),
            tabs: Some(vec![tab_info(1)]),
            ..Reply::default()
        };
        let back: Reply = serde_json::from_str(&serde_json::to_string(&reply).unwrap()).unwrap();
        assert_eq!(back, reply);
    }

    /// 状態の語は busy / background / attention / shell。group が無ければ null、送れる
    /// ペインに not_sendable は出ない。出力は ASCII だけで、日本語は戻せる。
    #[test]
    fn list_json_shape_is_ascii_with_null_group() {
        let text = format_list_reply(
            7,
            &Reply {
                tabs: Some(vec![tab_info(1)]),
                ..Reply::default()
            },
        )
        .unwrap();
        assert!(text.is_ascii(), "{text}");
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v[0]["number"], 1);
        assert_eq!(v[0]["title"], "日本語のタブ");
        assert!(v[0]["group"].is_null());
        assert_eq!(v[0]["parent"], false);
        assert_eq!(v[0]["active"], true);
        assert_eq!(v[0]["panes"][0]["status"], "attention");
        assert_eq!(v[0]["panes"][0]["sendable"], true);
        assert!(v[0]["panes"][0].get("not_sendable").is_none());
        assert_eq!(v[0]["panes"][1]["status"], "shell");
        assert_eq!(v[0]["panes"][1]["not_sendable"], "shell");
        assert_eq!(v[0]["panes"][1]["session_id"], B);
    }

    /// v0.1.70 以前の窓の依頼の形 (send / list を知らない)。
    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct V168Request {
        #[serde(default)]
        resumes: Vec<ResumeSpec>,
        #[serde(default)]
        close: Option<CloseRequest>,
    }
    /// v0.1.70 以前の窓の返事の形。
    #[derive(Debug, Default, Serialize)]
    struct V168Reply {
        accepted: Vec<Uuid>,
        skipped: Vec<Skipped>,
    }

    /// 古い窓は送る／一覧の依頼を「空の足す依頼」として読み (断らない・何も開かない)、
    /// send も tabs も無い返事を返す → 送る側は「古い版・開き直して」と言う。
    #[test]
    fn old_windows_read_send_and_list_as_an_empty_add() {
        for req in [
            send_req(A, "x"),
            Request {
                list: true,
                ..Request::default()
            },
        ] {
            let old: V168Request =
                serde_json::from_str(&serde_json::to_string(&req).unwrap()).unwrap();
            assert!(old.resumes.is_empty() && old.close.is_none());
        }
        let old_reply: Reply =
            serde_json::from_str(&serde_json::to_string(&V168Reply::default()).unwrap()).unwrap();
        let msg = format_send_reply(16096, &old_reply)
            .unwrap_err()
            .to_string();
        assert!(
            msg.contains("古い版")
                && msg.contains("開き直して")
                && msg.contains("何も送っていません"),
            "{msg}"
        );
        let msg = format_list_reply(16096, &old_reply)
            .unwrap_err()
            .to_string();
        assert!(
            msg.contains("古い版") && msg.contains("開き直して"),
            "{msg}"
        );
    }

    /// v0.1.71 `--parent`: 依頼の JSON (sessions と on)。足す・閉じる・送る依頼の JSON には
    /// `parent` を出さない。返事も往復する。
    #[test]
    fn parent_request_and_reply_roundtrip_as_json() {
        let req = Request {
            parent: Some(parent_request(vec![id(A)], false).unwrap()),
            ..Request::default()
        };
        let json = serde_json::to_string(&req).unwrap();
        assert!(
            json.contains(r#""parent":{"sessions":[""#) && json.contains(r#""on":false"#),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<Request>(&json).unwrap(), req);
        assert!(!serde_json::to_string(&send_req(A, "x"))
            .unwrap()
            .contains("parent"));
        assert!(!serde_json::to_string(&Request::default())
            .unwrap()
            .contains("parent"));
        let reply = Reply {
            parent: Some(ParentReply {
                tab_title: "司令塔".to_string(),
                session: id(A),
                on: true,
                changed: true,
                cleared: vec!["前".to_string()],
            }),
            ..Reply::default()
        };
        let back: Reply = serde_json::from_str(&serde_json::to_string(&reply).unwrap()).unwrap();
        assert_eq!(back, reply);
        // cleared が空なら JSON に出さない (読むときは空)。
        let none = ParentReply {
            cleared: Vec::new(),
            ..reply.parent.clone().unwrap()
        };
        let json = serde_json::to_string(&none).unwrap();
        assert!(!json.contains("cleared"), "{json}");
        assert_eq!(serde_json::from_str::<ParentReply>(&json).unwrap(), none);
    }

    /// 候補のセッションが無い `--parent` は送る前に断る (CCNEST_PANE では決めない)。
    #[test]
    fn parent_request_needs_a_session() {
        let msg = parent_request(Vec::new(), true).unwrap_err().to_string();
        assert!(
            msg.contains("--session") && msg.contains("何も変えていません"),
            "{msg}"
        );
        let r = parent_request(vec![id(A), id(B)], true).unwrap();
        assert_eq!((r.sessions.len(), r.on), (2, true));
    }

    /// 窓側: 候補のどれかを持つタブがちょうど 1 つのときだけ。0 個・2 個以上・候補なしは断る。
    #[test]
    fn pick_parent_pane_takes_exactly_one_tab() {
        let panes = vec![
            (0, 1, id(A)),
            (1, 2, id(B)),
            (1, 5, id(C)),
            (2, 3, id(D)),
            (3, 4, id(D)),
        ];
        assert_eq!(pick_parent_pane(&[id(B)], &panes), Ok((2, id(B))));
        assert_eq!(
            pick_parent_pane(&[id(C), id(B)], &panes),
            Ok((2, id(B))),
            "同じタブの 2 ペインは 1 タブ"
        );
        let e = pick_parent_pane(&[Uuid::nil()], &panes).unwrap_err();
        assert!(e.contains("ありません"), "{e}");
        let e = pick_parent_pane(&[id(D)], &panes).unwrap_err();
        assert!(e.contains("2 個"), "{e}");
        let e = pick_parent_pane(&[id(A), id(D)], &panes).unwrap_err();
        assert!(e.contains("3 個"), "{e}");
        assert!(pick_parent_pane(&[], &panes).is_err());
    }

    /// 返事の表示は 1 行 (どのタブを親にした／外した・前の親・セッションの先頭 8 文字)。
    #[test]
    fn format_parent_reply_is_one_line() {
        let reply = |on, changed, cleared: &[&str]| Reply {
            parent: Some(ParentReply {
                tab_title: "統括".to_string(),
                session: id(A),
                on,
                changed,
                cleared: cleared.iter().map(|s| s.to_string()).collect(),
            }),
            ..Reply::default()
        };
        let t = format_parent_reply(42, &reply(true, true, &[])).unwrap();
        assert_eq!(
            t,
            format!(
                "ccnest 42: タブ「統括」を Orchestrator にしました (セッション {})",
                &A[..8]
            )
        );
        let t = format_parent_reply(42, &reply(true, true, &["前"])).unwrap();
        assert!(
            t.contains("(前の Orchestrator「前」の印は外しました)"),
            "{t}"
        );
        let t = format_parent_reply(42, &reply(true, false, &[])).unwrap();
        assert!(t.contains("タブ「統括」はもう Orchestrator です"), "{t}");
        let t = format_parent_reply(42, &reply(false, true, &[])).unwrap();
        assert!(
            t.contains("タブ「統括」の Orchestrator の印を外しました"),
            "{t}"
        );
        let t = format_parent_reply(42, &reply(false, false, &[])).unwrap();
        assert!(
            t.contains("タブ「統括」は Orchestrator ではありません"),
            "{t}"
        );
        for on in [true, false] {
            for changed in [true, false] {
                let t = format_parent_reply(1, &reply(on, changed, &["x"])).unwrap();
                assert_eq!(t.lines().count(), 1, "{t}");
                assert!(!t.contains('親'), "画面の文に「親」を残さない: {t}");
            }
        }
        let refused = Reply {
            error: Some("セッション 7f460491 のタブはこの窓にありません".to_string()),
            ..Reply::default()
        };
        let msg = format_parent_reply(42, &refused).unwrap_err().to_string();
        assert!(
            msg.contains("Orchestrator を変えられません")
                && msg.contains("ありません")
                && msg.contains("何も変えていません"),
            "{msg}"
        );
        let empty = format_parent_reply(42, &Reply::default())
            .unwrap_err()
            .to_string();
        assert!(
            empty.contains("返事に Orchestrator の結果がありません") || empty.contains("古い版"),
            "{empty}"
        );
    }

    /// v0.1.70 の窓の依頼の形 (send / list はあるが parent は無い)。
    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct V170Request {
        #[serde(default)]
        resumes: Vec<ResumeSpec>,
        #[serde(default)]
        close: Option<CloseRequest>,
        #[serde(default)]
        send: Option<SendRequest>,
        #[serde(default)]
        list: bool,
    }

    /// v0.1.70 以前の窓は `--parent` の依頼を「空の足す依頼」として読み (何も開かない)、
    /// parent の無い返事を返す → 送る側は「古い版・開き直して」と言う。
    #[test]
    fn old_windows_read_parent_as_an_empty_add() {
        let req = Request {
            parent: Some(parent_request(vec![id(A)], true).unwrap()),
            ..Request::default()
        };
        let json = serde_json::to_string(&req).unwrap();
        let old: V170Request = serde_json::from_str(&json).unwrap();
        assert!(old.resumes.is_empty() && old.close.is_none() && old.send.is_none() && !old.list);
        let old168: V168Request = serde_json::from_str(&json).unwrap();
        assert!(old168.resumes.is_empty() && old168.close.is_none());
        let old_reply: Reply =
            serde_json::from_str(&serde_json::to_string(&V168Reply::default()).unwrap()).unwrap();
        let msg = format_parent_reply(16096, &old_reply)
            .unwrap_err()
            .to_string();
        assert!(
            msg.contains("古い版")
                && msg.contains("開き直して")
                && msg.contains("何も変えていません"),
            "{msg}"
        );
        // 新しい返事 (parent あり) は古い窓の返事ではない。
        assert!(!old_window_reply(&Reply {
            parent: Some(ParentReply {
                tab_title: String::new(),
                session: id(A),
                on: false,
                changed: false,
                cleared: Vec::new(),
            }),
            ..Reply::default()
        }));
    }

    /// 送れたら 1 行 (タブ名・文字数・状態)。実行中なら「今の作業のあとに読まれます」。
    /// 断られたら理由つきのエラー。
    #[test]
    fn format_send_reply_shows_the_tab_or_the_refusal() {
        let ok = |status| Reply {
            send: Some(SendReply {
                tab_title: "Affilia P1".to_string(),
                session: id(A),
                chars: 12,
                status,
            }),
            ..Reply::default()
        };
        let text = format_send_reply(15416, &ok(PaneState::Attention)).unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(
            text.contains("15416") && text.contains("Affilia P1") && text.contains("12 文字"),
            "{text}"
        );
        assert!(
            text.contains(&A[..8]) && text.contains("入力待ち"),
            "{text}"
        );
        assert!(!text.contains("あとに読まれます"), "{text}");
        for working in [PaneState::Busy, PaneState::Background] {
            let text = format_send_reply(1, &ok(working)).unwrap();
            assert!(
                text.contains("実行中なので、今の作業のあとに読まれます"),
                "{text}"
            );
        }
        let refused = Reply {
            error: Some(NotSendable::NotAtPrompt.message().to_string()),
            ..Reply::default()
        };
        let msg = format_send_reply(1, &refused).unwrap_err().to_string();
        assert!(
            msg.contains("ダイアログ中") && msg.contains("何も送っていません"),
            "{msg}"
        );
        let msg = format_list_reply(
            1,
            &Reply {
                error: Some("x".to_string()),
                ..Reply::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(msg.contains("x"), "{msg}");
    }

    /// 送ってよいか: シェル → 眠り → Enter 待ち → 画面 の順に断る。全部満たせば送れる。
    #[test]
    fn send_check_refuses_in_order() {
        assert_eq!(send_check(true, false, false, true), Ok(()));
        assert_eq!(
            send_check(false, true, true, false),
            Err(NotSendable::Shell)
        );
        assert_eq!(
            send_check(true, true, true, false),
            Err(NotSendable::Asleep)
        );
        assert_eq!(
            send_check(true, false, true, true),
            Err(NotSendable::EnterPending)
        );
        assert_eq!(
            send_check(true, false, false, false),
            Err(NotSendable::NotAtPrompt)
        );
        // 語と文はすべて別で、空でない。
        let all = [
            NotSendable::Shell,
            NotSendable::Asleep,
            NotSendable::EnterPending,
            NotSendable::NotAtPrompt,
        ];
        let codes: HashSet<&str> = all.iter().map(|n| n.code()).collect();
        assert_eq!(codes.len(), all.len());
        assert!(all
            .iter()
            .all(|n| n.code().is_ascii() && !n.message().is_empty()));
        assert!(NotSendable::NotAtPrompt.message().contains("書きかけ"));
    }

    /// ペインの状態の語: シェル・実行中・裏で実行中・対応待ち (判定前の Idle も)。
    #[test]
    fn pane_state_of_claude_status() {
        use crate::pane::status::ClaudeStatus;
        assert_eq!(PaneState::of(false, ClaudeStatus::Busy), PaneState::Shell);
        assert_eq!(PaneState::of(true, ClaudeStatus::Busy), PaneState::Busy);
        assert_eq!(
            PaneState::of(true, ClaudeStatus::Background),
            PaneState::Background
        );
        assert_eq!(
            PaneState::of(true, ClaudeStatus::NeedsAttention),
            PaneState::Attention
        );
        assert_eq!(
            PaneState::of(true, ClaudeStatus::Idle),
            PaneState::Attention
        );
        assert!(PaneState::Busy.working() && PaneState::Background.working());
        assert!(!PaneState::Attention.working() && !PaneState::Shell.working());
    }

    /// 送る文: BOM と前後の空白を外す・途中の改行は残す・空と上限超えは断る。
    #[test]
    fn check_send_text_trims_and_limits() {
        assert_eq!(
            check_send_text("\u{feff}  一行目\r\n二行目\r三行目\r\n\n").unwrap(),
            "一行目\n二行目\n三行目",
            "CRLF・CR は LF に"
        );
        assert!(check_send_text(" \n\t ")
            .unwrap_err()
            .to_string()
            .contains("空"));
        assert!(check_send_text("").is_err());
        let max = "あ".repeat(MAX_SEND_CHARS);
        assert_eq!(
            check_send_text(&max).unwrap().chars().count(),
            MAX_SEND_CHARS
        );
        let over = "あ".repeat(MAX_SEND_CHARS + 1);
        let msg = check_send_text(&over).unwrap_err().to_string();
        assert!(msg.contains("長すぎ") && msg.contains("16000"), "{msg}");
    }

    /// 自分自身のタブ宛ては断る。
    #[test]
    fn check_not_self_refuses_own_session() {
        assert!(check_not_self(&[], id(A)).is_ok());
        assert!(check_not_self(&[id(B)], id(A)).is_ok());
        let msg = check_not_self(&[id(B), id(A)], id(A))
            .unwrap_err()
            .to_string();
        assert!(msg.contains("自分") && msg.contains(&A[..8]), "{msg}");
    }

    /// セッション → ペインの共通の決め方 (`--close` と `--send`)。
    #[test]
    fn pick_session_pane_needs_exactly_one_tab() {
        const C2: &str = "5d0c8f3e-2b1a-4c9d-8e7f-6a5b4c3d2e1f";
        let panes = [(0, 1, id(C)), (1, 7, id(A)), (2, 9, id(B)), (2, 10, id(C2))];
        assert_eq!(
            pick_session_pane(&[id(A)], &panes),
            SessionPick::One {
                pane: 7,
                session: id(A)
            }
        );
        assert_eq!(
            pick_session_pane(&[id(C2)], &panes),
            SessionPick::One {
                pane: 10,
                session: id(C2)
            },
            "分割したタブの 2 つ目のペイン"
        );
        assert_eq!(
            pick_session_pane(&[id(B), id(C2)], &panes),
            SessionPick::One {
                pane: 9,
                session: id(B)
            },
            "同じタブの 2 ペインは 1 タブ"
        );
        assert_eq!(pick_session_pane(&[id(D)], &panes), SessionPick::NoTab);
        assert_eq!(pick_session_pane(&[], &panes), SessionPick::NoTab);
        assert_eq!(
            pick_session_pane(&[id(A), id(B)], &panes),
            SessionPick::ManyTabs(2)
        );
        // 同じセッションが 2 タブ (同じ会話を 2 か所で開いた)
        let twice = [(0, 1, id(A)), (1, 2, id(A))];
        assert_eq!(
            pick_session_pane(&[id(A)], &twice),
            SessionPick::ManyTabs(2)
        );
    }

    /// `--send` の宛先: 1 タブなら そのペイン、0・2 以上は理由つきで断る。
    #[test]
    fn pick_send_pane_refuses_none_and_many() {
        let panes = [(0, 1, id(A)), (1, 2, id(B)), (2, 3, id(B))];
        assert_eq!(pick_send_pane(id(A), &panes), Ok(1));
        let e = pick_send_pane(id(C), &panes).unwrap_err();
        assert!(e.contains("ありません") && e.contains(&C[..8]), "{e}");
        let e = pick_send_pane(id(B), &panes).unwrap_err();
        assert!(e.contains("2 個"), "{e}");
    }

    /// 送った記録の 1 行: タブ区切り 5 項目・改行を畳む・先頭 80 字・文字数は全体。
    #[test]
    fn sends_log_line_folds_and_cuts_the_head() {
        let text = format!("一行目\n\t二行目 {}", "あ".repeat(100));
        let line = sends_log_line("2026-12-13 10:00:00", "タブ\tA\n", id(A), &text);
        assert!(line.ends_with('\n'));
        let f: Vec<&str> = line.trim_end_matches('\n').split('\t').collect();
        assert_eq!(f.len(), 5, "{line}");
        assert_eq!(f[0], "2026-12-13 10:00:00");
        assert_eq!(f[1], "タブ A");
        assert_eq!(f[2], A);
        assert_eq!(f[3], text.chars().count().to_string());
        assert_eq!(f[4].chars().count(), SENDS_LOG_HEAD_CHARS);
        assert!(f[4].starts_with("一行目 二行目 あ"), "{}", f[4]);
        // 短い文はそのまま。
        let short = sends_log_line("t", "x", id(A), "hi");
        assert!(short.ends_with("\t2\thi\n"), "{short}");
    }

    /// 記録は追記 (フォルダが無ければ作る)。
    #[test]
    fn append_sends_log_appends_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a").join("sends.log");
        append_sends_log(&path, "1\n").unwrap();
        append_sends_log(&path, "2\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "1\n2\n");
    }

    /// 送る → 窓側が send 依頼を拾って返事 → 返事が届く。
    #[test]
    fn send_request_round_trips_a_send_request() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().to_path_buf();
        let server_dir = d.clone();
        let server = std::thread::spawn(move || {
            for _ in 0..200 {
                if let Some(inc) = take_requests(&server_dir).into_iter().next() {
                    let req = inc.request.unwrap();
                    let send = req.send.clone().unwrap();
                    let reply = Reply {
                        send: Some(SendReply {
                            tab_title: "t".to_string(),
                            session: send.session,
                            chars: send.text.chars().count(),
                            status: PaneState::Attention,
                        }),
                        ..Reply::default()
                    };
                    write_reply(&inc.reply_path, &reply).unwrap();
                    return send;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("server saw no request");
        });
        let reply = send_request(&d, &send_req(A, "日本語\n2 行"), Duration::from_secs(5)).unwrap();
        let seen = server.join().unwrap();
        assert_eq!(seen.text, "日本語\n2 行", "改行ごと届く");
        assert_eq!(reply.send.unwrap().chars, 7);
        assert_eq!(fs::read_dir(&d).unwrap().count(), 0);
    }
}

// Version History
// ver0.1 - 2026-11-11 - First version: file-drop requests so a running ccnest
//                       can be asked to open saved sessions as new tabs
//                       (`ccnest --add [--to <pid>] --resume <uuid>[=<title>]`).
//                       Inbox (per-pid folder, pruned on start, removed on
//                       drop), take_requests / plan_requests / write_reply on
//                       the window side, resolve_target / send / format_reply
//                       on the sender side.
// ver0.2 - 2026-11-23 - `ccnest --close [--after <s>]`: Request.close (CloseRequest) /
//                       Reply.close (CloseReply), PANE_ENV (`CCNEST_PANE`), resolve_close_target,
//                       check_close / schedule_close / take_due_closes (window side, pure),
//                       send_request (send() wraps it), format_close_reply.
// ver0.3 - 2026-12-02 - `--close` decides the tab by session id: CloseRequest { pane: Option,
//                       sessions, after_secs } (a by-session request carries no pane, so
//                       windows before v0.1.55 refuse it), close_request (sender side),
//                       ClosePick / pick_close_pane (window side: exactly one tab, else refuse;
//                       pane only without sessions), CloseReply.session / .pane, and
//                       format_close_reply names the tab and how it was decided.
// ver0.4 - 2026-12-13 - v0.1.70 `ccnest --send` / `--list`: Request.send (SendRequest) /
//                       Request.list (both left out of add / close JSON), Reply.send (SendReply)
//                       / Reply.tabs (TabInfo / PaneInfo / PaneState). pick_session_pane
//                       (SessionPick: the session -> pane core shared by pick_close_pane and
//                       pick_send_pane), send_check / NotSendable (shell, asleep, pending Enter,
//                       not at an empty prompt), check_send_text (trim, CRLF / CR -> LF, 16,000 chars),
//                       check_not_self, format_send_reply / format_list_reply (an old window
//                       answers with neither send nor tabs -> "old version"), sends.log
//                       (CCNEST_SENDS_LOG, sends_log_line, append_sends_log).
// ver0.5 - 2026-12-13 - v0.1.71 (親タブ P2) `ccnest --parent [--off] [--session <uuid>]`:
//                       Request.parent (ParentRequest { sessions, on }) / Reply.parent
//                       (ParentReply: tab_title, session, on, changed, cleared). parent_request
//                       (sender: refuses without a session candidate), pick_parent_pane (window:
//                       exactly one tab), format_parent_reply (one line; an old window answers
//                       with no parent -> "old version, reopen the window"). old_window_reply
//                       also checks parent. TabInfo.parent is filled by the window now.
// ver0.6 - 2026-12-13 - v0.1.72 (P4) `ccnest --list --last`: Request.last (only in the JSON when
//                       asked; old windows ignore it), PaneInfo.cwd (the window adds it for the panes
//                       wants_last_reply picks; taken off before printing) / last_reply / waiting
//                       (left out when absent, so plain --list prints the same bytes as v0.1.71).
//                       fill_last_replies: the sender reads each attention, awake pane's last reply
//                       (tail 4,000 chars) and its open decision items (status::waiting_items).
// ver0.7 - 2026-12-13 - v0.1.72: format_parent_reply says "Orchestrator" instead of 親タブ
//                       (「タブ「…」を Orchestrator にしました」「Orchestrator を変えられません」…).
//                       The JSON fields (parent) are unchanged.
// ver0.8 - 2026-12-22 - v0.1.81: check_close(pane_exists, tab_count, parent) also refuses the
//                       Orchestrator tab (tab_parent::KEEP_NOTICE) after the unknown-pane and
//                       last-tab checks.
