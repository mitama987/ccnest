//! `claude -p --model haiku` を 1 本の列で呼ぶ係。
//!
//! タブ名 ([`crate::claude::jp_title`]) とグループ ([`crate::claude::group`]) の
//! 両方が、ここの専用スレッド 1 本に頼みを並べる。claude を同時に 2 つ起こさない
//! (`~/.claude.json` を同時に書かない・描画と入力を止めない) ため。
//!
//! - 呼び方は v0.1.25 の日本語タブ名と同じ: 設定・CLAUDE.md・MCP・ツールなし、
//!   セッションは残さない、コンソールなし、[`GENERATE_TIMEOUT`] で打ち切り
//! - 結果 (標準出力そのまま。失敗・時間切れは None) は頼みに付けた `done` に渡す。
//!   整える (`clean_title` など) のは頼んだ側
//! - claude が PATH に無ければ無効 ([`Haiku::disabled`])
//! - `--setting-sources ""` で settings.json を読ませないぶん、その `env` にある
//!   プロバイダとモデルの設定 (Vertex / Bedrock・`ANTHROPIC_*` など) だけは
//!   起動時に拾って子に渡す ([`provider_env_from_settings`])。渡さないと Vertex
//!   の環境では子が `Not logged in` で落ち、タブ名もグループも付かない

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

/// 1 回の呼び出しの待ち時間上限。超えたら打ち切って None。
const GENERATE_TIMEOUT: Duration = Duration::from_secs(30);

/// 列に並べる頼み 1 件。
pub struct Job {
    /// `--system-prompt` に渡す文面。
    pub system_prompt: &'static str,
    /// 標準入力に渡す文。
    pub input: String,
    /// 終わったら (専用スレッドの上で) 呼ぶ。標準出力 (失敗・時間切れは None)。
    pub done: Box<dyn FnOnce(Option<String>) + Send>,
}

/// 頼みを並べる口。複製しても列は 1 本のまま (送信側を配るだけ)。
#[derive(Clone)]
pub struct Haiku {
    /// None = 無効 (claude が見つからない・テスト)。
    tx: Option<Sender<Job>>,
}

impl Haiku {
    /// 何も呼ばない。
    pub fn disabled() -> Self {
        Self { tx: None }
    }

    /// PATH 上の本物の claude (`CCNEST_CLAUDE_BIN` のシムは見ない) で専用スレッドを
    /// 1 本起こす。見つからなければ無効。
    pub fn from_env() -> Self {
        let Some(bin) = crate::claude::launcher::claude_on_path() else {
            return Self::disabled();
        };
        // 作業フォルダは ccnest のデータの置き場 (どのリポジトリの CLAUDE.md も読ませない)。
        let workdir = dirs::data_dir().map(|d| d.join("ccnest"));
        // settings.json は起動時に 1 回だけ読む (頼みのたびには読まない)。
        let env = settings_path()
            .map(|p| provider_env_from_settings(&p))
            .unwrap_or_default();
        Self::spawn(bin, workdir, env)
    }

    fn spawn(bin: PathBuf, workdir: Option<PathBuf>, env: Vec<(String, String)>) -> Self {
        let (tx, rx) = mpsc::channel::<Job>();
        let spawned = std::thread::Builder::new()
            .name("ccnest-haiku".to_string())
            .spawn(move || {
                for job in rx {
                    let out = run(
                        &bin,
                        workdir.as_deref(),
                        job.system_prompt,
                        &job.input,
                        &env,
                    );
                    (job.done)(out);
                }
            });
        Self {
            tx: spawned.ok().map(|_| tx),
        }
    }

    /// テスト用: 頼みを `tx` へ流すだけ (claude は呼ばない)。
    #[cfg(test)]
    pub fn with_sender(tx: Sender<Job>) -> Self {
        Self { tx: Some(tx) }
    }

    /// 頼みを受け付けるか (claude が見つかって、スレッドが起きている)。
    pub fn is_enabled(&self) -> bool {
        self.tx.is_some()
    }

