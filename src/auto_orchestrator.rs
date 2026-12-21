//! 窓を開いたら Orchestrator のタブを自動で開く (v0.1.80・入れた人だけ)。
//!
//! Orchestrator (中の名前は parent・[`crate::tab_parent`]) は、ほかのタブへ指示を配る
//! 統括のタブ。今までは窓を開くたびに手で開いていた。この設定を入れた PC では、窓の
//! 起動の段取り (`--restore` などで開き待ちの再開セッション) が済んだ最初の 2 秒 tick に、
//! 窓に Orchestrator がまだ無ければ 1 つ開く。
//!
//! - 入れ方 (既定は切): `%APPDATA%\ccnest\ui.json` の `"auto_orchestrator": true`、
//!   または環境変数 `CCNEST_AUTO_ORCHESTRATOR=on`。環境変数が ui.json より勝つ
//!   (`off` で ui.json の true を打ち消せる)。空の環境変数は無いのと同じ
//! - モデル: `"orchestrator_model"` / `CCNEST_ORCHESTRATOR_MODEL` (既定 `sonnet`)。
//!   名前として変な値は既定に戻す
//! - 開くタブ: 新しいセッション・タブ名 `Orchestrator`・承認なし (`bypassPermissions`)・
//!   最初の一言は `~/.claude/skills/ccnest-parent/first-message.md` (UTF-8)。ファイルが
//!   無ければ一言なしで開く (スキルの無い PC でもタブは開く)
//! - 1 つの窓で 1 回だけ判断する: 判断したら (開いても開かなくても) もう開かない。
//!   後から `ccnest --add` で足したタブでは開かない。戻したタブにもう Orchestrator が
//!   あれば開かない
//! - アクティブなタブ (ゆうさんが見ているタブ) は変えない

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::claude::launcher::ResumeExtras;

/// 入れる／切る環境変数 (ui.json より勝つ)。
pub const ENV: &str = "CCNEST_AUTO_ORCHESTRATOR";
/// モデルの環境変数 (ui.json より勝つ)。
pub const MODEL_ENV: &str = "CCNEST_ORCHESTRATOR_MODEL";
/// ui.json のキー (入れる／切る)。
pub const KEY: &str = "auto_orchestrator";
/// ui.json のキー (モデル)。
pub const KEY_MODEL: &str = "orchestrator_model";
/// 既定のモデル (Orchestrator は一覧と中継だけなので軽いモデル)。
pub const DEFAULT_MODEL: &str = "sonnet";
/// タブ名。
pub const TAB_NAME: &str = "Orchestrator";
/// 開始モード (`ccnest --list` / `--send` を承認なしで打つため)。
pub const PERMISSION_MODE: &str = "bypassPermissions";

/// 自動で開くときの指定。これがある (= `Some`) ことが「入っている」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub model: String,
}

/// 純粋: 文字の値を入／切に読む。読めない値は None (= 指定なし扱い)。
fn flag_text(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// 純粋: ui.json の値を入／切に読む (true/false・"on"/"off"・1/0)。
fn flag_value(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::String(s) => flag_text(s),
        Value::Number(n) => n.as_u64().and_then(|n| match n {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }),
        _ => None,
    }
}

/// 純粋: モデル名として使える値か (`--resume-model` と同じ決まり)。
fn valid_model(m: &str) -> bool {
    !m.is_empty()
        && !m.starts_with('-')
        && m.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '[' | ']' | ':'))
}

/// 純粋: 環境変数 (`env_on` / `env_model`) と ui.json の中身 (`map`) から設定を決める。
/// 入っていなければ None。環境変数が読める値なら ui.json より勝つ。
pub fn settings_from(
    env_on: Option<&str>,
    env_model: Option<&str>,
    map: &Map<String, Value>,
) -> Option<Settings> {
    let on = env_on
        .and_then(flag_text)
        .or_else(|| map.get(KEY).and_then(flag_value))
        .unwrap_or(false);
    if !on {
        return None;
    }
    let model = env_model
        .map(str::trim)
        .filter(|m| valid_model(m))
        .or_else(|| {
            map.get(KEY_MODEL)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|m| valid_model(m))
        })
        .unwrap_or(DEFAULT_MODEL)
        .to_string();
    Some(Settings { model })
}

