//! 左のセッション一覧のグループを AI (Haiku) で自動で付ける (v0.1.65 P3)。
//!
//! タブ名が決まったあと、`tab-groups.json` に記録の無いセッションにだけ 1 回、
//! 「今あるグループ」「タブの名前」「会話の話題 (ai-title)」「最後の依頼」を
//! `claude -p --model haiku` に渡してグループ名を 1 つ返させる。返ってきたら
//! `by: "ai"` で保存する (`App::refresh_auto_groups`)。
//!
//! - 頼みはタブ名と同じ 1 本の列 ([`crate::claude::haiku`]) に並ぶ
//! - 手で付けた／外した (`by: "user"`) もの・すでに AI が付けたものには頼まない。
//!   話題が変わっても自動では付け直さない (行が勝手に別のグループへ飛ばない)。
//!   右クリックの「グループを付け直す」で頼み直す
//! - 返事が空・失敗・時間切れ・名前にならない返事は未分類のまま、[`RETRY_AFTER`]
//!   おいて頼み直す (1 セッションにつきこの起動中 [`MAX_ATTEMPTS`] 回まで)。
//!   1 回の失敗で、窓を閉じるまで未分類のままにしないため
//! - 返ってきた名前は、今あるグループと大文字小文字・全角半角・空白をならして
//!   照らし、同じなら今ある綴りに寄せる ([`settle`])。その前に別名の表
//!   ([`crate::group_alias`]) で短い綴りにそろえる (XToolsPro6 → XTP6)
//! - `CCNEST_AUTO_GROUP=off` で無効 (手で分けるだけ)。claude が見つからないときも無効
//!
//! 文面を試すときは `scripts/dev/try_group_prompt.py` (この [`SYSTEM_PROMPT`] を読み、
//! [`build_input`] と同じ形の入力で本体と同じ呼び方をする)。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::claude::haiku::{Haiku, Job};
use crate::claude::jp_title::clean_title;
use crate::group_alias::{canon, Aliases};
use crate::sidebar::sessions::{HELD_GROUP, OLD_PARENT_GROUP, PARENT_GROUP, UNGROUPED};

/// グループを決める文面。改行を入れない (claude が `.cmd` のときも 1 つの引数で
/// 渡せるように)。2026-12-12 に実物のタブで試して決めた
/// (`scripts/dev/group_prompt_v2.txt` が出発点)。
///
/// - g1: v2 の文面に「会話の話題」「最後の依頼」を足しただけ → 28 本中 16 本が雑務
///   (ccnest・ココナラの話題まで雑務)・英語の話題に英語の説明文を返した
/// - g2: 手順を「名前を探す → 今あるグループと照らす → 無ければ雑務」に、
///   英語の kebab-case の話題からも名前を拾う例、説明文を書かない、を足した
///   → 雑務 13 本・ccnest とココナラは別のグループに。英語の話題に日本語の説明文
///   を返したタブが 1 本・Trello の用事がそれだけでグループになった
/// - g3: 「グループ名だけ」を最初にも書く・道具の使い方や設定・カードの更新は雑務
///
/// 文面を変えたら [`PROMPT_VERSION`] も上げる。
pub const SYSTEM_PROMPT: &str =
    "ターミナルのタブ (1 本が 1 つの会話) を、案件・製品ごとのグループに分けます。\
入力 (今あるグループ・タブの名前・会話の話題・最後の依頼) を読んで、このタブが入るグループ名を 1 つだけ返す。\
返事はグループ名そのものだけ (1 行・説明や文章を書かない・入力が英語でも同じ)。\
手順: 1. タブの名前と会話の話題 (英語の kebab-case のこともある) から、製品・案件・サービス・ツール・サイトの名前を探す。\
英字の固有名詞 (ccnest・Spike・XTP6・Affilia など) やカタカナのサービス名 (ココナラ・ダンススクールなど) は、\
知らない名前でもそれ 1 つが製品。英語の話題に出てくる名前は日本語の呼び名に直してよい \
(coconala → ココナラ、dance-school → ダンススクール)。\
2. 見つけた名前が「今あるグループ」のどれかと同じ (または明らかな言い換え・略称) なら、そのグループ名を一字一句そのまま返す。\
違えば、見つけた名前を新しいグループ名として返す。名前の入っていないタブを、似ていそうという理由で今あるグループに入れない。\
3. どこにも製品・案件の名前が無い (PC の設定・調べもの・買い物・相談・空きセッション・1 回きりの用事) ときだけ「雑務」。\
ブラウザ・OS・Trello のような道具の使い方や設定、カードやメモの更新だけの用事も「雑務」。\
最後の依頼は、名前が見つからないときの参考。「続き」「進めて」のような中身の無い依頼は無視する。\
グループ名の形: 名前そのものだけ・全角 6 文字まで。作業の種類 (修正・確認・記事・設計・E2E・出品案・再出品・配布・\
残作業・移行) や段階 (段3・P1・G1) は入れない。同じ製品の記事・動画・設計・検査は、どれもその製品のグループ。\
例: 「XTP6 価格改定」→ XTP6、「Affilia残作業」→ Affilia、「ネームギアDNS 段2」→ ネームギア、\
namegear-dns-change → ネームギア、ccnest-tab-rename → ccnest、coconala-listing-draft → ココナラ、\
「Windows視覚効果」→ 雑務、「空きセッション 1」→ 雑務。\
もう一度: グループ名だけを 1 行で返す (決められなければ「雑務」)。引用符・句読点・絵文字は付けない。";