    /// 列の最後に並べる。受け付けなかったら false (`done` は呼ばれない)。
    pub fn send(&self, job: Job) -> bool {
        self.tx.as_ref().is_some_and(|tx| tx.send(job).is_ok())
    }
}

/// 子の claude に渡さない環境変数。ccnest を Claude Code の中から起動した
/// ときに親セッションの印が漏れると、子が「子セッション」扱いになる
/// (再起動復元スクリプトで実際に踏んだ)。設定の置き場所 (CLAUDE_CONFIG_DIR) と
/// プロバイダの設定 ([`is_provider_env`]) は残す。
pub fn should_strip_env(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    if k == "CLAUDE_CONFIG_DIR" || is_provider_env(&k) {
        return false;
    }
    k.starts_with("CLAUDE") || k.starts_with("AI_AGENT")
}

/// 子の `claude -p` がどこの API をどのモデルで呼ぶかを決める環境変数か。
/// Vertex / Bedrock / Foundry の切り替えとその認証・地域、`ANTHROPIC_*`
/// (API キー・`ANTHROPIC_DEFAULT_HAIKU_MODEL` など)。hooks や画面の設定は入らない。
pub fn is_provider_env(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    matches!(
        k.as_str(),
        "CLAUDE_CODE_USE_VERTEX"
            | "CLAUDE_CODE_USE_BEDROCK"
            | "CLAUDE_CODE_USE_FOUNDRY"
            | "CLOUD_ML_REGION"
            | "AWS_REGION"
            | "AWS_PROFILE"
    ) || (k.starts_with("CLAUDE_CODE_SKIP_") && k.ends_with("_AUTH"))
        || k.starts_with("ANTHROPIC_")
        || k.starts_with("VERTEX_REGION_")
}

/// Claude Code のユーザー設定 (`$CLAUDE_CONFIG_DIR/settings.json`、
/// 無ければ `~/.claude/settings.json`)。
pub fn settings_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join("settings.json"));
    }
    dirs::home_dir().map(|h| h.join(".claude").join("settings.json"))
}

/// settings.json の `env` のうち [`is_provider_env`] に当たるものを返す。
/// 数・真偽は文字にする (null や入れ子は渡さない)。ファイルが無い・壊れている・
/// `env` が無いときは空 (渡すものが無いだけで、呼び方は今までと同じ)。
pub fn provider_env_from_settings(path: &Path) -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
    else {
        return Vec::new();
    };
    let Some(env) = value.get("env").and_then(|e| e.as_object()) else {
        return Vec::new();
    };
    env.iter()
        .filter(|(k, _)| is_provider_env(k))
        .filter_map(|(k, v)| {
            let v = match v {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                serde_json::Value::Bool(b) => b.to_string(),
                _ => return None,
            };
            Some((k.clone(), v))
        })
        .collect()
}

