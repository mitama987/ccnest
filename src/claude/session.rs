use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use serde::Deserialize;

/// 既知のコンテキストウィンドウの段階 (小さい順)。
///
/// **セッションがどちらの窓で動いているかを知る手段はディスク上に存在しない。**
/// transcript の `message.model` は `[1m]` サフィックスを落とすし、
/// `~/.claude/sessions/<pid>.json` に model フィールドは無く、`.claude.json` の
/// `lastModelUsage` は「前回セッションの複数モデル合算」で当てにならない。
///
/// そこで**片方向にだけ確実な推論**を使う: 累計使用量が 200k を超えたなら、
/// その窓は物理的に 200k ではありえない (プロンプトが窓に収まらない)。
/// 収まる最小の段階まで繰り上げる。逆に「200k を超えていない = 200k の窓」
/// とは言えないので、そちらには推論しない。
const CONTEXT_WINDOW_TIERS: [u64; 2] = [200_000, 1_000_000];

/// 何も観測できていないときの既定 (最小の段階)。
/// 環境変数 `CCNEST_CONTEXT_WINDOW` で明示指定すれば推論より優先される。
pub const DEFAULT_CONTEXT_WINDOW: u64 = CONTEXT_WINDOW_TIERS[0];

/// 初回の逆走査で読む末尾バイト数。実測では目的の行は EOF から 3〜5 行
/// (2.8〜7.7KB) 以内に収まるので、通常はこの 1 回で足りる。
const TAIL_START: u64 = 64 * 1024;
/// 逆走査ウィンドウの上限。実測の最大行長が 5.1MB あるため、それを 1 行
/// 丸ごと収容できるところまでは倍々で広げる。超えたら全文読みに落ちる。
const TAIL_MAX: u64 = 8 * 1024 * 1024;

/// Claude Code がローカル生成する通知行 (API エラー / 上限到達 / 中断) の
/// model 値。実データに 21 行実在し、**セッション最終行がこれ**のケースも
/// あるため、モデル名としても usage としても採用してはいけない。
const SYNTHETIC_MODEL: &str = "<synthetic>";

#[derive(Debug, Clone, Copy)]
pub struct ContextUsage {
    pub used: u64,
    pub window: u64,
}

impl ContextUsage {
    pub fn remaining(&self) -> u64 {
        self.window.saturating_sub(self.used)
    }
    pub fn ratio(&self) -> f32 {
        if self.window == 0 {
            0.0
        } else {
            (self.used as f32 / self.window as f32).min(1.0)
        }
    }
}

/// セッション JSONL の 1 パス走査で得られる「今の状態」。
#[derive(Debug, Clone, Default)]
pub struct SessionInfo {
    pub usage: Option<ContextUsage>,
    /// 最後の非 synthetic な assistant 行の `message.model` (生の ID)。
    pub model: Option<String>,
    /// [`SessionInfo::model`] と同じ行の `effort` (`high` / `xhigh` …)。その行に
    /// 無ければ None (前の行の値は残さない)。
    pub effort: Option<String>,
    /// このセッションが「今なにをしているか」の表示用文字列。
    /// 最後の実ユーザー発話 (または summary 行) の先頭行。OSC タイトルが
    /// 取れないときのフォールバック表示に使う。
    pub task: Option<String>,
    /// 最後の `ai-title` 行。日本語のタブ名を作る元 (`claude::jp_title`)。
    pub ai_title: Option<String>,
    /// 最後の `custom-title` 行 (人が付けた名前)。タブ名で最優先。
    pub custom_title: Option<String>,
    /// これまでに観測した最大の使用量。窓の推定に使う。単調増加なので、
    /// compact でコンテキストが縮んでも窓が 1M から 200k に戻ってしまう
    /// ことはない (`SessionTailer` が SessionInfo を持ち越すため)。
    peak_used: u64,
}

/// セッションファイルの読み取り状態。`(no session yet)` と実 I/O エラーを
/// 区別するために持つ (かつて `.ok()` で握り潰していたせいで、パス生成の
/// 恒久バグが「セッション未開始」に見えていた)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionState {
    /// まだファイルが無い (claude 起動直後 / shell ペイン)。
    #[default]
    NoSession,
    Ok,
    ReadError,
}

#[derive(Debug, Deserialize)]
struct Entry {
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    message: Option<Message>,
    /// assistant 行の effort。`message` の中ではなく行の最上位にある。文字列以外が
    /// 来ても行ごと読み捨てないよう、型を決めずに受ける ([`effort_label`])。
    #[serde(default)]
    effort: Option<serde_json::Value>,
    /// `type:"summary"` 行の要約文字列。
    #[serde(default)]
    summary: Option<String>,
    /// Claude Code が内部生成した user 行 (コマンド出力等) のマーカー。
    #[serde(default, rename = "isMeta")]
    is_meta: Option<bool>,
    /// `type:"ai-title"` 行。Claude Code が自動で付けるセッション名 (多くは英語の kebab-case)。
    #[serde(default, rename = "aiTitle")]
    ai_title: Option<String>,
    /// `type:"custom-title"` 行。`/rename` や `--name` で人が付けた名前。
    #[serde(default, rename = "customTitle")]
    custom_title: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Message {
    #[serde(default)]
    usage: Option<Usage>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    content: Option<Content>,
}

/// user 行の `message.content`。素の文字列と block 配列の両形が実在する。
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Content {
    Text(String),
    Blocks(Vec<ContentBlock>),
}

#[derive(Debug, Deserialize)]
struct ContentBlock {
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct Usage {
    #[serde(default)]
    input_tokens: Option<u64>,
    #[serde(default)]
    cache_creation_input_tokens: Option<u64>,
    #[serde(default)]
    cache_read_input_tokens: Option<u64>,
    #[serde(default)]
    output_tokens: Option<u64>,
}

impl Usage {
    fn total(&self) -> u64 {
        self.input_tokens.unwrap_or(0)
            + self.cache_creation_input_tokens.unwrap_or(0)
            + self.cache_read_input_tokens.unwrap_or(0)
            + self.output_tokens.unwrap_or(0)
    }
}

/// Translate a filesystem cwd into the encoded directory name that Claude Code
/// uses under `~/.claude/projects/`.
///
/// Rule (実データ 8/8 で検証): **英数字以外はすべて `-` に置換**する。
/// 非 ASCII はバイト数ではなく 1 文字につき `-` 1 個。
///
/// ```text
/// C:\Users\me\work\90_other\App  -> C--Users-me-work-90-other-App
/// C:\Users\me\work\50_ブログ     -> C--Users-me-work-50----
/// ```
pub fn encode_project_dir(cwd: &Path) -> String {
    cwd.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

pub fn claude_projects_root() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".claude").join("projects"))
}

pub fn session_path(cwd: &Path, session_id: &str) -> Option<PathBuf> {
    claude_projects_root().map(|root| {
        root.join(encode_project_dir(cwd))
            .join(format!("{session_id}.jsonl"))
    })
}

/// 観測済みの最大使用量からコンテキストウィンドウを推定する。
/// 明示指定 (`CCNEST_CONTEXT_WINDOW`) があればそれを最優先。
fn window_for(peak_used: u64) -> u64 {
    if let Some(w) = std::env::var("CCNEST_CONTEXT_WINDOW")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|w| *w > 0)
    {
        return w;
    }
    CONTEXT_WINDOW_TIERS
        .iter()
        .copied()
        .find(|w| peak_used <= *w)
        .unwrap_or(CONTEXT_WINDOW_TIERS[CONTEXT_WINDOW_TIERS.len() - 1])
}

/// タスク表示に採用しない user 行の先頭パターン。Claude Code がローカル
/// 生成するラッパ行・通知行 (実データで観測)。
const EXCLUDED_TASK_PREFIXES: &[&str] = &[
    "<command-name>",
    "<command-message>",
    "<local-command-stdout>",
    "<system-reminder>",
    "[Request interrupted",
];

/// Orchestrator (親タブ) から `ccnest --send` で届いた文の 1 行目に付く印 (v0.1.72)。
/// 印はタブの名前・AI の題の材料にしない (送るたびに、名前の無いタブの名前が印に
/// 変わっていた)。今の印と、v0.1.72 より前の印 (「親タブから」) の両方をはじく。
const SENT_MARKERS: &[&str] = &[
    "（Orchestrator から・ゆうさんの指示）",
    "（親タブから・ゆうさんの指示）",
];

/// タスク表示文字列の上限文字数。表示側 (タブ 16 セル・サイドバー横幅) で
/// さらに切り詰めるので、ここは「無駄に長い保持」を防ぐだけ。
const TASK_MAX_CHARS: usize = 200;

/// 純粋関数: 行が送った文の印 ([`SENT_MARKERS`]) で始まるなら、印のあとの残り
/// (trim 済み・印だけの行は空文字)。印で始まらなければ None。
fn after_sent_marker(line: &str) -> Option<&str> {
    let line = line.trim();
    SENT_MARKERS
        .iter()
        .find_map(|m| line.strip_prefix(m))
        .map(str::trim)
}

/// 純粋関数: 発話の文から、名前の材料にする行 (trim 済み)。ふつうは最初の行。
/// 最初の空でない行が送った文の印なら、印を飛ばして次の空でない行を使う
/// (印と同じ行に続きがあれば、その続き)。印だけの発話は None。
fn task_line(text: &str) -> Option<&str> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next()?;
    match after_sent_marker(first) {
        None => Some(first),
        Some(rest) if !rest.is_empty() => Some(rest),
        Some(_) => lines.next(),
    }
}

/// user 行から「本当のユーザー発話」だけを取り出す。tool_result のみの行、
/// isMeta 行、コマンド/リマインダのラッパ行、中断通知は除外する。
/// 採用時は最初の text の先頭行 (Orchestrator から送った文は印の次の行・
/// [`task_line`]) を trim し、[`TASK_MAX_CHARS`] で打ち切る。
fn user_task_text(entry: &Entry) -> Option<String> {
    if entry.is_meta == Some(true) {
        return None;
    }
    let msg = entry.message.as_ref()?;
    let text = match msg.content.as_ref()? {
        Content::Text(s) => s.as_str(),
        Content::Blocks(blocks) => blocks
            .iter()
            .find(|b| b.kind.as_deref() == Some("text"))
            .and_then(|b| b.text.as_deref())?,
    };
    let first = task_line(text)?;
    if EXCLUDED_TASK_PREFIXES.iter().any(|p| first.starts_with(p)) {
        return None;
    }
    Some(first.chars().take(TASK_MAX_CHARS).collect())
}