/// [`SYSTEM_PROMPT`] の版 (試すときの控え・履歴に書く)。保存済みのグループは
/// 版が変わっても付け直さない (付け直しは右クリックから)。
pub const PROMPT_VERSION: &str = "g3";

/// 入力に入れるタブの名前の長さ (文字)。
pub const NAME_MAX_CHARS: usize = 60;
/// 入力に入れる最後の依頼の長さ (文字)。
pub const LAST_REQUEST_MAX_CHARS: usize = 200;

/// 失敗した頼み (失敗・時間切れ・名前にならない返事) を頼み直すまでの待ち。
pub const RETRY_AFTER: Duration = Duration::from_secs(60);
/// 1 セッションに頼む回数の上限 (この起動中。「グループを付け直す」で数え直す)。
pub const MAX_ATTEMPTS: u8 = 3;

/// 純粋関数: 失敗した頼みを頼み直してよいか (`attempts` = これまでに頼んだ回数、
/// `wait` = 頼み直すまでの待ち)。
pub fn may_retry(attempts: u8, failed_at: Instant, now: Instant, wait: Duration) -> bool {
    attempts < MAX_ATTEMPTS && now.saturating_duration_since(failed_at) >= wait
}

/// `CCNEST_AUTO_GROUP_RETRY_SEC` の値から、頼み直すまでの待ち (秒の整数。無い・
/// 読めないときは [`RETRY_AFTER`])。E2E が待ちを短く／長くするための口。
pub fn retry_after_from_env(value: Option<&str>) -> Duration {
    value
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(RETRY_AFTER, Duration::from_secs)
}

/// `CCNEST_AUTO_GROUP` の値から、自動で付けるか (`off` / `0` で付けない)。
pub fn enabled_by_env(value: Option<&str>) -> bool {
    !value
        .map(str::trim)
        .is_some_and(|v| v.eq_ignore_ascii_case("off") || v == "0")
}

/// 純粋関数: 最後の発話が「依頼」として読めるか。Claude Code の会話ログの user 行には、
/// 裏の作業の知らせ (`<task-notification>`)・`!` のコマンドとその出力 (`<bash-stdout>`)・
/// 貼った画像 (`[Image #1]`) も入る。これらは話の中身を表さないので入力に入れない。
pub fn is_request(text: &str) -> bool {
    let t = text.trim_start();
    !(t.is_empty() || t.starts_with('<') || t.starts_with('!') || t.starts_with('['))
}