/// 起動時に読む: 環境変数と `ui_prefs` (無ければ ui.json を読まない)。
pub fn load_settings(ui_prefs: Option<&Path>) -> Option<Settings> {
    let map = ui_prefs.map(crate::ui_prefs::load_map).unwrap_or_default();
    let env_on = std::env::var(ENV).ok();
    let env_model = std::env::var(MODEL_ENV).ok();
    settings_from(env_on.as_deref(), env_model.as_deref(), &map)
}

/// 純粋: 今 Orchestrator を開くか。`armed` = 設定が入っていて、この窓でまだ判断して
/// いない／`startup_done` = 開き待ちの再開セッションが無い／`window_has_parent` = 窓に
/// もう Orchestrator がある。
pub fn should_open(armed: bool, startup_done: bool, window_has_parent: bool) -> bool {
    armed && startup_done && !window_has_parent
}

/// 純粋: 判断をこの tick で済ませる (= もう開かない) か。起動の段取りが済んだら、
/// 開いても開かなくても済ませる。
pub fn decides_now(armed: bool, startup_done: bool) -> bool {
    armed && startup_done
}

/// 最初の一言のファイルの場所を変える環境変数 (E2E 用・空なら無いのと同じ)。
pub const PROMPT_ENV: &str = "CCNEST_ORCHESTRATOR_PROMPT_FILE";

/// 最初の一言のファイル。[`PROMPT_ENV`] があればそのパス、無ければ
/// `~/.claude/skills/ccnest-parent/first-message.md`。
pub fn prompt_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(PROMPT_ENV).filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    Some(
        dirs::home_dir()?
            .join(".claude")
            .join("skills")
            .join("ccnest-parent")
            .join("first-message.md"),
    )
}