/// 1 行を取り込む。いずれの項目も「最後が勝つ」:
/// - assistant 行 (synthetic 除く) → model / usage
/// - user 行 (実ユーザー発話のみ) / summary 行 → task
/// - ai-title 行 → ai_title、custom-title 行 → custom_title
///   (どちらも Claude Code が数ターンごとに書き直すので末尾の窓で拾える)
fn apply_line(line: &str, info: &mut SessionInfo) {
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    let Ok(entry) = serde_json::from_str::<Entry>(line) else {
        return;
    };
    match entry.kind.as_deref() {
        Some("assistant") => {
            let Some(msg) = entry.message else {
                return;
            };
            if msg.model.as_deref() == Some(SYNTHETIC_MODEL) {
                return;
            }
            if let Some(m) = msg.model {
                info.model = Some(m);
                info.effort = effort_label(entry.effort.as_ref());
            }
            if let Some(u) = msg.usage {
                let used = u.total();
                info.peak_used = info.peak_used.max(used);
                info.usage = Some(ContextUsage {
                    used,
                    window: window_for(info.peak_used),
                });
            }
        }
        Some("user") => {
            if let Some(t) = user_task_text(&entry) {
                info.task = Some(t);
            }
        }
        // resume 時にファイル先頭へ書かれる要約行。後続の実ユーザー発話が
        // あれば自然に上書きされる。
        Some("summary") => {
            if let Some(s) = entry.summary.as_deref() {
                let s = s.trim();
                if !s.is_empty() {
                    info.task = Some(s.chars().take(TASK_MAX_CHARS).collect());
                }
            }
        }
        Some("ai-title") => {
            if let Some(t) = non_empty(entry.ai_title) {
                info.ai_title = Some(t);
            }
        }
        Some("custom-title") => {
            if let Some(t) = non_empty(entry.custom_title) {
                info.custom_title = Some(t);
            }
        }
        _ => {}
    }
}

/// 表示してよい effort の最大文字数。
const EFFORT_MAX_CHARS: usize = 12;

/// 純粋関数: 行の `effort` を表示用の小文字にする。英字だけの短い文字列でなければ None。
/// 値の一覧は持たない (新しい段が増えてもそのまま出る)。
fn effort_label(v: Option<&serde_json::Value>) -> Option<String> {
    let s = v?.as_str()?.trim();
    let ok =
        !s.is_empty() && s.len() <= EFFORT_MAX_CHARS && s.chars().all(|c| c.is_ascii_alphabetic());
    ok.then(|| s.to_ascii_lowercase())
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|t| t.trim().chars().take(TASK_MAX_CHARS).collect::<String>())
        .filter(|t| !t.is_empty())
}

pub fn session_info_from_str(content: &str) -> SessionInfo {
    let mut info = SessionInfo::default();
    for line in content.lines() {
        apply_line(line, &mut info);
    }
    info
}

/// ファイル末尾から `win` バイトを読み、**最初の改行より前を必ず捨てて**
/// 返す。バイト境界で切ってから行頭に揃えるので、UTF-8 のマルチバイト文字
/// を分断することが原理的に起きない。
///
/// 返り値は (行に揃ったテキスト, そのテキストが始まるファイル内オフセット)。
/// ファイル全体が `win` に収まる場合は先頭から返す (オフセット 0)。
fn read_tail(path: &Path, win: u64) -> Result<(String, u64)> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let start = len.saturating_sub(win);
    f.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.read_to_end(&mut buf)?;

    let (slice, offset) = if start == 0 {
        (&buf[..], 0)
    } else {
        match buf.iter().position(|b| *b == b'\n') {
            // 先頭の欠けた行を捨てる。改行の次から。
            Some(nl) => (&buf[nl + 1..], start + nl as u64 + 1),
            // ウィンドウ内に改行が 1 つも無い = 1 行の途中しか掴めていない。
            None => (&buf[buf.len()..], len),
        }
    };
    Ok((String::from_utf8_lossy(slice).into_owned(), offset))
}

/// 末尾から必要な行が見つかるまでウィンドウを倍々に広げて読む。
/// 見つからないまま `TAIL_MAX` を超えたら全文読みにフォールバックする。
fn read_tail_until_found(path: &Path) -> Result<(SessionInfo, u64)> {
    let file_len = File::open(path)?.metadata()?.len();
    let mut win = TAIL_START;
    loop {
        let (text, _) = read_tail(path, win)?;
        let info = session_info_from_str(&text);
        // 停止条件は model/usage のみ。task は「窓に入っていれば拾える」
        // best-effort とする (直前の user 行はほぼ常に assistant 行の直前に
        // あるので実用上は同じ窓に入る)。task を条件に足すと、user 行の無い
        // セッションで毎回全文読みに落ちてしまう。
        if info.model.is_some() || info.usage.is_some() || win >= file_len {
            return Ok((info, file_len));
        }
        if win >= TAIL_MAX {
            // 巨大行に阻まれている。ここまで来たら全文読みしかない。
            let mut buf = Vec::with_capacity(file_len as usize);
            File::open(path)?.read_to_end(&mut buf)?;
            let text = String::from_utf8_lossy(&buf);
            return Ok((session_info_from_str(&text), file_len));
        }
        win = win.saturating_mul(2);
    }
}

/// 1 ペイン分のセッション JSONL を追跡する。ペインと生死を共にするので
/// GC は不要。定常時のコストは `fs::metadata` 1 回だけ。
///
/// 初回のみ末尾から逆走査し、以降は前回の位置からの**差分バイトだけ**を
/// 読む。ファイルが縮んでいたら (rewind / 別セッションへの切替) 位置を
/// リセットして初回扱いに戻す。
#[derive(Debug, Default)]
pub struct SessionTailer {
    path: Option<PathBuf>,
    /// 消費済みバイト数。常に行境界に揃っている。
    offset: u64,
    stamp: Option<(u64, SystemTime)>,
    info: SessionInfo,
    state: SessionState,
    /// ペインの中の `/resume` を追う ([`SessionTailer::following`])。None = 追わない。
    follow: Option<Follow>,
}

/// ペインの中の `/resume` を追うための覚え (v0.1.79)。
#[derive(Debug)]
struct Follow {
    /// ペインの claude の ID (`--session-id` で渡したもの)。
    id: String,
    /// これより前に書かれたファイルは見ない (ペインの起動の少し前)。
    since: SystemTime,
    /// 次に目印を探しに行く時刻。
    next: Instant,
    scan: LogScan,
}

impl SessionTailer {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            ..Default::default()
        }
    }

    /// [`SessionTailer::new`] に加えて、ペインの中の `/resume` を追う。
    ///
    /// Claude Code はペインの中で `/resume` すると、続きを**開いた会話のファイル**
    /// (`<開いた ID>.jsonl`) に書き、`<ペインの ID>.jsonl` には書かない。その行の
    /// 最上位の `session_id` はペインの ID のまま (`sessionId` は開いた会話の ID・
    /// 2026-12-17 実データ)。そこで [`FOLLOW_EVERY`] ごとに、同じフォルダで
    /// ペインの起動後に書かれたファイルからペインの ID の目印を探し
    /// ([`find_live_log`])、見つかればそちらを読む。追わないと ai-title が読めず、
    /// 日本語のタブ名も自動グループも付かない。
    pub fn following(path: Option<PathBuf>, session_id: &str) -> Self {
        let follow = path.as_ref().map(|_| Follow {
            id: session_id.to_string(),
            since: SystemTime::now()
                .checked_sub(FOLLOW_SINCE_SLACK)
                .unwrap_or(SystemTime::UNIX_EPOCH),
            next: Instant::now(),
            scan: LogScan::default(),
        });
        Self {
            path,
            follow,
            ..Default::default()
        }
    }

    /// 今読んでいる会話ファイル。
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// 次の [`SessionTailer::refresh`] で、間隔を待たずに目印を探す。
    pub fn follow_now(&mut self) {
        if let Some(f) = self.follow.as_mut() {
            f.next = Instant::now();
        }
    }

    /// 間隔が来ていれば、ペインが今書いているファイルを探し、違えば読み先を替える
    /// (最初から読み直す)。
    fn follow_resume(&mut self) {
        let (Some(f), Some(cur)) = (self.follow.as_mut(), self.path.as_ref()) else {
            return;
        };
        let now = Instant::now();
        if now < f.next {
            return;
        }
        f.next = now + FOLLOW_EVERY;
        let Some(dir) = cur.parent() else {
            return;
        };
        let Some(live) = find_live_log(dir, &f.id, f.since, &mut f.scan) else {
            return;
        };
        if live != *cur {
            self.path = Some(live);
            self.offset = 0;
            self.stamp = None;
            self.info = SessionInfo::default();
        }
    }

    pub fn info(&self) -> &SessionInfo {
        &self.info
    }

    pub fn state(&self) -> SessionState {
        self.state
    }

    /// 追跡を止めて状態を捨てる。ペインを shell に戻したときに呼ぶ。
    pub fn disable(&mut self) {
        *self = Self::default();
    }

    /// metadata が変化していれば読み直す。2 秒 tick から呼ぶ。
    pub fn refresh(&mut self) {
        self.follow_resume();
        let Some(path) = self.path.clone() else {
            self.state = SessionState::NoSession;
            return;
        };
        let meta = match std::fs::metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.state = SessionState::NoSession;
                return;
            }
            Err(_) => {
                self.state = SessionState::ReadError;
                return;
            }
        };
        let stamp = (
            meta.len(),
            meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        );
        if self.stamp == Some(stamp) {
            return;
        }

        // ファイルが縮んだ = 別ファイルに差し替わった。最初から読み直す。
        if meta.len() < self.offset {
            self.offset = 0;
            self.info = SessionInfo::default();
        }

        let result = if self.offset == 0 {
            read_tail_until_found(&path).map(|(info, len)| {
                self.info = info;
                len
            })
        } else {
            self.read_delta(&path, meta.len())
        };

        match result {
            Ok(new_offset) => {
                self.offset = new_offset;
                self.stamp = Some(stamp);
                self.state = SessionState::Ok;
            }
            Err(_) => self.state = SessionState::ReadError,
        }
    }

    /// 前回位置から末尾までの追記分だけを読む。末尾の未完了行 (書き込み途中)
    /// は消費せず、次回に持ち越す。
    fn read_delta(&mut self, path: &Path, len: u64) -> Result<u64> {
        let mut f = File::open(path)?;
        f.seek(SeekFrom::Start(self.offset))?;
        let mut buf = Vec::with_capacity((len - self.offset) as usize);
        f.read_to_end(&mut buf)?;

        let complete = match buf.iter().rposition(|b| *b == b'\n') {
            Some(nl) => nl + 1,
            None => return Ok(self.offset), // まだ 1 行も完結していない
        };
        let text = String::from_utf8_lossy(&buf[..complete]);
        for line in text.lines() {
            apply_line(line, &mut self.info);
        }
        Ok(self.offset + complete as u64)
    }
}

/// ペインの中の `/resume` を追うとき、目印を探しに行く間隔 (2 秒 tick の 5 回に 1 回)。
const FOLLOW_EVERY: Duration = Duration::from_secs(10);
/// 目印を探すとき、まだ見ていないファイルの末尾から読む量。目印の `session_id` は
/// 行の後ろの方にあるので、最後の行の終わりが入れば足りる。
const FOLLOW_TAIL: u64 = 64 * 1024;
/// ペインの起動の少し前に書かれたファイルも候補にする (時計の刻みのずれ)。
const FOLLOW_SINCE_SLACK: Duration = Duration::from_secs(2);

/// [`find_live_log`] の覚え。ファイルごとに「どこまで目印を探したか」と、
/// 目印が見つかった (ペインが書いた) ファイル。毎回同じところを読み直さない。
#[derive(Debug, Default)]
pub struct LogScan {
    upto: HashMap<PathBuf, u64>,
    ours: HashSet<PathBuf>,
}