/// Haiku に渡す入力。`existing` = 今あるグループ (この窓のタブに付いている名前。
/// 未分類・保留は入れない)、`shown` = タブに出している名前、`ai_title` = 会話の
/// 話題、`last_user` = 最後の依頼。
pub fn build_input(
    existing: &[String],
    shown: &str,
    ai_title: Option<&str>,
    last_user: Option<&str>,
) -> String {
    let groups = if existing.is_empty() {
        "(まだ無い)".to_string()
    } else {
        existing.join("、")
    };
    let shown: String = shown.trim().chars().take(NAME_MAX_CHARS).collect();
    let mut s = format!("今あるグループ: {groups}\nタブ: {shown}\n");
    if let Some(ai) = ai_title.map(str::trim).filter(|a| !a.is_empty()) {
        s.push_str(&format!("会話の話題: {ai}\n"));
    }
    if let Some(u) = last_user.map(str::trim).filter(|u| is_request(u)) {
        let u: String = u.chars().take(LAST_REQUEST_MAX_CHARS).collect();
        s.push_str(&format!("最後の依頼: {u}\n"));
    }
    s
}

/// 名前のならし (NFKC 相当の最小): 全角の英数字・記号を半角に、大文字を小文字に、
/// 空白 (全角の空白も) を抜く。「ＳＰＩＫＥ」「spike」「Spi ke」は同じになる。
pub fn fold(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3000}' => ' ',
            _ => c,
        })
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// 純粋関数: Haiku の返事をグループ名にする。`clean_title` で 1 行目だけ・引用符
/// なしに整え (長文は捨てる)、「グループ名:」のような前置きを落とす。「未分類」
/// 「保留」は名前にしない (None = 未分類のまま)。別名の表 (`aliases`) で短い綴りに
/// そろえ、今あるグループとならして同じなら、今ある綴りを返す。
pub fn settle(raw: &str, existing: &[String], aliases: &Aliases) -> Option<String> {
    let mut name = clean_title(raw)?;
    for label in ["グループ名", "グループ"] {
        if let Some(rest) = name.strip_prefix(label) {
            let rest = rest.trim_start_matches([':', '：', ' ', '　']);
            if rest.len() < name.len() - label.len() {
                name = clean_title(rest)?;
            }
            break;
        }
    }
    let name = canon(&name, aliases);
    let key = fold(&name);
    if key.is_empty()
        || key == fold(UNGROUPED)
        || key == fold(HELD_GROUP)
        || key == fold(PARENT_GROUP)
        || key == fold(OLD_PARENT_GROUP)
    {
        return None;
    }
    Some(existing_spelling(name, existing))
}

/// 純粋関数: 手で打った・選んだグループ名を、別名の表と、ほかのタブに今ある綴りに
/// そろえる (「XToolsPro6」と打っても XTP6 に入る)。
pub fn settle_typed(name: &str, existing: &[String], aliases: &Aliases) -> String {
    existing_spelling(canon(name, aliases), existing)
}

/// ならして同じ名前が `existing` にあれば、その綴り。無ければ `name` のまま。
fn existing_spelling(name: String, existing: &[String]) -> String {
    let key = fold(&name);
    existing
        .iter()
        .find(|g| fold(g) == key)
        .cloned()
        .unwrap_or(name)
}

/// グループを頼むか決める材料 (タブ 1 本ぶん)。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Candidate {
    /// 自動で付ける (`CCNEST_AUTO_GROUP` が off でなく、claude が見つかった)。
    pub enabled: bool,
    /// Claude のタブ (shell だけのタブには頼まない)。
    pub claude: bool,
    /// 保留 (Alt+C) のタブ。
    pub held: bool,
    /// 親タブ (v0.1.71)。親は自動のグループ分けに頼まない (一覧の一番上に固定)。
    pub parent: bool,
    /// 眠っている (保留で claude を落とした) タブ。
    pub asleep: bool,
    /// タブの名前が決まった (手で付けた名前・`/rename`・日本語の名前のどれか)。
    pub name_settled: bool,
    /// この起動中にもう頼んだ／記録があると分かった。
    pub handled: bool,
    /// 今は頼んでよい (再開待ちのタブを開き終え、claude の起動から少し経った)。
    pub allow: bool,
}