/// `claude -p --model haiku` を 1 回呼ぶ。設定・CLAUDE.md・MCP・ツールを
/// 読ませないので入力は 800 トークン弱・2〜3 秒 (2026-10-24 実測)。
/// セッションは残さない。コンソールを持たせない (ccnest の raw mode を
/// 子が触らないように)。成功したときの標準出力を返す。
/// `env` (settings.json から拾ったプロバイダの設定) は、親の印を消したあとに
/// 入れる (Claude Code 本体と同じく settings.json の値が勝つ)。
fn run(
    bin: &Path,
    workdir: Option<&Path>,
    system_prompt: &str,
    input: &str,
    env: &[(String, String)],
) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args([
        "-p",
        "--model",
        "haiku",
        "--effort",
        "low",
        "--no-session-persistence",
        "--strict-mcp-config",
        "--tools",
        "",
        "--disable-slash-commands",
        "--setting-sources",
        "",
        "--system-prompt",
        system_prompt,
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    if let Some(dir) = workdir {
        let _ = std::fs::create_dir_all(dir);
        cmd.current_dir(dir);
    }
    for (k, _) in std::env::vars_os() {
        if should_strip_env(&k.to_string_lossy()) {
            cmd.env_remove(k);
        }
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
    }
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if started.elapsed() > GENERATE_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn strips_parent_claude_session_env_but_keeps_config_dir() {
        assert!(should_strip_env("CLAUDE_CODE_CHILD_SESSION"));
        assert!(should_strip_env("CLAUDECODE"));
        assert!(should_strip_env("AI_AGENT"));
        assert!(!should_strip_env("CLAUDE_CONFIG_DIR"));
        assert!(!should_strip_env("PATH"));
        assert!(!should_strip_env("ANTHROPIC_API_KEY"));
    }

    /// Vertex / Bedrock を選ぶ印は消さない (消すと子が Anthropic へ直接
    /// ログインしようとして `Not logged in` で落ちる)。
    #[test]
    fn keeps_provider_selection_env() {
        assert!(!should_strip_env("CLAUDE_CODE_USE_VERTEX"));
        assert!(!should_strip_env("CLAUDE_CODE_USE_BEDROCK"));
        assert!(!should_strip_env("CLAUDE_CODE_USE_FOUNDRY"));
        assert!(!should_strip_env("CLAUDE_CODE_SKIP_VERTEX_AUTH"));
        assert!(!should_strip_env("claude_code_use_vertex"));
        assert!(should_strip_env("CLAUDE_CODE_SESSION_ID"));
        assert!(should_strip_env("CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS"));
    }

    fn write_settings(dir: &Path, text: &str) -> PathBuf {
        let p = dir.join("settings.json");
        std::fs::write(&p, text).unwrap();
        p
    }

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn sorted(mut v: Vec<(String, String)>) -> Vec<(String, String)> {
        v.sort();
        v
    }

    /// settings.json の env から、プロバイダとモデルの設定だけを拾う。
    #[test]
    fn provider_env_is_read_from_settings_env() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_settings(
            dir.path(),
            r#"{
              "env": {
                "CLAUDE_CODE_USE_VERTEX": "1",
                "CLOUD_ML_REGION": "us",
                "ANTHROPIC_VERTEX_PROJECT_ID": "proj",
                "ANTHROPIC_DEFAULT_HAIKU_MODEL": "claude-haiku-5-5",
                "VERTEX_REGION_CLAUDE_HAIKU": "us-east5",
                "CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS": "1",
                "CLAUDE_CODE_DISABLE_MOUSE_CLICKS": "1",
                "MAX_THINKING_TOKENS": 1000
              },
              "hooks": {}
            }"#,
        );
        assert_eq!(
            sorted(provider_env_from_settings(&p)),
            pairs(&[
                ("ANTHROPIC_DEFAULT_HAIKU_MODEL", "claude-haiku-5-5"),
                ("ANTHROPIC_VERTEX_PROJECT_ID", "proj"),
                ("CLAUDE_CODE_USE_VERTEX", "1"),
                ("CLOUD_ML_REGION", "us"),
                ("VERTEX_REGION_CLAUDE_HAIKU", "us-east5"),
            ])
        );
    }

    /// 数や真偽で書かれていても文字にして渡す (null は渡さない)。BOM 付きでも読む。
    #[test]
    fn provider_env_accepts_numbers_bools_and_bom() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_settings(
            dir.path(),
            "\u{feff}{\"env\": {\"CLAUDE_CODE_USE_BEDROCK\": 1, \
             \"CLAUDE_CODE_SKIP_BEDROCK_AUTH\": true, \
             \"AWS_REGION\": \"us-west-2\", \"ANTHROPIC_MODEL\": null}}",
        );
        assert_eq!(
            sorted(provider_env_from_settings(&p)),
            pairs(&[
                ("AWS_REGION", "us-west-2"),
                ("CLAUDE_CODE_SKIP_BEDROCK_AUTH", "true"),
                ("CLAUDE_CODE_USE_BEDROCK", "1"),
            ])
        );
    }

    /// 無い・壊れている・env が無いときは何も渡さない (今までと同じ)。
    #[test]
    fn provider_env_is_empty_when_settings_are_unusable() {
        let dir = tempfile::tempdir().unwrap();
        assert!(provider_env_from_settings(&dir.path().join("none.json")).is_empty());
        let broken = write_settings(dir.path(), "{ not json");
        assert!(provider_env_from_settings(&broken).is_empty());
        let no_env = write_settings(dir.path(), r#"{"permissions": {}}"#);
        assert!(provider_env_from_settings(&no_env).is_empty());
        let env_not_object = write_settings(dir.path(), r#"{"env": "x"}"#);
        assert!(provider_env_from_settings(&env_not_object).is_empty());
    }

    /// 拾った設定は子の claude に環境変数として届く (ccnest 自身の環境に無くても)。
    #[cfg(windows)]
    #[test]
    fn run_passes_provider_env_to_the_child() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("fake-claude.cmd");
        std::fs::write(
            &bin,
            "@echo off\r\necho [%CLAUDE_CODE_USE_VERTEX%][%CLOUD_ML_REGION%]\r\n",
        )
        .unwrap();
        let env = pairs(&[("CLAUDE_CODE_USE_VERTEX", "1"), ("CLOUD_ML_REGION", "us")]);
        let out = run(&bin, None, "x", "y", &env).expect("fake claude runs");
        assert_eq!(out.trim(), "[1][us]");
    }

    #[test]
    fn disabled_haiku_refuses_jobs() {
        let h = Haiku::disabled();
        assert!(!h.is_enabled());
        let called = Arc::new(Mutex::new(false));
        let c = Arc::clone(&called);
        let ok = h.send(Job {
            system_prompt: "x",
            input: "y".to_string(),
            done: Box::new(move |_| *c.lock().unwrap() = true),
        });
        assert!(!ok);
        assert!(
            !*called.lock().unwrap(),
            "受け付けなかった頼みの done は呼ばない"
        );
    }

    /// タブ名とグループの頼みは同じ 1 本の列に並ぶ (複製しても送り先は同じ)。
    #[test]
    fn clones_share_one_queue() {
        let (tx, rx) = mpsc::channel();
        let a = Haiku::with_sender(tx);
        let b = a.clone();
        for (h, s) in [(&a, "title"), (&b, "group")] {
            assert!(h.send(Job {
                system_prompt: s,
                input: String::new(),
                done: Box::new(|_| {}),
            }));
        }
        let got: Vec<&str> = rx.try_iter().map(|j| j.system_prompt).collect();
        assert_eq!(got, ["title", "group"]);
    }

    /// 起こせない claude は None で返す (done は呼ばれる)。
    #[test]
    fn a_missing_binary_answers_none() {
        let dir = tempfile::tempdir().unwrap();
        let h = Haiku::spawn(dir.path().join("no-such-claude.exe"), None, Vec::new());
        let (tx, rx) = mpsc::channel();
        assert!(h.send(Job {
            system_prompt: "x",
            input: "y".to_string(),
            done: Box::new(move |out| tx.send(out).unwrap()),
        }));
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), None);
    }
}

// ---------------------------------------------------------------------------
// Version History
// ver0.1 - 2026-12-12 - New (v0.1.65 P3): the `claude -p --model haiku` call and its
//                       worker thread moved here from jp_title. Tab names and groups
//                       share this one queue (never two claude -p at once). Each job
//                       carries its system prompt, its input and a `done` callback
//                       that gets the raw stdout (None on failure / timeout).
// ver0.2 - 2026-12-16 - Fix (v0.1.77): pass the provider settings from settings.json's
//                       `env` (CLAUDE_CODE_USE_VERTEX / _BEDROCK / _FOUNDRY, their
//                       SKIP_*_AUTH, ANTHROPIC_*, CLOUD_ML_REGION, VERTEX_REGION_*,
//                       AWS_REGION / AWS_PROFILE) to the child. With
//                       `--setting-sources ""` and the CLAUDE* strip, a Vertex user's
//                       child said `Not logged in` and no tab name / group was ever
//                       made. should_strip_env keeps those keys too.