/// `path` (長さ `len`) のまだ探していない所に、目印のどれかがあるか。
/// 読むのは前回の続きから (多くても末尾 [`FOLLOW_TAIL`])。
fn has_marker(path: &Path, len: u64, markers: &[Vec<u8>], scan: &mut LogScan) -> bool {
    let seen = scan.upto.get(path).copied().unwrap_or(0);
    // 縮んだ (書き直された) ら最初から。
    let seen = if seen > len { 0 } else { seen };
    if seen == len {
        return false;
    }
    let longest = markers.iter().map(|m| m.len() as u64).max().unwrap_or(0);
    // 前回の終わりをまたぐ目印も拾えるよう、少し戻ってから読む。
    let start = seen
        .saturating_sub(longest)
        .max(len.saturating_sub(FOLLOW_TAIL));
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    if f.seek(SeekFrom::Start(start)).is_err() {
        return false;
    }
    let mut buf = Vec::with_capacity((len - start) as usize);
    if f.take(len - start).read_to_end(&mut buf).is_err() {
        return false;
    }
    scan.upto.insert(path.to_path_buf(), len);
    markers
        .iter()
        .any(|m| !m.is_empty() && buf.windows(m.len()).any(|w| w == m.as_slice()))
}

/// ペイン (claude の ID `own_id`) が今書いている会話ファイル。`dir` (ペインの
/// プロジェクトのフォルダ) の `*.jsonl` のうち、`since` より後に書かれたものを
/// 新しい順に見て、最初に当たったもの:
/// - `<own_id>.jsonl` (ペインが自分の会話に書いている)
/// - 最上位の `"session_id":"<own_id>"` を含む (ペインの中で `/resume` した会話)
///
/// 他のタブの会話には、その claude の ID しか書かれないので当たらない。
/// どれも当たらなければ None (読み先はそのまま)。
pub fn find_live_log(
    dir: &Path,
    own_id: &str,
    since: SystemTime,
    scan: &mut LogScan,
) -> Option<PathBuf> {
    let own_name = format!("{own_id}.jsonl");
    let markers = [
        format!("\"session_id\":\"{own_id}\"").into_bytes(),
        format!("\"session_id\": \"{own_id}\"").into_bytes(),
    ];
    let mut files: Vec<(SystemTime, u64, PathBuf)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                return None;
            }
            let meta = entry.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let modified = meta.modified().ok()?;
            (modified >= since).then_some((modified, meta.len(), path))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (_, len, path) in files {
        let ours = scan.ours.contains(&path)
            || path.file_name().and_then(|n| n.to_str()) == Some(own_name.as_str())
            || has_marker(&path, len, &markers, scan);
        if ours {
            scan.ours.insert(path.clone());
            return Some(path);
        }
    }
    None
}

/// 閉じた窓のタブを戻すとき (`ccnest --restore`) に会話ファイルの末尾から読む量。
/// ここで決まらなければ全文を読む (戻すときの 1 回だけなので追跡には足さない)。
const RESTORE_TAIL: u64 = 512 * 1024;

/// `continued-in` を探すための 1 行 (最上位の `type` と行き先だけ読む)。
#[derive(Debug, Deserialize)]
struct KindLine {
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default, rename = "continuedInSessionId")]
    continued_in: Option<String>,
}

/// 純粋: 会話ファイルの行から、有効な最後の `continued-in` 行の行き先を返す。
/// `{"type":"continued-in",...,"continuedInSessionId":"<新>"}` は「続きは別の
/// セッションで」の印。その行より後ろに `user` / `assistant` の行があれば、
/// 元のセッションへ戻って続けているので、その印は古い (たどらない)。
///
/// 返り値の 2 つ目は「このテキストだけで決まったか」(`continued-in` か発話の行が
/// 1 つでもあった)。末尾だけを読んだときに、足りなければ全文を読み直す目印。
pub fn scan_continued_in(text: &str) -> (Option<uuid::Uuid>, bool) {
    let mut target = None;
    let mut decided = false;
    for line in text.lines() {
        // 大きな行を全部 JSON として読まないよう、文字列で先にふるう。
        if !(line.contains("\"continued-in\"")
            || line.contains("\"user\"")
            || line.contains("\"assistant\""))
        {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<KindLine>(line) else {
            continue;
        };
        match entry.kind.as_deref() {
            Some("continued-in") => {
                target = entry
                    .continued_in
                    .and_then(|s| uuid::Uuid::parse_str(s.trim()).ok());
                decided = true;
            }
            Some("user") | Some("assistant") => {
                target = None;
                decided = true;
            }
            _ => {}
        }
    }
    (target, decided)
}

/// 会話ファイル `path` の有効な `continued-in` の行き先 ([`scan_continued_in`])。
/// 末尾 512 KB で決まらなければ全文。読めなければ None。
pub fn continued_in(path: &Path) -> Option<uuid::Uuid> {
    let (text, offset) = read_tail(path, RESTORE_TAIL).ok()?;
    let (target, decided) = scan_continued_in(&text);
    if decided || offset == 0 {
        return target;
    }
    let full = std::fs::read(path).ok()?;
    scan_continued_in(&String::from_utf8_lossy(&full)).0
}

/// 純粋: テキストの最後の `"permissionMode":"<英字>"` の値。`permission-mode` 行と
/// user 行の両方に出る (最後が勝つ)。英字以外の値は数えない
/// (`claude-sessions-snapshot.ps1` の `Get-LastPermissionMode` と同じ)。
pub fn last_permission_mode_in(text: &str) -> Option<String> {
    const KEY: &str = "\"permissionMode\":\"";
    let mut found = None;
    for (i, _) in text.match_indices(KEY) {
        let rest = &text[i + KEY.len()..];
        let end = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        if end > 0 && rest[end..].starts_with('"') {
            found = Some(&rest[..end]);
        }
    }
    found.map(str::to_string)
}

/// 会話ファイル `path` の最後の開始モード ([`last_permission_mode_in`])。
/// 末尾 512 KB に無ければ全文。読めない・無ければ None。
pub fn last_permission_mode(path: &Path) -> Option<String> {
    let (text, offset) = read_tail(path, RESTORE_TAIL).ok()?;
    if let Some(mode) = last_permission_mode_in(&text) {
        return Some(mode);
    }
    if offset == 0 {
        return None;
    }
    let full = std::fs::read(path).ok()?;
    last_permission_mode_in(&String::from_utf8_lossy(&full))
}

// ---- 最後の返答 (`ccnest --list --last`・v0.1.72) --------------------------------

/// `--list --last` の `last_reply` に出す上限 (文字数)。超えたら末尾だけ (先頭に `…`)。
pub const LAST_REPLY_MAX_CHARS: usize = 4_000;

/// 最後の返答を探す初回の窓 (末尾のバイト数)。足りなければ倍々 ([`TAIL_MAX`] まで・
/// その先は全文)。
const LAST_REPLY_TAIL_START: u64 = 256 * 1024;

/// 最後の返答を読むための 1 行 (user / assistant の行だけ読む)。
#[derive(Debug, Deserialize)]
struct ReplyLine {
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default, rename = "isSidechain")]
    is_sidechain: Option<bool>,
    #[serde(default, rename = "isMeta")]
    is_meta: Option<bool>,
    #[serde(default)]
    message: Option<Message>,
}

/// user 行の読み方 ([`user_line_kind`])。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UserLine {
    /// ターンの始まり: 人が打った発話、または続きの合図 (裏の担当の完了の知らせ
    /// `<task-notification>` など・Claude Code が自分で送る発話)。
    Turn,
    /// スラッシュコマンド (`<command-name>…`)。Claude に頼むコマンド (スキルなど) なら
    /// ターンの始まり、その場で済むコマンド (`/model` など) なら数えない
    /// (後ろに assistant の行が来る前に `<local-command-stdout>` が来たら取り消す)。
    Command,
    /// その場で済んだコマンドの出力 (`<local-command-stdout>` / `-stderr`)。
    LocalOutput,
    /// 数えない (tool_result だけの行・isMeta・サブエージェント・リマインダ・中断の知らせ)。
    Skip,
}

/// 発話に数えない user 行の出だし。
const NOT_A_TURN_PREFIXES: &[&str] = &[
    "<local-command-caveat>",
    "<system-reminder>",
    "[Request interrupted",
];

fn user_line_kind(line: &ReplyLine) -> UserLine {
    if line.is_sidechain == Some(true) || line.is_meta == Some(true) {
        return UserLine::Skip;
    }
    let Some(content) = line.message.as_ref().and_then(|m| m.content.as_ref()) else {
        return UserLine::Skip;
    };
    let text = match content {
        Content::Text(s) => s.as_str(),
        Content::Blocks(blocks) => match blocks
            .iter()
            .find(|b| b.kind.as_deref() == Some("text"))
            .and_then(|b| b.text.as_deref())
        {
            Some(t) => t,
            // tool_result だけの行 (道具の結果) は発話ではない。
            None => return UserLine::Skip,
        },
    };
    let text = text.trim_start();
    if text.is_empty() || NOT_A_TURN_PREFIXES.iter().any(|p| text.starts_with(p)) {
        UserLine::Skip
    } else if text.starts_with("<local-command-stdout>")
        || text.starts_with("<local-command-stderr>")
    {
        UserLine::LocalOutput
    } else if text.starts_with("<command-name>") || text.starts_with("<command-message>") {
        UserLine::Command
    } else {
        UserLine::Turn
    }
}

/// 純粋: 会話ログの行の並び `text` から、最後のターンの返答の本文。最後の、人が打った
/// 発話 (または続きの合図) より後ろにある、本体の assistant の `text` を順に `\n\n` で
/// つないだ物 (tool_use・thinking・サブエージェント `isSidechain: true` の行は入れない)。
/// 本文が無ければ None。
///
/// 返り値の 2 つ目は「ターンの始まりがこのテキストの中にあったか」。末尾だけを読んだ
/// ときに、無ければ読む量を広げる目印 ([`last_reply`])。
pub fn last_reply_in(text: &str) -> (Option<String>, bool) {
    let mut texts: Vec<String> = Vec::new();
    let mut found = false;
    // スラッシュコマンドの行で区切る前の状態 (その場で済んだコマンドなら戻す)。
    let mut before_command: Option<(Vec<String>, bool)> = None;
    for raw in text.lines() {
        // 大きな行を全部 JSON として読まないよう、文字列で先にふるう。
        if !(raw.contains("\"user\"") || raw.contains("\"assistant\"")) {
            continue;
        }
        let Ok(line) = serde_json::from_str::<ReplyLine>(raw) else {
            continue;
        };
        match line.kind.as_deref() {
            Some("assistant") => {
                if line.is_sidechain == Some(true) {
                    continue;
                }
                before_command = None;
                let parts: Vec<String> = match line.message.and_then(|m| m.content) {
                    Some(Content::Text(s)) => vec![s],
                    Some(Content::Blocks(blocks)) => blocks
                        .into_iter()
                        .filter(|b| b.kind.as_deref() == Some("text"))
                        .filter_map(|b| b.text)
                        .collect(),
                    None => Vec::new(),
                };
                for t in parts {
                    let t = t.trim();
                    if !t.is_empty() {
                        texts.push(t.to_string());
                    }
                }
            }
            Some("user") => match user_line_kind(&line) {
                UserLine::Turn => {
                    texts.clear();
                    found = true;
                    before_command = None;
                }
                UserLine::Command => {
                    before_command = Some((std::mem::take(&mut texts), found));
                    found = true;
                }
                UserLine::LocalOutput => {
                    if let Some((kept, was_found)) = before_command.take() {
                        texts = kept;
                        found = was_found;
                    }
                }
                UserLine::Skip => {}
            },
            _ => {}
        }
    }
    let reply = (!texts.is_empty()).then(|| texts.join("\n\n"));
    (reply, found)
}