/// 純粋関数: このタブのグループを (記録を見に行く前に) 頼む候補か。
/// 記録 (`tab-groups.json`) の有無は呼び出し側がこのあとで見る。
pub fn wants_group(c: &Candidate) -> bool {
    c.enabled
        && c.claude
        && !c.held
        && !c.parent
        && !c.asleep
        && c.name_settled
        && !c.handled
        && c.allow
}

/// 返事 1 件 (セッション id と、Haiku の標準出力。失敗は None)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub session_id: String,
    pub raw: Option<String>,
}

/// グループの頼み係。2 秒 tick から使う (`App::refresh_auto_groups`)。
pub struct AutoGrouper {
    haiku: Haiku,
    on: bool,
    /// 頼んだ／記録があると分かったセッション (この起動中は見に行かない)。
    handled: HashSet<String>,
    /// セッションごとの頼んだ回数 ([`MAX_ATTEMPTS`] まで)。
    attempts: HashMap<String, u8>,
    /// 失敗した頼み (セッション → 失敗が分かった時刻)。`retry_after` たったら頼み直す。
    failed: HashMap<String, Instant>,
    /// 頼み直すまでの待ち ([`retry_after_from_env`])。
    retry_after: Duration,
    /// 届いた返事 (専用スレッドが足し、tick が取り出す)。
    replies: Arc<Mutex<Vec<Reply>>>,
}

impl AutoGrouper {
    /// 頼まない。テストと無効時に使う。
    pub fn disabled() -> Self {
        Self {
            haiku: Haiku::disabled(),
            on: false,
            handled: HashSet::new(),
            attempts: HashMap::new(),
            failed: HashMap::new(),
            retry_after: RETRY_AFTER,
            replies: Arc::default(),
        }
    }

    /// `haiku` の列を使う。`CCNEST_AUTO_GROUP=off`・claude が見つからないときは無効。
    pub fn from_env(haiku: &Haiku) -> Self {
        let env = std::env::var("CCNEST_AUTO_GROUP").ok();
        if !enabled_by_env(env.as_deref()) || !haiku.is_enabled() {
            return Self::disabled();
        }
        Self {
            haiku: haiku.clone(),
            on: true,
            retry_after: retry_after_from_env(
                std::env::var("CCNEST_AUTO_GROUP_RETRY_SEC").ok().as_deref(),
            ),
            ..Self::disabled()
        }
    }

    /// 自動で付けるか。
    pub fn enabled(&self) -> bool {
        self.on
    }

    /// この起動中にもう頼んだ／記録があると分かったか。
    pub fn is_handled(&self, session_id: &str) -> bool {
        self.handled.contains(session_id)
    }

    /// もう見に行かない (記録があった)。
    pub fn mark_handled(&mut self, session_id: &str) {
        self.handled.insert(session_id.to_string());
    }

    /// もう一度頼めるようにする (「グループを付け直す」)。
    pub fn forget(&mut self, session_id: &str) {
        self.handled.remove(session_id);
        self.attempts.remove(session_id);
        self.failed.remove(session_id);
    }

    /// 頼みが失敗した (失敗・時間切れ・名前にならない返事)。[`RETRY_AFTER`] たったら
    /// [`AutoGrouper::release_retries`] がもう一度頼めるようにする。
    pub fn note_failure(&mut self, session_id: &str, now: Instant) {
        self.failed.insert(session_id.to_string(), now);
    }