/// 最初の一言を読む。無い・読めない・空なら None (一言なしで開く)。
pub fn read_prompt(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.trim_start_matches('\u{feff}').trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// 純粋: Orchestrator のセッションの起動指定。
pub fn extras(settings: &Settings, prompt: Option<String>) -> ResumeExtras {
    ResumeExtras {
        prompt,
        permission_mode: Some(PERMISSION_MODE.to_string()),
        model: Some(settings.model.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(text: &str) -> Map<String, Value> {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn off_by_default() {
        assert_eq!(settings_from(None, None, &map("{}")), None);
        assert_eq!(
            settings_from(None, None, &map(r#"{"sidebar_width": 30}"#)),
            None
        );
    }

    #[test]
    fn ui_json_turns_it_on() {
        for text in [
            r#"{"auto_orchestrator": true}"#,
            r#"{"auto_orchestrator": "on"}"#,
            r#"{"auto_orchestrator": 1}"#,
        ] {
            let s = settings_from(None, None, &map(text)).expect(text);
            assert_eq!(s.model, DEFAULT_MODEL, "{text}");
        }
        for text in [
            r#"{"auto_orchestrator": false}"#,
            r#"{"auto_orchestrator": "off"}"#,
            r#"{"auto_orchestrator": 0}"#,
            r#"{"auto_orchestrator": 2}"#,
            r#"{"auto_orchestrator": "maybe"}"#,
            r#"{"auto_orchestrator": null}"#,
        ] {
            assert_eq!(settings_from(None, None, &map(text)), None, "{text}");
        }
    }

    /// 環境変数が ui.json より勝つ。空・読めない値は無いのと同じ (ui.json を見る)。
    #[test]
    fn the_env_var_wins_over_ui_json() {
        let on = map(r#"{"auto_orchestrator": true}"#);
        let off = map("{}");
        assert!(settings_from(Some("on"), None, &off).is_some());
        assert!(settings_from(Some("ON"), None, &off).is_some());
        assert!(settings_from(Some("1"), None, &off).is_some());
        assert!(settings_from(Some("off"), None, &on).is_none());
        assert!(settings_from(Some("0"), None, &on).is_none());
        assert!(settings_from(Some(""), None, &on).is_some());
        assert!(settings_from(Some("??"), None, &on).is_some());
        assert!(settings_from(Some(""), None, &off).is_none());
    }

    #[test]
    fn the_model_comes_from_env_then_ui_json_then_the_default() {
        let m = map(r#"{"auto_orchestrator": true, "orchestrator_model": "opus"}"#);
        assert_eq!(settings_from(None, None, &m).unwrap().model, "opus");
        assert_eq!(
            settings_from(None, Some(" haiku "), &m).unwrap().model,
            "haiku"
        );
        assert_eq!(
            settings_from(None, Some("-bad"), &m).unwrap().model,
            "opus",
            "変な環境変数は ui.json へ"
        );
        let bad = map(r#"{"auto_orchestrator": true, "orchestrator_model": "a b"}"#);
        assert_eq!(settings_from(None, None, &bad).unwrap().model, "sonnet");
        let num = map(r#"{"auto_orchestrator": true, "orchestrator_model": 5}"#);
        assert_eq!(settings_from(None, None, &num).unwrap().model, "sonnet");
        assert_eq!(
            settings_from(Some("on"), Some("claude-sonnet-5-5[1m]"), &map("{}"))
                .unwrap()
                .model,
            "claude-sonnet-5-5[1m]"
        );
    }

    /// 開くのは、入っていて・起動の段取りが済んでいて・窓に Orchestrator が無いときだけ。
    #[test]
    fn should_open_only_when_armed_started_and_no_parent_yet() {
        assert!(should_open(true, true, false));
        assert!(
            !should_open(true, true, true),
            "戻したタブがもう Orchestrator"
        );
        assert!(!should_open(true, false, false), "戻すタブがまだ開き待ち");
        assert!(!should_open(false, true, false), "切・もう判断した窓");
        assert!(!should_open(false, false, true));
    }

    /// 起動の段取りが済んだら、開いても開かなくても判断を済ませる (2 回目は無い)。
    #[test]
    fn decides_once_the_startup_is_done() {
        assert!(decides_now(true, true));
        assert!(!decides_now(true, false));
        assert!(!decides_now(false, true));
    }

    #[test]
    fn read_prompt_trims_and_treats_missing_or_blank_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("first-message.md");
        assert_eq!(read_prompt(&path), None, "無ければ一言なし");
        std::fs::write(&path, "  \n\n").unwrap();
        assert_eq!(read_prompt(&path), None, "空なら一言なし");
        std::fs::write(&path, "\u{feff}あなたは Orchestrator です。\n\n").unwrap();
        assert_eq!(
            read_prompt(&path).as_deref(),
            Some("あなたは Orchestrator です。")
        );
    }

    #[test]
    fn extras_start_without_approval_on_the_model() {
        let e = extras(
            &Settings {
                model: "sonnet".into(),
            },
            Some("hi".into()),
        );
        assert_eq!(e.model.as_deref(), Some("sonnet"));
        assert_eq!(e.permission_mode.as_deref(), Some("bypassPermissions"));
        assert_eq!(e.prompt.as_deref(), Some("hi"));
        let e = extras(
            &Settings {
                model: "sonnet".into(),
            },
            None,
        );
        assert_eq!(e.prompt, None);
    }
}

// Version History
// ver0.1 - 2026-12-21 - New (v0.1.80): open the Orchestrator tab when a window starts (opt-in).
//                       ui.json "auto_orchestrator" / CCNEST_AUTO_ORCHESTRATOR (the env var
//                       wins; off by default), "orchestrator_model" / CCNEST_ORCHESTRATOR_MODEL
//                       (default sonnet). Pure settings_from / should_open / decides_now,
//                       first message from ~/.claude/skills/ccnest-parent/first-message.md
//                       (none if missing; CCNEST_ORCHESTRATOR_PROMPT_FILE overrides the path
//                       for E2E), extras = bypassPermissions + the model.