/// 純粋: `s` の末尾 `max` 文字 (文字の境目で切る)。切ったら先頭に `…` を付ける。
pub fn tail_chars(s: &str, max: usize) -> String {
    let count = s.chars().count();
    if count <= max {
        return s.to_string();
    }
    let skip = count - max;
    let start = s.char_indices().nth(skip).map_or(s.len(), |(i, _)| i);
    format!("…{}", &s[start..])
}

/// 会話ファイル `path` の最後のターンの返答の本文 ([`last_reply_in`]・切らずに全部)。
/// 末尾 256 KB から読み、ターンの始まりが見つからなければ倍々に広げる (8 MB を超えたら
/// 全文)。始まりが見つからなくても、読んだ範囲の本文が [`LAST_REPLY_MAX_CHARS`] 以上
/// あれば、そこで止める (その範囲はすべて最後のターンの中)。読めない・本文が無ければ None。
pub fn last_reply(path: &Path) -> Option<String> {
    let mut win = LAST_REPLY_TAIL_START;
    loop {
        let (text, offset) = read_tail(path, win).ok()?;
        let (reply, found) = last_reply_in(&text);
        let enough = reply
            .as_ref()
            .is_some_and(|r| r.chars().count() >= LAST_REPLY_MAX_CHARS);
        if found || offset == 0 || enough {
            return reply;
        }
        if win >= TAIL_MAX {
            let full = std::fs::read(path).ok()?;
            return last_reply_in(&String::from_utf8_lossy(&full)).0;
        }
        win = win.saturating_mul(2);
    }
}

/// 純粋: セッション `id` の会話ファイルのあるフォルダ (`root` = `~/.claude/projects`)。
/// `cwd` (窓が教えたペインの起動フォルダ) のフォルダにあればそこ。無い・`cwd` が
/// 分からない (v0.1.71 以前の窓) ときは `root/*/<id>.jsonl` を探し、いちばん新しく
/// 書かれたフォルダ。どこにも無ければ None。
pub fn find_session_dir(root: &Path, cwd: Option<&Path>, id: &uuid::Uuid) -> Option<PathBuf> {
    let name = format!("{id}.jsonl");
    if let Some(cwd) = cwd {
        let dir = root.join(encode_project_dir(cwd));
        if dir.join(&name).is_file() {
            return Some(dir);
        }
    }
    std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let dir = entry.path();
            let modified = std::fs::metadata(dir.join(&name)).ok()?.modified().ok()?;
            Some((modified, dir))
        })
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, dir)| dir)
}

/// セッション `id` の最後の返答の本文 (切らずに全部・[`last_reply`])。会話ファイルは
/// [`find_session_dir`] で探し、続きの id に移っていたら `continued-in` をたどった最新の
/// ファイルを読む。`root` は `~/.claude/projects` (テストでは一時フォルダ)。
pub fn last_reply_of(root: &Path, cwd: Option<&Path>, id: &uuid::Uuid) -> Option<String> {
    let dir = find_session_dir(root, cwd, id)?;
    let path_of = |i: &uuid::Uuid| dir.join(format!("{i}.jsonl"));
    let newest =
        crate::restore::follow_chain(*id, |i| continued_in(&path_of(i)), |i| path_of(i).is_file());
    last_reply(&path_of(&newest))
}