    /// 失敗から [`RETRY_AFTER`] たった頼みを、もう一度頼めるようにする (回数の上限まで)。
    /// 上限に達したセッションは、この起動中は未分類のまま。戻り値は頼み直せるように
    /// したセッションの数。
    pub fn release_retries(&mut self, now: Instant) -> usize {
        let due: Vec<String> = self
            .failed
            .iter()
            .filter(|(id, at)| {
                let attempts = self.attempts.get(*id).copied().unwrap_or(0);
                may_retry(attempts, **at, now, self.retry_after)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in &due {
            self.failed.remove(id);
            self.handled.remove(id);
        }
        due.len()
    }

    /// セッション `session_id` のグループを頼む (1 回だけ)。頼んだら true。
    pub fn request(&mut self, session_id: &str, input: String) -> bool {
        if !self.on || !self.handled.insert(session_id.to_string()) {
            return false;
        }
        *self.attempts.entry(session_id.to_string()).or_insert(0) += 1;
        self.failed.remove(session_id);
        let replies = Arc::clone(&self.replies);
        let id = session_id.to_string();
        self.haiku.send(Job {
            system_prompt: SYSTEM_PROMPT,
            input,
            done: Box::new(move |raw| {
                if let Ok(mut r) = replies.lock() {
                    r.push(Reply {
                        session_id: id,
                        raw,
                    });
                }
            }),
        })
    }

    /// 届いた返事を取り出す (古い順)。
    pub fn take_replies(&self) -> Vec<Reply> {
        self.replies
            .lock()
            .map(|mut r| std::mem::take(&mut *r))
            .unwrap_or_default()
    }

    /// 取り出した返事を戻す (名前の入力中などで今は当てない)。先頭へ戻す。
    pub fn put_back(&self, mut replies: Vec<Reply>) {
        if replies.is_empty() {
            return;
        }
        if let Ok(mut r) = self.replies.lock() {
            replies.append(&mut r);
            *r = replies;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// 別名の表が無いときの [`super::settle`]。
    fn settle(raw: &str, existing: &[String]) -> Option<String> {
        super::settle(raw, existing, &Aliases::default())
    }

    #[test]
    fn the_prompt_has_no_newline() {
        // claude が .cmd でも 1 つの引数で渡せるように (Rust は改行入りの引数を .cmd に渡せない)。
        assert!(!SYSTEM_PROMPT.contains('\n'));
        assert!(!SYSTEM_PROMPT.contains('\r'));
        assert!(SYSTEM_PROMPT.contains("雑務"));
    }

    #[test]
    fn env_switch() {
        assert!(enabled_by_env(None));
        assert!(enabled_by_env(Some("")));
        assert!(enabled_by_env(Some("on")));
        assert!(!enabled_by_env(Some("off")));
        assert!(!enabled_by_env(Some(" OFF ")));
        assert!(!enabled_by_env(Some("0")));
    }

    #[test]
    fn build_input_lists_the_groups_and_the_tab() {
        assert_eq!(
            build_input(&names(&["Spike", "雑務"]), " Spike記事 ", Some("spike-article"), Some(" 続きを書いて ")),
            "今あるグループ: Spike、雑務\nタブ: Spike記事\n会話の話題: spike-article\n最後の依頼: 続きを書いて\n"
        );
        assert_eq!(
            build_input(&[], "alpha", None, Some("  ")),
            "今あるグループ: (まだ無い)\nタブ: alpha\n"
        );
    }

    #[test]
    fn noise_in_the_last_request_is_left_out() {
        assert!(is_request("続きを書いて"));
        assert!(is_request("  ccnest を直して"));
        for noise in [
            "<task-notification>",
            "<bash-stdout>WARNING:",
            "! \"/c/Program Files/x.exe\"",
            "[Image #1]",
            "   ",
        ] {
            assert!(!is_request(noise), "{noise:?}");
            assert_eq!(
                build_input(&[], "alpha", Some("a-b"), Some(noise)),
                "今あるグループ: (まだ無い)\nタブ: alpha\n会話の話題: a-b\n"
            );
        }
    }

    #[test]
    fn build_input_cuts_the_name_and_the_last_request() {
        let long_name = "名".repeat(NAME_MAX_CHARS + 5);
        let long_req = "依".repeat(LAST_REQUEST_MAX_CHARS + 5);
        let s = build_input(&[], &long_name, None, Some(&long_req));
        assert!(s.contains(&format!("タブ: {}\n", "名".repeat(NAME_MAX_CHARS))));
        assert!(s.contains(&format!(
            "最後の依頼: {}\n",
            "依".repeat(LAST_REQUEST_MAX_CHARS)
        )));
    }

    #[test]
    fn fold_evens_out_case_width_and_spaces() {
        assert_eq!(fold("ＳＰＩＫＥ"), "spike");
        assert_eq!(fold("Spi ke"), "spike");
        assert_eq!(fold("ＸＴＰ６"), "xtp6");
        assert_eq!(fold("ダンス　スクール"), "ダンススクール");
        assert_ne!(fold("Spike"), fold("Spik"));
    }

    #[test]
    fn settle_takes_the_existing_spelling() {
        let existing = names(&["Spike", "ダンススクール", "XTP6"]);
        assert_eq!(settle("SPIKE\n", &existing).as_deref(), Some("Spike"));
        assert_eq!(settle("「ｘｔｐ６」", &existing).as_deref(), Some("XTP6"));
        assert_eq!(
            settle("ダンス スクール", &existing).as_deref(),
            Some("ダンススクール")
        );
        assert_eq!(
            settle("ccnest", &existing).as_deref(),
            Some("ccnest"),
            "新しい名前はそのまま"
        );
        assert_eq!(settle("雑務。", &existing).as_deref(), Some("雑務"));
    }

    /// v0.1.85: 別名の表があれば短い綴りにそろえる (今あるグループが無くても)。
    #[test]
    fn settle_uses_the_alias_table() {
        let t = Aliases::from_pairs([("XToolsPro", "XTP")]);
        let existing = names(&["XTP3", "XTP6"]);
        assert_eq!(
            super::settle("XToolsPro6\n", &existing, &t).as_deref(),
            Some("XTP6")
        );
        assert_eq!(
            super::settle("XToolsPro6", &[], &t).as_deref(),
            Some("XTP6")
        );
        assert_eq!(
            super::settle("グループ: XToolsPro3", &[], &t).as_deref(),
            Some("XTP3")
        );
        assert_eq!(
            super::settle("Spike", &existing, &t).as_deref(),
            Some("Spike")
        );
        // 表が無ければ今までどおり
        assert_eq!(
            settle("XToolsPro6", &existing).as_deref(),
            Some("XToolsPro6")
        );
        // 予約の名前に化ける別名は使わない
        let bad = Aliases::from_pairs([("foo", "保留")]);
        assert_eq!(super::settle("foo", &[], &bad), None);
    }

    #[test]
    fn settle_typed_uses_the_table_and_the_existing_spelling() {
        let t = Aliases::from_pairs([("XToolsPro", "XTP")]);
        let existing = names(&["XTP6", "雑務"]);
        for (typed, want) in [
            ("XToolsPro6", "XTP6"),
            ("xtp6", "XTP6"),
            ("雑務", "雑務"),
            ("新しい案件", "新しい案件"),
        ] {
            assert_eq!(settle_typed(typed, &existing, &t), want);
        }
    }

    #[test]
    fn settle_drops_a_label_prefix() {
        assert_eq!(settle("グループ名: Spike", &[]).as_deref(), Some("Spike"));
        assert_eq!(settle("グループ：雑務", &[]).as_deref(), Some("雑務"));
        // 「グループ」で始まる名前そのものは残す
        assert_eq!(settle("グループ分け", &[]).as_deref(), Some("グループ分け"));
    }

    #[test]
    fn settle_rejects_empty_prose_and_reserved_names() {
        assert_eq!(settle("", &[]), None);
        assert_eq!(settle("  \n ", &[]), None);
        assert_eq!(settle(&"あ".repeat(41), &[]), None, "説明文は捨てる");
        assert_eq!(settle("未分類", &[]), None);
        assert_eq!(settle("保留", &[]), None);
        // v0.1.72: 見出し「Orchestrator」と同じ名前は使わない (大文字小文字・全角も)。
        // v0.1.71 の見出し「親」もはじいたまま。
        for name in [
            "Orchestrator",
            "orchestrator",
            "ＯＲＣＨＥＳＴＲＡＴＯＲ",
            "親",
        ] {
            assert_eq!(settle(name, &[]), None, "{name}");
        }
    }

    #[test]
    fn wants_group_only_for_a_named_live_claude_tab_without_a_request() {
        let ok = Candidate {
            enabled: true,
            claude: true,
            held: false,
            parent: false,
            asleep: false,
            name_settled: true,
            handled: false,
            allow: true,
        };
        assert!(wants_group(&ok));
        for c in [
            Candidate {
                enabled: false,
                ..ok
            },
            Candidate {
                claude: false,
                ..ok
            },
            Candidate { held: true, ..ok },
            Candidate { parent: true, ..ok },
            Candidate { asleep: true, ..ok },
            Candidate {
                name_settled: false,
                ..ok
            },
            Candidate {
                handled: true,
                ..ok
            },
            Candidate { allow: false, ..ok },
        ] {
            assert!(!wants_group(&c), "{c:?}");
        }
    }

    fn with_queue(tx: mpsc::Sender<Job>) -> AutoGrouper {
        AutoGrouper {
            haiku: Haiku::with_sender(tx),
            on: true,
            ..AutoGrouper::disabled()
        }
    }

    #[test]
    fn request_once_then_the_reply_comes_back() {
        let (tx, rx) = mpsc::channel();
        let mut g = with_queue(tx);
        assert!(g.request("s1", "in".to_string()));
        assert!(
            !g.request("s1", "in".to_string()),
            "同じセッションは 1 回だけ"
        );
        assert!(g.is_handled("s1"));
        let job = rx.try_recv().unwrap();
        assert_eq!(job.system_prompt, SYSTEM_PROMPT);
        assert_eq!(job.input, "in");
        assert!(rx.try_recv().is_err());
        assert!(g.take_replies().is_empty());
        (job.done)(Some("Spike\n".to_string()));
        assert_eq!(
            g.take_replies(),
            vec![Reply {
                session_id: "s1".to_string(),
                raw: Some("Spike\n".to_string())
            }]
        );
        assert!(g.take_replies().is_empty(), "取り出したら空");
    }

    #[test]
    fn forget_allows_one_more_request() {
        let (tx, rx) = mpsc::channel();
        let mut g = with_queue(tx);
        g.mark_handled("s1");
        assert!(!g.request("s1", String::new()));
        g.forget("s1");
        assert!(g.request("s1", String::new()));
        assert_eq!(rx.try_iter().count(), 1);
    }

    #[test]
    fn may_retry_needs_the_wait_and_a_free_attempt() {
        let t0 = Instant::now();
        let w = RETRY_AFTER;
        assert!(!may_retry(1, t0, t0 + w - Duration::from_secs(1), w));
        assert!(may_retry(1, t0, t0 + w, w));
        assert!(may_retry(MAX_ATTEMPTS - 1, t0, t0 + w, w));
        assert!(!may_retry(MAX_ATTEMPTS, t0, t0 + w * 10, w));
        assert!(may_retry(
            1,
            t0,
            t0 + Duration::from_secs(5),
            Duration::from_secs(5)
        ));
    }

    #[test]
    fn retry_wait_from_env() {
        assert_eq!(retry_after_from_env(None), RETRY_AFTER);
        assert_eq!(retry_after_from_env(Some("5")), Duration::from_secs(5));
        assert_eq!(
            retry_after_from_env(Some(" 600 ")),
            Duration::from_secs(600)
        );
        assert_eq!(retry_after_from_env(Some("abc")), RETRY_AFTER);
        assert_eq!(retry_after_from_env(Some("")), RETRY_AFTER);
    }

    /// 失敗した頼みは、待ちのあとで頼み直せる。上限の回数で打ち切る。
    #[test]
    fn a_failed_request_is_asked_again_after_the_wait_up_to_the_limit() {
        let (tx, rx) = mpsc::channel();
        let mut g = with_queue(tx);
        let t0 = Instant::now();
        assert!(g.request("s1", String::new()));
        g.note_failure("s1", t0);
        assert_eq!(
            g.release_retries(t0 + Duration::from_secs(10)),
            0,
            "待ちの前"
        );
        assert!(!g.request("s1", String::new()));
        assert_eq!(g.release_retries(t0 + RETRY_AFTER), 1);
        assert!(g.request("s1", String::new()), "2 回目");
        assert_eq!(
            g.release_retries(t0 + RETRY_AFTER * 5),
            0,
            "失敗していなければ頼み直さない"
        );
        g.note_failure("s1", t0);
        assert_eq!(g.release_retries(t0 + RETRY_AFTER), 1);
        assert!(g.request("s1", String::new()), "3 回目");
        g.note_failure("s1", t0);
        assert_eq!(g.release_retries(t0 + RETRY_AFTER * 5), 0, "上限");
        assert!(!g.request("s1", String::new()));
        assert_eq!(rx.try_iter().count(), MAX_ATTEMPTS as usize);
    }

    /// 「グループを付け直す」(forget) は回数も数え直す。
    #[test]
    fn forget_resets_the_attempts() {
        let (tx, rx) = mpsc::channel();
        let mut g = with_queue(tx);
        let t0 = Instant::now();
        for _ in 0..MAX_ATTEMPTS {
            assert!(g.request("s1", String::new()));
            g.note_failure("s1", t0);
            g.release_retries(t0 + RETRY_AFTER);
        }
        assert!(!g.request("s1", String::new()));
        g.forget("s1");
        assert!(g.request("s1", String::new()));
        assert_eq!(rx.try_iter().count(), MAX_ATTEMPTS as usize + 1);
    }

    #[test]
    fn disabled_grouper_never_requests() {
        let mut g = AutoGrouper::disabled();
        assert!(!g.enabled());
        assert!(!g.request("s1", String::new()));
    }

    #[test]
    fn put_back_keeps_the_order() {
        let g = AutoGrouper::disabled();
        let r = |id: &str| Reply {
            session_id: id.to_string(),
            raw: None,
        };
        g.replies.lock().unwrap().push(r("c"));
        g.put_back(vec![r("a"), r("b")]);
        let ids: Vec<String> = g.take_replies().into_iter().map(|x| x.session_id).collect();
        assert_eq!(ids, ["a", "b", "c"]);
    }
}

// ---------------------------------------------------------------------------
// Version History
// ver0.1 - 2026-12-12 - New (v0.1.65 P3): automatic groups for the sessions list.
//                       SYSTEM_PROMPT (g1, from scripts/dev/group_prompt_v2.txt; one
//                       line), build_input (groups in this window, the shown name up
//                       to 60 chars, ai-title, the last request up to 200 chars),
//                       fold / settle (clean_title, drop a label prefix, never 未分類 /
//                       保留, the existing spelling wins), wants_group (pure),
//                       AutoGrouper (one request per session per run, replies queued
//                       for the 2 s tick). CCNEST_AUTO_GROUP=off disables it.
//                       Prompt g3 after measuring on 28 real tabs (g1 sent 16 to 雑務);
//                       is_request leaves <task-notification> / <bash-stdout> / ! / [Image]
//                       out of the last request.
// ver0.2 - 2026-12-12 - A failed request (failure / timeout / a reply that is not a
//                       name) is asked again after RETRY_AFTER (60 s), up to
//                       MAX_ATTEMPTS (3) per session per run: may_retry (pure),
//                       note_failure / release_retries; forget resets the count.
//                       CCNEST_AUTO_GROUP_RETRY_SEC changes the wait (for the E2E).
//                       One failed call no longer leaves the tab ungrouped until
//                       the window is closed (seen once in the real check).
// ver0.3 - 2026-12-13 - v0.1.71 (親タブ P2): Candidate.parent — a parent tab is never
//                       asked for a group (wants_group is false). settle refuses 「親」
//                       (the parent header) like 「未分類」/「保留」.
// ver0.4 - 2026-12-13 - v0.1.72: settle refuses PARENT_GROUP (now 「Orchestrator」, folded so
//                       case / full-width also match) and still the old 「親」 (OLD_PARENT_GROUP).
// ver0.5 - 2027-01-01 - v0.1.85: settle takes the alias table (group_alias::canon before the
//                       reserved names and the existing spelling: XToolsPro6 -> XTP6);
//                       settle_typed for a name typed or picked by hand. Prompt unchanged (g3).