/// モデル ID を人間が読める短縮表記にする。
///
/// ```text
/// claude-opus-4-8           -> Opus 4.8
/// claude-fable-5            -> Fable 5
/// claude-haiku-4-5-20251001 -> Haiku 4.5
/// claude-opus-4-8[1m]       -> Opus 4.8 (1M)
/// (規則に当てはまらないもの)  -> 生の ID をそのまま
/// ```
pub fn pretty_model(id: &str) -> String {
    let (base, one_m) = match id.strip_suffix("[1m]") {
        Some(b) => (b, true),
        None => (id, false),
    };
    let Some(rest) = base.strip_prefix("claude-") else {
        return id.to_string();
    };
    let mut parts: Vec<&str> = rest.split('-').filter(|s| !s.is_empty()).collect();
    // 末尾の 8 桁日付 (例: -20251001) は表示しない。
    if parts
        .last()
        .is_some_and(|s| s.len() == 8 && s.chars().all(|c| c.is_ascii_digit()))
    {
        parts.pop();
    }
    let Some((family, version)) = parts.split_first() else {
        return id.to_string();
    };
    // バージョンが数値トークンだけで構成されていなければ規則の対象外。
    if version.is_empty()
        || !version
            .iter()
            .all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
    {
        return id.to_string();
    }
    let mut out = String::with_capacity(base.len());
    let mut chars = family.chars();
    if let Some(first) = chars.next() {
        out.extend(first.to_uppercase());
        out.push_str(chars.as_str());
    }
    out.push(' ');
    out.push_str(&version.join("."));
    if one_m {
        out.push_str(" (1M)");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    // ---- encode_project_dir ------------------------------------------------

    #[test]
    fn encodes_windows_path() {
        let p = PathBuf::from(r"C:\Users\me\proj");
        // ドライブのコロンも `-` になるので `C--` で始まる。
        assert_eq!(encode_project_dir(&p), "C--Users-me-proj");
    }

    #[test]
    fn encodes_unix_path() {
        let p = PathBuf::from("/home/me/proj");
        assert_eq!(encode_project_dir(&p), "-home-me-proj");
    }

    #[test]
    fn encodes_path_with_underscore_and_dot() {
        // 実データ: C--Users-mitam-Desktop-work-30-XTP2-POST-r5--docs-...
        let p = PathBuf::from(r"C:\work\30_XTP2_POST_r5\.docs");
        assert_eq!(encode_project_dir(&p), "C--work-30-XTP2-POST-r5--docs");
    }

    #[test]
    fn encodes_non_ascii_one_dash_per_char() {
        // 実データ: C--Users-mitam-Desktop-work-50----
        let p = PathBuf::from(r"C:\work\50_ブログ");
        assert_eq!(encode_project_dir(&p), "C--work-50----");
    }

    // ---- parsing -----------------------------------------------------------

    #[test]
    fn empty_jsonl_gives_no_usage() {
        let info = session_info_from_str("");
        assert!(info.usage.is_none());
        assert!(info.model.is_none());
    }

    #[test]
    fn usage_takes_last_message() {
        let jsonl = r#"
{"type":"user","message":{"role":"user"}}
{"type":"assistant","message":{"role":"assistant","model":"claude-opus-4-8","usage":{"input_tokens":1000,"cache_read_input_tokens":500,"output_tokens":200}}}
{"type":"assistant","message":{"role":"assistant","model":"claude-opus-4-8","usage":{"input_tokens":1500,"cache_read_input_tokens":800,"output_tokens":300}}}
"#;
        let info = session_info_from_str(jsonl);
        assert_eq!(info.usage.unwrap().used, 1500 + 800 + 300);
    }

    #[test]
    fn tolerates_malformed_lines() {
        let jsonl =
            "garbage\n{\"type\":\"assistant\",\"message\":{\"usage\":{\"input_tokens\":42}}}\n";
        let info = session_info_from_str(jsonl);
        assert_eq!(info.usage.unwrap().used, 42);
    }

    #[test]
    fn parses_model_from_last_assistant_line() {
        let jsonl = r#"
{"type":"assistant","message":{"model":"claude-fable-5","usage":{"input_tokens":10}}}
{"type":"assistant","message":{"model":"claude-opus-4-8","usage":{"input_tokens":20}}}
"#;
        assert_eq!(
            session_info_from_str(jsonl).model.as_deref(),
            Some("claude-opus-4-8")
        );
    }

    #[test]
    fn model_switch_mid_session_takes_latest() {
        // 実観測: 同一セッション内で fable-5 -> opus-4-8 に切り替わる。
        let jsonl = r#"
{"type":"assistant","message":{"model":"claude-fable-5","usage":{"input_tokens":10}}}
{"type":"user","message":{"role":"user","content":"<command-name>/model</command-name>"}}
{"type":"assistant","message":{"model":"claude-opus-4-8","usage":{"input_tokens":20}}}
"#;
        assert_eq!(
            session_info_from_str(jsonl).model.as_deref(),
            Some("claude-opus-4-8")
        );
    }

    #[test]
    fn skips_synthetic_model_and_takes_previous_real_one() {
        // 実データにセッション最終行が <synthetic> のケースがある。
        let jsonl = r#"
{"type":"assistant","message":{"model":"claude-opus-4-8","usage":{"input_tokens":1000,"output_tokens":50}}}
{"type":"assistant","message":{"model":"<synthetic>","id":"66cbae66-615f-4775-9cb4-8d31b8712f4e","usage":{"input_tokens":0,"output_tokens":0}}}
"#;
        let info = session_info_from_str(jsonl);
        assert_eq!(info.model.as_deref(), Some("claude-opus-4-8"));
        // synthetic の全ゼロ usage で上書きされていないこと (既存バグの回帰防止)。
        assert_eq!(info.usage.unwrap().used, 1050);
    }

    #[test]
    fn ignores_non_assistant_lines() {
        let jsonl = r#"
{"type":"user","message":{"model":"claude-opus-4-8","usage":{"input_tokens":999}}}
{"type":"mode","mode":"normal"}
"#;
        let info = session_info_from_str(jsonl);
        assert!(info.model.is_none());
        assert!(info.usage.is_none());
    }

    // ---- context window inference -----------------------------------------

    #[test]
    fn window_stays_at_first_tier_below_threshold() {
        let jsonl = r#"{"type":"assistant","message":{"model":"claude-opus-4-8","usage":{"input_tokens":150000}}}"#;
        let u = session_info_from_str(jsonl).usage.unwrap();
        assert_eq!(u.window, 200_000);
        assert_eq!(u.used, 150_000);
    }

    #[test]
    fn window_promotes_when_usage_exceeds_a_tier() {
        // 200k を超えた時点で「窓は 200k ではありえない」ことが確定する。
        let jsonl = r#"{"type":"assistant","message":{"model":"claude-opus-4-8","usage":{"input_tokens":237532}}}"#;
        let u = session_info_from_str(jsonl).usage.unwrap();
        assert_eq!(u.window, 1_000_000);
        // 100% に張り付かず、正しい比率になる。
        assert!((u.ratio() - 0.237_532).abs() < 0.001, "{}", u.ratio());
    }

    #[test]
    fn window_stays_promoted_after_compaction_drops_usage() {
        // compact でコンテキストが縮んでも窓は 1M のまま (peak が単調増加)。
        let jsonl = r#"
{"type":"assistant","message":{"model":"claude-opus-4-8","usage":{"input_tokens":344593}}}
{"type":"assistant","message":{"model":"claude-opus-4-8","usage":{"input_tokens":40000}}}
"#;
        let u = session_info_from_str(jsonl).usage.unwrap();
        assert_eq!(u.used, 40_000);
        assert_eq!(u.window, 1_000_000, "compact 後に 200k へ戻ってはいけない");
    }

    #[test]
    fn window_promotion_survives_incremental_refresh() {
        // 追記読みでも peak は持ち越される。
        let (_d, path) = write_tmp(
            "w.jsonl",
            "{\"type\":\"assistant\",\"message\":{\"model\":\"claude-opus-4-8\",\"usage\":{\"input_tokens\":344593}}}\n",
        );
        let mut t = SessionTailer::new(Some(path.clone()));
        t.refresh();
        assert_eq!(t.info().usage.unwrap().window, 1_000_000);

        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(b"{\"type\":\"assistant\",\"message\":{\"model\":\"claude-opus-4-8\",\"usage\":{\"input_tokens\":50000}}}\n").unwrap();
        drop(f);
        t.refresh();
        let u = t.info().usage.unwrap();
        assert_eq!(u.used, 50_000);
        assert_eq!(u.window, 1_000_000);
    }

    #[test]
    fn window_caps_at_largest_tier() {
        let jsonl = r#"{"type":"assistant","message":{"model":"claude-opus-4-8","usage":{"input_tokens":9000000}}}"#;
        let u = session_info_from_str(jsonl).usage.unwrap();
        assert_eq!(u.window, 1_000_000);
        assert_eq!(u.ratio(), 1.0, "上限を超えたら 100% に張り付く");
    }

    #[test]
    fn model_none_when_no_assistant_line() {
        let jsonl = "{\"type\":\"user\",\"message\":{\"role\":\"user\"}}\n";
        assert!(session_info_from_str(jsonl).model.is_none());
    }

    // ---- tail read ---------------------------------------------------------

    fn write_tmp(name: &str, body: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        let mut f = File::create(&path).unwrap();
        f.write_all(body.as_bytes()).unwrap();
        (dir, path)
    }

    #[test]
    fn tail_read_drops_partial_first_line() {
        let body = "{\"type\":\"assistant\",\"message\":{\"model\":\"claude-fable-5\"}}\n\
                    {\"type\":\"assistant\",\"message\":{\"model\":\"claude-opus-4-8\"}}\n";
        let (_d, path) = write_tmp("s.jsonl", body);
        // 2 行目の途中から始まる窓を要求する。
        let win = 30;
        let (text, off) = read_tail(&path, win).unwrap();
        assert!(off > 0, "窓が先頭に届いてしまっている");
        // 欠けた行は捨てられ、完結した行だけが残る。
        for line in text.lines() {
            assert!(serde_json::from_str::<serde_json::Value>(line).is_ok());
        }
    }

    #[test]
    fn tail_read_keeps_utf8_intact_with_multibyte() {
        // 非 ASCII を大量に含む行をバイト境界で切っても壊れないこと。
        let mut body = String::new();
        for i in 0..50 {
            body.push_str(&format!(
                "{{\"type\":\"assistant\",\"message\":{{\"model\":\"claude-opus-4-8\",\"note\":\"日本語のテキスト{i}\",\"usage\":{{\"input_tokens\":{i}}}}}}}\n"
            ));
        }
        let (_d, path) = write_tmp("ja.jsonl", &body);
        let (text, _) = read_tail(&path, 100).unwrap();
        for line in text.lines() {
            assert!(serde_json::from_str::<serde_json::Value>(line).is_ok());
        }
    }

    #[test]
    fn tail_widens_window_when_first_window_has_no_assistant_line() {
        // 先頭に assistant 行、その後に巨大な非 assistant 行を置く。初期窓には
        // assistant 行が入らないので、ウィンドウが広がって初めて見つかる。
        let filler = "x".repeat(100 * 1024);
        let body = format!(
            "{{\"type\":\"assistant\",\"message\":{{\"model\":\"claude-opus-4-8\",\"usage\":{{\"input_tokens\":7}}}}}}\n\
             {{\"type\":\"user\",\"pad\":\"{filler}\"}}\n"
        );
        let (_d, path) = write_tmp("wide.jsonl", &body);
        let (info, len) = read_tail_until_found(&path).unwrap();
        assert_eq!(info.model.as_deref(), Some("claude-opus-4-8"));
        assert_eq!(len, body.len() as u64);
    }

    #[test]
    fn tailer_reads_appended_lines_incrementally() {
        let (_d, path) = write_tmp(
            "t.jsonl",
            "{\"type\":\"assistant\",\"message\":{\"model\":\"claude-fable-5\",\"usage\":{\"input_tokens\":10}}}\n",
        );
        let mut t = SessionTailer::new(Some(path.clone()));
        t.refresh();
        assert_eq!(t.state(), SessionState::Ok);
        assert_eq!(t.info().model.as_deref(), Some("claude-fable-5"));

        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(b"{\"type\":\"assistant\",\"message\":{\"model\":\"claude-opus-4-8\",\"usage\":{\"input_tokens\":99}}}\n").unwrap();
        drop(f);

        t.refresh();
        assert_eq!(t.info().model.as_deref(), Some("claude-opus-4-8"));
        assert_eq!(t.info().usage.unwrap().used, 99);
    }

    #[test]
    fn tailer_holds_back_incomplete_trailing_line() {
        let (_d, path) = write_tmp(
            "p.jsonl",
            "{\"type\":\"assistant\",\"message\":{\"model\":\"claude-fable-5\"}}\n",
        );
        let mut t = SessionTailer::new(Some(path.clone()));
        t.refresh();

        // 改行の無い書きかけの行を追記する。
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(b"{\"type\":\"assistant\",\"message\":{\"model\":\"claude-op")
            .unwrap();
        drop(f);
        t.refresh();
        assert_eq!(t.info().model.as_deref(), Some("claude-fable-5"));

        // 続きが書かれて行が完結したら取り込まれる。
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(b"us-4-8\"}}\n").unwrap();
        drop(f);
        t.refresh();
        assert_eq!(t.info().model.as_deref(), Some("claude-opus-4-8"));
    }

    #[test]
    fn tailer_reports_no_session_for_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut t = SessionTailer::new(Some(dir.path().join("nope.jsonl")));
        t.refresh();
        assert_eq!(t.state(), SessionState::NoSession);
        assert!(t.info().model.is_none());
    }

    #[test]
    fn tailer_resets_when_file_shrinks() {
        let (_d, path) = write_tmp(
            "r.jsonl",
            "{\"type\":\"assistant\",\"message\":{\"model\":\"claude-opus-4-8\"}}\n",
        );
        let mut t = SessionTailer::new(Some(path.clone()));
        t.refresh();
        assert_eq!(t.info().model.as_deref(), Some("claude-opus-4-8"));

        // より短い内容で置き換える。
        std::fs::write(
            &path,
            "{\"type\":\"assistant\",\"message\":{\"model\":\"claude-fable-5\"}}\n",
        )
        .unwrap();
        t.refresh();
        assert_eq!(t.info().model.as_deref(), Some("claude-fable-5"));
    }

    #[test]
    fn tailer_disable_clears_state() {
        let (_d, path) = write_tmp(
            "d.jsonl",
            "{\"type\":\"assistant\",\"message\":{\"model\":\"claude-opus-4-8\"}}\n",
        );
        let mut t = SessionTailer::new(Some(path));
        t.refresh();
        assert!(t.info().model.is_some());
        t.disable();
        assert!(t.info().model.is_none());
        assert_eq!(t.state(), SessionState::NoSession);
    }

    // ---- ペインの中の /resume に追従 (v0.1.79) ---------------------------------

    const PANE_ID: &str = "11111111-2222-4333-8444-555555555555";

    /// 別の会話を `/resume` したあと、ペインの claude が書く行 (最上位の
    /// `session_id` がペインの ID、`sessionId` は開いた会話の ID)。実データの形。
    fn resumed_line(file_id: &str) -> String {
        format!(
            "{{\"type\":\"assistant\",\"message\":{{\"model\":\"claude-opus-5-5\"}},\
             \"session_id\":\"{PANE_ID}\",\"sessionId\":\"{file_id}\"}}\n"
        )
    }

    fn write_at(dir: &Path, name: &str, body: &str, mtime: SystemTime) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, body).unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
        path
    }

    fn secs_ago(s: u64) -> SystemTime {
        SystemTime::now() - std::time::Duration::from_secs(s)
    }

    #[test]
    fn live_log_is_the_file_the_pane_writes_into_after_resume() {
        let dir = tempfile::tempdir().unwrap();
        let other = write_at(
            dir.path(),
            "bbbbbbbb.jsonl",
            &format!(
                "{{\"type\":\"user\",\"sessionId\":\"bbbbbbbb\"}}\n{}",
                resumed_line("bbbbbbbb")
            ),
            secs_ago(1),
        );
        let mut scan = LogScan::default();
        assert_eq!(
            find_live_log(dir.path(), PANE_ID, secs_ago(60), &mut scan),
            Some(other)
        );
    }

    #[test]
    fn live_log_skips_files_of_other_panes_and_old_files() {
        let dir = tempfile::tempdir().unwrap();
        // 他のタブの会話 (いちばん新しいが、ペインの ID が無い)。
        write_at(
            dir.path(),
            "other-tab.jsonl",
            "{\"type\":\"assistant\",\"session_id\":\"ffffffff\",\"sessionId\":\"ffffffff\"}\n",
            secs_ago(1),
        );
        // ペインが起動する前に書かれた (目印があっても古い)。
        write_at(
            dir.path(),
            "before.jsonl",
            &resumed_line("before"),
            secs_ago(600),
        );
        let mut scan = LogScan::default();
        assert_eq!(
            find_live_log(dir.path(), PANE_ID, secs_ago(60), &mut scan),
            None
        );

        let ours = write_at(dir.path(), "ours.jsonl", &resumed_line("ours"), secs_ago(5));
        assert_eq!(
            find_live_log(dir.path(), PANE_ID, secs_ago(60), &mut scan),
            Some(ours)
        );
    }

    #[test]
    fn live_log_takes_the_newest_of_the_panes_files() {
        let dir = tempfile::tempdir().unwrap();
        let own = write_at(
            dir.path(),
            &format!("{PANE_ID}.jsonl"),
            "{\"type\":\"user\"}\n",
            secs_ago(30),
        );
        let resumed = write_at(
            dir.path(),
            "resumed.jsonl",
            &resumed_line("resumed"),
            secs_ago(2),
        );
        let mut scan = LogScan::default();
        assert_eq!(
            find_live_log(dir.path(), PANE_ID, secs_ago(60), &mut scan),
            Some(resumed.clone())
        );
        // 自分のファイルに戻って書いた (もう一度 /resume した) ら、そちら。
        File::options()
            .write(true)
            .open(&own)
            .unwrap()
            .set_modified(SystemTime::now())
            .unwrap();
        assert_eq!(
            find_live_log(dir.path(), PANE_ID, secs_ago(60), &mut scan),
            Some(own)
        );
    }

    #[test]
    fn live_log_remembers_a_file_once_it_was_seen_as_the_panes() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_at(dir.path(), "r.jsonl", &resumed_line("r"), secs_ago(3));
        let mut scan = LogScan::default();
        assert_eq!(
            find_live_log(dir.path(), PANE_ID, secs_ago(60), &mut scan),
            Some(path.clone())
        );
        // そのあと目印の無い行 (ai-title など) だけが足されても、ペインのファイルのまま。
        let mut f = File::options().append(true).open(&path).unwrap();
        f.write_all(&vec![b'x'; 70 * 1024]).unwrap();
        f.write_all(b"\n{\"type\":\"ai-title\",\"aiTitle\":\"t\"}\n")
            .unwrap();
        drop(f);
        assert_eq!(
            find_live_log(dir.path(), PANE_ID, secs_ago(60), &mut scan),
            Some(path)
        );
    }

    #[test]
    fn tailer_follows_a_resume_inside_the_pane() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join(format!("{PANE_ID}.jsonl"));
        let mut t = SessionTailer::following(Some(own.clone()), PANE_ID);
        t.refresh();
        assert_eq!(t.state(), SessionState::NoSession);
        assert_eq!(t.path(), Some(own.as_path()));

        // ペインの中で /resume → 開いた会話のファイルに書き始める。
        let resumed = dir.path().join("bbbbbbbb.jsonl");
        std::fs::write(
            &resumed,
            format!(
                "{{\"type\":\"ai-title\",\"aiTitle\":\"tidy-up-docs\",\"sessionId\":\"bbbbbbbb\"}}\n{}",
                resumed_line("bbbbbbbb")
            ),
        )
        .unwrap();
        t.follow_now();
        t.refresh();
        assert_eq!(t.path(), Some(resumed.as_path()));
        assert_eq!(t.state(), SessionState::Ok);
        assert_eq!(t.info().ai_title.as_deref(), Some("tidy-up-docs"));
        assert_eq!(t.info().model.as_deref(), Some("claude-opus-5-5"));
    }

    #[test]
    fn plain_tailer_never_switches_files() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join(format!("{PANE_ID}.jsonl"));
        let mut t = SessionTailer::new(Some(own.clone()));
        std::fs::write(dir.path().join("x.jsonl"), resumed_line("x")).unwrap();
        t.refresh();
        assert_eq!(t.path(), Some(own.as_path()));
        assert_eq!(t.state(), SessionState::NoSession);
    }

    /// 測るだけ (`cargo test find_live_log_cost -- --ignored --nocapture`): 実物の会話の
    /// フォルダ (`CCNEST_FOLLOW_COST_DIR`、無ければ `~/.claude/projects` の下で `*.jsonl` が
    /// いちばん多いフォルダ) に、どこにも無いペインの ID で [`find_live_log`] を当てる。
    /// 1 回目はまだ見ていないファイルの末尾 (多くても [`FOLLOW_TAIL`]) を読み、2 回目は
    /// 増えた所だけを読む (10 秒ごとの探し方の重さ)。フォルダが無ければ何もしない。
    #[test]
    #[ignore]
    fn find_live_log_cost() {
        let count = |d: &Path| -> usize {
            std::fs::read_dir(d).map_or(0, |it| {
                it.flatten()
                    .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("jsonl"))
                    .count()
            })
        };
        let dir = std::env::var_os("CCNEST_FOLLOW_COST_DIR")
            .map(PathBuf::from)
            .or_else(|| {
                std::fs::read_dir(claude_projects_root()?)
                    .ok()?
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .max_by_key(|p| count(p))
            });
        let Some(dir) = dir.filter(|d| d.is_dir()) else {
            println!("find_live_log_cost: no folder, skipped");
            return;
        };
        let id = "00000000-0000-4000-8000-000000000000";
        for (label, since) in [
            ("1 day", secs_ago(24 * 3600)),
            ("all", SystemTime::UNIX_EPOCH),
        ] {
            let recent = std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("jsonl"))
                .filter(|e| {
                    e.metadata()
                        .and_then(|m| m.modified())
                        .is_ok_and(|m| m >= since)
                })
                .count();
            let mut scan = LogScan::default();
            let t = std::time::Instant::now();
            assert_eq!(find_live_log(&dir, id, since, &mut scan), None);
            let first = t.elapsed();
            let t = std::time::Instant::now();
            assert_eq!(find_live_log(&dir, id, since, &mut scan), None);
            let second = t.elapsed();
            println!(
                "find_live_log_cost: since {label}: {recent} of {} jsonl searched; first {:.1} ms, second {:.2} ms",
                count(&dir),
                first.as_secs_f64() * 1e3,
                second.as_secs_f64() * 1e3,
            );
        }
    }

    // ---- task extraction ---------------------------------------------------

    // 素の文字列 content の user 行から task が取れる
    #[test]
    fn user_line_string_content_sets_task() {
        let jsonl = r#"{"type":"user","message":{"role":"user","content":"タブバーの実装をして"}}"#;
        assert_eq!(
            session_info_from_str(jsonl).task.as_deref(),
            Some("タブバーの実装をして")
        );
    }

    // block 配列 content でも最初の text block から取れる
    #[test]
    fn user_line_blocks_content_sets_task() {
        let jsonl = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"fix the tests"}]}}"#;
        assert_eq!(
            session_info_from_str(jsonl).task.as_deref(),
            Some("fix the tests")
        );
    }

    // 複数 user 行は最後が勝つ
    #[test]
    fn task_takes_last_user_line() {
        let jsonl = r#"
{"type":"user","message":{"role":"user","content":"最初の依頼"}}
{"type":"assistant","message":{"model":"claude-opus-4-8","usage":{"input_tokens":10}}}
{"type":"user","message":{"role":"user","content":"次の依頼"}}
"#;
        assert_eq!(
            session_info_from_str(jsonl).task.as_deref(),
            Some("次の依頼")
        );
    }

    // tool_result だけの user 行 (text block なし) は無視して前の task を保持
    #[test]
    fn tool_result_only_user_line_keeps_previous_task() {
        let jsonl = r#"
{"type":"user","message":{"role":"user","content":"本当の依頼"}}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}
"#;
        assert_eq!(
            session_info_from_str(jsonl).task.as_deref(),
            Some("本当の依頼")
        );
    }

    // isMeta:true の user 行は無視
    #[test]
    fn is_meta_user_line_ignored() {
        let jsonl = r#"
{"type":"user","message":{"role":"user","content":"本当の依頼"}}
{"type":"user","isMeta":true,"message":{"role":"user","content":"Caveat: the messages below were generated"}}
"#;
        assert_eq!(
            session_info_from_str(jsonl).task.as_deref(),
            Some("本当の依頼")
        );
    }

    // <command-name> 等のラッパ行・中断通知は無視
    #[test]
    fn wrapper_and_interrupt_user_lines_ignored() {
        let jsonl = r#"
{"type":"user","message":{"role":"user","content":"本当の依頼"}}
{"type":"user","message":{"role":"user","content":"<command-name>/model</command-name>"}}
{"type":"user","message":{"role":"user","content":"<local-command-stdout>done</local-command-stdout>"}}
{"type":"user","message":{"role":"user","content":"<system-reminder>note</system-reminder>"}}
{"type":"user","message":{"role":"user","content":"[Request interrupted by user]"}}
"#;
        assert_eq!(
            session_info_from_str(jsonl).task.as_deref(),
            Some("本当の依頼")
        );
    }

    // summary 行単独なら task に採用、後続の実ユーザー発話があれば上書き
    #[test]
    fn summary_sets_task_and_user_overrides() {
        let only_summary = r#"{"type":"summary","summary":"タブ実装の続き","leafUuid":"x"}"#;
        assert_eq!(
            session_info_from_str(only_summary).task.as_deref(),
            Some("タブ実装の続き")
        );

        let with_user = r#"
{"type":"summary","summary":"タブ実装の続き","leafUuid":"x"}
{"type":"user","message":{"role":"user","content":"色分けもやって"}}
"#;
        assert_eq!(
            session_info_from_str(with_user).task.as_deref(),
            Some("色分けもやって")
        );
    }

    // 複数行のユーザー発話は先頭行のみ
    #[test]
    fn multiline_user_text_takes_first_line() {
        let jsonl =
            r#"{"type":"user","message":{"role":"user","content":"一行目の依頼\n二行目の詳細"}}"#;
        assert_eq!(
            session_info_from_str(jsonl).task.as_deref(),
            Some("一行目の依頼")
        );
    }

    // v0.1.72: Orchestrator から送った文は、1 行目の印を飛ばして次の行 (ゆうさんの
    // 言葉) を名前の材料にする。今の印と昔の印 (親タブから) のどちらも。
    #[test]
    fn sent_marker_line_is_skipped_for_the_next_line() {
        for mark in [
            "（Orchestrator から・ゆうさんの指示）",
            "（親タブから・ゆうさんの指示）",
        ] {
            let jsonl = format!(
                r#"{{"type":"user","message":{{"role":"user","content":"{mark}\nXTP6 の価格を直して\n詳しくは…"}}}}"#
            );
            assert_eq!(
                session_info_from_str(&jsonl).task.as_deref(),
                Some("XTP6 の価格を直して"),
                "{mark}"
            );
            // 印と言葉のあいだに空行があっても、次の空でない行。
            let jsonl = format!(
                r#"{{"type":"user","message":{{"role":"user","content":"  {mark}  \n\n  見本を撮り直して "}}}}"#
            );
            assert_eq!(
                session_info_from_str(&jsonl).task.as_deref(),
                Some("見本を撮り直して"),
                "{mark}"
            );
            // block 配列 content でも同じ。
            let jsonl = format!(
                r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"text","text":"{mark}\nブロックの依頼"}}]}}}}"#
            );
            assert_eq!(
                session_info_from_str(&jsonl).task.as_deref(),
                Some("ブロックの依頼")
            );
        }
    }

    // 印だけの発話は名前の候補にしない (前の発話の名前のまま)。
    #[test]
    fn sent_marker_only_keeps_the_previous_task() {
        let jsonl = r#"
{"type":"user","message":{"role":"user","content":"前の依頼"}}
{"type":"user","message":{"role":"user","content":"（Orchestrator から・ゆうさんの指示）"}}
{"type":"user","message":{"role":"user","content":"（親タブから・ゆうさんの指示）\n\n"}}
"#;
        assert_eq!(
            session_info_from_str(jsonl).task.as_deref(),
            Some("前の依頼")
        );
        // 最初の発話が印だけなら、名前の候補は無いまま。
        let jsonl = r#"{"type":"user","message":{"role":"user","content":"（Orchestrator から・ゆうさんの指示）"}}"#;
        assert_eq!(session_info_from_str(jsonl).task, None);
    }

    // 印の無い発話は今までどおり 1 行目。印が 1 行目でない (文の途中に出る) ときも
    // 1 行目のまま。
    #[test]
    fn text_without_a_leading_marker_is_unchanged() {
        assert_eq!(task_line("ふつうの依頼\n2 行目"), Some("ふつうの依頼"));
        assert_eq!(
            task_line("先に言葉\n（Orchestrator から・ゆうさんの指示）"),
            Some("先に言葉")
        );
        assert_eq!(task_line("  \n  "), None);
        // 印と同じ行に続きがあれば、その続き。
        assert_eq!(
            task_line("（Orchestrator から・ゆうさんの指示） 同じ行の依頼\n次"),
            Some("同じ行の依頼")
        );
        // 似ているが別の括弧書きは印ではない。
        assert_eq!(
            task_line("（メモ）あとで見る\n次"),
            Some("（メモ）あとで見る")
        );
    }

    // 200 文字を超える発話は打ち切られる (char 境界安全)
    #[test]
    fn long_user_text_truncated() {
        let long = "あ".repeat(300);
        let jsonl = format!(r#"{{"type":"user","message":{{"role":"user","content":"{long}"}}}}"#);
        let task = session_info_from_str(&jsonl).task.unwrap();
        assert_eq!(task.chars().count(), 200);
    }

    // ai-title / custom-title は最後の行が勝つ (空の行は無視)
    #[test]
    fn ai_and_custom_titles_take_last_line() {
        let jsonl = r#"
{"type":"ai-title","aiTitle":"fix-login-bug","sessionId":"s"}
{"type":"custom-title","customTitle":"手動の名前","sessionId":"s"}
{"type":"ai-title","aiTitle":"japanese-tab-names","sessionId":"s"}
{"type":"ai-title","aiTitle":"  ","sessionId":"s"}
"#;
        let info = session_info_from_str(jsonl);
        assert_eq!(info.ai_title.as_deref(), Some("japanese-tab-names"));
        assert_eq!(info.custom_title.as_deref(), Some("手動の名前"));
        assert_eq!(info.task, None);
    }

    // 追記読み (インクリメンタル) でも task は更新される
    #[test]
    fn tailer_updates_task_incrementally() {
        let (_d, path) = write_tmp(
            "task.jsonl",
            "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"最初の依頼\"}}\n\
             {\"type\":\"assistant\",\"message\":{\"model\":\"claude-opus-4-8\",\"usage\":{\"input_tokens\":10}}}\n",
        );
        let mut t = SessionTailer::new(Some(path.clone()));
        t.refresh();
        assert_eq!(t.info().task.as_deref(), Some("最初の依頼"));

        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(
            "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"次の依頼\"}}\n"
                .as_bytes(),
        )
        .unwrap();
        drop(f);
        t.refresh();
        assert_eq!(t.info().task.as_deref(), Some("次の依頼"));
    }

    // ---- effort ------------------------------------------------------------

    /// `message` の外 (行の最上位) に `"effort"` を持つ assistant 行。`effort` は JSON のまま。
    fn effort_line(model: &str, effort: &str) -> String {
        format!(
            "{{\"type\":\"assistant\",\"effort\":{effort},\"message\":{{\"model\":\"{model}\",\"usage\":{{\"input_tokens\":5}}}}}}\n"
        )
    }

    #[test]
    fn effort_comes_from_the_top_level_of_the_last_assistant_line() {
        let one = effort_line("claude-opus-5-6", "\"high\"");
        assert_eq!(session_info_from_str(&one).effort.as_deref(), Some("high"));
        let two = effort_line("claude-opus-5-6", "\"medium\"")
            + &effort_line("claude-opus-5-6", "\"xhigh\"");
        assert_eq!(session_info_from_str(&two).effort.as_deref(), Some("xhigh"));
    }

    #[test]
    fn effort_is_cleared_by_a_model_line_without_effort() {
        // 前の行の effort を残すと「Haiku 4.5 high」という無い組み合わせが出る。
        let jsonl = effort_line("claude-opus-5-6", "\"high\"")
            + "{\"type\":\"assistant\",\"message\":{\"model\":\"claude-haiku-4-5-20251001\"}}\n";
        let info = session_info_from_str(&jsonl);
        assert_eq!(info.model.as_deref(), Some("claude-haiku-4-5-20251001"));
        assert_eq!(info.effort, None);
    }

    #[test]
    fn effort_survives_synthetic_and_modelless_lines() {
        let jsonl = effort_line("claude-opus-5-6", "\"high\"")
            + &effort_line("<synthetic>", "\"low\"")
            + "{\"type\":\"assistant\",\"effort\":\"low\",\"message\":{\"usage\":{\"input_tokens\":9}}}\n"
            + "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n";
        let info = session_info_from_str(&jsonl);
        assert_eq!(info.model.as_deref(), Some("claude-opus-5-6"));
        assert_eq!(info.effort.as_deref(), Some("high"));
    }

    #[test]
    fn odd_effort_values_do_not_lose_the_model_or_usage() {
        for odd in [
            "3",
            "null",
            "{\"level\":\"high\"}",
            "\"\"",
            "\"very high\"",
            "\"abcdefghijklm\"",
        ] {
            let info = session_info_from_str(&effort_line("claude-opus-5-6", odd));
            assert_eq!(info.model.as_deref(), Some("claude-opus-5-6"), "{odd}");
            assert_eq!(info.usage.unwrap().used, 5, "{odd}");
            assert_eq!(info.effort, None, "{odd}");
        }
        let info = session_info_from_str(&effort_line("claude-opus-5-6", "\" HIGH \""));
        assert_eq!(info.effort.as_deref(), Some("high"));
    }

    #[test]
    fn tailer_follows_an_effort_change() {
        let (_d, path) = write_tmp("e.jsonl", &effort_line("claude-opus-5-6", "\"high\""));
        let mut t = SessionTailer::new(Some(path.clone()));
        t.refresh();
        assert_eq!(t.info().effort.as_deref(), Some("high"));
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(effort_line("claude-opus-5-6", "\"xhigh\"").as_bytes())
            .unwrap();
        drop(f);
        t.refresh();
        assert_eq!(t.info().effort.as_deref(), Some("xhigh"));
    }

    // ---- pretty_model ------------------------------------------------------

    #[test]
    fn pretty_model_known_ids() {
        assert_eq!(pretty_model("claude-opus-4-8"), "Opus 4.8");
        assert_eq!(pretty_model("claude-fable-5"), "Fable 5");
        assert_eq!(pretty_model("claude-sonnet-5"), "Sonnet 5");
    }

    #[test]
    fn pretty_model_strips_date_suffix() {
        assert_eq!(pretty_model("claude-haiku-4-5-20251001"), "Haiku 4.5");
    }

    #[test]
    fn pretty_model_1m_suffix() {
        assert_eq!(pretty_model("claude-opus-4-8[1m]"), "Opus 4.8 (1M)");
    }

    #[test]
    fn pretty_model_unknown_passthrough() {
        assert_eq!(pretty_model("gpt-foo"), "gpt-foo");
        assert_eq!(pretty_model("claude-unknown-x"), "claude-unknown-x");
        assert_eq!(pretty_model("claude-opus"), "claude-opus");
        assert_eq!(pretty_model("<synthetic>"), "<synthetic>");
    }

    // ---- continued-in / permissionMode (ccnest --restore) -------------------

    const OLD: &str = "0d0be5c2-3071-4259-9b93-a49d8a60a7cf";
    const NEW1: &str = "7d1547ae-b413-4824-8667-cfb723dd1600";
    const NEW2: &str = "110172ed-ad21-422c-9276-15af36f96a66";

    fn ci(new: &str) -> String {
        format!(
            r#"{{"type":"continued-in","timestamp":"2026-11-30T08:07:42.793Z","sessionId":"{OLD}","continuedInSessionId":"{new}"}}"#
        )
    }

    fn uid(s: &str) -> uuid::Uuid {
        uuid::Uuid::parse_str(s).unwrap()
    }

    const USER: &str = r#"{"parentUuid":"x","isSidechain":false,"type":"user","message":{"role":"user","content":"hi"}}"#;
    const ASSISTANT: &str = r#"{"parentUuid":"x","type":"assistant","message":{"model":"claude-opus-5-5","content":[]}}"#;

    /// 最後の行が continued-in → その行き先。
    #[test]
    fn continued_in_at_the_end_is_followed() {
        let text = [USER, ASSISTANT, &ci(NEW1)].join("\n");
        assert_eq!(scan_continued_in(&text), (Some(uid(NEW1)), true));
    }

    /// 後ろに発話がある continued-in は古い (戻って続けた)。
    #[test]
    fn continued_in_followed_by_a_turn_is_stale() {
        let text = [USER, &ci(NEW1), USER, ASSISTANT].join("\n");
        assert_eq!(scan_continued_in(&text), (None, true));
        let text = [&ci(NEW1), ASSISTANT].join("\n");
        assert_eq!(scan_continued_in(&text).0, None);
    }

    /// 複数回 (送る → 戻る → また送る) は最後の有効な 1 行。
    #[test]
    fn the_last_valid_continued_in_wins() {
        let text = [
            USER,
            &ci(NEW1),
            USER,
            ASSISTANT,
            &ci(NEW2),
            r#"{"type":"cost-state","sessionId":"x"}"#,
        ]
        .join("\n");
        assert_eq!(scan_continued_in(&text), (Some(uid(NEW2)), true));
    }

    /// 入れ子の "type":"assistant" (progress 行の中身など) は発話に数えない。
    /// 発話も印も無いテキストは「決まらない」(全文を読み直す目印)。
    #[test]
    fn nested_types_do_not_count_and_nothing_means_undecided() {
        let nested = r#"{"type":"progress","data":{"message":{"type":"assistant"}}}"#;
        let text = [&ci(NEW1), nested].join("\n");
        assert_eq!(scan_continued_in(&text), (Some(uid(NEW1)), true));
        assert_eq!(scan_continued_in(r#"{"type":"cost-state"}"#), (None, false));
        assert_eq!(scan_continued_in("{ broken\n"), (None, false));
    }

    /// 末尾で決まらない (末尾に発話も印も無い) ときは全文を読む。
    #[test]
    fn continued_in_reads_the_whole_file_when_the_tail_is_silent() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        let filler = format!(
            "{{\"type\":\"cost-state\",\"pad\":\"{}\"}}",
            "x".repeat(1000)
        );
        let mut text = ci(NEW1);
        for _ in 0..(RESTORE_TAIL as usize / 1000 + 10) {
            text.push('\n');
            text.push_str(&filler);
        }
        std::fs::write(&p, &text).unwrap();
        assert_eq!(continued_in(&p), Some(uid(NEW1)));
        assert_eq!(continued_in(&dir.path().join("none.jsonl")), None);
    }

    #[test]
    fn last_permission_mode_takes_the_last_word() {
        let text = [
            r#"{"type":"permission-mode","permissionMode":"plan","sessionId":"x"}"#,
            r#"{"type":"user","permissionMode":"bypassPermissions","message":{"content":"a"}}"#,
        ]
        .join("\n");
        assert_eq!(
            last_permission_mode_in(&text).as_deref(),
            Some("bypassPermissions")
        );
        let text = format!(
            "{text}\n{}",
            r#"{"type":"permission-mode","permissionMode":"acceptEdits"}"#
        );
        assert_eq!(
            last_permission_mode_in(&text).as_deref(),
            Some("acceptEdits")
        );
        // 英字以外の値・文字列の中の (エスケープされた) 例は数えない。
        let text = format!(
            "{text}\n{}\n{}",
            r#"{"type":"permission-mode","permissionMode":"bad-mode"}"#,
            r#"{"type":"user","message":{"content":"say \"permissionMode\":\"plan\""}}"#
        );
        assert_eq!(
            last_permission_mode_in(&text).as_deref(),
            Some("acceptEdits")
        );
        assert_eq!(last_permission_mode_in(r#"{"type":"user"}"#), None);
    }

    #[test]
    fn last_permission_mode_reads_the_whole_file_when_needed() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        let mut text = r#"{"type":"permission-mode","permissionMode":"plan"}"#.to_string();
        let filler = format!(
            "{{\"type\":\"cost-state\",\"pad\":\"{}\"}}",
            "x".repeat(1000)
        );
        for _ in 0..(RESTORE_TAIL as usize / 1000 + 10) {
            text.push('\n');
            text.push_str(&filler);
        }
        std::fs::write(&p, &text).unwrap();
        assert_eq!(last_permission_mode(&p).as_deref(), Some("plan"));
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        f.write_all(b"\n{\"type\":\"user\",\"permissionMode\":\"acceptEdits\"}")
            .unwrap();
        assert_eq!(last_permission_mode(&p).as_deref(), Some("acceptEdits"));
        assert_eq!(last_permission_mode(&dir.path().join("none.jsonl")), None);
    }

    // ---- 最後の返答 (`--list --last`) -------------------------------------
    // 実物の会話ログの形 (2026-12-13 にこの PC の ~/.claude/projects を読んで確かめた):
    // user 行の content は文字列か [{type: text|tool_result|image}]、assistant 行は
    // 1 行 1 ブロック ([{type: text|tool_use|thinking}])。裏の担当の完了の知らせは
    // `<task-notification>` で始まる user 行 (promptSource: system)。その場で済む
    // コマンドは caveat (isMeta) → `<command-name>` → `<local-command-stdout>` の 3 行。
    // 中身は作り物の短い文。

    fn u(content: &str) -> String {
        serde_json::json!({"type": "user", "isSidechain": false, "message": {"role": "user", "content": content}}).to_string()
    }
    fn u_meta(content: &str) -> String {
        serde_json::json!({"type": "user", "isMeta": true, "isSidechain": false, "message": {"role": "user", "content": content}}).to_string()
    }
    fn tool_result() -> String {
        serde_json::json!({"type": "user", "isSidechain": false, "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "ok"}]}}).to_string()
    }
    fn a_text(text: &str) -> String {
        serde_json::json!({"type": "assistant", "isSidechain": false, "message": {"model": "claude-opus-5-5", "content": [{"type": "text", "text": text}]}}).to_string()
    }
    fn a_block(kind: &str) -> String {
        serde_json::json!({"type": "assistant", "isSidechain": false, "message": {"model": "claude-opus-5-5", "content": [{"type": kind, "thinking": "hmm", "name": "Bash", "input": {}}]}}).to_string()
    }
    fn side_text(text: &str) -> String {
        serde_json::json!({"type": "assistant", "isSidechain": true, "message": {"model": "claude-opus-5-5", "content": [{"type": "text", "text": text}]}}).to_string()
    }
    fn lines(parts: &[String]) -> String {
        parts.join("\n") + "\n"
    }

    /// 最後の人の発話より後ろの、本体の text だけを順につなぐ。
    #[test]
    fn last_reply_joins_the_texts_after_the_last_prompt() {
        let text = lines(&[
            u("前の頼み"),
            a_text("前の返答"),
            u("今の頼み"),
            a_block("thinking"),
            a_text("調べるね。"),
            a_block("tool_use"),
            tool_result(),
            side_text("サブエージェントの文"),
            a_text("終わったよ。\n\n▼ ゆうさんの判断待ち\n・A か B か"),
            r#"{"type":"system","subtype":"turn_duration","durationMs":5}"#.to_string(),
        ]);
        assert_eq!(
            last_reply_in(&text),
            (
                Some("調べるね。\n\n終わったよ。\n\n▼ ゆうさんの判断待ち\n・A か B か".to_string()),
                true
            )
        );
    }

    /// 続きの合図 (裏の担当の完了の知らせ) もターンの始まり。リマインダ・中断の知らせ・
    /// tool_result は始まりではない。
    #[test]
    fn last_reply_starts_at_a_task_notification() {
        let text = lines(&[
            u("頼み"),
            a_text("担当に渡した。"),
            u_meta("<system-reminder>x</system-reminder>"),
            u("<task-notification>\n<task-id>a1</task-id>\n</task-notification>"),
            a_text("担当の報告を読んだ。"),
            u("<system-reminder>y</system-reminder>"),
            u("[Request interrupted by user]"),
        ]);
        assert_eq!(
            last_reply_in(&text).0.as_deref(),
            Some("担当の報告を読んだ。")
        );
    }

    /// その場で済むコマンド (`/model`) は区切りにしない。Claude に頼むコマンド (スキル)
    /// は区切り。
    #[test]
    fn last_reply_skips_local_commands_but_not_skills() {
        let local = lines(&[
            u("頼み"),
            a_text("返答。"),
            u_meta("<local-command-caveat>Caveat</local-command-caveat>"),
            u("<command-name>/model</command-name>\n<command-message>model</command-message>"),
            u("<local-command-stdout>Set model</local-command-stdout>"),
        ]);
        assert_eq!(last_reply_in(&local), (Some("返答。".to_string()), true));
        let skill = lines(&[
            u("頼み"),
            a_text("返答。"),
            u("<command-message>ship</command-message>\n<command-name>/ship</command-name>"),
            u_meta("スキルの中身"),
            a_text("スキルの返答。"),
        ]);
        assert_eq!(last_reply_in(&skill).0.as_deref(), Some("スキルの返答。"));
    }

    /// 発話のあと本文がまだ無い・本文が 1 つも無い → None。始まりが無いテキストは
    /// found = false (広げて読む目印)。
    #[test]
    fn last_reply_none_and_not_found() {
        let text = lines(&[
            u("前"),
            a_text("前の返答"),
            u("今の頼み"),
            a_block("tool_use"),
        ]);
        assert_eq!(last_reply_in(&text), (None, true));
        let text = lines(&[a_text("途中から"), a_block("tool_use"), a_text("続き")]);
        assert_eq!(
            last_reply_in(&text),
            (Some("途中から\n\n続き".to_string()), false)
        );
        assert_eq!(last_reply_in("{ broken\n"), (None, false));
        assert_eq!(last_reply_in(""), (None, false));
    }

    /// 末尾 4,000 文字 (文字の境目)・切ったら先頭に `…`。
    #[test]
    fn tail_chars_cuts_on_char_boundaries() {
        assert_eq!(tail_chars("あいう", 3), "あいう");
        assert_eq!(tail_chars("あいうえお", 2), "…えお");
        assert_eq!(tail_chars("", 5), "");
        let long = "字".repeat(LAST_REPLY_MAX_CHARS + 10);
        let cut = tail_chars(&long, LAST_REPLY_MAX_CHARS);
        assert_eq!(cut.chars().count(), LAST_REPLY_MAX_CHARS + 1);
        assert!(cut.starts_with('…'));
    }

    /// ファイルから: 始まりが末尾の窓に無ければ広げて読む。
    #[test]
    fn last_reply_reads_more_when_the_turn_starts_earlier() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        let mut parts = vec![u("前"), a_text("前の返答"), u("頼み"), a_text("最初の文")];
        let pad = tool_result().replace("\"ok\"", &format!("\"{}\"", "x".repeat(1000)));
        for _ in 0..(LAST_REPLY_TAIL_START as usize / 1000 + 50) {
            parts.push(a_block("tool_use"));
            parts.push(pad.clone());
        }
        parts.push(a_text("最後の文"));
        std::fs::write(&p, lines(&parts)).unwrap();
        assert_eq!(last_reply(&p).as_deref(), Some("最初の文\n\n最後の文"));
        assert_eq!(last_reply(&dir.path().join("none.jsonl")), None);
    }

    /// フォルダの探し方 (cwd のフォルダ → 無ければ全部から) と continued-in のたどり方。
    #[test]
    fn last_reply_of_finds_the_folder_and_follows_continued_in() {
        let root = tempfile::tempdir().unwrap();
        let cwd = Path::new(r"C:\w\app");
        let dir = root.path().join(encode_project_dir(cwd));
        std::fs::create_dir_all(&dir).unwrap();
        let old = uid(OLD);
        std::fs::write(
            dir.join(format!("{OLD}.jsonl")),
            lines(&[u("頼み"), a_text("古い返答"), ci(NEW1)]),
        )
        .unwrap();
        std::fs::write(
            dir.join(format!("{NEW1}.jsonl")),
            lines(&[u("続きの頼み"), a_text("新しい返答")]),
        )
        .unwrap();
        assert_eq!(
            find_session_dir(root.path(), Some(cwd), &old),
            Some(dir.clone())
        );
        assert_eq!(
            last_reply_of(root.path(), Some(cwd), &old).as_deref(),
            Some("新しい返答")
        );
        // cwd が分からない (古い窓)・違う cwd → 全部のフォルダから探す
        assert_eq!(find_session_dir(root.path(), None, &old), Some(dir.clone()));
        assert_eq!(
            last_reply_of(root.path(), Some(Path::new(r"C:\other")), &old).as_deref(),
            Some("新しい返答")
        );
        // どこにも無い
        assert_eq!(find_session_dir(root.path(), Some(cwd), &uid(NEW2)), None);
        assert_eq!(last_reply_of(root.path(), None, &uid(NEW2)), None);
    }
}

// Version History
// ver0.1 - 2026-04-25 - Initial JSONL context-usage parser.
// ver0.2 - 2026-07-20 - Fixed encode_project_dir (non-alphanumeric -> '-'; the
//                       old rule never matched a real ~/.claude/projects dir, so
//                       context usage silently showed "(no session yet)").
//                       Added model extraction (<synthetic> excluded), byte-based
//                       incremental tail reading (SessionTailer) to remove
//                       multi-MB full-file parses from the render path, and
//                       pretty_model() for short display names.
// ver0.3 - 2026-07-20 - Infer the context window instead of hardcoding 200k.
//                       Nothing on disk states a session's window (the transcript
//                       strips the `[1m]` model suffix), but usage above a tier
//                       proves the window is larger — a prompt cannot exceed its
//                       own window. Peak usage is monotonic so compaction never
//                       demotes the window back. CCNEST_CONTEXT_WINDOW still wins.
// ver0.4 - 2026-08-11 - SessionInfo.task: 最後の実ユーザー発話 (user 行) または
//                       summary 行からタスク表示用文字列を抽出。tool_result のみ /
//                       isMeta / コマンドラッパ / 中断通知は除外。OSC タイトルが
//                       取れないペインのフォールバック表示に使う。
// ver0.8 - 2026-10-24 - SessionInfo.ai_title / custom_title: ai-title 行と
//                       custom-title 行 (/rename) を拾う。日本語タブ名の元。
// ver0.9 - 2026-12-05 - For `ccnest --restore` (one read, not in SessionTailer):
//                       scan_continued_in / continued_in (the last continued-in
//                       line with no user / assistant line after it) and
//                       last_permission_mode_in / last_permission_mode (the
//                       last "permissionMode":"<letters>"). Tail 512 KB, then
//                       the whole file when the tail does not decide.
// ver0.10 - 2026-12-13 - v0.1.72 `ccnest --list --last`: last_reply_in (pure: the main assistant
//                       texts after the last prompt or continuation such as <task-notification>;
//                       thinking / tool_use / sidechain / meta / tool_result-only / reminders /
//                       interrupt notes are not turns; a local slash command is undone by its
//                       <local-command-stdout>), tail_chars (last N chars, "…" when cut),
//                       last_reply (tail 256 KB doubling to 8 MB, then the whole file),
//                       find_session_dir (cwd folder, else projects/*/<id>.jsonl newest) and
//                       last_reply_of (follows continued-in with restore::follow_chain).
// ver0.11 - 2026-12-13 - v0.1.72: the mark that the Orchestrator puts on the first line of a sent
//                       text (SENT_MARKERS: 「（Orchestrator から・ゆうさんの指示）」 and the older
//                       「（親タブから・ゆうさんの指示）」) is not a task: task_line skips it and takes
//                       the next non-empty line (or the rest of the same line); a text with only
//                       the mark is not a task (the previous one stays). The tab name, the AI title
//                       input and the AI group input all read SessionInfo.task, so all three skip it.
// ver0.12 - 2026-12-19 - v0.1.79: a /resume inside the pane is followed. SessionTailer::following
//                        (pane id) looks every FOLLOW_EVERY (10 s) for the file the pane's claude
//                        writes into (find_live_log: *.jsonl in the same folder written since the
//                        pane started, newest first; <pane id>.jsonl or one whose tail has the
//                        top-level "session_id":"<pane id>"; LogScan remembers how far each file
//                        was searched and which files are the pane's) and reads that file from
//                        the start. SessionTailer::new never switches. path() / follow_now().
//                        find_live_log_cost (ignored) measures one search on a real folder.
// ver0.13 - 2027-01-01 - v0.1.84: SessionInfo.effort, from the top-level "effort" of the same
//                        assistant line as the model (effort_label; cleared when that line has none).
