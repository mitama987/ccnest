# VERSION HISTORY ARCHIVE

各ソースファイル末尾の `// Version History` を横断して追える形でまとめたもの。
新しいものが上。

---

## 2027-01-01 — 窓を縮めると文字が切れる・同じ文が何回も出る（v0.1.86）

ブランチ: `fix/scrollback-reflow`・`fix/resize-overlap`（main `3ff6183`＝v0.1.83 から）・計画 Fable／実装 Opus

### 背景
ゆうさん「ウィンドウが縮まっていると文字が切れちゃってる。切れないように、ちゃんとウィンドウのサイズに応じて文字を折り返しするようにしてほしい」。

### 原因
- vendor の vt100 の `Grid::set_size` は画面の行だけを切り詰め、履歴には触らなかった。履歴は書かれたときの幅のままで、描くのは今の幅まで → 右側が見えない
- 行数を縮めると下の行を捨てていた。ConPTY は下の行を残す前提で描き直すので、上にあった行がどこにも残らなかった
- 全角の 1 桁目が最終列に来ると、右の枠線にはみ出した
- 同じ文が 2 回出るのは、大きさが変わると Claude Code が会話の末尾を（履歴へ流れた分も含めて）新しい幅で書き直すため。ccnest を通さない記録でも同じバイト列。計測は `.docs/resize-capture-2027-01.md`

### 変更
- `vendor/vt100-0.15.2`: 幅が変わったら履歴と画面を論理行に戻して折り直す（`Row::wrap_pad`・`row::reflow`・`Grid::set_size_reflow`）／行数を縮めたら空の行を先に削り、残りは上から履歴へ（`set_rows`・`fit_rows`）／履歴の上限は狭いペインほど行数を多く（`scrollback_limit`）／幅が変わると `reset_generation` が進み、古い選択は消える
- 同上: 大きさを変えたあとの書き直しを履歴と合わせる（`Grid::merge_repaint`・既定は無効・Claude のペインだけ有効）。フレームの終わり（`?2026l`・`?25h`）で、履歴の末尾が書き直しの頭とまるごと同じときだけ古いほうを落とす。書き直しが前の画面の途中から始まるときは、上書きで消える行を履歴へ足す。場所が 1 つに決まらなければ何もしない
- `src/pane/mod.rs`: `apply_size` の順番（ロック → PTY へ送る → parser）／`src/ui/mod.rs`: 枠線の守り／`src/pane/pty.rs`: 記録に大きさの変更を残す
- 前からあった panic を 3 つ直した（カーソル保存 → 行数を縮める → 復元、幅 1 桁に全角、1 行だけのペインの折り返し）

### 確かめたこと
- `cargo fmt`・`clippy -D warnings`・`cargo test --all`（974 passed・4 ignored）。新しい `tests/vt100_reflow.rs` は本物の記録も流す
- E2E `scripts/e2e/scrollback-reflow.py`（窓なし・偽 claude・幅／行数／分割／左の一覧／保留の 5 場面）PASS。v0.1.85 の exe では FAIL 33 件
- 本物の Claude Code 2.1.358（sonnet・窓なし）: 幅を縮める → 戻す → 高さを縮める → 戻す の各段階で、40 項目の全文が読めて、重なりなし
- 同じく本物で、次の依頼を考えている間（スピナーが回っている間）に 縮める → 戻す → 高さを縮める → 戻す: 前の返答の 40 項目は全文が読め、【02】〜【39】は 1 回ずつ・枠の乱れ 0
- 重さ（release）: 2000 行の折り直し 1 回 1.0〜2.7 ms、書き直しの判定 1 回 0.3〜0.7 ms

### 残る制約
- Claude Code が自分で改行した行は、広げても縮めてもそのまま（縮めると短い行が混ざる）。表や枠は文字と同じに折り返される
- 画面の一番上をまたいでいた行は、広げても 2 行のままのことがある（文字は失わない）
- 幅で長さが変わる罫線・表や、同じ行が何度も出る会話では、重なりが残ることがある。書き直しの途中で続けて大きさを変えると、行が消えることがある
- 履歴が上限いっぱいで長い行が多いと、縮めたときに一番古い行が押し出される
- 【未確認】Windows Terminal の本物の窓の端をドラッグする操作・返答の文が少しずつ画面に出ている間の大きさの変更
- 開いている窓は、開き直すまで古い動きのまま

---

## 2027-01-01 — グループ名の表記そろえ（別名の表）・同じ系列を隣に並べる（v0.1.85）

ブランチ: `feature/group-alias-family-order`（main `3ff6183`＝v0.1.83 から）・計画 Fable／実装 Opus

### 背景
ゆうさん「これは XTP3、XTP6 とかの表記にして（XToolsPro6 などと表記ゆれになってるので）あと、なるべく種類ごとに連続であった方が私が見やすいかな XTP3 の次は XTP6 みたいな」。

### 原因
- グループ名を付ける Haiku が「XToolsPro6」と返すことがあり、`settle` の `fold` は大小・全角半角・空白しかならさないので「XTP6」と別のグループになった
- 名前の付いたグループは最初に出た順なので、XTP3 と XTP6 の間に別のグループが挟まった

### 変更
- `src/group_alias.rs`（新規）: 別名の表 `%APPDATA%\ccnest\group-aliases.json`（`CCNEST_GROUP_ALIASES`）。名前が長い綴り、または長い綴り + 数字なら短い綴りに。略し方は人によって違うので本体に書かず、表が無ければ何も変えない
- `src/claude/group.rs`: `settle` が表を受ける・手入力用の `settle_typed`。文面は g3 のまま
- `src/app.rs`: 保存済みのグループは読むときにそろえる（`tab-groups.json` は書き戻さない）・AI の返事・手で移したとき・`group_names` の順
- `src/sidebar/sessions.rs`: `family_key`／`family_order`。系列（末尾の数字を外した残り）が最初に出た所に集まり、番号の小さい順。数字の無い名前の順は今までどおり
- `scripts/e2e/auto-group.ps1` に場面 N と `-Only`・`session-groups-wt.ps1` に `-Family`

### 確かめたこと
- 先にテストを足し、別名 5 本・並び 3 本が落ちるのを見てから実装。`cargo fmt --all`・`cargo clippy --all-targets -- -D warnings`・`cargo test --all` は緑
- E2E `auto-group.ps1`（窓なし・偽の Haiku・全場面）45 項目 PASS。N: 保存済みの XToolsPro3 → 見出し XTP3、返事の XToolsPro6 → 見出しも保存も XTP6、並びは XTP3・XTP6・Spike。表が無ければ長い綴りのまま
- E2E `session-groups-wt.ps1 -Family`: 見出しが XTP3・XTP6・X本垢・Spike・クーポン・雑務

### 残る制約
- 表は起動時に 1 回読む。開いている窓は開き直すまで前の見出しのまま
- AI の返事が前置きつきで 16 文字を超えると、前からある切り詰め（`clean_title`）が別名より先に効く

---

## 2027-01-01 — 下の行のモデル名の後ろに effort（v0.1.84）

ブランチ: `feature/status-effort`（main `3ff6183`＝v0.1.83 から）・計画 Fable／実装 Opus

### 背景
ゆうさん「ccnestにeffortも表示して」。下の行にはモデル名しか出ておらず、high か xhigh かは動いている間のスピナー行でしか分からなかった。

### 変更
- `src/claude/session.rs`: assistant 行の最上位の `effort` を、モデル名と同じ行から読む（`SessionInfo.effort`・`effort_label`）。その行に無ければ None に戻す（前の行の値と違うモデルの組み合わせを出さない）。文字列以外の値でも行ごと読み捨てないよう `serde_json::Value` で受ける
- `src/app.rs`: `focused_effort_label`
- `src/ui/mod.rs`・`theme.rs`: モデル名の後ろに空白 1 つと effort（明るいオレンジ `status_effort`）。幅が足りないときは、使用量の残り時間の次・使用量の前に丸ごと落とす
- `scripts/e2e/status-effort.ps1`（新規）・README・`Cargo.toml`／`Cargo.lock` を 0.1.84

### 確かめたこと
- 先にテストを足し、`effort` と `status_effort` が無いことで落ちるのを見てから実装。`cargo fmt --all`・`cargo clippy --all-targets -- -D warnings`・`cargo test --all`（lib 882 passed・2 ignored、結合 2／5／2 passed）
- E2E（窓なし・本物の claude に偽の会話ログ・何も送らない）: 新しい exe で `Opus 5.6 high`・`Fable 5.2 xhigh`・`Haiku 4.5`（effort なし）の 3 場面 PASS。v0.1.83 の exe では前の 2 場面が FAIL

### 残る制約
- 出るのは最後の返答の effort。`/effort`・`/model` の直後と開き直した直後は、次の返答まで前の値のまま（モデル名と同じ）

---

## 2026-12-23 — 担当に送った伝言が未読の間も 🟢（v0.1.83）

ブランチ: `fix/agent-row-queued`（main `40cb615`＝v0.1.82 から）・計画と実装 Opus

### 背景
ゆうさん「なんで、オレンジアイコン？」。スクショは裏で担当が 1 人動いていて、ゆうさんのやることは無いタブ。開いて見ているのに 🟨 だった。

### 原因
動いている担当に SendMessage で伝言を足すと、担当が読むまで一覧の行の後ろに `· 1 queued` が付く（`3m 23s · ↓ 124.0k tokens · 1 queued`・Claude Code v2.1.356）。`is_running_agent_row` は ` tokens` で終わる行だけを見ていた。待ちの行も札も無い画面だったので、目印が 1 つも無くなった。`is_safe_to_stop` も同じ関数を使うので、この画面で保留（Alt+C）にすると担当ごと Claude を止めていた。

### 変更
- `src/pane/status.rs`: `strip_queued_count`（末尾の ` · <数字> queued` を外す）を足し、`is_running_agent_row` の頭で通す。ほかの後ろの文字は受けない（終わった担当の行が残る版が出たときに 🟢 が貼り付くのを防ぐ）
- `scripts/e2e/agent-list-waiting.ps1` に `-Queued`・`fixtures/agent-list-queued-step1.txt`（新規）・README・`Cargo.toml`／`Cargo.lock` を 0.1.83

### 確かめたこと
- 先にテストを足して 2 本が落ちるのを見てから実装。`cargo fmt --all`・`cargo clippy --all-targets -- -D warnings`・`cargo test --all`（lib 874 passed・2 ignored、結合 2／5／2 passed）
- E2E `-Queued`（窓なし・偽 claude）: v0.1.82 の exe で 🟨 と「保留で担当ごと止まる」を再現（4 項目 FAIL）→ 新しい exe で 10 項目 ok
- 回し直し: `agent-list-waiting.ps1`（既定）10・`unseen-agents-green.ps1` 11、どれも PASS
- 【未確認】本物の Claude Code の `1 queued` の画面（テストと E2E の画面はスクショからの書き起こし）

---

## 2026-12-22 — 担当が動いている間は、開かなくても 🟢（v0.1.82）

ブランチ: `fix/unseen-green-while-agents`（main `cd197ae`＝v0.1.81 から）・計画 Fable／実装 Opus

### 背景
ゆうさん「一回オレンジになって確認しに行ったら緑になるが、確認しなくてもずっと緑になっててくれないんだっけ？」。スクショは裏で担当 2 人が動いていて、返答が `✻ Waiting for 2 background agents to finish` で終わったタブ。やることは無いのに、開くまで 🟨 だった。

### 原因
v0.1.53 の「見るまでオレンジ」。`unseen_turn_end` の目印が立つと `displayed_status` が 🟨 で出す。裏にあるのが担当か、シェルだけかは見ていなかった。

### 決めたこと
- ゆうさん（3 案から）: **担当が動く間は緑**。裏がシェルだけのときは今までどおり開くまで 🟨（終わった報告の見落としを防ぐ）。「裏が動く間は全部緑」「変えない」は選ばなかった
- ゆうさんの言葉に無かった所: 札が `background tasks`（種類が混ざった札）なら担当ありと読む。`monitor`・`MCP task` だけならシェルと同じ扱い

### 変更
- `src/pane/status.rs`: `has_background_agents`（待ちの行・一覧の行・フッターの担当の札のどれか）・`AGENT_NOUNS`・`is_agent_pill`。`displayed_status` に `agents_running`。フッターの切り分けを `footer_tokens` に切り出し、`has_background_work` と共用（結果は変えていない）
- `src/app.rs` `refresh_pane_state`: 上の判定を渡す。`CCNEST_STATUS_TRACE` の見出しの末尾に `agents=`
- 目印（`unseen_turn_end`）の立て方・下ろし方は変えていない。担当が動いている間も覚えたままなので、担当が終わってシェルだけ残ると、開いていなくても 🟨 になる
- 触っていない: `detect_status`・`asks_for_decision`・`is_safe_to_stop`・`aggregate_status`・`window_state`
- `scripts/e2e/unseen-agents-green.ps1`（新規）・`scripts/e2e/turn-end-shim.ps1`（旗 `agent<N>`・`agentdone<N>`）・README・`Cargo.toml`／`Cargo.lock` を 0.1.82

### 確かめたこと
- 単体: 先にテストを足して 5 本が落ちるのを見てから実装。`cargo fmt --all`・`cargo clippy --all-targets -- -D warnings`・`cargo test --all`（lib 873 passed・2 ignored、結合 2／5／2 passed）
- E2E `unseen-agents-green.ps1`（窓なし・偽 claude）: 11 項目 ok で PASS。担当だけ → 開かないまま 🟢（3 tick 後も）／シェルだけ → 🟨／担当が終わりシェルだけ残る → 開かないまま 🟨／開く → 🟢／担当＋シェル → 🟢
- 同じ台本を `-Expect red` で v0.1.81 の exe に: 担当だけ・担当＋シェルが 🟨 になるのを再現（11 項目 ok）
- 回し直し（どれも FAIL 0）: `unseen-turn-end.ps1` 11・`agent-list-waiting.ps1` 10・`idle-compaction-waiting.ps1` 7・`decision-later-items.ps1` 10・`park-working-tabs.ps1` 21。ccnest のプロセスは前後とも 1（ゆうさんの窓だけ）
- 【未確認】本物の Claude Code での見え方（窓を開き直してから）

### 知っておくこと
- 開いたままの窓は古い版のまま。開き直すまで今までどおり 🟨 になる
- 🟢 になったタブは、ほかの 🟢 と同じ扱い: タブバーでは右へ小さく寄る・Alt+←→ で飛ばされる・`--list --last` と Orchestrator の「私待ち」に出ない
- 担当が動く間に、「判断待ち」の節を使わず文章だけで質問して終わった返答は 🟢 のまま
- 担当の合図が全部 1 tick 消えると（シェルの札は残っている）2 秒だけ 🟨 が出る。ならす仕組みは入れていない（本当の 🟨 が毎回 2 秒遅れるため）
- 一度開いたタブで、担当の完了の知らせのターンが tick の間（2 秒未満）に終わり、シェルだけ残ると 🟢 のまま（前からある穴）
- E2E の台本は「自分の開始より後に起きた ccnest」を掴むので、7 秒ずつずらせば並べて回せる（7 本で確かめた）。古い exe は `ccnest.exe` という名前の写しを `-Exe` に渡す

---

## 2026-12-22 — Orchestrator のタブを閉じられないようにする（v0.1.81）

ブランチ: `feature/orchestrator-no-close`（main `c42bc58`＝v0.1.80 から）

### 背景
ゆうさん「Orchestratorのタブは消せないようにしようかな」。Orchestrator はほかのタブへ指示を届ける役で、うっかり閉じると中継が止まる。今までは Ctrl+W・中クリック・`ccnest --close` のどれでも確認なしで閉じていた。

### 変更
- `src/tab_parent.rs`: 純関数 `refuses_close(parent, removes_tab)`＝両方 true のときだけ断りの文 `KEEP_NOTICE`（「Orchestrator は閉じません (左の一覧で右クリック →「Orchestrator を外す」、または ccnest --parent --off のあとなら閉じられます)」）。お知らせと `--close` の返事で同じ文
- `src/app.rs`: `close_tab(idx) -> bool`（Orchestrator はお知らせだけで false・控えも取らず、ペインも止めない）。`close_focused_pane() -> bool`（タブが消える最後の 1 ペインだけ断る・分割中の 1 ペインは閉じる）。`accept_close` は `check_close` に印を渡し、断るときは同じ文をお知らせにも出す。`process_pending_closes` は `close_tab` が false なら「閉じました」を出さない（予約のあとで Orchestrator にしたタブも閉じない）
- `src/remote.rs`: `check_close(pane_exists, tab_count, parent)`。順番は「ペイン無し → 最後のタブ → Orchestrator」
- `src/event.rs`: 中クリックで断られたら、トレースに `close_tab idx=N refused=orchestrator`・`tab_rects` は消さない
- `scripts/e2e/orchestrator-no-close.ps1`（新規）・`scripts/e2e/dblclick-rename-tab.ps1`（起動の .cmd に holds／groups／sends.log の一時ファイルと `WORKLOG_OFF=1`）
- `README.md`（キーの表の Ctrl+W・中クリック、`--close` の節、Orchestrator の節、ver0.1.81 の行）・`Cargo.toml`／`Cargo.lock` を 0.1.81
- スキル `~/.claude/skills/ccnest-parent/SKILL.md` の「知っておくこと」に 1 行

### 確かめたこと
- 単体: `cargo fmt --all`・`cargo clippy --all-targets -- -D warnings`・`cargo test --all`（lib 864 passed・2 ignored、結合 2／5／2 passed。新しいテスト 5 本＋`check_close`・`format_close_reply` のテストに断りを足した）
- E2E `scripts/e2e/orchestrator-no-close.ps1`（窓なし・偽 claude・一時ファイル・`WORKLOG_OFF=1`・`--to`／`--close` は使い捨ての窓の pid だけ）: 36 項目すべて ok で PASS
  - 窓 W（左の一覧）: alpha の行を中クリック → 4 タブのまま・alpha が親・偽 claude が生きている・最後の行に「Orchestrator は閉じません…」／alpha を前面にして Ctrl+W → 同じ／`--close --after 0 --session <alpha>` → exit 1「タブを閉じられません: Orchestrator は閉じません…」・5 秒後も 4 タブ／bravo を中クリック → 3 タブ／右クリック「Orchestrator を外す」→ Ctrl+W で alpha が消える／delta を `--parent` → `--close` exit 1 → `--parent --off` → `--close --after 0` exit 0 で消える
  - 窓 T（上のタブバー）: `1:xray` を中クリック → 2 タブのまま／Ctrl+D で分割 → Ctrl+W でペインが 2 → 1・タブと印は残る → もう一度 Ctrl+W → 残る（お知らせあり）／`--close --after 6 <yankee>` のすぐ後に `--parent <yankee>` → 10 秒後も yankee がある
- 回し直し（同じ条件・環境変数で一時ファイルと `WORKLOG_OFF=1`）: `close-tab.ps1` 42 ok PASS・`parent-tab.ps1` 45 ok PASS・`auto-orchestrator.ps1` 17 ok PASS・`reopen-tab.ps1` 6 ok PASS・`dblclick-rename-tab.ps1` 29 ok PASS（どれも FAIL 0・ccnest のプロセスは前後とも 1＝ゆうさんの窓だけ）。`mmb-close-tab.ps1` は本物のキーボードを取るので回していない

### 知っておくこと
- 開いたままの窓は古い版で動いているので、開き直すまで今までどおり閉じられる。新しい `ccnest --close` を古い窓へ打っても閉じる（止めるのは窓の側）
- 分割した Orchestrator のタブで、Claude の入ったペインだけを Ctrl+W で閉じることはできる（タブと印は残る）
- Orchestrator が窓の最後の 1 タブのときも Ctrl+W・中クリックは止まる。窓を終えるのは Ctrl+Q
- 上のタブバー表示（幅 90 未満・`CCNEST_SIDEBAR=off`）では右クリックのメニューが無いので、外すのは `ccnest --parent --off` だけ
- 無くなっても自動では開き直さない（`open_auto_orchestrator` は変えていない）

---

## 2026-12-21 — 窓を開いたら Orchestrator を自動で開く設定（v0.1.80）

ブランチ: `feature/auto-orchestrator`（main `3971959`＝v0.1.79 から）

### 背景
ゆうさん「Orchestratorタブ ccnest起動時に一番上に毎回おいてほしいかも」。全員の既定にはせず、ゆうさんの PC だけ（会社の PC で ccnest を起動したときも効くこと）＝入れた PC だけの設定にした。今までは窓を開くたびに `~/.claude/scripts/open-parent-tab.ps1` で開いていた。会社の PC（Vertex）にはそのスクリプトが無いので、ccnest の中で開く。

### 変更
- `src/auto_orchestrator.rs`（新規）: 設定の読み方 `settings_from`（純関数）＝ ui.json の `auto_orchestrator`（true/false・"on"/"off"・1/0）と環境変数 `CCNEST_AUTO_ORCHESTRATOR`（読める値なら ui.json より勝つ・空は無いのと同じ）。既定は切。モデルは `orchestrator_model`／`CCNEST_ORCHESTRATOR_MODEL`（既定 `sonnet`・変な名前は既定へ）。判断 `should_open(armed, startup_done, window_has_parent)`・`decides_now`。最初の一言 `~/.claude/skills/ccnest-parent/first-message.md`（無い・空なら一言なし・`CCNEST_ORCHESTRATOR_PROMPT_FILE` で場所を変えられる）。起動指定 `extras`＝`bypassPermissions`＋モデル
- `src/app.rs`: `App.auto_orchestrator`（起動時に読む）。`take_auto_orchestrator`＝開き待ちの再開セッションが無くなった最初の判断で、開いても開かなくても None にする（後の `--add` では開かない）。`open_auto_orchestrator`＝新しいセッションのタブを末尾に足し、タブ名 `Orchestrator`（tab_names に保存）・親の印（`set_parent_tab`）・お知らせ。アクティブなタブは変えない
- `src/event.rs`: 2 秒 tick で `spawn_next_resume` が `Ok(false)`（開く残りが無い）のときに `open_auto_orchestrator`（最後の再開から 1 tick あく＝claude を同時に 2 つ起こさない）
- `src/ui_prefs.rs`: `load_map` を `pub(crate)`（幅を保存するときも新しいキーは残る）
- `scripts/e2e/auto-orchestrator.ps1`（新規）・`README.md`（Orchestrator の節に小節・ver0.1.80 の行）・`Cargo.toml`／`Cargo.lock` を 0.1.80

### 確かめたこと
- 単体: `cargo fmt --all -- --check`・`cargo clippy --all-targets -- -D warnings`・`cargo test --all`（lib 859 passed・2 ignored、結合 2／5／2 passed。新しいテスト 10 本）
- E2E `scripts/e2e/auto-orchestrator.ps1 -Real`（窓なし・偽 claude＋本物の claude・一時ファイル・`WORKLOG_OFF=1`）: 21 項目すべて ok で PASS
  - A: ui.json で入れた新しい窓 → 2 タブ・2 本目が `Orchestrator` で唯一の親・tab-parent.json はそのセッションだけ・1 本目がアクティブのまま・左の一覧の最初の見出しが `Orchestrator`・claude に `--session-id … --dangerously-skip-permissions --model sonnet <最初の一言>`
  - B: その窓へ `--add` → 3 タブ・親 1 つ。`--parent --off` してからもう一度 `--add` → 4 タブ・新しい Orchestrator は開かない
  - C: 設定なし → 1 タブ・tab-parent.json なし／D: ui.json で入れても `CCNEST_AUTO_ORCHESTRATOR=off` なら開かない／E: 環境変数で入れる・`opus`・最初の一言のファイルが無い → `--model opus` で一言なし
  - F: `--resume` 2 本の 2 本目に親の印 → 2 タブのまま（その 1 本が親）／G: 印の無い 2 本 → 2 本が開いた後に 3 本目として Orchestrator・1 本目がアクティブ／H: 上のタブバー → Orchestrator が番号 1・元のタブがアクティブのまま
  - R（本物の claude 2.1.353）: claude.exe が `--dangerously-skip-permissions --model sonnet "あなたは、この ccnest の窓の Orchest…"` で起動し、会話ログができた。最初は一時フォルダで試して会話ログができなかった（新しいフォルダの「このフォルダを信頼しますか」で止まる）ので、R は信頼済みのリポの下（`target\e2e-auto-orch-*`）で開く

### 知っておくこと
- 会社の PC の Claude Code が承認なし（bypass）を管理者の設定で禁止していると、Orchestrator の claude は承認なしで始まらない（その PC では未確認）
- 古い窓は開き直すまで今までどおり

---

## 2026-12-19 — ペインの中で /resume したタブに日本語タブ名・自動グループが付かないのを直す（v0.1.79）

ブランチ: `fix/follow-in-pane-resume`（main `2fb766a`＝v0.1.78 から）

### 背景
ゆうさん「ccnest 更新したけど、まだメニューのグループ化失敗する？」。Vertex を使う別の PC で v0.1.77 に更新後、新しく始めたタブには日本語名と `ccnest` グループ（by ai）が付いた＝v0.1.77 の修正は効いていた。一方、同じ窓のもう 1 本のタブは英語の名前のまま、グループも付かなかった。その PC には Rust が無いので、原因の調べと差分（未コンパイル・未テスト）をそちらで作り、この PC で仕上げた。

### 原因（Vertex を使う別の PC の実データで確認）
- そのタブは新規セッション（ペインの ID を A とする）として起動し、ペインの中の `/resume` で別の会話 B を開いていた
- Claude Code は続きを `B.jsonl` に書き、`A.jsonl` は作らない。その行の最上位の `session_id` はペインの ID（A）、`sessionId` は開いた会話の ID（B）
  - 他の会話ファイルでも同じ形（`--resume` で開いた claude は、自分の新しい ID を `session_id` に書く）
- ccnest は `<ペインの ID>.jsonl` を読み続けるので、ai-title が読めず名前が決まらない → グループの問い合わせ（名前が決まったタブだけ）も始まらない

### 変更
- `src/claude/session.rs`
  - `find_live_log`（純関数）: ペインのプロジェクトのフォルダの `*.jsonl` のうち、ペインの起動（の 2 秒前）より後に書かれたものを新しい順に見て、`<ペインの ID>.jsonl` か、末尾に `"session_id":"<ペインの ID>"` を含むものを返す。`LogScan` に、ファイルごとにどこまで探したか（続きだけ読む・初回は末尾 64 KB）と、ペインのものと分かったファイルを覚える
  - `SessionTailer::following`: 10 秒ごとに `find_live_log` で探し、違うファイルなら読み先を替えて最初から読む。`SessionTailer::new` は今までどおり替えない。`path()`／`follow_now()`
- `src/pane/mod.rs`: 新規セッション（`SessionStart::New`）のペインだけ `following`。`--resume` で開いたペインは ID が昔の会話の ID なので、昔の `/resume` の行に当たらないよう追わない
- テスト（session.rs）: `live_log_is_the_file_the_pane_writes_into_after_resume`・`live_log_skips_files_of_other_panes_and_old_files`・`live_log_takes_the_newest_of_the_panes_files`・`live_log_remembers_a_file_once_it_was_seen_as_the_panes`・`tailer_follows_a_resume_inside_the_pane`・`plain_tailer_never_switches_files`。測るだけの `find_live_log_cost`（`#[ignore]`・`CCNEST_FOLLOW_COST_DIR`、無ければ `~/.claude/projects` の下で `*.jsonl` がいちばん多いフォルダに 2 回当てる）
- `scripts/e2e/auto-group.ps1` に場面 P: 新規タブの偽 claude が、自分の `--session-id` を `session_id` に入れた行を kilo の会話ファイルに足す → kilo の名前の行ができ、`Resumed`（by ai・ペインの ID で記録）の下に入る。`Write-Run` にペインの claude（`CCNEST_CLAUDE_BIN`）の引数（省略可）を足した
- `README.md`: 日本語タブ名の節に一段落と ver0.1.79 の行。`Cargo.toml`／`Cargo.lock` を 0.1.79

### 確かめたこと
- 単体: `cargo fmt --all -- --check`（別の PC で書いたテストの折り返しだけ `cargo fmt --all` で整えた）・`cargo clippy --all-targets -- -D warnings`・`cargo test --all`（lib 848 passed・2 ignored、結合 2／5／2 passed。新しいテスト 6 本を含む）・`cargo build --release` を通した。コンパイルを通すための直しは無かった
- 重さ（`find_live_log_cost`・この PC の会話 633 本のフォルダ・release）: 1 日以内に書かれた 29 本が対象のとき 1 回目 10.3 ms／2 回目 1.2 ms。633 本すべてを対象にしても 2 回目は 1.05 ms（1 回目は各ファイルの末尾 64 KB を読むので 198 ms）。debug では 47.3／1.03 ms と 1087.5／2.47 ms。実際の対象はペインの起動より後に書かれたファイルだけで、一度読んだ所は読み直さない
- E2E `auto-group.ps1`（窓なし・偽 claude）: 新しい exe は 38 項目すべて ok で PASS（場面 P: kilo の行ができ `Resumed` の下・ペインの ID に Resumed by ai・kilo の問い合わせ 1 回）。v0.1.78 の exe は 34 ok／FAIL (4)、落ちたのは場面 P の 4 項目だけ（kilo の行が無くタブに名前が付かない・kilo の問い合わせ 0 回）＝不具合の再現
- この PC（Claude Code 2.1.353）の会話ファイルでも同じ形を確かめた: 新しい順 150 本のうち 147 本に最上位の `session_id` があり、10 本はファイル名と違う ID の行（user／assistant／attachment）を持つ
- 本物の claude（2.1.353・sonnet）で、ペインの中の `/resume` を通した（新しい台本 `scripts/e2e/resume-in-pane-real.ps1`・窓なし。使い捨ての ccnest #1 で会話を 1 本作り、ccnest #2 の新規タブで `/resume` → 一覧の 1 本目を Enter → 1 往復）。前提は本物でも同じ: `<ペインの ID>.jsonl` はできず、開いた会話のファイルに、最上位の `session_id` がペインの ID・`sessionId` が開いた会話の ID の行が 4 行（attachment 2・assistant 1・system 1）足された（その会話の元の行の `session_id` は自分の ID）
- 新しい exe: 返答の 3 秒後に日本語名「メロンパン屋の名前」（ai-title「Melon bread bakery name」から）、6 秒後にペインの ID で `雑務`（by ai）。トレースは `group_ask` → `group_reply` → `group_set`。8 項目すべて ok で PASS。v0.1.78 の exe: 前提の 4 項目は ok、名前・グループ・トレースの 3 項目が 90 秒待っても起きず FAIL (3)（一覧は英語の「Melon bread bakery …」のまま）＝不具合の再現
- Vertex を使う別の PC での確認はまだ

### 知っておくこと
- 名前・グループ・保留の記録はペインの ID のまま。窓を閉じて `--restore`／Ctrl+Shift+T で開き直すと、ペインの ID（会話ファイルが無い）で開こうとするのは今までどおり（別の課題）
- 別のフォルダの会話を `/resume` した場合は追わない（同じプロジェクトのフォルダだけ探す）
- `--resume` で開いたペインの中での `/resume` も追わない

---

## 2026-12-19 — 閉じた窓を戻すときのモデル指定 `--restore-model`（v0.1.78）

ブランチ: `feature/restore-model`（main `eafe1ea`＝v0.1.77 から）

### 背景
ゆうさん「ひらくときは Fable にして。制限かかってたら Opus 5.5 で」（デスクトップの「Claudeセッション（復元だけ）」で戻すタブのモデル）。`--resume` には `--resume-model` があるが、閉じた窓を戻す `--restore`／`--restore-file` にはモデルの口が無かった。

### 変更
- `src/cli.rs`: `Cli.restore_model`・`--restore-model <model>`／`--restore-model=<model>`。`--restore*` と一緒のときだけ（`--close` とは不可）。名前の確かめは `--resume-model` と共通の `check_model` に切り出した
- `src/restore.rs`: `set_model(plan, model)`＝戻す全セッション（保留も）に `model` を付ける。None なら何もしない
- `src/main.rs`: 起動（`prepare_launch`）と `--add`（`prepare_add`）の両方で `set_model`
- テスト: `restore_options_parse`／`restore_option_errors` に追記・`set_model_marks_every_spec`（単体 843 passed）
- E2E `scripts/e2e/restore-window.ps1`: 場面 1 に `--restore-model fable`（A2・C が `--model fable`）・場面 2 は付けない（`--model` なし）・場面 3 の `--add` に `--restore-model opus`（G が `--model opus`）→ PASS

### 知っておくこと
- `--add` は、送る側の CLI で段取り（モデル込み）を作って窓へ送る。受け取る窓は v0.1.46 以降なら `ResumeSpec.model` を読む
- Fable か Opus かを選ぶのは呼ぶ側（`~/.claude/scripts/claude-sessions-toggle.ps1`）。ccnest は渡された名前を付けるだけ

---

## 2026-12-16 — Vertex の環境で日本語タブ名・自動グループが付かないのを直す（v0.1.77）

ブランチ: `fix/haiku-provider-env`（main `dab1b20`＝v0.1.76 から）

### 背景
ゆうさん「ccnest って自動でセッションの内容をグルーピングしないのはなぜ？」。Vertex を使う別の PC（Claude Code を Vertex AI で使用）で、v0.1.65 以降も一度もグループが付いておらず、タブ名も英語の kebab-case のままだった。`%APPDATA%\ccnest\tab-groups.json` も `jp-titles.json` も作られていない＝裏の `claude -p --model haiku` が毎回失敗していた。その PC には Rust が無いので、原因の調べと差分（未コンパイル・未テスト）をそちらで作り、このPCで仕上げた。

### 原因（Vertex を使う別の PC で実測）
- Vertex の設定（`CLAUDE_CODE_USE_VERTEX=1`・`CLOUD_ML_REGION`・`ANTHROPIC_VERTEX_PROJECT_ID`・`ANTHROPIC_DEFAULT_HAIKU_MODEL`）は `~/.claude/settings.json` の `env` にだけあり、Windows の環境変数には無い
- `haiku.rs` の `run()` は `--setting-sources ""` で settings.json を読ませず、さらに `should_strip_env` で `CLAUDE*` を消していた → 子は Vertex を知らずに Anthropic へ直接ログインしようとする
- ccnest と同じ引数・同じ環境変数の消し方で呼ぶと `Not logged in · Please run /login`、`CLAUDE_CODE_USE_VERTEX=1` を足すと `OK`
- `claude.cmd`（npm のシム）経由であることは無関係（文面に改行が無いので 1 つの引数で渡せている）

### 変更
- `src/claude/haiku.rs`:
  - `is_provider_env`: プロバイダとモデルを決める環境変数（`CLAUDE_CODE_USE_VERTEX`／`_BEDROCK`／`_FOUNDRY`・`CLAUDE_CODE_SKIP_*_AUTH`・`ANTHROPIC_*`・`CLOUD_ML_REGION`・`VERTEX_REGION_*`・`AWS_REGION`／`AWS_PROFILE`）
  - `settings_path`／`provider_env_from_settings`: `$CLAUDE_CONFIG_DIR`（無ければ `~/.claude`）の settings.json の `env` から上のキーだけを拾う（数・真偽は文字に、null は渡さない、BOM 可、無い・壊れているときは空）
  - `Haiku::from_env` で起動時に 1 回読み、`spawn`→`run` に渡す。`run` は親の印を消したあとに `cmd.env` で入れる（settings.json の値が勝つ）
  - `should_strip_env` は `is_provider_env` に当たるキーを消さない（Windows の環境変数に `CLAUDE_CODE_USE_VERTEX` を置いている環境も、今までは消していた）
  - hooks・permissions・CLAUDE.md・MCP は今までどおり読ませない（`--setting-sources ""` はそのまま）
- テスト: `keeps_provider_selection_env`・`provider_env_is_read_from_settings_env`・`provider_env_accepts_numbers_bools_and_bom`・`provider_env_is_empty_when_settings_are_unusable`・`run_passes_provider_env_to_the_child`（Windows のみ。偽の `claude.cmd` が受け取った環境変数を echo する）
- `scripts/e2e/auto-group.ps1` に場面 V: `CLAUDE_CONFIG_DIR` を一時フォルダに向け、その settings.json の `env` に `CLAUDE_CODE_USE_VERTEX` = "1"（と、プロバイダの設定でないキー）を書く。偽の claude は新しいタブ（india／juliet）のときだけ、印が届かなければ `Not logged in`・終了コード 1、届けば `Vertex` を返す。V1 印あり → india が `Vertex`（by ai）の下・ほかのキーは届かない／V2 印なし → juliet は 1 回聞かれ、グループも記録も付かない。`Write-Run` に設定フォルダの引数（省略可）を足しただけで、今までの場面は変えていない
- `README.md`: 日本語タブ名の節に一段落（Bedrock／Foundry は「渡すが未確認」）と ver0.1.77 の行。`Cargo.toml`／`Cargo.lock` を 0.1.77

### 確かめたこと
- 単体: テスト 5 本を先に入れ、コンパイルエラー（`provider_env_from_settings` が無い 6 か所・`run` と `spawn` の引数の数）を見てから直した。`claude::haiku` 9 件 PASS。`cargo test --all` は lib 841 passed（1 ignored）＋結合 9 passed。`cargo fmt --check`・clippy `-D warnings`・release ビルド通過
- E2E（窓なし・偽の claude）: `auto-group.ps1`
  - v0.1.76 の exe: 31 ok／2 FAIL。落ちたのは V1 の 2 項目だけ（偽の claude が見たのは `india vertex= other=`＝印が届かず `Not logged in`）＝不具合の再現
  - 新しい exe: 33 項目 PASS（V1 は `india vertex=1 other=`・`Vertex` by ai、V2 は juliet が 1 回だけ聞かれて記録なし）
- 本物の claude: `auto-group-real.ps1`（sonnet の短い 2 ターン＋Haiku）4 項目 PASS（`ccnest`／`ココナラ` の 2 グループが by ai で付いた）。このPCの settings.json の `env` には許可リストに当たるキーが無いので、このPCの動きは変わらない
- 本物の Vertex での確認はまだ（配布のあと、Vertex を使う別の PC で確かめる）

### 知っておくこと
- settings.json は ccnest の起動時に 1 回だけ読む。設定を変えたら ccnest を開き直す。効くのは、新しい版で開いた窓だけ
- 渡すのは許可リストのキーだけ。Vertex／Bedrock の認証情報（`GOOGLE_APPLICATION_CREDENTIALS`・`AWS_ACCESS_KEY_ID` など）やプロキシ（`HTTPS_PROXY`・`NODE_EXTRA_CA_CERTS`）を settings.json の `env` にだけ書いている環境では、まだ失敗しうる（今回は足していない）
- `apiKeyHelper` など `env` 以外の設定は今までどおり読まない

---

## 2026-12-16 — 入力欄で反転させた所を Backspace／Delete／Ctrl+X で消す（v0.1.76）

ブランチ: `feature/cut-selection`（main `860e0db`＝v0.1.75 から）

### 背景
ゆうさん「CC の入力欄で、メモ帳みたいに反転させて、切り取ったり、削除したりしたい」。Claude Code の入力欄には範囲選択が無い（Shift+← も Shift+Home もカーソルが動くだけ）。ccnest のドラッグの反転は ccnest 自身の選択なので Claude には届かず、Backspace は反転を消してカーソルの前の 1 字を消していた。今回は 1 行の中だけ。打って置き換える・Shift+矢印の選択・やり直しは範囲外。

### 実測（Claude Code 2.1.348・自前の ConPTY・Enter は送らない・`WORKLOG_OFF=1`）
- クリックでカーソルを置く手は使えない: ゆうさんの `~/.claude/settings.json` の env が `CLAUDE_CODE_DISABLE_MOUSE_CLICKS=1`。`--settings` で 0 にした起動ではクリックの桁にカーソルが動いたが、既定では無視される → ←→ で動かす
- ←→・Backspace・Delete は書記素 1 つ分（全角 1 字・絵文字・❤️（VS16）・ZWJ の家族・国旗・e＋結合文字も 1 回）。`[Pasted text #1 +11 lines]` の札も 1 回。Home／End は見た目の行の頭／終わり
- 文字の間の空白は書かれない（空のセル）。続きの行は 2 桁下げ。改行（Shift+Enter）の境目は ← 1 回分（行末と次の行頭が別の止まり所）
- 折り返しの境目は幅で描かれ方が変わる: 幅 110 では行末と次の行頭の 2 つの止まり所（空白で折り返すと、消えた空白 1 字分）。ccnest の中（幅 108）では、全角で埋まった行の終わりの位置が次の行頭に描かれ、行末へ置こうとすると行末の 1 字前と次の行頭を行ったり来たりした（1 回目の実装はここで「カーソルが来ませんでした」で止まった・何も消さず）
- ccnest の中の Claude は classic（`CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1`）で動いている。入力欄の形（罫線 2 本・`❯`＋NBSP・カーソル＝入力のカーソル）は fullscreen と同じ
- 消したあとの Ctrl+_（ccnest では Ctrl+Z）1 回で戻る（Delete ×5・Backspace ×5 のどちらも）

### 変更
- `src/cut.rs`（新規・純粋関数）:
  - `cut_key`: 修飾なしの Backspace／Delete と、Shift・Alt の付かない Ctrl+X
  - `find_input_box`／`row_units`／`input_units`: 入力欄（最後の罫線とその上の罫線のあいだ・1 行目は `❯`＋空白）と、Claude の 1 字ずつの区切り（空セル＝空白 1 字・札は 1 つ・色の付いた字・確かめられない字）。`char_ok` は数え方が決まっている字だけ（ASCII・ラテン・ギリシャ・キリル・記号の一部・かな・漢字・ハングル・全角英数。絵文字・結合文字・半角の濁点 U+FF9E/FF9F は外す）
  - `plan`: 反転が入力欄の字に掛かっていなければ `Outside`（今までどおり）。2 行以上・確かめられない字・色の付いた字・札の一部・右端まで・400 字超・全角の右半分だけ・両端とも行の境目の 1 字は断る。全角の字は左半分のセルが反転の中にあるときだけ数える（反転の見た目と Ctrl+C のコピーに合わせた。初めは字に掛かれば数えていて、実機で反転より 1 字多く消えた）
  - `route`／`CutJob::step`: 行の境目（続きの行の頭・次の行がある行の終わり）は 2 か所に描かれうるので、カーソルの行き先と確かめる所にしない。後ろの端が 1 か所なら後ろの端へ → ← N-1 で 1 字目の後ろを確かめ → ← 1 → Delete N。後ろの端が境目なら前の端へ → → N-1 で最後の字の前 → → 1 → Backspace N。両端とも境目なら最後の字の前へ → ← N-2 → ← 1 → Delete N。最後の 1 字分は確かめた所からの 1 字なので、着く位置は決まっている（描かれ方は 2 通りのどちらでもよい）。送るたびにカーソルが動いて 100ms 止まるのを待つ（描画の途中＝カーソルが隠れている間は見ない）。2.5 秒・往復 8 回で来なければやめる。途中で反転した所の文字・画面の大きさ・alt 画面・reset 世代が変わってもやめる
- `src/event.rs`:
  - `handle_key`: 反転がある時、Ctrl+C の次で Backspace／Delete／Ctrl+X を `start_cut` に渡す（`Outside` なら今までどおり反転を消してキーを送る）
  - `start_cut`: フォーカス中・眠っていない・Claude が動いているペインの、履歴を遡っていない画面だけ。Ctrl+X は先にコピー（`spec.text`）。断る時は何も消さずにお知らせ（Ctrl+X は Ctrl+C と同じ文をコピーだけ・札は切り取らずにコピーだけ）
  - `advance_cut`: イベントループが毎周 1 歩ずつ進める（止めない・アイドルでも 30ms ごと）。ほかの書き込み（クリック・ホイール・`ccnest --send`）がペインに届いたら消さずにやめる（`Pane::write_count`）。途中のキーと貼り付けは `app.cut_held` に控え、終わってから順に流す
- `src/pane/mod.rs`: `write()` の回数（`write_count`）。`src/app.rs`: `cut_job`・`cut_held`。`src/lib.rs`: `pub mod cut`
- `scripts/e2e/cut-selection.py`＋`cut-input-stub.js`（新規）: 使い捨ての ccnest（自前の ConPTY・窓なし）＋入力欄を描く偽 claude（受け取ったバイトと入力の文をログに書く・ファイルがある間は矢印でカーソルが動かない）。クリップボードは文字なら控えて戻す（画像などなら Ctrl+X の項目を飛ばす）
- `README.md`（キーの表 1 行・ver0.1.76）・`Cargo.toml`／`Cargo.lock` を 0.1.76

### 確かめたこと
- 単体: `cut::` 25 件（テストを先に書き、仮の実装で 18 件 FAIL を見てから実装。全角の半分の直しも、先にテストを直して FAIL を見た。境目の直しはテストを先に書いたが、FAIL を走らせて見ないまま実装した）。`cargo test --all` は lib 836 passed（1 ignored）＋結合 9 passed。clippy `-D warnings` 通過
- E2E（窓なし）: `cut-selection.py` 12 項目 PASS（消す: Backspace・Delete・Ctrl+X（クリップボード `alpha`）・かな 3 字・Backspace の直後の Z が後に入る／消さない: 反転なし・会話の反転は 0x7f 1 つだけ・カーソルが動かない Claude は Delete／Backspace を 1 つも送らずお知らせ・同じく Ctrl+X はコピーだけ・シェルのペインは 0x7f 1 つだけ）。`ctrl-z-undo.py` 9 項目・`emoji-input.py` 9 項目 PASS
- 本物の Claude Code（新しい exe の中・幅 110 の窓＝ペイン 108・pyte で入力欄を読む・Enter は送らない・`WORKLOG_OFF=1`・クリップボードは控えて戻した）: 33 項目 PASS

| 打った文 | 反転 → キー | 残った文 | Ctrl+Z |
|---|---|---|---|
| `alpha bravo charlie` | `bravo` → Backspace | `alpha  charlie` | 元どおり |
| 同上 | `charlie` → Delete | `alpha bravo` | 元どおり |
| 同上 | `alpha`（入力の先頭）→ Ctrl+X | ` bravo charlie`（クリップボード `alpha`） | 元どおり |
| `あいうえお かきくけこ` | `かきく` → Backspace | `あいうえお けこ` | 元どおり |
| 同上 | 「か」の右半分〜「け」の左半分 → Ctrl+X | `あいうえお かこ`（クリップボード `きくけ`） | 元どおり |
| `w00 … w39`（2 行に折り返し） | 1 行目の `w12 ` → Delete／2 行目の `w33` → Backspace | それぞれだけ消える | 元どおり |
| かな 64 字（2 行に折り返し） | 1 行目の最後の 3 字 → Backspace | その 3 字だけ消える | 元どおり |
| かな 130 字（3 行） | 2 行目まるごと → Backspace／2 行目の頭 3 字 → Delete | それぞれだけ消える | 元どおり |
| 3 行の入力（Shift+Enter） | 2 行目の `line` → Backspace／1 行目の `here` → Ctrl+X | それぞれだけ消える（クリップボード `here`） | 元どおり |
| 同上 | 1 行目〜2 行目にまたがる → Backspace | 変わらない（お知らせ「2 行以上にまたがる反転は消せません」） | — |
| `ab😀cd` | 全部 → Backspace | 変わらない（お知らせ「絵文字など…」） | — |
| `head [Pasted text #1 +11 lines] tail` | 札まるごと → Ctrl+X | 変わらない（お知らせ「札は切り取れません」・クリップボードは札の文字） | — |
| 同上 | 札まるごと → Backspace | `head  tail` | 元どおり（札が戻る） |
| 同上 | 札の一部 → Backspace | 変わらない（お知らせ「札の一部だけ…」） | — |

### 知っておくこと
- 消すまでに 0.3〜0.5 秒ほど掛かる（送るたびにカーソルが止まるのを待つ）。その間に打ったキーは後から順に入る
- 打って置き換える（反転したまま文字を打つ）は今回やっていない。今までどおり反転が消えて、カーソルの所に入る
- 2 行以上にまたがる反転は消さない（お知らせだけ）。改行の数え方と、行の境目の描かれ方が幅で変わるのを確かめきれていないため
- 効くのは、新しい版で開いた窓だけ

---

## 2026-12-16 — Claude のペインで Ctrl+Z を「元に戻す」にし、Ctrl+_ が「-」になるのを直す（v0.1.75）

ブランチ: `feature/ctrl-z-undo`（main `47b9daa`＝v0.1.74 から）

### 背景
ゆうさん「入力欄でメモ帳みたいに Ctrl+Z を使いたい」。Claude Code の「元に戻す」は `chat:undo`＝既定のキー Ctrl+_ と Ctrl+Shift+-（バイト 0x1f）。Ctrl+Z（0x1a）では何も起きず、やり直し（redo）は無い（Claude Code 2.1.348 で確認）。ccnest の中では Ctrl+_ も効かず、入力欄に「-」が打たれていた。

### 原因（実測）
自前の ConPTY に起こした ccnest（`CCNEST_INPUT_TRACE=1`）へ書いて、crossterm が渡す形を見た（この PC は日本語配列）。

| 書いた物 | crossterm の KeyEvent | v0.1.74 が子へ送った物 |
|---|---|---|
| 0x1a／Ctrl+Z のキー記録 | `Char('z')` + CONTROL | 0x1a |
| 0x1f／Ctrl+Shift+- のキー記録（uChar 0x1f） | `Char('-')` + SHIFT\|CONTROL | `-` |
| 0x1c／Ctrl+¥・Ctrl+ろ | `Char('\\')` + CONTROL | `\` |
| 0x1d／Ctrl+] | `Char(']')` + CONTROL | `]` |
| 0x1e／Ctrl+Shift+6 | `Char('6')` + SHIFT\|CONTROL | `6` |
| Ctrl+[（uChar 0x1b） | `Char('[')` + CONTROL | `[` |

crossterm は制御文字を生んだキーを「Shift なしで出る文字」に引き直して渡す（`get_char_for_key`）。`key_to_bytes` は Ctrl＋英字だけを制御文字にし、ほかは文字のまま送っていた。Windows の配列（英語・日本語）で Ctrl（と Shift）が生む制御文字は ToUnicodeEx で確かめた（日本語配列: Ctrl+Shift+- 0x1f・Ctrl+[ 0x1b・Ctrl+¥／ろ 0x1c・Ctrl+] 0x1d・Ctrl+Shift+6 0x1e。Ctrl+-・Ctrl+^・Ctrl+/・Ctrl+Shift+ろ は何も生まない）。

### 変更
- `src/event.rs`:
  - `ctrl_symbol_byte(c, shift)`: Ctrl+[ 0x1b・Ctrl+\ 0x1c・Ctrl+] 0x1d・Ctrl+Shift+6 0x1e・Ctrl+Shift+- と Ctrl+_ 0x1f。`key_to_bytes` は Ctrl＋英字の次にこれを見る（Alt 付き＝AltGr の記号を含む は今までどおり ESC＋文字）
  - `pane_key_bytes(key, app_cursor, claude_running)`: Claude が動いているペイン（`Pane::claude_running`）では、Shift・Alt の付かない Ctrl+Z（`is_plain_ctrl_z`・CapsLock の `Char('Z')` も）を `CLAUDE_UNDO`＝0x1f にする。`handle_key` の素通しはこれで送る
  - 変えない物: シェルのペイン（cmd・Ctrl+C 2 連打でシェルにしたペイン）の Ctrl+Z（0x1a）・Ctrl+Shift+Z・Ctrl+Alt+Z・Ctrl+-（Shift なし）・Ctrl+@・日本語配列の Ctrl+^・Ctrl+/・Ctrl+Space・Ctrl＋数字（Ctrl+1〜5 は ccnest の割り当て）
  - 眠っているペインを起こす・サイドバーにフォーカス中は捨てる・タブ名の入力中は名前の欄が取る、は今までどおり（`resolve` は Ctrl+Z を素通しのまま）
- `src/keymap.rs`: テストだけ（Ctrl+Z・Ctrl＋記号が素通しのまま）
- `scripts/e2e/ctrl-z-undo.py`: 新規。使い捨ての ccnest（自前の ConPTY・窓なし）＋偽 claude（`emoji-input-stub.js`）。Ctrl+C 2 連打でシェルにしたペインでは、cmd から同じ偽物を別のログで起こして受け取ったバイトを見る（ComSpec を偽物にすると、偽 claude の .cmd も ComSpec で起こされて動かない）
- `README.md`（キーの表 2 行・ver0.1.75）・`Cargo.toml`／`Cargo.lock` を 0.1.75

### 確かめたこと
- 単体: 直す前（`pane_key_bytes` が `key_to_bytes` を呼ぶだけの仮の版）で `ctrl_z_is_undo_only_in_a_claude_pane`（0x1a）と `key_to_bytes_ctrl_symbols_are_the_standard_control_codes`（`-`）が FAIL → 直して ok。`cargo test --all` は lib 811 passed（1 ignored）＋結合 9 passed。clippy `-D warnings` 通過
- E2E（窓なし）: `ctrl-z-undo.py` 9 項目 PASS。v0.1.74 では FAIL (6)（Claude のペインの Ctrl+Z 2 形が 1a・Ctrl+_ 2 形が `-`・Ctrl+] が `]`、シェルのペインの Ctrl+_ が `-`。シェルの Ctrl+Z と Ctrl+Shift+Z は前から 1a）。`emoji-input.py` 9 項目 PASS
- 本物の Claude Code（新しい exe の中・窓なし・pyte で入力欄を読む・Enter は送らない・`WORKLOG_OFF=1`）:

| 操作 | v0.1.75 | v0.1.74 |
|---|---|---|
| `alpha bravo` と打つ | `alpha bravo` | `alpha bravo` |
| Backspace ×6 | `alpha` | `alpha` |
| Ctrl+Z | `alpha bravo` | `alpha`（何も起きない） |
| Ctrl+A → Ctrl+K | （空） | （空） |
| Ctrl+Z | `alpha bravo` | （空のまま） |
| ` charlie` と打つ | ` charliealpha bravo`（戻した後のカーソルは行頭） | ` charlie` |
| Ctrl+Shift+-（Ctrl+_） | `alpha bravo` | ` charlie-` |
| 0x1f | （空・もう 1 つ前） | ` charlie--` |

### 知っておくこと
- Claude Code は約 1 秒以内に続いた変更を 1 つの「元に戻す」にまとめる。0.9 秒おきに打った時は、Backspace ×6 のあとの Ctrl+Z で打つ前（空）まで戻った。人が打つ速さなら 1 手ずつ戻る
- 元に戻したあとのカーソルは行頭に来ることがある（Claude Code の動き）
- 効くのは、新しい版で開いた窓だけ
- ゆうさんの Windows Terminal の settings.json は Ctrl+Shift+Z を `User.TogglePaneZoom` に使っているので、Ctrl+Shift+Z は ccnest まで届かない（今回は変えない）。同じ settings.json に Ctrl+Z・Ctrl+Shift+- の割り当ては無い

---

## 2026-12-16 — グループの見出しは「▾」を押したときだけ開閉する（v0.1.74）

ブランチ: `feature/fold-mark-only`（main `b1e4362`＝v0.1.73 から）

### 背景
ゆうさん「ccnest で ← メニューはクリックでトグル開閉しなくてよいかも」。左のセッション一覧のグループの見出し（`▾ Spike`・`▸ 雑務 (4)`）は、v0.1.64 から行のどこを押しても開閉していた。3 案から「『▾』を押したときだけ開閉」をゆうさんが選んだ（2026-12-16）。

| 押す所 | 前 | 後 |
|---|---|---|
| `▾`／`▸` とその右の空白（行の左端から 2 マス） | 開閉する | 開閉する |
| 見出しの名前・右の余白 | 開閉する | 何も起きない |
| キーボード（Ctrl+1 → 見出しで Enter） | 開閉する | 変えない |

### 変更
- `src/sidebar/sessions.rs`: `FOLD_MARK_HIT_W = 2`（印 1 桁＋空白 1 桁＝`header_label` の出だし `"{mark} "` の幅）。出だしの幅がこれと同じで、名前がその次の桁から始まることをテストで見張る。`Row::Header` の説明を直した
- `src/event.rs`: 純粋関数 `on_fold_mark(rect, mx)`（行の左端から `FOLD_MARK_HIT_W` 桁の中か・狭い行では行の外へ広げない）。`group_at` は名前と一緒に行の矩形も返す。`handle_mouse` の (0.8) は見出しの上の左クリックを今までどおり全部受けて `return` し、`toggle_fold`・`fold_seen_active`・trace は印の上のときだけ
- `src/ui/mod.rs`: `group_rects` は行全体のまま（名前の上のクリックも見出しで止めるため）。コメントだけ
- E2E: `session-sidebar.ps1` P5 を「`click:5`（名前）で開いたまま・3 本の行が残る」→「`click:1`（印）でたたむ」の対に。`alt-arrow-nav.ps1` G・`session-groups-wt.ps1` は見出しを押す桁を 5 → 1 に
- `README.md`（キーの表・一覧の説明・ver0.1.74）・`Cargo.toml`／`Cargo.lock` を 0.1.74

### 確かめたこと
- 単体: 直す前（`on_fold_mark` を行全体のままにした仮の版）で `on_fold_mark_is_the_mark_and_the_space_only`（名前の 1 文字目）と `the_name_and_the_right_of_the_header_do_nothing`（桁 3 で開閉した）が FAIL → 直して ok。`cargo test --all` は lib 806 passed（1 ignored）＋結合 9 passed
- `handle_mouse` のテスト: 印（桁 1）でたたみ空白（桁 2）で開く・前面のタブを覚える／名前（桁 3・4・10）と右端（桁 26）は開閉せず、ペインの選択も残る（見出しが無ければ同じ所の左クリックで選択が消えることを前提として確かめた）
- E2E（窓なし）: `session-sidebar.ps1 -Groups` 24 項目 PASS・`alt-arrow-nav.ps1` 19 項目 PASS。v0.1.73 で `session-sidebar.ps1 -Groups` は FAIL (4)（「a click on the name (col 5) keeps spike open」が `▸ spike (3)` でたたまれて FAIL。続く印のクリックで開いてしまうので後ろの 3 項目も連鎖で FAIL）
- `session-groups-wt.ps1` は本物の Windows Terminal の窓が前面を取るので回していない（押す桁の直しだけ）

### 知っておくこと
- 効くのは、新しい版で開いた窓だけ
- Files の木のフォルダの開閉・タブの行のクリック・前面になったタブのグループが自動で開く動きは変えていない

---

## 2026-12-13 — 入力欄で絵文字が消えるのを直す（crossterm の直しを取り込む・v0.1.73）

ブランチ: `fix/emoji-input`（main `a10d0c5`＝v0.1.72 から）

### 背景
ゆうさん「ccnest 絵文字が消えるね」「CC へのフォーム」。Claude Code の入力欄に打った絵文字が出ない。

### 原因
- Windows Terminal は、IME で確定した文字・絵文字パネルの文字・貼り付けを「文字」としてコンソールへ渡す。コンソールは UTF-16 の 1 単位ごとに「押す」と「離す」のキー入力にして届ける
- BMP の外の文字（😂 U+1F602・🟢 U+1F7E2・🟨 U+1F7E8・拡張 B の漢字 𠮷 など）は 2 単位（サロゲートペア）。届く順は 上位の押す → 上位の離す → 下位の押す → 下位の離す
- crossterm 0.28.1（`src/event/sys/windows/parse.rs`）は、サロゲートの「離す」も 1 単位として数えるので、上位＋上位、下位＋下位 の組になって、どちらも文字にならず捨てる。ccnest にはキー入力が 1 つも届かない
- ✨（U+2728）のように BMP の中の絵文字は 1 単位なので届く。押す 2 つ → 離す 2 つ の順で届く形では、同じ文字が 2 回届く
- 本家は 2026-12-11 に直した（crossterm-rs/crossterm `753a62d5`「fix(windows): keep emoji pasted into Windows Terminal」#1073）。まだどの版にも入っていない（0.29 にも無い）。ratatui 0.29 は crossterm 0.28 に依存

### 変更
- `vendor/crossterm-0.28.1/`: crates.io の 0.28.1 の `src`・`Cargo.toml`（example の定義を外した）・`LICENSE`・`README.md`・`CHANGELOG.md`。`src/event/sys/windows/parse.rs` に本家の直し（サロゲートの「離す」は読み飛ばす）と、本家のテスト 2 件（`pairs_pasted_surrogates_across_key_releases`・`pairs_alt_code_surrogates_on_key_release`）
- `Cargo.toml`: `[patch.crates-io] crossterm = { path = "vendor/crossterm-0.28.1" }`（ratatui の中の crossterm も同じ物になる）・version 0.1.73
- `scripts/e2e/emoji-input.py`／`emoji-input-stub.js`: 新規。使い捨ての ccnest を自前の ConPTY（pywinpty・窓なし・前面を取らない）で起こし、偽 claude（node・受け取ったバイトを書き出す）に届いた物を 9 通りで見る
- `README.md`: ver0.1.73

### 確かめたこと
- 取り込んだテスト: 直す前は 1 件 FAIL（`[None, None, None, None]`＝丸ごと捨てている）→ 直して 2 件 ok（`vendor/crossterm-0.28.1` で `cargo test --lib sys::windows::parse`）
- `emoji-input.py`: 直した版 9 項目 PASS／v0.1.72 は 6 項目 FAIL（😂 が届かない・文の途中の 😂 が抜ける・貼り付けの印の中でも抜ける・押す離すの組は届かない・押す 2 つ → 離す 2 つ は 2 回届く・🟢🟨𠮷 と家族の絵文字が抜ける）
- 本物の Claude Code（使い捨ての ccnest・`WORKLOG_OFF=1`・送信はしない）の入力欄に `emojitest😂mid✨end🟢` を打つ: 直した版は画面にそのまま出る／v0.1.72 は `emojitestmid✨end`
- 本物の Windows Terminal（使い捨ての窓・WM_CHAR を窓へ直に送る＝前面を取らない入力）: 😂 が届く（この道は押すだけで届くので、直す前も届いていた。変わらないことの確認）

### 知っておくこと
- 効くのは、新しい版で開いた窓だけ
- `vendor/crossterm-0.28.1` は、ratatui が直しの入った crossterm の版へ上がったら外す
- 本家の同じ日の直し（Alt コードの文字を Press で返す #1186・Ctrl+英字を配列によらず返す #1156・Ctrl+Space #1145・仮想キーの無い Esc #1224）は取り込んでいない（困っている症状が無い。記号 → ★ ※ ■ ▼ … ① — é ─ は今の版でも届く）
- 実物の Windows Terminal の窓を開く検査は、開いた瞬間に前面を取る（今回、ゆうさんの下矢印 1 回が使い捨ての窓に入った）。入力の検査は ConPTY の台本で行う

---

## 2026-12-13 — 私待ちのまとめ `ccnest --list --last`・画面の呼び名を Orchestrator に・送った文の印をタブ名にしない（P4・v0.1.72）

ブランチ: `feature/parent-tab-p4`（P2 の先頭 `4105140`＝v0.1.71 から）

### 背景
承認済みの計画（親タブ）の P4。親タブが「いまゆうさんの返事を待っているタブと、その中身」を 1 回のコマンドで読み、タブごとの判断待ちを並べて、答えを `--send` で配れるようにする。

### 変更
- `src/claude/session.rs`: `last_reply_in`（純粋・最後の人の発話か続きの合図より後ろの、本体の assistant の text を `\n\n` でつなぐ。thinking・tool_use・`isSidechain`・isMeta・tool_result だけの行・リマインダ・中断の知らせは入れない。その場で済むコマンド（`<command-name>` の後ろに `<local-command-stdout>`）は区切りにしない）・`tail_chars`（末尾 4,000 文字・文字の境目・切ったら先頭に `…`）・`last_reply`（末尾 256 KB から倍々・8 MB を超えたら全文）・`find_session_dir`（`cwd` のフォルダ → 無ければ `projects/*/<id>.jsonl` のいちばん新しい物）・`last_reply_of`（`continued-in` をたどる）
- `src/pane/status.rs`: `waiting_items`（本文用の入口）。画面の `asks_for_decision` と共通の `open_decision_items`／`decision_items`（`screen` の印で、0 桁目の記号の無い行でターンが区切れるかだけを変える）。見出しは Markdown の `#`・`**` も外して読む。節は Markdown の見出し（`#`）・罫線（`---`）でも終わる。項目は記号だけ外して原文のまま、続きの行は改行でつなぐ
- `src/remote.rs`: `Request.last`（頼んだときだけ JSON に出る）・`PaneInfo.cwd`／`last_reply`／`waiting`（無ければ出さない）・`wants_last_reply`（attention で起きているペイン）・`fill_last_replies`（送る側で読んで付け、`cwd` は外す）
- `src/app.rs`: `list_tabs_for(last)`。窓は会話ログを読まず、対象のペインの起動フォルダだけ返す
- `src/cli.rs`／`src/main.rs`: `--last`（`--list` と一緒のときだけ）。`run_list` が会話ログを読む
- E2E: 新しい `scripts/e2e/list-last.ps1`（窓なし・偽 claude・作り物の会話ログ・22 項目・`-OldExe` で v0.1.70 の窓の探し直しも）と `scripts/e2e/list-last-real.ps1`（本物の claude・sonnet・2 ターン・10 項目）
- 本物の claude を起こす台本 11 本に `WORKLOG_OFF=1`（作業記録のフックが本物の Trello／カレンダーにカードと予定を作らない）。`status-marker-wt.ps1` は WT が環境を作り直すことがあるので、`background-marker.ps1` と同じく窓の中の `run.cmd` で環境変数を決める
- `README.md`: `--list --last` の説明と見本・ver0.1.72

### 計画から変えた点・足した点
- 会話ログを読むのは送る側（窓のイベントループで読まない）。窓は `--last` のときだけ対象のペインの起動フォルダを返し、出力の前に外す
- 古い窓（起動フォルダを返さない）には、送る側が `~/.claude/projects/*/<id>.jsonl` を探す
- その場で済むスラッシュコマンド（`/model` など）は「人が打った発話」に数えない（数えると、判断待ちの返答のあとに `/model` を打っただけで `last_reply` が消える）
- 項目は行頭の記号（`・` `-`）だけ外す（親が通し番号を付けて並べるため）
- 「・ほかは無い」は画面と同じく「なし」の類と読まない（出だしが「なし」の語でない）ので項目に残る

### 足した変更 1: 画面の呼び名を Orchestrator に（v0.1.71 は配らずに v0.1.72 にまとめる）
ゆうさんの決定（2026-12-13）「親じゃなくて統括とかオーケストレーションとか、でかつ英語にしてほしい」。人の目に入る文だけを変え、中の名前は変えない。

| 場所 | 前 | 後 |
|------|----|----|
| 左の一覧の見出し（`PARENT_GROUP`） | `▾ 親` | `▾ Orchestrator` |
| 右クリック | `親タブにする`／`親タブを外す` | `Orchestrator にする`／`Orchestrator を外す` |
| お知らせ・`--parent` の返事 | `タブ「〇〇」を親タブにしました` | `タブ「〇〇」を Orchestrator にしました` |
| 〃 | `(前の親「〇〇」の印は外しました)` | `(前の Orchestrator「〇〇」の印は外しました)` |
| 〃 | `タブ「〇〇」はもう親タブです` | `タブ「〇〇」はもう Orchestrator です` |
| 〃 | `タブ「〇〇」の親タブの印を外しました` | `タブ「〇〇」の Orchestrator の印を外しました` |
| 〃 | `タブ「〇〇」は親タブではありません` | `タブ「〇〇」は Orchestrator ではありません` |
| `--parent` の断り | `親タブを変えられません` | `Orchestrator を変えられません` |
| 〃 | `返事に親タブの結果がありません` | `返事に Orchestrator の結果がありません` |

- `src/sidebar/sessions.rs`: `PARENT_GROUP = "Orchestrator"`・昔の「親」は `OLD_PARENT_GROUP`。見出しは既定の幅で切れずに出て、狭い幅では幅を超えずに末尾が `…`（テストを足した）
- `src/claude/group.rs`: AI の答えが `Orchestrator`（大文字小文字・全角も）か昔の「親」なら、グループ名にしない
- `src/app.rs`（`tab_menu_items`・`parent_notice`）・`src/remote.rs`（`format_parent_reply`）・`src/cli.rs`（`--parent`／`--off` の説明。`--help` の画面は ccnest に無い）
- 変えていない: `--parent`／`--off`・JSON の `parent`・`tab-parent.json`・`CCNEST_TAB_PARENT`・型と関数の名前・E2E の台本のファイル名
- `README.md`: 節の名前を「Mark the orchestrator tab」に、人向けの説明を orchestrator tab に

### 足した変更 2: 送った文の印がタブ名にならない
- 不具合: 手で付けた名前・セッション名・AI の題・端末タイトルが無いタブは、一覧の名前が「最後のユーザー発話の 1 行目」になる。Orchestrator から 1 通送ると、そのタブの名前が送った文の 1 行目の印に変わっていた
- `src/claude/session.rs`: `SENT_MARKERS`（`（Orchestrator から・ゆうさんの指示）` と昔の `（親タブから・ゆうさんの指示）`）。`task_line` が、最初の空でない行が印なら飛ばして次の空でない行を使う（印と同じ行に続きがあればその続き）。印だけの発話は候補にしない（前の名前のまま）。印の無い発話は今までどおり 1 行目
- タブ名（`pick_task` の最後の候補）・AI の題（`jp_title::build_input` の「最後の依頼」）・AI のグループ（`group::build_input` の「最後の依頼」）はどれも `SessionInfo.task` を読むので、3 つとも印を使わなくなる

### テスト（足した分）
- `cargo test`: lib 802 件（＋ほか 9 件）が通る。見出しの幅・AI のグループ名で Orchestrator／親をはじく・右クリックとお知らせと返事の文・印つき → 次の行／印だけ → 前のまま／印の無い発話は今までどおり
- E2E `parent-tab.ps1`: 見出しが `▾ Orchestrator` のまま切れずに出る・画面に「親」が無い・右クリックの項目・返事の文。9b を足した（名前の無いタブ foxtrot: 印の次の行が名前・印だけでは変わらない・昔の印も飛ばす・印の無い文は今までどおり）。直す前の exe では 9b の 3 項目が落ち、直したあとで PASS
- 見本 `parent-tab-wt.ps1` の見本のタブ名「司令塔」を「Orchestrator」に。見出しを全文で確かめる。撮り直した見本（前 73,912 bytes・後 73,724 bytes）は、後の画面で左の一番上に `▾ Orchestrator` が切れずに出て、下のお知らせが `タブ「Orchestrator」を Orchestrator にしました`
- ほかの E2E: `session-sidebar.ps1`・`send-tab.ps1`・`list-last.ps1`・`auto-group.ps1` も PASS

---

## 2026-12-13 — 親の印と一番上 `ccnest --parent`（P2・v0.1.71）

ブランチ: `feature/parent-tab-p2`（main `129d527`＝v0.1.70 から）

### 背景
※ 画面の呼び名は v0.1.72 で Orchestrator に変えた（v0.1.71 は配らずに v0.1.72 にまとめる）。

承認済みの計画（親タブ）の P2。仕事を配る側のタブ（親）に印を付け、左の一覧の一番上に出す。親は AI の自動グループに回さない。`--list` の `parent` が本当の値になる。P3（まとめ）・P4（自動の見張り）は別の段。

### 変更
- `src/tab_parent.rs`（新規）: `%APPDATA%\ccnest\tab-parent.json`（セッション id → 時刻・`tab_holds.rs` と同じ形・200 件まで・`CCNEST_TAB_PARENT` で置き場を変えられる）。`set_parent`（この窓のほかのタブの印を外して 1 回で書く）・`remove`・`is_parent`・`opens_as_parent`（窓に親がもういれば、開いたタブは親にしない）・`carry`（セッション id が変わったら印を移す）
- `src/restore.rs`: `carry_marks` が名前・保留と同じく親の印も新しい id へ移す（`carry_parent_at`）
- `src/sidebar/sessions.rs`: `Bucket::Parent`（見出し「親」・すべてのグループと「保留」より上）。`bucket_of(topic, held, parent)` は親が先。親だけがグループで残りが未分類のときも見出しを出す
- `src/claude/group.rs`: `Candidate.parent`。親は `wants_group` で外す。AI の答え「親」はグループ名にしない
- `src/app.rs`: `Tab.parent`／`ClosedTab.parent`。`set_parent_tab`（窓に 1 つ・純粋関数 `parent_flags_after`・上のタブバーのときだけ `move_tab` で先頭へ）・`parent_notice`・`accept_parent`・右クリックのメニューの最後に「親タブにする」／「親タブを外す」（`MenuAction::SetParent`）・`list_tabs` の `parent`・親は「グループを付け直す」を出さない。開き直し（`Ctrl+Shift+T`・`--resume`・`--add`・`--restore`）で印が戻る
- `src/remote.rs`: 頼みに `parent`（`ParentRequest { sessions, on }`）、返事に `ParentReply`。`parent_request`（セッションが無ければ断る）・`pick_parent_pane`（ちょうど 1 タブ）・`format_parent_reply`（1 行）。古い窓（v0.1.70 以前）は空の追加として読む →「この窓は古い版で --parent を読めません。窓を開き直してください (何も変えていません)」
- `src/cli.rs`／`src/main.rs`: `--parent`・`--off`（`--parent` とだけ）。タブは `--session` か、親プロセスのコマンドラインのセッション（`--close` と同じ）。`CCNEST_PANE` は使わない
- `src/event.rs`・`src/ui/mod.rs`: メニューと一覧の描画
- E2E: 新しい `scripts/e2e/parent-tab.ps1`（窓なし・偽 claude・偽 Haiku・43 項目・`-OldExe`）。使い捨ての ccnest を起こす既存の台本 42 本と `_nowindow.ps1` に `CCNEST_TAB_PARENT`（本物の tab-parent.json を読まない・書かない）
- `README.md`: 「Mark the parent tab」の節・一覧の説明・`--list` の `parent`・ver0.1.71

### 計画から変えた点・足した点
- **先頭へ動かすのは上のタブバーのときだけ**: 左の一覧を出しているときも動かすと、ほかのタブの番号とグループの並び（最初に出た順）が変わり、印を外したあとにグループの順が入れ替わった（E2E で見つけた）。一覧では見出し「親」が一番上に出るので動かさない
- **開き直しで親が 2 つになるとき**: 窓にもう親がいれば、あとから開いたタブは親にしない（ファイルの印は消さない）
- **「親」はグループ名にしない**: AI が「親」と答えても未分類のまま（見出しが 2 つにならないように）
- `--parent` は `--to` と、`--session` の繰り返し（どれか 1 つのタブ）も受ける

---

## 2026-12-13 — ほかのタブの一覧と、ほかのタブへの送信 `ccnest --list`／`--send`（P1・v0.1.70）

ブランチ: `feature/parent-tab`（main `8581415`＝v0.1.69 から）

### 背景
承認済みの計画（親タブ）の P1「一覧と送信」。1 つのタブ（親）の Claude から、同じ窓のほかのタブ（子）の様子を読み、子の入力欄へ指示を書いて送れるようにする。送ってよいのは「入力欄が空で待っている」ときだけ（ダイアログ・書きかけ・保留で眠っている・シェルには何も書かない）。P2〜P4（親の印・まとめ・自動の見張り）は別の段。

### 変更
- `src/remote.rs`: 頼みのファイルに `send`（`SendRequest { session, text }`）と `list` を足した。どちらも空のときは JSON に出さない（`--add`／`--close` の JSON は今までと同じ）。返事に `send`（`SendReply`）・`tabs`（`TabInfo`／`PaneInfo`）。セッション → ペインの選び方を純粋関数 `pick_session_pane`（`SessionPick`）に出し、`--close --session` と `--send` で共有（ちょうど 1 タブのときだけ・0／2 以上は断る・文言は今までどおり）。`PaneState`（busy／background／attention／shell）・`NotSendable`（shell／asleep／enter_pending／dialog_or_draft と日本語の理由）・`send_check`・`check_send_text`（BOM と前後の空白を外す・CRLF／CR は LF・空と 16,000 文字超えは断る）・`check_not_self`・`format_send_reply`／`format_list_reply`（古い窓は send も tabs も返さない →「この窓は古い版で --send／--list を読めません。窓を開き直してください (何も送っていません)」）・`sends.log`（`%APPDATA%\ccnest\sends.log`・時刻／タブ名／セッション id／文字数／先頭 80 文字を 1 行に・`CCNEST_SENDS_LOG` で置き場を変えられる）
- `src/cli.rs`: `--list`・`--send`・`--text`・`--text-file`。組み合わせ: `--list` は `--to` だけ・`--send` は `--session` 1 つと文 1 つが要る（`--to` は可）・`--text*` は `--send` だけ・`--session` は `--close` か `--send`
- `src/main.rs`: `run_list`（ASCII だけの JSON を出す）・`run_send`（文を先に確かめ、送り先の窓を `--to`／`CCNEST_PID` で決め、親プロセスをたどって自分のセッションなら断る → 頼みを出して 1 行で答える・断られたら終了コード 1）
- `src/app.rs`: `accept_send`（その時の画面を読み、`claude` が動いている・眠っていない・Enter 待ちでない・入力欄が空、のときだけ `bracketed_paste` で貼り、`pending_sends` に Enter を予約・`sends.log` に 1 行・ステータスバーに「タブ「〇〇」へ送信しました」）・`process_pending_sends`（毎ループ `expire_notice` の隣で、時刻の来た Enter `\r` を書く）・`list_tabs`（状態は 2 秒ごとの判定・`sendable` はその場で画面を読む）・`paste_to_pane` を event.rs からここへ。`SEND_ENTER_DELAY` = 300 ms（`CCNEST_SEND_ENTER_MS` で変えられる・測る用）
- `src/event.rs`: メインループで `process_pending_sends` を呼ぶ・`paste_to_pane` は `App` のものを呼ぶ
- `src/pane/mod.rs`・`src/pane/pty.rs`（計画から足した所・下）: vt100 の parser を PTY と同じ 40x140（`pty::INITIAL_ROWS`／`INITIAL_COLS`）で始める
- `README.md`: 「List the tabs of a running window」「Send a message to another tab」の節と ver0.1.70
- E2E: 新しい `scripts/e2e/send-tab.ps1`（窓なし・偽 claude `send-tab-shim.ps1` が受け取った入力をそのまま記録・`-OldExe` で古い窓）と `scripts/e2e/send-tab-real.ps1`（本物の claude・`-EnterMs` で貼り付け → Enter の間を測る）

### 計画から変えた点・足した点
- **parser の大きさ（足した）**: 裏で開いて一度も描いていないタブは、ConPTY が 40x140 で描いた画面を 24x80 の parser が受けて崩れていた（下の数行しか残らない）。そのため「入力欄が空か」も「実行中か」も読めず、`--add` で裏に開いたタブへ送れない・`--list` の状態がずれる。E2E（`-Trace` で画面を出して）で見つけ、parser を PTY と同じ大きさで始めるよう直した（`respawn_as_shell` も同じ。眠っているペインは PTY が無いので 24x80 のまま）。最初の描画で矩形に合わせ直すのは今までどおり
- **改行（足した）**: `--text-file` が CRLF のとき、送った文字数（CR を含む）と届く文（貼り付けは CR を落とす）の文字数がずれたので、確かめる段階で CRLF／CR を LF にそろえた
- **貼り付け → Enter の間（測って決めた）**: 本物の claude（sonnet）で 0・100・300 ms を測った。どれでも、短い文も 5,928 文字・200 行の貼り付けも 1 通で送信され返事が来た（食われた Enter は 0 回）。300 ms は重い機械や上限 16,000 文字への余裕として残した。送る側は Enter を待たずに戻り、その間タブは `enter_pending` で次の送信を断るので、遅れは見えない
- 送る側の「自分のセッション」は窓へ頼む前に断る（窓に頼まずに 0.1 秒で返る）

### テスト
- 単体（新規 22 件）: remote（頼み／返事の往復・add／close の JSON が変わらない・v0.1.68 の頼み／返事の型で古い窓をまねて「古い版」・`format_send_reply`・`send_check` の順番・`PaneState::of`・`check_send_text`（CRLF も）・`check_not_self`・`pick_session_pane`／`pick_send_pane`・`sends_log_line`・`append_sends_log`・一覧の JSON が ASCII だけ）／cli（`--list` 単独と `--to`・`--send` と `--text`／`--text-file`・組み合わせの誤り）／app（`bracketed_paste` が CR を落とす・`list_tabs`・送れないときは何も書かない・同じセッションが 2 タブなら断る・時刻の来た Enter だけ書く・Enter 待ちのペインには送れない）
- E2E `send-tab.ps1`（release の exe・窓なし・偽 claude 8 つ＋保留で眠ったタブ）50 項目 PASS: `--list`（ASCII・9 タブ・番号・名前・active・group null・parent false・idle は送れる・busy は送れる・dialog／draft は dialog_or_draft・眠ったタブは asleep）／空の入力欄へ送る → `<ESC>[200~hello from the parent tab<ESC>[201~<CR>` がちょうど 1 回（貼り付けと Enter は別の読み込み・約 300 ms あと）・ステータスバー・`sends.log`／3 行の文（BOM・CRLF・最後の改行つき）→ LF 入りの 1 通と Enter 1 回／実行中のタブ → 届いて「今の作業のあとに読まれます」／ダイアログ・書きかけ・眠ったタブ・知らないセッション・2 タブにあるセッション・自分のタブ・空・16,001 文字・動いていない pid → どれも終了コード 1 で何も届かない（眠ったタブは起きない）／`-OldExe`（v0.1.68 の exe）→ `--send`／`--list` とも「古い版」で何も届かない。回帰: `pane-size-resync` 19・`close-tab` 42・`add-tab` 21・`hold-sleep` 38・`status-marker` 9・`unseen-turn-end` 11・`park-working-tabs` 21、すべて PASS
- 本物の claude `send-tab-real.ps1`（sonnet・窓なし・2 タブ）PASS（3b は 300 ms の回で PASS・ほかの段は同じ版の通しの回で PASS）: A へ送った文が会話ログに 1 通のユーザー発言としてそのまま入り、返事が付く・B のログは変わらない／3 行の文が改行入りの 1 通（ユーザー発言は 1 → 2 の 1 件だけ増える）／200 行・5,928 文字が 1 通（Claude Code は `<pasted_content id="…">` で包んで保存・中身は送った文と一致）／B に長い仕事（1〜250 の英語）を送って `--list` が busy になってから 2 通目 →「実行中なので、今の作業のあとに読まれます」・2 通目は長い答えのあとに読まれて返事が付く・その間 A にユーザー発言は増えない。作ったセッションのログは消した
- `cargo test` 751 + 9 件 ok（1 件 ignored）・`cargo clippy --all-targets -- -D warnings` は ccnest のコードの警告 0（vendor の vt100 と Cargo.toml の未使用依存の警告は前から）・`cargo fmt` 済み

---

## 2026-12-13 — 判断待ちが「今は無い」のとき 🟨 になるのを直す（v0.1.69）

ブランチ: `fix/decision-none-words`（main `680b6fc`＝v0.1.68 から）

### 背景
ユーザーのスクショ「オレンジなのはなぜ？」。裏で担当（general-purpose・3m 8s · ↓ 152.8k tokens）が動いていて、ユーザーのやることは無いのに、タブが 🟨 だった。報告の「▼ ゆうさんの判断待ち」の 1 行目が「・今は無い」で、`is_none_item` が読めるのは「なし」「無し」「ありません」「None」だけだった。「無い」が「今答えられる項目」と数えられ、`asks_for_decision` が真になっていた。2 行目の「P3 の報告が来たら、…」は後回しの項目として正しく外れていた。

### 変更
- `src/pane/status.rs`: `DECISION_NONE_WORDS` に `無い`・`ない`、`DECISION_NONE_LEADS` に `何も`・`なにも` を足した。判定の作り（出だしを外して前方一致）とほかの関数は変えていない
- `README.md`: 「なし」と読む言い回しの例に足し、版の履歴に ver0.1.69

### 変えていない動き
- 最初の項目が「なし」の類なら節ごと無いと読む（`asks_for_decision` の `is_none_item(first)`）
- 最初の項目が今答えられる項目なら、後ろに「・ほかは無い」があっても 🟨

### 知っておくこと
- 「ない」で始まる項目（`・ないと困る設定を…`）は「無い」と読まれる。「なし」にも同じ穴（`・なしで進めてよいか`）が前からある。実物では見ていないので作りは変えていない

### テスト
- 単体: `decision_none_wordings_are_not_a_decision` に 7 つの言い回し（`・今は無い`・`・今はない`・`・特に無い`・`・無い`・`・ない`・`・何もなし`・`・何も無い`）・新規 `decision_nai_wording_with_running_agent_is_background`（スクショの書き起こし）・新規 `decision_item_followed_by_nai_line_is_still_a_decision`。直す前は前の 2 本が落ちた
- E2E: 新しい `scripts/e2e/decision-none-wording.ps1`（窓なし・偽 claude・画面は `fixtures/decision-none-wording-step1.txt`／`-step2.txt`）。`-Expect red -Exe <v0.1.68 の exe>` で直す前の 🟨 を再現

---

## 2026-12-13 — 左のサイドバーの幅を右の枠線のドラッグで変える（P2・v0.1.68）

ブランチ: `feature/sidebar-resize`（P1 の `feature/alt-arrow-nav` `efadba6` の上）

### 背景
ユーザー依頼「左メニューの横幅を、枠をドラッグして変えられるようにする」（承認済みの計画の P2）。幅が 1 桁変わるたびにペインの大きさを Claude へ送ると、Claude が毎回画面を描き直す（12 桁引けば 12 回）ので、引いている間はガイドの線だけ・幅は離したときに 1 回だけ変える。あわせて P1 の残り（キー案内の並び）を直した。

### 変更
- `src/ui/mod.rs`（P2-0）: `STATUS_HINT` の `Alt+↑↓:tab  Alt+←→:🟨` を `Ctrl+Q:quit` の後ろ（末尾）へ移した。狭い窓で右が切れても `Alt+C:hold`・`Ctrl+C×2:shell`・`Ctrl+Q:quit` が今までどおり見える
- `src/sidebar/mod.rs`: `SidebarState.width`（覚えた幅）・定数 `SIDEBAR_DEFAULT_W`（28・`ui/mod.rs` の `SIDEBAR_W` から移した）・`SIDEBAR_MIN_W`（16）・`PANE_KEEP_W`（40）。純粋関数 `effective_width(desired, term_w)`（描く幅 = 覚えた幅を 16〜窓 − 40 に詰める・窓が狭くて両方守れないときは下限の 16 が勝つ・覚えた幅は変えない）と `width_for_pointer(col, term_w)`（離した桁 + 1 を同じ範囲に収める）
- `src/ui_prefs.rs`（新規）: `%APPDATA%\ccnest\ui.json` の `{"sidebar_width": N}`。`tab_holds.rs` と同じ型（`store_path`・書く前に読み直す・一時ファイル → rename）。知らないキーは残して書き戻す。無い・壊れている・オブジェクトでない・16 未満・u16 に入らない値は既定の 28。`CCNEST_UI_PREFS=<path>` で置き場を変えられる
- `src/ui/mod.rs`: `Constraint::Length(effective_width(...))`。`draw` が枠線の矩形（`sidebar_border`・1 桁・上から下まで）を返す（`sessions_rect` と同じ出力引数 → `run_event_loop` → `handle_mouse`）。`app.sidebar_resize` があるあいだ、ポインタの桁にオレンジ（`theme.border_claude`）の `│` をサイドバーの上から下まで重ねる（メニューより下・左隣が 2 桁の文字なら空白に替えて線を隠さない）
- `src/app.rs`: `SidebarResize { press_x, pointer_x }`・`App.sidebar_resize`（`tab_drag` と同じ持ち方）・`App.ui_prefs_path`（起動時に `ui_prefs::store_path()`・その幅で始める）・`App::set_sidebar_width`（同じなら何もしない・替わったら選択を捨てて保存）。テスト用の `App::for_test`（眠ったペイン 1 つ・claude の頼みは持たない）
- `src/event.rs`: `handle_mouse` の (0.85) 枠線の上の `Down(Left)` で始める・(0.4) `Drag(Left)` はガイドを動かすだけ・`Up(Left)` で幅を決める（押した桁で離したら何もしない）。どれも `try_forward_mouse` より前で取り、マウスモードの子へ流さない。別のボタン・ホイールで、`process_batch` の `Event::Resize` でもやめる（幅は変えない）。ペインの大きさは今までの `sync_pane_sizes` が次の描画で 1 回だけ送る（新しい送り方は足していない）。`CCNEST_INPUT_TRACE` に `pane_resize pane=N RxC`（送り直しを数えるため）・`sidebar_resize_start x=N`・`sidebar_width from=A to=B` を記録。Drag は「ポインタ移動だけのバッチ」に入らないので、引いている間も毎回描き直される（確認済み）
- E2E の守り（P2-2）: 使い捨ての ccnest を起こす台本 38 本すべてで `CCNEST_UI_PREFS` を一時ファイルへ（`$env:CCNEST_WINDOW_STATE = 'off'` の次の行に `$env:CCNEST_UI_PREFS = Join-Path $env:TEMP "ccnest-e2e-ui-$PID.json"`・.bat を書く台本は `'set CCNEST_UI_PREFS=%TEMP%\ccnest-e2e-ui-%RANDOM%.json'`・`restore-window`／`window-state` は `CCNEST_WINDOW_STATE_DIR` の次）。`_nowindow.ps1` も読み込んだとき空なら一時ファイルにする
- E2E（P2-3）: 新しい `scripts/e2e/sidebar-resize.ps1`（窓なし・`-Wt` で WT のスクショ 3 枚）と偽 claude `sidebar-resize-shim.ps1`（マウスモード 1002 + SGR・受け取った入力を記録）。`dblclick-rename-tab.ps1` の内側に `press`／`pull`／`release`（押したまま画面を読むため）
- `README.md`・`docs/index.html`: サイドバーの「幅」（ドラッグ・範囲・`ui.json`・`CCNEST_UI_PREFS`）を足し、「28 cells wide」を「既定 28」に

### 計画から変えた点
- ガイドの色: 依頼文は「オレンジ（`theme.border_focused` の色）」だったが、`border_focused` は水色（LightCyan）。計画の「オレンジ」を取り、Claude のペインの枠と同じ `theme.border_claude`（Rgb 255,140,0）にした（WT の実機スクショで水色に見えて気づき、P2-1b で直した）

### テスト
- 単体（新規 24 件）: `sidebar` の `effective_width_*` 4 件（収まる幅・16 未満・窓 − 40 超・狭い窓では下限が勝つ）・`width_for_pointer_is_column_plus_one_within_the_range`・`a_new_sidebar_starts_at_the_default_width`／`ui_prefs` 7 件（無いファイル・読み書き・壊れたファイル・オブジェクトでない JSON・範囲外の値・知らないキーを残す・ほかの窓が書いた分を読み直す）／`event::sidebar_resize_tests` 9 件（押す → 引く → 離すで幅と保存・選択が消える・動かさなければ何も変えない・16 と窓 − 40 で止まる・マウスモードの子へ流れない・別のボタンとホイールでやめる・窓のリサイズでやめる・枠線の外では始まらない・`set_sidebar_width`）／`ui` 2 件（`border_column`・覚えた幅で描きガイドを重ねる・狭い窓で詰める）。`status_hint_shows_alt_arrows_before_rename` は `..._at_the_end` に
- E2E（release の exe・窓なし）: `sidebar-resize.ps1` 24 項目 PASS（子へのマウスの報告 0 件・対照のクリックは 2 件届く）・`-Wt` 15 項目 PASS（スクショ 3 枚）。回帰: `alt-arrow-nav` 19・`session-sidebar` 50・`hold-tab` 28・`park-working-tabs` 21・`drag-reorder-tab` 18・`dblclick-rename-tab` 29・`tab-shrink` 15・`pane-size-resync` 19・`unseen-turn-end` 11・`auto-group` 26、すべて PASS（`alt-arrow-nav` は最初の回で 2 件 FAIL＝キー案内の Alt が末尾へ移って 92 桁で切れたため。確かめ方を「前からの案内が見える」に直して 19 PASS）
- 本物の `%APPDATA%\ccnest\ui.json` は作られていない（E2E のあとで確認）
- `cargo test` 729 + 9 件 ok（1 件 ignored）・`cargo clippy --all-targets` は ccnest のコードの警告 0（vendor の vt100 と Cargo.toml の未使用依存の警告は前から）・`cargo fmt --check` ok

---

## 2026-12-13 — 見出しの 🟨 の数を消す・Alt+↑↓／Alt+←→ の役割分け（P1・v0.1.67）

ブランチ: `feature/alt-arrow-nav`（main `639212d`＝v0.1.66 から）

### 背景
ユーザーのスクショ（左のセッション一覧・v0.1.66）から。①グループの見出しの右端の「🟨1」が変な所にある → 見出しから消す（ユーザー決定）。②タブの切り替えを Alt+↑↓ に、Alt+←→ は 🟨（対応が必要）のタブだけに飛ぶ（🟢 には止まらない）。左メニューの幅のドラッグ（P2・v0.1.68）は別の担当。

### 変更
- `src/sidebar/sessions.rs`: `header_label` を `▾ Spike`／たたむと `▸ 雑務 (3)` だけに（右寄せの `🟨N` と `HEADER_RIGHT_PAD` を削除・幅に入らない名前は今までどおり末尾 `…`・たたんだときの件数は残す）。`Entry::Header`・`Row::Header`・`entries()` から `attention` を外した
- `src/app.rs`: `session_entries` から 🟨 の数え上げを外した。純粋関数 `neighbor_matching(order, active, dir, pred)`（`active` から `dir` の向きに進み、端で回り、自分以外で `pred` が真の最初のタブ・無ければ None）と `App::next_attention_tab(dir)`（`pred` = `tab_needs_attention`＝保留と claude なしは対象外）
- `src/keymap.rs`: `Alt+↑/↓` = `PrevTab`/`NextTab`、`Alt+←/→` = 新しい `PrevAttentionTab`/`NextAttentionTab`。`Ctrl+Tab`／`Ctrl+Shift+Tab` はそのまま。サイドバーのフォーカス中も同じ
- `src/event.rs`: 新しい 2 つの Action を `next_attention_tab` へ。動けなければ「ほかに対応が必要なタブはありません」を 2 秒（`set_notice_until`）。Alt 付きの ↑↓ はホイールの偽矢印の判定（`is_plain_updown_press` は修飾なしだけ）に入らないことをテストで確認（直す所は無し）。`NextTab`／`PrevTab` を特別扱いしている所はほかに無かった（名前の入力中・メニュー表示中は全部のキーを先に取る）
- `src/ui/mod.rs`: ステータスバーのキー案内を `STATUS_HINT` に出し、`Alt+↑↓:tab  Alt+←→:🟨` を `Alt+F:rename` の前に足した（幅が足りなければ右端で切れる＝今までどおり）
- `README.md`・`docs/index.html`: キーの表・説明・Windows Terminal の注意書き（WT の Alt+矢印は 4 つとも「ペイン間の移動」）
- E2E: `dblclick-rename-tab.ps1` の内側に `altup`／`altdown`（VK_UP 0x26／VK_DOWN 0x28・LEFT_ALT|ENHANCED_KEY）。タブの切り替えに Alt+←→ を使っていた `session-sidebar.ps1`・`hold-sleep.ps1`・`park-working-tabs.ps1`・`pane-size-resync.ps1`（トレースの `Key\(Left` も `Key\(Up` に）・`unseen-turn-end.ps1` を Alt+↑↓ に。`session-sidebar.ps1` の P3／P4／P5 は「見出しは名前だけ（🟨 が無い）」に。新しい `scripts/e2e/alt-arrow-nav.ps1`

### テスト
- 単体: `alt_up_down_switch_tabs_and_alt_left_right_jump_to_attention_tabs`・`neighbor_matching_skips_tabs_that_do_not_match_and_wraps`・`neighbor_matching_is_none_without_another_match`・`alt_updown_skips_the_wheel_phantom_check_and_switches_tabs`・`status_hint_shows_alt_arrows_before_rename`・`header_label_open_is_the_name_only`・`header_label_folded_shows_the_count_only`（既存の見出しのテストは新しい形に）
- E2E: `alt-arrow-nav.ps1` 19 項目 PASS。回帰: `session-sidebar` 50・`hold-tab` 28・`park-working-tabs` 21・`drag-reorder-tab` 18・`dblclick-rename-tab` 29・`tab-shrink` 15・`pane-size-resync` 19・`unseen-turn-end` 11・`hold-sleep` 38、すべて PASS（FAIL 0）
- `cargo test` 705 + 9 件 ok（1 件 ignored）・`cargo clippy --all-targets` は ccnest のコードの警告 0（vendor の vt100 と Cargo.toml の未使用依存の警告は前から）

---

## 2026-12-12 — セッション一覧: 見出しの上に 1 行あける（v0.1.66）

ブランチ: `feature/session-list-gap`

### 背景
ユーザー「メニューの上下の間隔が狭いかな」。端末は 1 行単位でしか空けられないので、①グループの間だけ 1 行／②全部の行の間に 1 行、を聞いて ① に決定（② はタブ 13 本で 26 行を超え、24 行の窓で一覧がスクロールになる）。

### 変更
- `src/sidebar/sessions.rs`: `visual_lines`（純粋関数）＝各行を描く行番号。見出しの上に 1 行あける（先頭の行は除く・グループなしの一覧は詰めたまま）
- `src/ui/mod.rs` `draw_sessions`: 描く位置を `visual_lines` で決める。スクロールの位置は描く行の単位で数える（前面の行が見える位置へ合わせるのも同じ）。キー操作のカーソルと `entries` の添字は行のまま

### テスト
- 単体: `visual_lines_leave_a_blank_line_above_each_header_but_the_first`・`visual_lines_without_headers_are_the_row_indexes`

---

## 2026-12-12 — AI でグループを自動で付ける（P3・v0.1.65）

ブランチ: `feature/session-auto-group`（`feature/session-groups` の先頭 `28ec2ae` から）

### 背景
P2 でグループ（見出し・たたむ・右クリックで移す・保存）はできたが、手で分けるのは手間。計画どおり、タブ名が決まったら Haiku にグループを 1 回だけ付けさせる。

### 変更
- `src/claude/haiku.rs`（新規）: `jp_title` の `claude -p --model haiku`（設定・MCP・ツールなし・コンソールなし・30 秒で打ち切り）と専用スレッドをここへ出した。頼み（`Job`）は文面・入力・`done`（標準出力を受け取る）を持ち、タブ名とグループが同じ 1 本の列に並ぶ
- `src/claude/jp_title.rs`: `JpTitler::from_env(&Haiku)`・`settled()`（日本語の名前ができた／失敗した／作らない＝グループを頼んでよい）。キャッシュ・キー・`CCNEST_JP_TITLE=off` は変えない。`CCNEST_JP_TITLES=<path>` でキャッシュの置き場を変えられる（E2E 用）
- `src/claude/group.rs`（新規）: `SYSTEM_PROMPT`（g3・改行なし）・`PROMPT_VERSION`・`build_input`（今あるグループ・タブの名前 60 字・ai-title・最後の依頼 200 字）・`is_request`（`<task-notification>`・`<bash-stdout>`・`!`・`[Image #1]` は最後の依頼に入れない）・`fold`／`settle`（`clean_title`・「グループ名:」を落とす・未分類／保留は名前にしない・今ある綴りに寄せる）・`wants_group`（純粋関数）・`AutoGrouper`（1 起動 1 回・返事は tick で当てる）
- `src/app.rs`: `auto_grouper`・`refresh_auto_groups`（返事を当てる → 記録の無いタブを頼む）・`regroup_tab`／`can_regroup`・`group_pane`・`tab_menu_items` に「グループを付け直す」（`MenuAction::Regroup`）
- `src/event.rs`: 2 秒 tick で `refresh_auto_groups`・メニューの「グループを付け直す」
- `src/tab_groups.rs`: `remove`・`has_any`
- E2E: `auto-group.ps1`（新規・偽の Haiku を PATH の先頭に置く）・`auto-group-real.ps1`（新規・本物の claude で 1 回）。既存の E2E 35 本に `CCNEST_AUTO_GROUP=off`（グループの頼みは `CCNEST_CLAUDE_BIN` の偽 claude を通らず PATH の本物を呼ぶため）。`jp-tab-title.ps1` は窓なし・キャッシュは一時ファイル
- `scripts/dev/try_group_prompt.py`: `group.rs` の文面を読み、本番と同じ入力（会話ログは読むだけ）で実物のタブを流す。`group_prompt_v2.txt` は出発点の文面

### 計画と違えた点
- 「タブ名が決まった」は、手で付けた名前・`/rename`・日本語の名前ができた（または作れなかった・`CCNEST_JP_TITLE=off`）のどれか。ai-title が出ただけでは頼まず、日本語の名前を待つ（英語の仮の名前でグループを決めないため）
- 保留のタブは、眠っているかどうかにかかわらず頼まない（一覧では「保留」に入るので見えない。保留を外せば次の tick で頼む）
- 「グループを付け直す」は押した瞬間にそのタブを未分類にする（決まるまで未分類、の決まりに合わせる）。メニューの項目は `CCNEST_AUTO_GROUP=off` では出さず、shell だけのタブ・保留のタブでは押せない
- 返事を当てるのは、タブを引いている最中・名前の入力中・クリック直後 600 ms を避けて次の tick へ回す（`refresh_tab_parking` と同じ）
- 待っているあいだに手で移した／外した（記録ができた）タブには返事を当てない
- 最後の依頼から、会話ログの雑音（裏の作業の知らせ・`!` のコマンド・貼った画像）を外す（`is_request`）。測り直しで ccnest・ココナラの話題まで雑務になった原因の 1 つ
- `unicode-normalization` は足さず、ならしは全角英数・全角空白・大文字小文字・空白だけ（NFKC の最小）
- E2E の P3 は `session-sidebar.ps1` に足さず `auto-group.ps1` を新しく作った。偽の Haiku は新しい環境変数を足さず、PATH の先頭に `claude.cmd` を置く
- `CCNEST_JP_TITLES` を足した（本物の確認でタブ名のキャッシュを本物に書かないため）

### 文面の測り直し（実物のタブ 28 本・全部の窓を 1 つの窓として流した）
- g1（v2 に話題と最後の依頼を足しただけ）: 雑務 16 本（ccnest・ココナラの話題まで）・英語の話題に英語の説明文
- g2: 雑務 13 本・ccnest とココナラが別のグループ。英語の話題に日本語の説明文が 1 本・Trello の用事が単独のグループ
- g3（採用）: 雑務 12・SNSダッシュボード 3・yu3 3・ダンススクール 2・Spike 2・note 2・ココナラ／ccnest／XTP5／Affilia 各 1。外れ: 「再出品 お試し配布」は note、「権限再出品」は雑務（同じ案件だが、話題に製品名が無い）・「バズブログのnote記事下書き」は note

### 追記（同日）: 失敗した頼みを頼み直す
- きっかけ: 本物の確認の 1 回目で、2 タブのうち 1 タブ（ccnest の話）にグループが付かなかった。トレースを足した 2 回目は 2 タブとも付き（`group_ask` → 2 秒で `group_reply` → `group_set`）、原因は再現しなかった
- それまでの決まり「失敗したらこの起動中は頼み直さない」だと、1 回の失敗（失敗・時間切れ・名前にならない返事）で窓を閉じるまで未分類のままになる → 60 秒（`RETRY_AFTER`）おいて頼み直す・1 セッションにつきこの起動中 3 回（`MAX_ATTEMPTS`）まで
- `src/claude/group.rs`: `may_retry`（純粋関数）・`retry_after_from_env`・`AutoGrouper::note_failure`／`release_retries`・`forget` は回数も数え直す。`src/app.rs`: 名前にならない返事で `note_failure`（トレース `group_retry_later`）、tick ごとに `release_retries`
- `CCNEST_AUTO_GROUP_RETRY_SEC=<秒>` で待ちを変えられる（E2E 用）。`auto-group.ps1` に場面 R（1 回目は空 → 6 秒後の 2 回目で付く・ちょうど 2 回）。ほかの場面は 600 秒にして「待ちのあいだは頼み直さない」を保つ

### テスト
- `cargo fmt` → `cargo clippy --all-targets`（新しい警告なし）→ `cargo test`: lib 697 件 + 結合 9 件が通る（1 件は前からの ignored）
- E2E `auto-group.ps1`（偽の Haiku）: 23 項目 PASS（1 回目は A1 の「まだ呼んでいない」が 10 秒の待ちとの競争で FAIL → その項目を外した）
- 回帰（0.1.64 の版の exe・`CCNEST_AUTO_GROUP=off` を足した台本）: session-sidebar 50・tab-shrink 15・hold-tab 28・park-working-tabs 21・drag-reorder-tab 18・dblclick-rename-tab 29・reopen-tab 6・restore-window 32 項目、すべて PASS。jp-tab-title（本物の Haiku 1 回・窓なし）はタブ行 `1:ログイン転送…`・キャッシュは一時ファイル
- 本物の確認 `auto-group-real.ps1`（sonnet・2 タブ・1 往復ずつ・1 回だけ）: ココナラの話のタブは `ココナラ`（by ai）で一時の `tab-groups.json` に入った。ccnest の話のタブは日本語の名前（`ccnest 左側のセッション一`）までできたが、180 秒のうちにグループが付かず未分類のまま（FAIL）。同じ入力を Haiku に直接渡すと `ccnest` が返る（2 回）ので、頼みが途中で失敗したか、前の ai-title で頼んで失敗した（この起動中は頼み直さない）と見ている。決め手が無いので、`CCNEST_INPUT_TRACE` に group_ask / group_reply / group_set を出すようにし、台本もそれを出すようにした（次の本物の確認で原因が分かる）。本物の `%APPDATA%\ccnest\tab-groups.json`・`jp-titles.json` は書かれていない

---

## 2026-12-12 — セッション一覧のグループ（P2・v0.1.64）

ブランチ: `feature/session-groups`（`feature/session-sidebar` から）

### 背景
P1 の縦の一覧で名前は読めるようになったが、13 本が 1 列に並ぶと「どの仕事のタブか」が追えない。ゆうさんの決定（2026-12-12）: 一覧をグループ（見出し＋たたむ）で分け、手で移せるようにする。AI の自動振り分け（P3）は別パッケージ。

### 変更
- `src/tab_groups.rs`（新規）: `%APPDATA%\ccnest\tab-groups.json`（`CCNEST_TAB_GROUPS`）。セッション id → `{ group, by: "ai" | "user", at }`。読み直してから足す・一時ファイル → rename・500 件まで。`グループから外す` は空のグループを `by: "user"` で残す（P3 が振り直さないため）
- `src/sidebar/sessions.rs`: `Bucket`（名前つき／雑務／未分類／保留）・`bucket_of`・`grouped`（グループは最初に出た順 → 雑務 → 未分類 → 保留。中は 🟨 → 🟢）・`has_groups`・`flatten`・`Entry`（見出し／タブ）・`entries`・`header_label`（`▾ Spike  🟨2`／`▸ 雑務 (4)  🟨3`・🟨 が 0 なら数なし）・`build_list`・`Row::Header`
- `src/sidebar/mod.rs`: `term_w`（一覧が出ているか）・たたみの状態（窓ごと）・`open_group_of_new_front`（前面のタブが替わったら、そのグループを開く）
- `src/app.rs`: `Tab.topic`（開く・`--resume`・`--add`・Ctrl+Shift+T で読む）・一覧のあいだ `tab_order()` はグループの順（Alt+←→／Ctrl+Tab も同じ）・`set_tab_topic`（`by: "user"` で保存）・`begin_new_group`・右クリックのメニュー（`MenuTarget::Pane/Tab`・`MenuItem.label` は `Cow`・`MoveToGroup/NewGroup/Ungroup`）
- `src/event.rs`: 一覧の行の右クリック → グループのメニュー・見出しのクリック → たたむ／開く・新しいグループの名前は名前の入力の仕組みで受ける・Sessions の節のカーソルと Enter は見出しも含めて動く・**P1 の直し**: 90 桁未満で一覧が出ていないとき Ctrl+1 で見えない一覧へフォーカスを移さない
- `src/ui/mod.rs`・`theme.rs`: 見出しの行（白太字・保留は灰色太字）・見出しの矩形 `group_rects`
- `src/restore.rs`: `--restore` で id が替わったセッションへグループを写す（`carry_groups_at`）
- E2E: `session-sidebar.ps1` に P1〜P8（グループ）と H の Ctrl+1（効く・効かないの対）。`session-groups-wt.ps1`（新規・WT の窓で撮る）。`_nowindow.ps1`（新規・`CreateNoWindow` で起こす）を作り、回帰の 7 本（tab-shrink／hold-tab／park-working-tabs／drag-reorder-tab／dblclick-rename-tab／reopen-tab／restore-window）の `Start-Process -WindowStyle Hidden` を置き換え（ゆうさんのキー入力を吸わないため）。`dblclick-rename-tab.ps1` の内側に `rclick`・`ctrldigit`・`up`

### 計画と違えた点
- `MenuAction::MoveToGroup` はグループの名前（String）を持つ（番号ではない）ので `MenuAction` は Copy でなく Clone
- 「グループから外す」は消さずに空のグループを `by: "user"` で残す
- Ctrl+Shift+T はファイルを読み直さず、閉じたタブが覚えていたグループを戻す（名前と同じ）
- 前面のタブのグループは「前面が替わったとき」に開く。前面のグループの見出しを押せば、前面が替わるまではたたんだまま
- たたんだグループへ移したら、そのグループを開く
- メニューに「今いるグループへ移す」は出さない
- 一覧が出ているかは `SidebarState.term_w`（描くときに入れる）で見る
- 分割したペインの新しいセッションにはグループが付かない（名前と同じ制約）

### テスト
- 単体: `cargo test` 計 685 件（lib 676（ほか 1 件 ignored）＋ 結合 9）
- 単体の追加: `tab_groups` 9 件・`sessions`（バケツ・並び・見出しの文字・`build_list`）・たたみの状態・`tab_menu_items` 2 件・`group_at`・Ctrl+1 の対・`carry_groups_at`
- E2E（release の exe・窓なし）: `session-sidebar.ps1` 50 項目 PASS（P1 の A〜H・G に加え、P1 グループなしは見出しなし／P2 新しいグループ／P3 移す・🟨 が 🟢 より上・見出しの 🟨2／P4 2 つ目のグループ／P5 たたむと `▸ spike (3)` で 🟨 の数は残る・Alt+← で前面のグループが開く／P6 json は全部 by user／P7 外すと group "" by user／P8 `--resume` で同じグループ）、`-Off` 3 項目 PASS。回帰: `tab-shrink.ps1` 15・`hold-tab.ps1` 28・`park-working-tabs.ps1` 21・`drag-reorder-tab.ps1` 18・`dblclick-rename-tab.ps1` 29・`reopen-tab.ps1` 6・`restore-window.ps1` 32 すべて PASS
- 見た目: WT 120 x 24・10 セッション（Spike 2／ダンススクール 2（🟢 1）／雑務 3（たたむ・🟢 1）／未分類 2／保留 1）で撮影（`10_ClaudeCompany\outputs\99_ops\ccnest_session_sidebar_p2.png`）。行の桁ずれ・絵文字の欠けなし・見出しの 🟨 の数は同じ桁にそろう

---

## 2026-12-12 — 左にセッション一覧（P1・グループなし・v0.1.63）

ブランチ: `feature/session-sidebar`

### 背景
タブ 13 本で 1 行のタブバーの名前が 6 桁前後まで縮み、何のタブか読めない。ゆうさんの決定（2026-12-12）: ChatGPT／Claude のように左へセッションを縦に並べる。一覧を出しているあいだは上のタブバーを消し、Ctrl+B で閉じるとタブバーに戻す。グループ（P2）・AI の自動グループ（P3）は別パッケージ。計画は `~/.claude/plans/cc-chatgpt-claude-cc-cryptic-pony-of-c4adf42f-….md`。

### 変更
- `src/sidebar/mod.rs`: `Section::Sessions` を先頭（既定の節）に。Files 1 → 2 …・`cursors` は 5 個（`SECTION_COUNT`）。純粋関数 `sidebar_shown(visible, active, term_w)`（一覧の節だけ 90 桁未満で閉じた扱い）・`sessions_shown`・`sidebar_default_from`（`CCNEST_SIDEBAR=off`／`0`）。起動時から表示。`wants_data`（一覧の節のあいだはファイルの木と git を 2 秒ごとに読み直さない）。スクロール位置 `sessions_scroll`／`sessions_offset`（前面のタブか行の数が変わったときだけ前面の行へ合わせる・ホイールの位置は戻さない）。Ctrl+F の行き帰り用 `files_from_sessions`
- `src/sidebar/sessions.rs`（新規）: 純粋関数 `build_rows`（`Row::Tab { tab_idx, label }`・` 🟨 3 名前`・マーカーは 2 桁にそろえる（保留の ● は空白で埋める）・番号は右寄せ 2 桁・名前は幅で `…`・入力中は入力の末尾とカーソル `▎`）・`scroll_for`・`clamp_scroll`
- `src/ui/mod.rs`: サイドバーの幅 21 → 28（`SIDEBAR_W`）。一覧のあいだは `draw_tabbar` を呼ばず、`main_layout(area, false)` でタブバーの 1 行をペインへ返す。`draw_sessions`: `App::tab_order()` の順に行を描き、行の矩形を `tab_rects` へ入れる（`event.rs` のクリック・ダブルクリック・中クリックがそのまま効く）。色は `tab_active`（前面・行の端まで帯）／`tab_held`／`tab_rename_selected`。`draw` が一覧の矩形 `sessions_rect` を返す。`width_of`／`ellipsize_*` を `pub(crate)` に
- `src/event.rs`: 一覧のあいだ、行を押したあとの Drag は飲むだけ（横の並べ替えをしない）・一覧の上のホイールは一覧を 3 行ずつ動かす・行を押したら `sidebar_focused` を下ろす。Sessions の節で Enter = カーソルの行のタブへ。Ctrl+1 はカーソルを前面の行から。Ctrl+F は一覧から開いた Files なら一覧へ戻る
- `src/keymap.rs`: Ctrl+5 = `SidebarSection(4)`
- E2E: `scripts/e2e/session-sidebar.ps1`（新規・窓なし・偽 claude）、`scripts/e2e/session-sidebar-wt.ps1`（新規・WT の窓で一覧とタブバーを撮る）。`dblclick-rename-tab.ps1` の内側に `-RowAttrs`（追加の行を色つきで返す）。使い捨ての ccnest を起こすほかの E2E 32 本に `CCNEST_SIDEBAR=off`

### 計画と違えた点
- `sidebar_shown` は `(visible, 節, term_w)` の 3 引数。90 桁未満で閉じるのはセッション一覧だけ（Files などを自分で開いたときは今までどおり狭くても出す）
- 一覧の上の節の見出し行（` Sessions (1)  Files (2) …`）は残した（ほかの節への入口のため。P2 の見出しを入れるときに見直す）
- 名前の切り詰めは `tab_label` ではなく `ellipsize_right` を直に使った（一覧の形は `N:名前` ではなく `N 名前`）
- 「CCNEST_SIDEBAR=off」のスクショは、同じ WT の窓で Ctrl+B を押してタブバーに戻した状態で撮った（WT の窓は 1 回だけ）

### テスト
- 単体 +27（`cargo test` 計 655 件 = lib 646（ほか 1 件 ignored）＋ 結合 9）: `build_rows` 9 件・`scroll_for`／`clamp_scroll` 5 件・節の番号／`sidebar_shown`／`sessions_shown`／`CCNEST_SIDEBAR`／`wants_data`／スクロール位置 9 件・Ctrl+1..5・`main_layout` のタブバーなし・一覧の行の `tab_at`・`rect_contains`
- E2E: `session-sidebar.ps1` 23 項目 PASS（A 一覧と並び順・タブバーなし／B 行を押すと前面・枠はフォーカス色にならない／C 横に引いても並べ替えなし／D ダブルクリックで入力・`3 zz`／E 中クリックで閉じる／F Ctrl+B の行き帰り／H 80 桁はタブバー／G `CCNEST_SIDEBAR=off` は今までのタブバー・Ctrl+B で一覧）。`CCNEST_SIDEBAR=off` を足した `tab-shrink.ps1`（15）・`hold-tab.ps1`（28・「held tab has its own colour」も ok）・`park-working-tabs.ps1`（21）・`drag-reorder-tab.ps1`（18）・`dblclick-rename-tab.ps1`（29）すべて PASS
- 見た目: WT 120 x 24・9 タブ（日本語の名前・🟨 6／🟢 2／保留 1）で撮影（`10_ClaudeCompany\outputs\99_ops\ccnest_session_sidebar_p1.png`／`_off.png`）。行の桁ずれ・絵文字の欠けなし

---

## 2026-12-07 — 「〜たら」で始まる判断待ちの項目は数えない（v0.1.62）

ブランチ: `fix/decision-later-items`

### 背景
ゆうさんのスクショ: 裏で担当が 1 つ動いている（待ちの行・一覧の行あり）のに 🟨。返答の「▼ ゆうさんの判断待ち」に「・見本ができたら、OK と色を選んでほしい」（レイナの作業が終わってからの話）と「・Slack（有料）にも出すか」（今答えられる）があった。ゆうさん「レイナが終わったらゆうさんがやること、の場合は緑アイコンにしてほしい」→ 3 案から「〜たら の項目だけ後回し扱い（今答えられる項目が 1 つでもあれば 🟨）」を選択。

### 変更
- `src/pane/status.rs`: `asks_for_decision` が節の項目を全部見る（それまでは最初の 1 行だけ）。`decision_items`（空行・次の見出し `▼`／`■`／罫線・0 桁目の記号で始まらない行で終わる。記号の無い行は前の項目の折り返し）・`is_later_item`（記号を外した本文の出だしの句＝最初の `、`／`，`／`,`／空白まで、が `DECISION_LATER_ENDINGS` の「たら／だら／てから／でから／次第／後／あと」で終わる）
- 最初の項目が空・「なし」の類なら今までどおり偽。裏の仕事が無ければ今までどおり 🟨
- レイナの書き方: 判断待ちは今答えられることだけ・後回しは「〜たら、」で始める（`~/.claude/CLAUDE.md`・メモリ）
- `scripts/e2e/decision-later-items.ps1`（新規・窓なし・偽 claude `idle-compaction-shim.ps1`・画面は `fixtures/decision-later-items-step1.txt`／`step2.txt`）

### テスト
- 単体 +6: スクショの書き起こしで「後回し＋今」→ NeedsAttention（順番を入れ替えても）／「後回しだけ」→ Background（2 つ・折り返しつき）／裏の仕事なしの後回しだけ → NeedsAttention／`is_later_item` の当たる 10・当たらない 7／空行なしで次の見出しが来ても次の節の項目は数えない

---

## 2026-12-05 — タブが多いときは名前を縮めて 1 行に収める（P1・v0.1.61）

ブランチ: `feature/tab-shrink`

### 背景
タブバーは 1 行に左から並べ、右にはみ出た分は描かない作り（`tab_rects` にも入らない＝押せない）。幅 約 200 桁に 14 タブで、10 枚目から先（前面のタブ・右へ寄せた 🟢・保留 ●）が見えなかった。ゆうさんの選択は「縮めて全部見せる」（ブラウザのタブと同じ）。それでも入らない本数の送り（`‹3`・`4›`）は P2（別パッケージ）。

### 変更
- `src/ui/mod.rs`: `TAB_LABEL_MIN`（6 = `12:` + 全角 1 文字 + `…`）・`TabFit::{Cap(n), Small}`・純粋関数 `fit_tab_cap(naturals, fixed_total, width)`（上限を 16 から 6 まで 1 ずつ下げ、合計が入る最初の値。短い名前は縮まない）と `fit_tab_cap_spare`（右の組のタブが前面になったときの 1 枚ぶんの予備を足す）
- `TabSpec`（タブ 1 枚の材料）・`TabRow`（ラベル・桁・仕切り）・純粋関数 `tab_row_fit`／`tab_row_label`／`layout_tab_row`。`draw_tabbar` は「材料を集める → `layout_tab_row` → 描く」の 2 回に分けた。`tab_rects`・`TabItem`・`render_tab_items`・仕切り・すべり・浮かせるタブはそのまま
- 縮める長さは「タブの顔ぶれと名前」だけで決まる: 左の組は前面でも同じ上限、右へ寄せた組・保留の組は前面でなければ小さいまま数え、前面になったときに名前つきになる 1 枚ぶん（いちばん大きいもの）を予備に空けておく。どれが前面になっても各タブの位置が動かない（`src/event.rs` のダブルクリック・引いて並べ替えは直前の描画の位置で判定するため）
- 上限 6 でも入らないとき（`TabFit::Small`）は、左の組も前面でなければ「マーカー + 番号」。前面のタブは上限 6 で名前つき（この形では前面が替わると位置が動く。計画どおり）
- 名前の入力中のタブは縮めない（入力を開くと、ほかのタブがそのぶん縮むことがある）
- 入るときは直す前と 1 桁も変わらない（上限 16）
- `src/event.rs` は触っていない
- `scripts/e2e/tab-shrink.ps1`（新規・窓なし・偽 claude・Alt+F で日本語の長い名前）: 120 桁に 3 タブ（今の長さのまま）／8 タブ（全部の番号・名前は …・タブ 1 を押しても位置が動かない・タブ 5 のダブルクリックでタブ 5 の入力が開く）／12 タブ（前面以外は「マーカー + 番号」・右端を押すと前面が替わる）。`-Wt` で Windows Terminal の窓のタブの行を撮る

### テスト
- 単体 +14（`cargo test` 計 623 件 = lib 614 ＋ 結合 9）: `fit_tab_cap` の 6 件（入るなら 16／あふれたら入る最大／短い名前は縮まない／6 でも入らなければ Small／幅 0・タブ 0 枚／予備は大きい 1 枚ぶん）、`layout_tab_row` の 8 件（幅 200・14 タブで全部が行に入る／前面を替えても位置が変わらない／前面も同じ長さ／入るときは直す前と同じ（直す前の並べ方をテストに写して比べる）／入力中は縮めない／Small／仕切りなし／0 枚・幅 0）
- E2E: `tab-shrink.ps1` PASS。`drag-reorder-tab.ps1`・`dblclick-rename-tab.ps1`・`park-working-tabs.ps1`・`hold-tab.ps1` PASS（`hold-tab.ps1` の「the held tab has its own colour」も今回は ok）
- 実物の見た目: Windows Terminal の新しい窓（200 桁・14 タブ・日本語まじりの長い名前・最後の 1 本を保留）を `tab-shrink.ps1 -Wt` で撮った。直す前は 10 枚目の途中で切れ、直した後は 13 本の名前つき（`N:` + 2〜4 文字 + `…`）と保留 `●14` まで全部が入る
- `cargo test` を E2E と同時に回したとき `pane::pty::tests::kill_terminates_grandchildren_through_conpty` が 1 回落ちた（E2E のプロセスと重なったため。単独で回し直して 623 件すべて通過）

---

## 2026-12-05 — Ctrl+Q はタブ 2 本以上なら 2 回押しで終了（P4・v0.1.60）

ブランチ: `feature/quit-confirm`

### 背景
Ctrl+Q を誤って押して、Claude のタブが 10 本以上ある窓を丸ごと終わらせてしまうことがあった。今までは `Action::Quit` が即 `app.exit(ExitReason::Quit)`。

### 変更
- `src/app.rs`: 純粋関数 `quit_step(last_press, now, tab_count, enabled) -> QuitStep::{Ask, Quit}`（タブ 1 本以下・無効なら Quit／2 本以上は 1 回目から 3 秒未満の 2 回目で Quit・それ以外は Ask＝やり直し・判定は時刻だけ）・`QUIT_CONFIRM_WINDOW`（3 秒）・`quit_confirm_enabled()`（`CCNEST_QUIT_CONFIRM=off`／`0`・`OnceLock`）・`quit_confirm_notice()`・`App.last_quit_press`・`App::press_quit()`（タブ数＝`tabs.len()`＋`pending_resumes.len()`）
- お知らせは期限を持つ形に: `App.notice` の 2 つ目を「出した時刻」→「消す時刻」に。`set_notice` は今までどおり 8 秒（`NOTICE_TTL`）、`set_notice_until(text, deadline)` を足した。`notice_expired()` は純粋関数
- `src/event.rs`: `Action::Quit` → `app.press_quit(Instant::now())`。期限の切れたお知らせの片付けを 2 秒 tick から毎周（アイドルでも `idle_wait`＝30ms ごと）に移した。確認の文面は 3 秒ちょうどで消える（受け付けていないのに文面が残る時間を作らない）
- 名前の入力中・メニューが開いている間・選択中の Ctrl+Q の扱いは変えていない（`handle_key` の前段で横取りされるまま）
- `scripts/e2e/window-state.ps1`: 場面 5 を 2 回押しに（1 回目 → 動いたまま・`ended` なし／4 秒あけて → まだ動く／続けて 3 秒以内 → `ended: "quit"`）、5b タブ 1 本は 1 回で終了、5c `CCNEST_QUIT_CONFIRM=off` はタブ 2 本でも 1 回で終了。キー送りに `sleep:<ms>` と `alive`（その時点で ccnest が動いているか）を足した
- ほかの E2E で Ctrl+Q を送って終わらせている所は無かった（`mmb-close-tab.ps1` は `$VK_Q` を定義しているだけで使っていない）
- ついでの片付け: `scripts/e2e/resume-prompt.ps1` を、見える conhost の窓ではなく `cmd.exe` ＋ `CreateNoWindow`（`add-tab.ps1`／`window-state.ps1` と同じ）で起こす形に

### テスト
- 単体 +6（`cargo test` 計 609 件 = lib 600 ＋ 結合 9）: タブ 1 本は 1 回で終了／2 本以上は 1 回目が Ask・3 秒未満の 2 回目で Quit／3 秒ちょうど・4 秒後は Ask（やり直し）／無効なら何本でも Quit／3 秒 < 8 秒と文面／お知らせの期限
- E2E: `window-state.ps1`・`restore-window.ps1`・`add-tab.ps1`・`close-tab.ps1`・`reopen-tab.ps1`・`resume-prompt.ps1` PASS。`hold-tab.ps1` は前から落ちる「the held tab has its own colour」の 1 項目だけ FAIL（ほかは ok）

---

## 2026-12-05 — 閉じた窓のタブを戻す口（P2・v0.1.59）

ブランチ: `feature/window-restore`

### 背景
P1（v0.1.58）で各窓が `windows/<pid>.json` に顔ぶれを書き続けるようになった。P2 はそれを読んで、事故で閉じた窓（Ctrl+Q でわざと終えた窓も）のタブを開き直す口。デスクトップのショートカットのスクリプト（P3）と Ctrl+Q の 2 回押し（P4）は別パッケージ。

### 変更
- 新規 `src/restore.rs`: 純粋関数 `split_live`（動いている／閉じた・新しい順）・`same_dir`・`pick_latest`・`follow_chain`（`continued-in` を最大 10 段・輪で止まる・行き先の会話ファイルが無ければ手前で止まる）・`open_sessions`（動いている窓の全ペインの id とたどった id）・`plan`（一覧 → `ResumeSpec`。タブの順 → ペインの順・分割はペインごとに 1 タブ・会話ファイルなし／開いている／同じ id の 2 回目は飛ばす・文面は保留でないタブにだけ・文面を付けたセッションだけ最後の `permissionMode`）・`closed_entries`・`ascii_json`。包み `prepare_launch`／`prepare_add`／`carry_marks`（id が変わったら保留と手で付けた名前を写す・保留のタブのセッションを保留にする）／`mark_restored`（`windows/restored/` へ移す）／`closed_windows_json`
- `src/claude/session.rs`: `scan_continued_in`／`continued_in`（その行より後ろに user／assistant の行があれば古い・最後の有効な 1 行だけ）・`last_permission_mode_in`／`last_permission_mode`（最後の `"permissionMode":"<英字>"`）。末尾 512 KB → 決まらなければ全文。`SessionTailer` には足していない
- `src/cli.rs`: `--restore`・`--restore-file <path>`・`--restore-prompt-file <path>`・`--closed-windows`。組み合わせの検査（`--restore` と `--restore-file` は同時不可／`--restore*` と `--resume`・`--close` は同時不可／`--restore-prompt-file` は `--restore*` があるときだけ／`--closed-windows` は単独）
- `src/main.rs`: 起動は `App::with_resumes` が成功したあとに一覧を移してお知らせ（`set_notice`）。`--add --restore*` は窓の返事（`error` なし）を受け取ったあとに移す。開くセッションが 0 の一覧は送らずに移す。`--closed-windows` は JSON（配列・新しい順・ASCII だけ＝日本語は `\uXXXX`・BOM なし）を出して終わる
- `src/window_state.rs`: `RESTORED_DIR`・`prune_restored`（`restored/` の中は 14 日で消す・起動時の `prune` の隣）
- `src/app.rs`: `with_resumes` の最初のタブも、保留で文面の無い再開セッションは眠ったまま開く（`spawn_next_resume` と同じ `opens_dormant`）
- E2E のついでの片付け: 使い捨ての ccnest を起こす 24 本に `CCNEST_WINDOW_STATE=off`（PowerShell の環境変数か、起動用 .cmd の `set`）

### テスト
- 単体 +22（`cargo test` 計 603 件 = lib 594 ＋ 結合 9）: 引数の組み合わせ／候補選び（同じフォルダ・死んだ持ち主・最新・`ended` は問わない）／一覧 → ResumeSpec（順番・分割・保留は文面なし・開いている物と会話ログなしと重複は飛ばす・たどった先が開いていれば飛ばす）／`continued-in`（後ろに発話があれば無効・複数回・入れ子の type は数えない・末尾で決まらなければ全文）／`follow_chain`（輪・10 段・行き先なし）／`permissionMode`（最後が勝つ・英字以外とエスケープされた例は数えない・全文読み）／保留と名前の写し／restored への移動（同じ名前は時刻付き）／`--closed-windows` の JSON（ASCII・`\` のエスケープ・null・サロゲート）／`restored/` の 14 日
- E2E `scripts/e2e/restore-window.ps1`（窓なし・偽 claude）: PASS（32 項目）

### 残る制限
- 分割の形は戻さない（ペインごとに 1 タブ・決定済み）。モデルは戻さない（claude の既定＝前に使っていたモデル）
- `--closed-windows` の `tabs` は、閉じた窓ごとに会話ファイルの末尾を読んで数える（30 窓 × タブ数）

---

## 2026-12-05 — 窓のタブの顔ぶれを自分で保存し続ける（P1・保存のみ・v0.1.58）

ブランチ: `feature/window-state`

### 背景
窓を事故で閉じる（×・Ctrl+Q・Alt+F4）と、開いていたタブの一覧がどこにも残らず、ログから割り出すしかなかった。× で閉じると終了処理は走らないので、「動いている間ずっと書き続ける」形にした。戻す口（P2）・スクリプト（P3）・Ctrl+Q の確認（P4）は別パッケージ。

### 変更
- 新規 `src/window_state.rs`: 型（`WindowState`／`TabEntry`／`PaneEntry`・version 1・既定値のフィールドは出さない）、`Writer`（`open_own`／`open`／`write_if_changed`／`finish`）、片付け（`prune`・`select_to_remove`）、生死の判定（`owner_alive` = `remote::pid_alive` ＋ `process_started_at` が `started_at` と ±2 秒）、`process_started_at(pid)`（Windows は GetProcessTimes・それ以外は None）、`stale_own_rename`
- 置き場 `<data_dir>/ccnest/windows/<pid>.json`。`CCNEST_WINDOW_STATE_DIR` で変更、`CCNEST_WINDOW_STATE=off` で無効
- 書くタイミング: ループ開始直後に 1 回／2 秒 tick の `spawn_next_resume` のあと、前回と中身が違うときだけ（`saved_at` は比べない）。一時ファイル → rename
- 終わり方: `App.exit_reason`（`ExitReason::Quit`／`NoTabsLeft`／`InputClosed`）を `App::exit()` が `quit` と一緒に立てる（最初の理由を残す）。最後のタブを閉じた → ファイルを消す／Ctrl+Q → `ended: "quit"`／入力が切れた → `ended` なしで書く。エラー・パニックで抜けたときは何もしない
- 起動時の片付け: 持ち主が動いていないファイルのうち `saved_at` が 14 日より古いものと、30 個を超えた分（古い順）を消す。壊れたファイル・版が違うファイルは触らない。自分の pid のファイルに別の `started_at` が入っていたら `<pid>-<その started_at>.json` に改名して残す
- `src/app.rs`: `ExitReason`・`App::exit`・`App::window_tabs`（タブバーの並び → 開き待ち。開き待ちの名前は渡されたタブ名かフォルダ名・最初の一言は入れない）
- `src/event.rs`: 係の生成・初回の書き込み・tick・終了時。Ctrl+Q と InputClosed は `app.exit(..)` 経由

### テスト
- 単体 +16（`cargo test` 計 576 件 = lib 567 ＋ 結合 9）: JSON の形と読み戻し・状態名・off の判定・FILETIME の換算・±2 秒・自分のプロセスの生死・作成時刻・差分でしか書かない・quit／closed／タブ 0 の仕上げ・片付けの選び方（14 日と上限）・壊れたファイルは無視・同じ pid の古いファイルの改名・終了理由 → 仕上げの対応
- E2E `scripts/e2e/window-state.ps1`（窓なし・偽 claude・キーは WriteConsoleInputW）: 起動でファイル（タブ 1・pid・started_at・cwd）／Ctrl+T で 2 本／Ctrl+W で 1 本／Stop-Process で `ended` なし・最後の顔ぶれのまま／Ctrl+Q で `ended: "quit"`／最後のタブを閉じるとファイルが消える／`CCNEST_WINDOW_STATE=off` で書かない／起動時に 20 日前の死んだ窓のファイルが消え 1 日前のものは残る
- 既存 E2E `add-tab`・`close-tab`・`reopen-tab`・`hold-tab` に `CCNEST_WINDOW_STATE=off` を足した（本物の `%APPDATA%\ccnest\windows` に書かせない）

### 配る前の直し（同じ v0.1.58・ブランチ `fix/window-state-status-throttle`）
- 状態（`status`＝実行中／待ち）だけが変わったときは、前に書いてから 30 秒（`STATUS_ONLY_INTERVAL_SECS`）たつまで書かない。タブが十数本動いていると状態は 1 分に何度も変わり、そのたびに書いていたため。顔ぶれ（タブ・名前・保留・セッション）の変化は今までどおり次の tick で書き、終わるとき（`finish`）は待たずに書く
- `lineup_key`（`saved_at` と `status` を除いた鍵）・`status_write_due`（時計が戻ったときも書く）。`status` は「最後に書いた時点」の参考値
- 単体 +5（計 581 件 = lib 572 ＋ 結合 9・ほかに測るだけの `tick_cost_with_13_tabs` が ignore）
- 実測（デバッグビルド・13 タブ）: 何も変わっていない tick 1 回 206 µs（2 秒に 1 回 = CPU 1 コアの約 0.01%）・ファイル 3,297 バイト。`cargo test tick_cost -- --ignored --nocapture`

### 残る制限
- Windows 以外は `remote::pid_alive` が常に真なので、片付けは何も消さない
- ほかの E2E（上の 4 本以外）は機能を切っていないので、回すと本物の置き場に使い捨ての窓のファイルが残る（14 日・30 個で片付く）

---

## 2026-12-05 — 「判断待ち」の節は最後のターンの中にあるときだけ効く（v0.1.57）

ブランチ: `fix/decision-last-turn`

### 背景
2026-12-05 のゆうさんのスクショ: 裏の担当が 1 つ動いていて、入力欄のすぐ上は `✻ Waiting for 1 background agent to finish`、フッターに `3 background tasks`、一覧に `○ general-purpose … 3m 50s · ↓ 181.8k tokens`。「裏で実行中」の目印は 3 つとも出ているのに、タブは 🟨 だった。

原因は `asks_for_decision`（v0.1.42）。画面にある最後の「判断待ち」の見出しを取り、古い節と読むのは「見出しより後ろにユーザーの発話（`❯ …`）がある」ときだけだった。スクショの画面には 1 つ前のターンの報告の `▼ ゆうさんの判断待ち`（中身あり）が残っていて、次のターンは裏の担当の完了の知らせ（`● Agent "P4 サムネ 2 枚" finished · 55s`）で始まったので `❯` が無い。今の返答（判断待ちの節なし）ではなく、前の返答の節で色が決まっていた。古い節が上へ流れて画面から消えると 🟢 に変わるので、同じ状態でもスクロール量で色が変わっていた。

### 変更（`src/pane/status.rs`）
- `is_turn_end_line`: ターン終了の行か。待ちの行（`is_waiting_line`）か、完了行 `<記号> <動詞 1 語> for <経過時間>`（`✻ Churned for 5s · done 17:06 · 1 shell still running`／`✻ Worked for 2m 24s`）。返答の印 `●` とユーザーの発話の印 `❯` で始まる行、記号の無い行は当たらない
- `superseded_by_later_turn`: 見出しより後ろの 0 桁目の行を順に見て、ターン終了の行のあとにさらに 0 桁目の行があれば真（次のターンが始まっている）。放置中のまとめのお知らせは読み飛ばす
- `asks_for_decision`: 字下げを残した行で見る（それまでは全部 `trim` していて 0 桁目かどうかが分からなかった）。`superseded_by_later_turn` が真なら偽

変えていないもの: `is_safe_to_stop`（判断待ちを見ていない）・`unseen_turn_end`・見出しと「なし」の語の表。裏の仕事が全部終われば今までどおり 🟨。

### テスト
- 単体（+6・`cargo test` 計 559 件）: スクショの書き起こし → Background／前のターンの終わりが完了行の 4 通り → Background／新しいターンにも節（中身あり）→ NeedsAttention／新しいターンの節が「今はなし」→ Background／節のあとに同じターンの道具の行が続いてからターン終了 → NeedsAttention／`is_turn_end_line` の当たる形 7・当たらない形 13。直す前は 3 件が赤
- E2E `scripts/e2e/decision-last-turn.ps1`（窓なし・ASCII のみ・偽 claude `idle-compaction-shim.ps1`・画面は `fixtures/decision-last-turn-step1.txt`／`step2.txt`）: 1) 最後の返答が判断待ちの節で終わり担当が 2 つ動いている → `detected=NeedsAttention` 2) 担当の完了の知らせで次のターンが始まり、節の無い返答と待ちの行で終わった → `detected=Background`。`-Expect red -Exe <v0.1.56 の exe>` では 2) が `NeedsAttention`（直す前の動きを再現）

### 残る制限
- 前のターンがターン終了の行を出さずに終わった場合（本体 v2.1.331 にその経路がある）は、古い節を古いと読めず 🟨 のまま
- 判断待ちが残っていても、新しい短い返答が節なしで終わり、裏がまだ動いていれば 🟢（裏が全部終われば 🟨）
- テストと E2E の画面はスクショからの書き起こし

---

## 2026-12-02 — ペインの ConPTY の大きさのずれを、タブが前面に来たときに戻す（v0.1.56）

ブランチ: `fix/pane-size-resync`

### 背景
2026-12-02 の実例: あるタブの画面が崩れた。ペインは 121 桁で描いているのに ConPTY は 120 桁だった。ConPTY は最終列まで埋まった行を改行なしで送り、端末の自動折り返しに任せるので、行が 1 つごとに 1 桁ずつ前へ詰まる。中のアプリが `mode con cols=…` を打つ・`ESC[8;行;桁t` を書くと ConPTY の大きさは変わるが、ConPTY は ccnest へ何も知らせてこない（`ESC[8;…t` が来るのは起動直後の 1 回だけ・`CCNEST_PTY_DUMP` で確認）。ccnest は描く矩形が変わったときしか大きさを送らない（`Pane::resize_if_changed`）ので、ずれたままになっていた。出力から気づく直しは成り立たない。

### 変更
- `src/pane/pty.rs`: `PtyHandle::resize` が送れたか（ロック取得と `ResizePseudoConsole` の成否）を返す
- `src/pane/mod.rs`: `resize_if_changed` は送れなかったとき `last_size` を更新しない（次の描画でもう一度送る）。戻り値は parser の大きさが変わったか（送り損ねが続いても描き直しを回し続けない）。`resend_size()` で `last_size` を PTY へだけ送り直す（parser は触らない・眠っているペイン／大きさ未定は何もしない）
- `src/event.rs`: 描画のあと、描いたペインの id の組が前回の描画と違う（＝前面のタブが替わった最初の描画）とき、そのペインへ送り直す（純粋関数 `resync_due`・起動直後の最初の描画は送らない）。入力トレースに `pane_resync why=tab pane=N RxC ok=..`

### 2 秒 tick では送り直さない（実測）
ずれていない ConPTY へ同じ大きさを送り直すと、ConPTY は画面をまるごと描き直して送ってくる。場面 still（25x118）で 2 秒ごとに送り直した版を 20 秒置いたら、生バイトが 1 回 826 バイトずつ増えた（計 8260 バイト・中身は `ESC[?25l ESC[H` から全行）。毎 tick の描き直しになるので tick の送り直しは入れず、タブが替わったときだけにした。

### テスト
- 単体: `resync_due`（最初の描画・タブが替わった・同じタブ・描いたペインなし）、`drawn_pane_ids`、`apply_size`（送り損ねたら `last_size` は変わらず次で送る）、`resend_size`（眠っているペイン）、`PtyHandle::resize` が生きている ConPTY で true。`cargo test` 計 553 件
- E2E `scripts/e2e/pane-size-resync.ps1`（窓なし・ASCII のみ・偽 claude `pane-size-resync-shim.ps1`）: modecon／esc はずらしてから 3 秒（tick 1 回以上）ずれたまま → Ctrl+T → Alt+Left で 67／104 ms 後にペインの大きさ（118x25）へ戻り、L01〜L06 が 1 行ずつ並ぶ。still はタブが前面のまま 7 秒、送り直し 0・生バイトの増え 0、そのあとタブを替えても行は並んだまま

### 残る制限
- タブを替えるまでは、ずれたまま（前面のタブの中でずれた場合は、別のタブへ行って戻ると直る）

---

## 2026-12-02 — `ccnest --close` をセッション id でタブを決める形に（v0.1.55）

ブランチ: `fix/close-by-session`

### 背景
2026-12-02 の実例: Claude Code がセッションを「裏のジョブ」に移すと、そのジョブ（`claude.exe daemon run` の下の `--bg-pty-host` → `claude.exe --session-id <新> --fork-session --resume …\<元>.jsonl`）は ccnest の子ではなくなるのに、環境変数は `CCNEST_PID=16096`・`CCNEST_PANE=7` のまま残る。ペイン 7 はもう窓に無く `--close` は「そのペインはこの窓にありません」で終わった（タブは別のペイン id で残っていた）。古い番号がたまたま別の生きているタブを指していたら、別のタブを閉じていた。

### 変更
- `src/ancestry.rs`（新規）: 親をたどって一番近いコマンドラインからセッション id を拾う。形は `--session-id <uuid>`・`--resume <uuid>`・`--resume <…\<uuid>.jsonl>`（`-r`・`=` の形も）。止める所は窓（`CCNEST_PID`）・名前が `ccnest.exe` の親・もういない親・子より後に生まれた親（pid の使い回し）・読めない親。純粋関数 `split_command_line`／`session_ids_in_command_line`／`nearest_session_ids`、Windows は Toolhelp＋`GetProcessTimes`＋`NtQueryInformationProcess(ProcessCommandLineInformation)`。新しい crate は足していない（`windows-sys` 0.52 の feature `Wdk_System_Threading` を足しただけ）
- `src/cli.rs`: `--session <uuid>`（繰り返し可・`--close` 専用）
- `src/remote.rs`: `CloseRequest { pane: Option, sessions: Vec, after_secs }`。セッションで決める依頼は `pane` を送らない。`close_request`（送る側）・`pick_close_pane`（窓側・ちょうど 1 タブだけ・0／2 以上は断る・候補なしだけペイン）。`CloseReply` に `session`・`pane`。返事の 1 行に「セッション xxxxxxxx で決定」／「ペイン N で決定」
- `src/app.rs` `accept_close`: 窓の全ペインの (タブ, ペイン, セッション) から `pick_close_pane` で決める。最後のタブを閉じない決まりはそのまま
- `src/main.rs` `send_close`: `--session` か親たどりの候補で依頼を組む

### 古い窓への守り
セッションで決める依頼の JSON は `{"close":{"sessions":[…],"after_secs":5}}`（`pane` なし）。v0.1.51〜v0.1.54 の窓は `pane` が必須なので `missing field pane` で依頼ごと断る＝古い `CCNEST_PANE` で別のタブを閉じることは無い。送る側はこの断りを「v0.1.55 より前の古い版・何も閉じていません・窓を開き直して」と言い換える。v0.1.51 より前の窓は `close` を知らず、閉じる予約の無い返事になる（今までどおりエラー）。ペインで決める依頼の JSON は v0.1.51 と同じ形のまま。

### テスト
- 単体: `ancestry` 8 件（3 つの実例の形・bg-pty-host の形・Windows の引用規則・裏のジョブの木・ふつうのタブ・止まる所・本物の自分のコマンドライン）、`remote` の `pick_close_pane`（一致 1／0／2 タブ・古いペイン番号が別のタブを指す・候補なしでペイン）・`close_request`・古い窓の形で読めないこと・返事の文、`cli` の `--session`。`cargo test` 計 546 件
- E2E `scripts/e2e/close-tab.ps1`（窓なし・ASCII のみ）: `--close` を「親がもういない cmd.exe」の下で走らせ、その cmd のコマンドラインに claude と同じ旗を載せる（このスクリプトを打つシェルの Claude を拾わない）。足した場面: ④古い `CCNEST_PANE`＋合うセッション ⑤古い `CCNEST_PANE` が別の生きているタブを指す＋裏のジョブの形 → セッションのタブだけ閉じる ⑥どれにも合わない → 終了コード 1・何も閉じない ⑦明示の `--session`。⑫（`-OldExe` を付けたときだけ）v0.1.54 の窓はセッションの依頼を断り、2 つのタブとも残る。46 項目 PASS

### 残る制限
- 本物の裏のジョブからの `--close` は、今動いている窓（v0.1.54 以前）を開き直すまで試せない（未確認）
- タブの中で手で `claude --resume <別の id>` を打った場合、その id は窓のペインに無いので断られる（ペインには戻らない）

---

## 2026-11-24 — 裏のエージェントが動いているのに 🟨 のままになる（v0.1.54）

ブランチ: `fix/agent-list-background`

### 背景
ゆうさん（2026-11-24・スクショ）: 「添付の状態だと、私のやることないと思うが、オレンジアイコンのまま。CC は動いてるよね？」
返答は終わっていて、裏で `general-purpose`（2m 17s）が動いている。タブは 🟨。

### 原因
- 「裏で実行中」の目印は 2 つだけだった: フッターの札（`1 shell` など）と、入力欄のすぐ上の `✻ Waiting for 1 background agent to finish`
- スクショの画面にはどちらも無い。裏のエージェントは札を出さず、待ちの行も出ていなかった
- 本体 v2.1.331 を読むと、待ちの行はターン終了の行（turn_duration）の差し替えで、ターン終了の行そのものを作らない経路がある（team の実行中・detached な tool call の保留・中断など）
- 画面に出ていたのはフッターの下の一覧だけ: `● main`／`○ general-purpose  ブランディング設定を保存中   2m 17s · ↓ 116.0k tokens`
- 同じ理由で `is_safe_to_stop` も真になり、この画面のタブを Alt+C で保留にすると裏のエージェントごと Claude を止めていた

### 変更
- `src/pane/status.rs` `has_running_agent_row`（純粋関数）: 最後の罫線より後ろ（フッター）に、`<経過時間> · ↓ <数> tokens` で終わる行があれば真。行の判定は `is_running_agent_row`（後ろから `tokens` ← 数 ← `↓` ← `·` ← `<n>s` と読む。丸の記号・エージェントの種類・説明は見ない）
- `detect_status`: Background の条件に足した。スピナー行があれば Busy・「判断待ち」の節に中身があれば 🟨（v0.1.42）・別タブで返答が終わったら開くまで 🟨（v0.1.53）は変えていない
- `is_safe_to_stop`: 一覧に動いている行があれば偽（保留にしても止めない）
- README のタブの節・`Cargo.toml` 0.1.54

### 実物で確かめたこと（claude v2.1.331・`scripts/e2e/agent-list-real.ps1`・窓なし・sonnet）
- 動いている間は一覧に行がある: `  ◯ general-purpose  Run ping command   2s · ↓ 47.7k tokens`（丸は U+25EF・1 分を超えると `1m 1s`）。出だしの 1 秒だけ `0s` でトークン数が無い（この瞬間は返答中）
- エージェントが終わると一覧ごと消える（フッターは `/tasks to see subagents · ← 8 agents`）
- 動いている間のフッターに `↓ to manage` が出る（v2.1.325 には無かった）
- **待ちの行が出ない場面は再現できなかった**（`run_in_background` あり／なし・エージェントが動いている間にもう 1 ターン、の 3 通りとも待ちの行が出た）。待ちの行が無い画面のテストと E2E はスクショからの書き起こし

### テスト
- 単体: `running_agent_row_without_waiting_line_is_background` ほか 8 件（status.rs）
- E2E: `scripts/e2e/agent-list-waiting.ps1`（窓なし・偽 claude。判定と、保留で止めない／一覧が消えたら止める、の対）。v0.1.53 の exe では 4 項目 FAIL、v0.1.54 で PASS
- 実物: `scripts/e2e/agent-list-real.ps1`（動いている間 Background・終わったあと NeedsAttention）

### 残る制限
- 本体が一覧の行の形を変えたら 🟨 に戻る（`agent-list-real.ps1` で実物を取り直す）
- 一覧に「終わったエージェントの行」が経過時間とトークン数つきで残る版が出たら 🟢 が貼り付く（v2.1.331 では一覧ごと消える）

---

## 2026-11-23 — スクロール中も色を判定する・裏が動いていても見るまで 🟨（v0.1.53）

ブランチ: `fix/status-scroll-and-unseen`

### 背景
ゆうさん（2026-11-23）:
1. 「CC の回答がスクロールの途中だと緑色のタブになる。手動でスクロールして最後まで見たらオレンジになった」
2. 報告で返答が終わっていても、フッターに `1 shell` があると 🟢 のまま。ゆうさんの判断待ちなのに分からない（シェルが本当に動いているときもあるので壁打ち）→ 案 A「見るまでオレンジ」に決定

### 原因
1. `App::refresh_pane_state` は `screen.scrollback() == 0` のときしか判定せず、履歴を見ている間は前回の状態（返答中の 🟢）を据え置いていた
2. 判定は「裏の仕事の札あり → Background（🟢）」だけで、返答を読んだかどうかを見ていなかった

### 変更
- `src/app.rs` `live_screen_text`: 判定のときだけ同じロックの中で `set_scrollback(0)` → 行を読む → 元の位置へ戻す
- `src/pane/status.rs` `unseen_turn_end`／`displayed_status`（純粋関数）: Busy → Background に変わった tick にそのタブを見ていなければ目印を立て、立っている間は NeedsAttention で出す。今見ているタブのペインは毎 tick で下ろす。Background 以外になったら下ろす
- `src/pane/mod.rs` `Pane.detected`（画面から読んだそのままの判定）・`Pane.unseen_turn_end`
- `CCNEST_STATUS_TRACE` の見出しに `detected`・`unseen`・`scroll`
- README のタブの節・`Cargo.toml` 0.1.53

### 決めたこと（ゆうさんの言葉に無かった所）
- 「見た」は今見ているタブ（`active_tab`）にそのペインがあること。2 秒 tick で判定するので、開いてから 🟢 になるまで最大 2 秒
- 窓を開いた直後・`--resume` で開いたタブ（前回の判定が Busy でない Background）は目印を立てない＝今までどおり 🟢
- 裏のエージェント／workflow 待ち（`Waiting for … to finish`）も同じ扱い

### テスト
- 単体: `turn_end_with_background_while_away_is_unseen` ほか 6 件（status.rs）・`live_screen_text_reads_bottom_and_keeps_scroll_position`（app.rs）
- E2E: `scripts/e2e/unseen-turn-end.ps1`（窓なし・偽 claude `turn-end-shim.ps1`・11 項目 PASS）。回帰に `idle-compaction-waiting.ps1`・`park-working-tabs.ps1`・`hold-sleep.ps1` も PASS

---

## 2026-11-21 — 止まっている保留タブの案内に「Alt+C で再開」と書く（v0.1.50）

ブランチ: `feature/hold-wake-hint`

### 背景
ゆうさん（2026-11-21）「キーを打ったまま良いね。何のキーを打てばよいか？ もういっかい ALT＋c だと分かりやすいかも」。
v0.1.49 の案内は「キーを押すと続きから再開」で、どのキーかが書かれていなかった。

### 変更（文言だけ・動きは変えていない）
- 枠のタイトル: 「保留中: Claude 停止・キーを押すと続きから再開」→「保留中: Claude 停止・Alt+C で再開」（`src/ui/mod.rs` `ASLEEP_TITLE_NOTE`）
- ステータスバーのお知らせ: 「(開いてキーを押すと続きから再開)」→「(もう一度 Alt+C で続きから再開)」（`src/app.rs` `hold_notice`）
- プロセスなしで開いた保留のセッションの画面: 「Alt+C で保留を外すと、会話の続きから再開します (文字を打っても再開します)。」（`src/pane/mod.rs` `DORMANT_HINT`）
- README のタブの節・`Cargo.toml` 0.1.50

### 動き（v0.1.49 のまま）
- 止まっているタブで Alt+C → 保留が外れて Claude が `--resume` で起きる
- 止まっているペインに文字・Enter・貼り付けを送っても起きる（保留は付いたまま）
- 開く・Alt+←→ で通るだけでは起きない

### テスト
- 単体: `asleep_pane_title_says_how_to_wake`（「Alt+C で再開」）・`hold_notice_says_what_happened`（「Alt+C」）
- E2E: `scripts/e2e/hold-sleep.ps1`（窓を作らない起こし方）

---

## 2026-11-21 — 保留にしたタブの Claude を止めてメモリを空ける（v0.1.49）

ブランチ: `feature/hold-sleep`

### 背景

ゆうさん「CCNEST ってタブ開いてるだけでメモリ食ってる？ 保留にしたやつはメモリ解放とかできるのかな？」。実測で claude.exe は 1 タブ 620〜849 MB（8 タブで約 6.0 GB・PC の空き 1.8 GB）。v0.1.48 の保留は見た目だけで、プロセスは動いたままだった。

レイナの案「対応待ち 🟨 のタブを保留にしたときだけ落とす。動いているタブは落とさない」→ ゆうさん「これお願い」。

### 動き

- Alt+C で保留にした瞬間、そのタブの claude のペインを 1 つずつ見て、**止めても失う物が無いと言えるペインだけ**プロセスを木ごと終了する
- 止めたペインは最後の画面をそのまま残す。枠のタイトルに「保留中: Claude 停止・キーを押すと続きから再開」
- **開くだけ・Alt+←→ で通り過ぎるだけでは起こさない**（メモリを使わない）
- 眠っているペインにキー（文字・Enter・矢印・貼り付け）を打つと、同じペインで `claude --resume <セッション id>` を起こし直す。そのキーは捨てる。保留を外したとき（Alt+C）も起こす。Ctrl+C は何もしない（シェル化もしない）
- ステータスバーの下段に 8 秒、結果を出す:「Claude を止めてメモリを空けました」／「作業中か入力の途中なので Claude は動かしたままです」
- `--resume`／`--add` で開く保留のセッションは、プロセスを起こさずに開く（再起動後の復元で保留のタブにメモリを使わない）。最初の一言（`--resume-prompt-file`）があるセッションは起こす
- `CCNEST_HOLD_SLEEP=off` で v0.1.48 と同じ（保留は見た目だけ）

### 「止めても失う物が無い」の決め方（ここが要）

`status::is_safe_to_stop`。次の全部を満たすときだけ真。読めない画面は偽＝止めない側に倒す。

- 実行中でない（スピナー行・`esc to interrupt` が無い）
- 裏の仕事が無い（フッターの札 `1 shell` など・`Waiting for … to finish`）。**タブの色（🟨）では決めない**: `detect_status` は「判断待ち」の節があれば裏でシェルが動いていても 🟨 を返すので、色で決めると裏の仕事を止めてしまう
- 入力欄が空で出ている（`at_empty_prompt`: 罫線 2 本のあいだが `❯` だけ）。許可・質問・計画承認のダイアログの途中（入力欄が無い）と、書きかけの入力がある画面は偽

加えて `app::sleep_check`:

- 画面は Alt+C を押したその場で読み直す（2 秒 tick の状態は古いことがある。履歴を見ている途中なら最下部へ戻してから読む）
- 最後にキーを送ってから 5 秒以内のペインは止めない（送った直後は、まだスピナー行が出ていないことがある）
- 画面のロックが取れなかったら止めない

止めるのは保留にしたその時だけ。保留中にあとから作業が終わったタブを自動で止めることはしない（見ていないときに、画面の読み違いでプロセスを止める事故を避ける）。

### 実装

- `src/pane/status.rs`: `at_empty_prompt`・`is_safe_to_stop`
- `src/pane/mod.rs`: `Pane.pty` を `Option` に（None = 眠っている）。`sleep()`・`dormant()`・`asleep()`・`since_last_write()`。`write()` は眠っていれば何もしない
- `src/app.rs`: 純粋関数 `sleep_check`・`hold_notice`・`opens_dormant`、`App::sleep_held_tab`・`wake_pane`・`wake_tab`・`notice`（時間で消えるお知らせ）。`refresh_pane_state` は眠っているペインを読み飛ばす。`spawn_next_resume` は保留のセッションを `Pane::dormant` で開く
- `src/event.rs`: `Action::ToggleHoldTab` のあとで `sleep_held_tab`／`wake_tab`。眠っているペインにフォーカスがあるときのキー（`is_wake_action` = 素通しと貼り付け）で `wake_pane`。2 秒 tick でお知らせを片付ける
- `src/ui/mod.rs`: `pane_title_asleep`。お知らせがあるあいだ、ステータスバーの下段（操作ヒントの行）をお知らせに替える（上段の cwd の枠は幅が足りないと真っ先に落ちるので使わない）

### 確認

- `cargo test`: 497 件（新規 10 件: `status` 5 件・`sleep_check_stops_only_when_it_is_known_to_be_safe`・`hold_notice_says_what_happened`・`opens_dormant_only_for_a_held_session_without_a_prompt`・`only_input_meant_for_the_pane_wakes_it`・`asleep_pane_title_says_how_to_wake`）。`cargo fmt --all --check`・`cargo clippy --all-targets -- -D warnings` 警告なし
- E2E `scripts/e2e/hold-sleep.ps1`: **PASS**（38 項目）。偽 claude（`hold-sleep-shim.ps1`）が Claude Code の画面の形を描く: 空の入力欄／スピナー行／書きかけの入力
  - 空の入力欄のタブを保留 → プロセスが消える・お知らせ／開く → 最後の画面と「保留中」・何も起きない／Alt+←→ で通る → 何も起きない
  - Enter → `--resume <同じ id>` で起動／保留を外す → 起きたまま／もう一度保留 → 止まる／眠ったまま外す → 起きる
  - スピナー行のタブ・書きかけのあるタブ・キーを送った直後のタブ → 止めない（キーの 6 秒後に保留し直すと止まる）
  - 別の窓を `--resume` で起こす → 保留のセッションはプロセスなしで開く・Enter で起きる
- 同 `-Off`: **PASS**（`CCNEST_HOLD_SLEEP=off` では止めない）
- **本物の Claude Code 2.1.330**（`hold-sleep-real.ps1`・sonnet）: **PASS**（14 項目）
  - 1 ターン打って返事が終わった画面（`❯` だけの入力欄）で Alt+C → `stopped=1 kept=0`・claude.exe 0 個・**650 MB 空いた**（残りはペインの擬似コンソールのホスト 1 個・約 1 MB）
  - Enter → `claude.exe --resume <同じ id>` が起動し、会話（`● mango`）が画面に戻る
  - 起こし直したセッションも、保留し直すと止まる
- 既存 E2E `hold-tab.ps1`（28 項目）・`park-working-tabs.ps1`・`drag-reorder-tab.ps1`・`dblclick-rename-tab.ps1`・`reopen-tab.ps1` は PASS のまま（これらの偽 claude は入力欄を描かないので、保留にしても止まらない = 今までどおり）
- E2E はどれも窓を作らない起こし方（CREATE_NO_WINDOW）で回した

### 残る制限

- 止めたペインを起こすと、モードは窓の既定（plan）に戻る（Ctrl+Shift+T と同じ）。入力欄の書きかけは、あれば止めないので消えない
- 質問・許可のダイアログが出ているタブは止めない（止めるとダイアログが消えるため）。保留にしてもメモリは空かない
- 本体の版が変わって入力欄の形（罫線 2 本と `❯`）が変わると、止めなくなる（お知らせは「動かしたまま」になる）。そのときは `CCNEST_STATUS_TRACE` で実物を取って `at_empty_prompt` を直す
- 止めたあと、ペインの擬似コンソールのホスト（約 1 MB）は ccnest がペインを閉じるまで残る。閉じたタブでも同じ（前からの動き）
- 保留中にあとから作業が終わったタブは、止まらない。空けたいときは一度外して保留し直す

---

## 2026-11-21 — タブの「保留」（Alt+C で灰色の丸 + 番号だけ・v0.1.48）

ブランチ: `feature/tab-hold`

### 背景

ゆうさん「一旦保留のタブもあることに気づいたから、タブ開いてる状態で Ctrl+C でアーカイブみたいな感じにして、灰色アイコンに変えて、アイコン + 数字だけのタブにできないかな？」。🟨（対応が必要）の中に「いまは手を付けない」タブが混ざると、本当に見るべき 🟨 が埋もれる。

壁打ちで決めたこと:

- キーは **Alt+C**。Ctrl+C はすでに 3 役（選択のコピー／Claude の中断／2 連打で Claude を落としてシェル化）で、保留のつもりで作業を止める事故になる。「タブをクリックした直後の Ctrl+C」案も、暴走しているタブを止めに行く操作（クリック → すぐ Ctrl+C）が保留になるのでやめた
- 戻すのは **手で**（もう一度 Alt+C）。状態が 🟢／🟨 に変わっても灰色のまま（ゆうさん「手で戻すまで灰色」）
- Claude Code 本体（2.1.330 の exe）に `alt+c`／`meta+c` の割り当ては無い。`meta+a` はあるので、代わりの候補だった Alt+A は選ばなくて正解だった

### 動き

- 前面のタブで Alt+C → そのタブはタブバーのいちばん右（2 本目の仕切り `│` の後ろ）へ行き `●5` だけになる。前面は隣のタブへ移る（メールのアーカイブと同じ）
  - 隣の決め方: 同じ組の右隣 → 同じ組の左隣 → 保留でない右のタブ → 保留でない左のタブ → 無ければそのまま
- 保留のタブをクリックすると、その場で名前つき（`● 5:名前`）で開く。そこで Alt+C → 名前つきの組の元いた位置へ戻る（前面はそのまま）
- 保留のタブは状態を出さない。実行中でも、終わって対応待ちになっても `●番号` のまま
- 緑を寄せるとき（2 秒 tick だけ）と違い、押した瞬間に位置が変わる。自分で押したキーなので、動くことが返事になる
- 保留はセッション id ごとに `%APPDATA%\ccnest\tab-holds.json` に保存。Ctrl+Shift+T・窓を閉じたあと・`--resume`／`--add` でも保留のまま。`CCNEST_TAB_HOLDS=<path>` で置き場所を変える
- ドラッグの並べ替えは同じ組の中だけ（組が 3 つになっただけで決まりは同じ）。`Alt+←→` は保留のタブも順に通る
- `CCNEST_TAB_GROUP=off` では位置を動かさず、その場で `●番号` にする（仕切りなし）

### 実装

- `src/app.rs`
  - `Tab.held`・`Tab::group()`・`enum TabGroup { Left, Working, Held }`・純粋関数 `tab_group(held, parked)`（保留が勝つ）
  - `display_order` は組の列を受ける（組の順に安定ソート）。純粋関数 `active_after_hold(order, groups, idx)`
  - `App::toggle_hold_tab(idx)`: 反転 → 途中のすべり・引いている最中の並べ替え・ダブルクリックの 1 回目を捨てる → 保留にしたときだけ前面を隣へ → 保存
  - `Tab.parked` は保留の間も裏で更新し続ける（外した瞬間に正しい組へ入る）
  - `ClosedTab.held`（開き直しても保留）・`saved_tab_hold`（`--resume`／`--add` で開くタブ）
- `src/tab_holds.rs`（新規）: `tab_names` と同じ型（書く前に読み直す・一時ファイル → rename・500 件まで）。中身は「セッション id → 保留にした時刻」
- `src/keymap.rs`: `Action::ToggleHoldTab`。`alt && !ctrl` の `c`／`C`（Ctrl+C と Ctrl+Alt+C は取らない）
- `src/event.rs`: `Action::ToggleHoldTab` → `toggle_hold_tab(active_tab)`。`same_group_rects` は組の型を問わない形に（`Tab::group` を渡す）。トレース `hold_tab idx=N held=… active=M`
- `src/ui/mod.rs`: `HELD_MARKER`（文字の `●`・1 桁）・純粋関数 `tab_marker`（保留は状態を見ない）。仕切りは組の境ごとに 1 本（最大 2 本）。ステータスバーのヒントに `Alt+C:hold`
- `src/ui/theme.rs`: `tab_held`（暗い灰色。丸も番号もこの色）

### マーカーの選び方

丸の絵文字に灰色は無い（⚪ 白／⚫ 黒）。Windows Terminal の実物に 3 案を並べて撮った:

- 文字の `●` を灰色で塗る: 小さく控えめ。「今は見なくていい」が伝わる
- ⚪: 🟢 と同じ大きさで白く光り、保留なのにいちばん目立つ
- ⚫: 黒地に溶けてほぼ見えない

初期値は `●`。替えるなら `HELD_MARKER` の 1 か所。

### 確認

- `cargo test`: 487 件（新規 14 件: `tab_holds` 6 件・`display_order_puts_held_tabs_last`・`tab_group_held_wins_over_parked`・`active_after_hold_*` 2 件・`alt_c_toggles_hold`・`ctrl_c_is_not_hold`・`held_tab_label_is_grey_dot_and_number`・`tab_marker_held_ignores_the_status`。`display_order_keeps_each_group_in_tab_order` は組の列に書き直し）。`cargo fmt --all --check`・`cargo clippy --all-targets -- -D warnings` 警告なし
- E2E `scripts/e2e/hold-tab.ps1`: **PASS**（28 項目）。偽 claude 5 本（bravo だけ実行中）
  - Alt+C → `alpha cc delta │ 🟢2 │ ●5`・前面は delta・保存 1 件／保留のタブをクリック → `● 5:echo`／もう一度 Alt+C → 元の位置・保存 0 件
  - alpha を保留 → 前面は右隣の cc（緑の bravo ではない）
  - 実行中の bravo を保留 → 実行をやめて対応待ちになっても `●2` のまま
  - 保留のタブを中クリックで閉じる → Ctrl+Shift+T → 保留のまま開き直る
  - Ctrl+C は保留にしない（`hold_tab` が出ない・キーは ccnest に届いている）
  - 別の窓を `--resume` で起こす → 保存にあるセッションのタブだけ `●2`
- 同 `-Off`: **PASS**（5 項目。その場で `●5`・仕切りなし）
- 同 `-Wt`: **PASS**。実物の Windows Terminal のスクショで `●1 ●4` が 1 桁ずつ・灰色で出ることを確認
- 既存 E2E `park-working-tabs.ps1`（21 項目）・`drag-reorder-tab.ps1`・`dblclick-rename-tab.ps1`・`reopen-tab.ps1` は PASS のまま

### E2E は窓を作らずに回す（CREATE_NO_WINDOW）

ゆうさん「テストはデスクトップ 2 でやって」。テストの窓が今の画面に出て、打っている文字（「もて」）がそちらへ入っていた。3 つ試して、最後の形に落ち着いた。

1. **別のデスクトップへ移して見せる（取り下げ）**: conhost を隠して起こし、最初のプロセスにしたスクリプトが自分の窓を `IVirtualDesktopManager.MoveWindowToDesktop` で移してから出す形（`on-desktop2.ps1`→`on-other-desktop.ps1`）。移すこと自体はできた（`move_hr=0`）。しかし
   - この日、ゆうさんの窓は全部 Win+Tab の並びで 2 番目のデスクトップにあった。「デスクトップ 2」へ移すと目の前に出る
   - 「今いない方」へ移す形に変えて試したら、その窓が前面になり、**Windows が表示ごとそのデスクトップへ切り替えた**。ゆうさんから見ると窓が全部消えた（実害: 作業が止まり、別のセッションで原因を調べてもらうことになった。何も閉じてはいない）
2. **隠したまま回す（不採用）**: `Start-Process conhost.exe -WindowStyle Hidden`。窓は 1 度も見えないが、計測すると**隠れた ConsoleWindowClass の窓が前面の窓になる**（5 本を回す間のサンプル 1,055 回のうち 770 回）。ゆうさんのキー入力が見えない窓へ吸われる
3. **窓を作らない（採用）**: `ProcessStartInfo.CreateNoWindow = true`（`CREATE_NO_WINDOW`）で `cmd.exe /c <run.cmd>` を起こす。コンソールはあるが窓が無いので、出るものも前面になるものも無い。画面の読み取り（`ReadConsoleOutputW`）と入力（`WriteConsoleInputW`）は窓が無くても通る
   - 計測: 5 本を回す間のサンプル 1,046 回で、見えるテストの窓 0 回・テストの窓が前面 0 回。5 本とも PASS

- 入れたのはタブ系の 5 本（`hold-tab`・`park-working-tabs`・`drag-reorder-tab`・`dblclick-rename-tab`・`reopen-tab`）。ほかの E2E は、次に回す前に起こす行を同じ形へ替える
- **Windows Terminal の窓（`-Wt`・`*-wt.ps1`）はこの形にできない**（実物の窓を撮るのが目的）。今の画面に出て前面を取る。絵文字や色の見た目を撮るときだけ、回数を最小にして使う
- 窓が見える形（1 のとき）は、ゆうさんの本物のマウスがテストの窓の上を通ると本物のマウス入力が混ざり、ドラッグの手順が途中で切れた（`park-working-tabs.ps1` が 5 回中 2 回落ちた）。窓を作らない形では起きていない

### 残る制限

- conhost は `●` を 2 桁で描く（WT は 1 桁）。conhost で保留のタブより右の桁がずれ、閉じたあとに字が残って見えることがある。ccnest は WT 前提（`…` や `│` と同じ扱い）
- 保留にしてもプロセス（claude.exe）は動いたまま = メモリは空かない。実測で 1 タブの claude.exe は 620〜849 MB（8 タブで約 6.0 GB）。保留のタブのプロセスを落として、開いたときに `--resume` で戻す形は別の変更

---

## 2026-11-21 — 緑のタブは右へ小さく寄せ、オレンジを左に固める（v0.1.47）

ブランチ: `feature/tab-park-working`

※ 版番号: 作業中に別のセッションが v0.1.46（`--resume-prompt-file`）を main へ入れたので、こちらは v0.1.47 に振り直した。衝突は文書と末尾の履歴だけで、コードは自動で合わさった（合わせたあとに全テストと E2E を回し直した）。

### 背景

ゆうさん「緑アイコンのタブは、グルーピングしてまとめられないかな？基本オレンジアイコンのタブしか私みないので」。壁打ちで 3 案（細くする／1 つにまとめる／オレンジを左に寄せる）を出し、ゆうさんの答えは「B（1 つにまとめる）でいってみよう」→ 続けて「オレンジは左に固めたかった」「小さくなれば十分」。

読み取り: 欲しいのは「オレンジが左にまとまっていること」で、緑は消えなくてよく小さくなれば足りる。そこで「1 つのチップにまとめて開閉する」のではなく、**緑を 1 枚ずつ小さく（🟢番号）して右へ寄せる**形にした。まとめるチップが無いので開閉の操作が要らず、緑のタブも 1 クリックで行ける。

### 動き

- 緑（実行中／裏で実行中）が 4 秒続いたタブは、タブバーの右側へ移り `🟢3` のように「マーカー + 番号」だけになる
- 対応が必要（🟨）のタブと、claude の無いタブは左に名前つきで残る。左右の境に仕切り `│`
- どちらの組の中でも元の並び順のまま。🟨 に戻ったタブは、待たずに、名前つきの組の元いた位置へ戻る
- 前面のタブは、寄せてあっても名前つきで出す（小さいタブをクリックすると、その場で名前つきに広がる）
- 次／前のタブ（`Alt+←→`・`Ctrl+Tab`）は、タブバーに見えている並びの順
- ドラッグの並べ替えは同じ組の中だけ（組は状態で決まるので、引いても越えられない）
- タブの番号は本当の並び順のまま（画面の上では連番にならない）
- `CCNEST_TAB_GROUP=off` で今までどおり

### 位置が勝手に動かない工夫

壁打ちで挙げた弱点（タブの位置が勝手にずれる → 押し間違い）への対策。

- 組が変わるのは 2 秒 tick（`App::refresh_tab_parking`）だけ。クリックした瞬間には何も動かない
- タブを引いている最中・名前の入力中・タブをクリックしてから 600 ms（ダブルクリックの途中かもしれない）は組を変えず、次の tick へ回す
- 前面にしたタブを左へ動かさない: 組は状態だけで決め、前面かどうかは「名前を出すか」にだけ効く。小さいタブをダブルクリックしても 2 回目が同じタブに当たる（マーカーの桁は変わらない）
- 緑になってすぐは寄せない（4 秒の猶予）。すぐ終わるターンでタブが右へ行って戻るのを避ける

### 実装

- `src/app.rs`
  - `Tab.parked`／`Tab.working_since`、`PARK_AFTER`（4 秒）、`tab_group_enabled()`（`CCNEST_TAB_GROUP`）
  - 純粋関数 `park_step(prev, working, now)`・`display_order(parked)`・`neighbor_in_order(order, active, dir)`
  - `App::tab_status`（マーカーと寄せる判定で共用）・`tab_order`・`refresh_tab_parking`・`cancel_slides_outside_group`
  - `next_tab`／`prev_tab` は `tab_order` の上で動く
- `src/event.rs`: 2 秒 tick で `refresh_pane_state` の直後に `refresh_tab_parking`。ドラッグは `same_group_rects` で同じ組の矩形だけを `tab_drop_target` に渡す（組の中はタブバーの並び = タブ番号の順なので、判定は今までどおり）
- `src/ui/mod.rs`: `draw_tabbar` は `tab_order` の順に描く。寄せたタブは `tab_label_small`、境に `TAB_GROUP_DIVIDER`。浮かせるタブはタブ番号から items の位置へ直す

### 確認

- `cargo test`: 473 件（先に main に入った v0.1.46 の分を合わせた数。新規 5 件: `park_step_parks_after_the_grace_and_unparks_at_once`・`display_order_keeps_each_group_in_tab_order`・`neighbor_in_order_follows_the_tab_bar`・`tab_label_small_is_marker_and_number_only`・`drag_targets_stay_inside_the_dragged_tabs_group`）。`cargo fmt --all --check`・`cargo clippy --all-targets -- -D warnings` 警告なし
- E2E `scripts/e2e/park-working-tabs.ps1`: **PASS**（21 項目）。偽 claude 5 本（alpha・delta = 対応待ち／bravo・cc・echo = 実行中。`idle<N>` のファイルを置くと実行中をやめる）
  - 猶予のあと `alpha delta │ 🟢2 🟢3 echo(前面)` → alpha をクリック → `🟢2 🟢3 🟢5`（名前つきの組は動かない）
  - 小さい 3 をクリック → その場で `3:cc`（マーカーの桁は同じ）／小さい 2 をダブルクリック → 名前の入力が開く
  - cc が実行中をやめる → `alpha cc delta │ …`（元の並びの位置へ戻る）
  - alpha を cc の上へ引く → `move_tab from=0 to=2` の 1 回（間の bravo は別の組）／寄せた組の上まで引く → 名前つきの組の右端で止まる
  - Alt+→: 名前つきの組の右端 → 寄せた組の先頭 → … → 名前つきの組の先頭へ回る
- 同 `-Off`: **PASS**（`CCNEST_TAB_GROUP=off` で 5 枚とも名前つき・並び順どおり・仕切りなし）
- 同 `-Wt`: **PASS**。実物の Windows Terminal のスクショで、仕切り `│` と `🟢2` が 1 桁ずつずれずに出ることを確認
- 既存 E2E `dblclick-rename-tab.ps1`（27 項目）・`drag-reorder-tab.ps1`（19 項目）は PASS のまま（偽 claude が対応待ちなので寄せられない）

### 残る制限

- 判定が一瞬だけ 🟨 に振れると、そのタブは左へ出て 4 秒後に右へ戻る。実物で起きるかは未確認（起きたら `CCNEST_STATUS_TRACE` で取る）
- 寄せたタブに手で付けた名前・タスク名は、前面にするまで見えない

---

## 2026-11-21 — 再開したセッションに最初の一言とモードを渡す（`--resume-prompt-file`／`--resume-permission-mode`・v0.1.46）

ブランチ: `feature/resume-prompt-file`

### 背景

メイン PC が Windows Update で夜中に自動で再起動し、動いていた Claude セッションが全部止まる（11/12 0:35・11/21 0:12）。ゆうさん「セッションの控えを自動でとって、再起動したら、そのセッションを再開させて、各セッションで、続きを行える？」。

`ccnest --resume` は開き直すだけで、最初の一言を渡す口が無かった。また、開き直したタブは全部 plan モードで始まるので、続きを指示しても計画を出し直して承認待ちで止まる。ゆうさんの決定は「直前のモードに戻す」。

### 動き

- `--resume <id>[=<名前>]` の後ろに `--resume-prompt-file <パス>` → そのセッションだけ、ファイルの文面を最初の一言として送る（`claude --resume <id> "<文面>"`）。文面は BOM を外して 1 行に畳む
- `--resume-permission-mode <モード>` → そのセッションだけ、そのモードで始める
  - `bypassPermissions` → `--dangerously-skip-permissions`（`CCNEST_CLAUDE_PERMISSION_MODE=off` と同じ渡し方）
  - それ以外 → `--permission-mode <モード>`
  - 安全弁 `CCNEST_CLAUDE_NO_SKIP_PERMISSIONS` が効いている窓では bypass に上げない
- どちらも直前の `--resume` 1 つにだけ効く。付けていないセッションは今までと 1 文字も変わらない
- `--add`（動いている窓への依頼）でも同じ指定が届く（`ResumeSpec` に載る）
- 誤用（`--resume` より前・読めないファイル・空のファイル・英字でないモード）は窓を開く前にエラー終了

### 触った所

- `src/cli.rs`: `ResumeSpec.prompt`／`.permission_mode`・`parse_args_with`（ファイル読みを注入）・`normalize_prompt`
- `src/claude/launcher.rs`: `ResumeExtras`・`opts_for_resume`・`build_claude_args_with`・`spawn_claude` が extras を受け取る
- `src/pane/mod.rs`: `Pane::spawn_with`（`Pane::spawn` はそのまま）
- `src/app.rs`: `with_resumes`／`spawn_next_resume` が extras を渡す

### 確かめ

- 単体テスト 468 本（追加 10 本）・clippy
- `scripts/e2e/resume-prompt.ps1`: 使い捨ての ccnest＋偽 claude。文面（日本語・空白・`;` 入り）が 1 つの引数で届く／指定の無いセッションは窓の既定のまま／誤用 3 種はエラー → PASS
- `scripts/e2e/resume-prompt-real.ps1`: 本物の claude（sonnet）。再開 3 秒後に文面がユーザー発話として会話ログに入り、返事が返り、`permissionMode` は `bypassPermissions` → PASS。本物のシム（`ccnest-claude-launcher.exe`）越しの引数は `--settings … --effort high --resume <id> --dangerously-skip-permissions "<文面>"`

### 使う側

`~/.claude/scripts/claude-sessions-restore.ps1 -AutoContinue`（ver1.3）と `~/.claude/scripts/wu-restart-notify/`（Windows Update の通知・控え・再起動後の復元）。
## 2026-11-21 — タブをダブルクリックして名前を変える（v0.1.45）

ブランチ: `feature/tab-dblclick-rename`

### 背景

ゆうさん「ccnest でタブをダブルクリックするとセッション名を変えられるようにして」。

読んで分かったこと:

- 名前変更の入口は `Alt+F` だけで、マウスの入口が無かった
- **`Alt+F` で付けた名前は、Claude のタブでは表示に出ていなかった**。付けた名前は `Tab.title`（フォルダ名の所）に入るが、タブの表示は Claude のタスク名（`/rename` > 日本語名 > 英語タイトル > 最後の発話）があればそちらを出す。ほぼ全部のタブが Claude なので、名前変更は実質効いていなかった
- 名前の入力中の貼り付け（端末の貼り付け・Enter を含むかたまり）は、名前ではなく裏のペインへ流れていた
- 付けた名前はメモリの中だけで、窓を閉じると消える

入口だけ足しても名前が変わって見えないので、入口・表示・貼り付け・保存をそろえた。

### 動き

- タブをダブルクリック（同じタブを 500 ms 以内に 2 回・間に並べ替えなし）→ そのタブが名前の入力になる。1 回目のクリックは今までどおり即タブ切替
- 入力は Explorer の名前変更と同じ型
  - 今の名前が丸ごと選ばれた状態（青い帯に白文字）で始まる。最初の 1 文字で丸ごと置き換え、Backspace で全部消える
  - Enter で確定、Esc で取り消し。入力中のタブ以外を左クリックしても確定（そのクリックは飲む＝タブは切り替わらず、選択も始まらない）
  - 何も打たずに Enter → 何も変えない（今出ている自動の名前を、手で付けた名前として固めない）
  - 空にして Enter → 手で付けた名前を外し、自動の名前に戻る
  - Ctrl+V と端末の貼り付けは名前の欄へ（最初の空でない 1 行・制御文字は落とす）
  - 入力中はマウスでタブを切り替え・閉じる・並べ替えできない
- 手で付けた名前は、自動の名前より優先して `N:名前` で出る（16 セルで切るのは今までどおり）
- `Alt+F` も同じ入力に入る
- 名前は `%APPDATA%\ccnest\tab-names.json`（セッション id → 名前）に覚える。Ctrl+Shift+T の開き直し・窓を閉じたあと・`--resume <id>`・`--add` で同じ名前が出る

### 決めたこと

- **名前は ccnest の中だけ**。Claude 本体の `/rename`（`/resume` の一覧に出る名前）には書かない。動いている claude の会話ログへ外から行を足す・入力欄へ `/rename` を打ち込む、はどちらも返答中に壊す恐れがある
- 分割しているタブは、全ペインのセッション id に同じ名前を覚えさせる（どのペインにフォーカスがあっても、どのペインのセッションを後で開いても消えない）
- 配布（v タグ）は今回しない

### 実装

- `src/tab_names.rs`（新規）: `load`／`set`／`remove`／`lookup`。書く前に読み直す（複数の窓が同じファイルを使う）・一時ファイル → rename・500 件を超えたら付けた時刻の古い順に落とす・`CCNEST_TAB_NAMES=<path>` で置き場所を変える
- `src/app.rs`
  - `Tab.user_title`／`ClosedTab.user_title`、`App::rename_fresh`（まだ何も打っていない）、`App::last_tab_click`（直前のタブクリック）
  - `shown_tab_name(user_title, task)`（描画と入力の初期値で共用）、`tab_display_name`／`begin_rename_tab`／`end_rename_tab`／`set_tab_user_title`
  - `--resume`／`--add` でタブを作るとき `saved_tab_name` で保存した名前を引く
  - タブの並びが変わる所（`move_tab`／`remove_tab`／`reopen_closed_tab`）で `last_tab_click` を捨てる。`remove_tab` は名前の入力も取り消す（前面のタブがずれて別のタブに名前が付くのを防ぐ）
- `src/event.rs`
  - `is_tab_double_click(last, now, hit)`（純粋）と `TabMouseAction::Rename`。`classify_tab_mouse` に「2 回目か」を渡す
  - `RenameOutcome`・`rename_key`・`rename_finish`・`rename_paste`（純粋）。確定の反映は `apply_rename_outcome` 1 つで、Enter と外クリックが共用
  - `handle_mouse` (0.7): 入力中の左 Down は `try_forward_mouse` より先に取る（マウスモードの子へ流さない）。対の Up は `mouse_local_drag` でローカルに消化（コンテキストメニューと同じ型）
  - `process_batch`: 入力中は貼り付けのかたまりを名前の欄へ
  - トレース: `begin_rename_tab idx=N`・`rename_tab idx=N name=Some("…")`／`name=None`
- `src/ui/mod.rs`・`src/ui/theme.rs`: `user_title` をタスク名より先に出す。まだ何も打っていない入力は `tab_rename_selected`（青い帯に白文字）

計画から変えた点: 計画には「入力中に日本語を打つと Claude の入力欄に入る見立て（未実測）」と書いたが、読み違いだった。貼り付け扱いになるのは Enter を含むかたまり（`classify_run`）と `Event::Paste` だけで、IME の確定（Enter なしの複数文字）は 1 文字ずつ名前の欄に入る。直したのは貼り付けの行き先だけ。

### 確認

- `cargo test`: 459 件（新規 17 件: `tab_names` 8 件・`is_tab_double_click_needs_same_tab_within_500ms`・`rename_*` 7 件・`user_title_wins_over_the_task_name`。`classify_tab_mouse_table` は Rename の行を追加）。`cargo fmt --all --check`・`cargo clippy --all-targets -- -D warnings` 警告なし
- E2E `scripts/e2e/dblclick-rename-tab.ps1`: **PASS**（27 項目）。使い捨て conhost に `WriteConsoleInputW` でマウスとキーを入れ、タブバーの文字・トレース・`tab-names.json` を読む
  - ダブルクリック → 入力（今の名前＋カーソル・選択色）→ `pay` + Enter → `2:pay`・2 秒 tick 2 回のあとも同じ・保存 1 件
  - 日本語 2 文字を 1 かたまりで → 名前の欄に入り `2:決済`
  - 何も打たずに Enter → 変わらない／700 ms 空けた 2 回 → 入力は開かない
  - 外（ペイン）をクリック → 確定／入力中にタブを引く → `move_tab` なし／別のタブをクリック → 入力は閉じ、前面は変わらない
  - 文字＋Enter を 1 かたまり（貼り付け扱い）→ 名前の欄に入り、入力は開いたまま
  - Backspace + Enter → 自動の名前に戻り、保存からも消える
  - 中クリックで閉じる → Ctrl+Shift+T → 名前が残る／終了 → `--resume <id>` で開き直す → 同じ名前
- E2E `scripts/e2e/dblclick-rename-tab-wt.ps1`: **PASS**（実物の Windows Terminal・本物のマウス入力）。ダブルクリックの 2 回とも `Mouse(Down(Left)@5,0)` で届き `begin_rename_tab idx=0`。スクショで「名前が青い帯で選ばれた状態」と確定後の `🟨 1:pay` を確認
- 既存 E2E `drag-reorder-tab.ps1` は PASS のまま（19 項目）。`mmb-close-tab.ps1` は SendInput 方式（ゆうさんの操作とぶつかる）なので回していない。中クリックで閉じる動きは新しい E2E の J で見ている

### 分かったこと

- WT はダブルクリックの 2 回目の押下もアプリへ渡す（マウスモードの間は WT 自身の単語選択にならない）
- WT の画面の桁・行とピクセルの対応は、ペインの中を 2 か所クリックして `CCNEST_INPUT_TRACE` に出たセルから割り出せる（タイトルバーの高さやフォントを当て推量しない）。`dblclick-rename-tab-wt.ps1` の probe
- PowerShell の関数が 1 要素の配列を返すと文字列に展開され、`[0]` が先頭の 1 文字になる。`@(関数)` で受ける
- トレースの照合で `rename_tab idx=` は `begin_rename_tab idx=` にも当たる。`[^_]rename_tab` で区別する
- conhost の読み取りでは、入力カーソル `▎`（U+258E）も全角の文字も 1 セル目に文字・2 セル目は属性 0x200。名前とカーソルは「名前の直後にカーソル」で照合する

---

## 2026-11-18 — クリックした所まで選択を伸ばす（Alt+クリック／Shift+クリック・v0.1.44）

ブランチ: `feature/click-extend-selection`

### 背景

ゆうさん「CC の回答をコピーする際に、Shift+マウス左クリックで、元位置からクリック位置全部反転出来たりする？一般的なブラウザ等々でできるやつ」。

それまではできなかった。理由は 2 つ。

- ccnest に機能が無かった。左クリックは毎回そこから新しい選択を始め、引かずに離すと選択は消える
- Windows Terminal は Shift 付きのマウス入力をアプリへ渡さない。WT の `ControlInteractivity::_canSendVTMouseInput` は Shift が押されていると false を返し、WT 自身の選択に回す（設定では変えられない）

そこで **WT の中では Alt+クリック**を合図にした（Ctrl+クリックは URL を開くのに使用中）。Shift を渡す端末（conhost 直など）では Shift+クリックでも同じ動き。

### 動き

- 選択が残っている → クリックが選択の中なら、始点はそのままで終点がクリック位置に動く。選択の外なら、遠い側の端を始点にして選択を丸ごと含むように伸びる（下へ引いた選択の先をクリック＝始点はそのまま。ダブルクリックの行選択から上へ伸ばしても、その行が欠けない）
- 選択が無い → 直前に普通にクリックした位置から、クリック位置まで
- 押したまま引けば終点がついてくる
- 始点が無い／別のペイン／alt 画面の出入り／RIS／ペインの大きさが変わった → 普通のクリックと同じ
- コピーは今までどおり（Ctrl+C・右クリックメニュー）

長い回答は「頭をクリック → ホイールで下へ → 終わりを Alt+クリック」で選べる。始点はバッファの絶対行で控えるので、履歴を動かしても同じ文字を指し続ける。

### 実装

- `src/app.rs`: `ClickAnchor { pane_id, pos, alt, grid_gen, size }` と `App::click_anchor`
- `src/event.rs`
  - `is_extend_click(mods)`: Alt か Shift で、Ctrl なし（AltGr = Ctrl+Alt は対象外）
  - `extended_selection(existing, anchor, pid, click, alt, grid_gen, size)`: 純粋関数。伸ばせないときは None
  - `mouse_forced_local(kind, mods)`: マウスモードのペインで ccnest 側が処理する入力。Shift／Ctrl は今までどおり全部、Alt は左ボタン（押す・引く・離す）だけ
  - 普通のクリックで `click_anchor` を控える所は 2 つ: 通常ペインの新規選択と、マウスモードのペインの保留クリック
  - alt 画面の子へホイールを流すときは `click_anchor` も捨てる（選択と同じ理由。子が中身を動かすので追えない）
  - `fmt_event`: マウスの修飾キーを付いているときだけ出す（`Mouse(Down(Left)@31,7,KeyModifiers(ALT))`）。伸ばしたときは `extend_selection pane=N anchor=.. cursor=..`

計画では「始点はそのまま＋ダブルクリックの行選択から上へのときだけ行末を始点に」だったが、選択の外をクリックしたときは一律に「遠い側の端を始点にする」1 本の決まりにした。ダブルクリックかどうかを覚える状態が要らず、どの向きでも選んだ文字が欠けない。ブラウザ（Windows）と違うのは「上へ引いた選択の下をクリック」「下へ引いた選択の上をクリック」の 2 つだけで、そこはブラウザだと元の選択が外れる。

### 制限

- 全画面表示（alt 画面）のアプリは、ホイールで動かすと選択も始点も消える（今までの選択と同じ）。見えている範囲の中だけ
- WT の中の Shift+クリックは WT 自身の選択のまま

### 確認

- `cargo test`: 442 件（新規 9 件: `extend_*` 6 件・`extend_click_needs_alt_or_shift_without_ctrl`・`alt_left_button_stays_local_in_a_mouse_mode_pane`・`trace_shows_mouse_modifiers_only_when_present`）。`cargo fmt --all --check`・`cargo clippy --all-targets` 警告なし
- E2E `scripts/e2e/click-extend-selection.ps1`: **PASS**（通常ペイン）。使い捨て conhost に `WriteConsoleInputW` で「クリック → Alt+クリック → Shift+クリック → 中を Alt+クリック → 手前を Alt+クリック → クリック」を入れ、反転したセルを読み戻す（20 項目）
- 同 `-MouseMode`: **PASS**（マウスモードのペイン）。押したままのセルが反転しない＝保留クリックの経路に入っていることを先に確かめる
- E2E `scripts/e2e/click-extend-selection-wt.ps1`: **PASS**（実物の Windows Terminal・本物のマウス入力）
  - `Mouse(Down(Left)@31,7,KeyModifiers(ALT))` → `extend_selection pane=1 anchor=(14, 2) cursor=(30, 5)`
  - Shift+クリックのマウス入力は 1 件も届かない
  - スクショで LN09 の途中から LN12 の途中まで反転
- 既存 E2E `url-click-wrap.ps1`（Ctrl+クリック 4/4）・`drag-reorder-tab.ps1` は PASS のまま

### 分かったこと

- ConPTY は、子アプリが VT 入力（stdin に `ENABLE_VIRTUAL_TERMINAL_INPUT` 0x200）を使っているときだけ、マウスモードの要求（`ESC[?1000h` など）を端末（ccnest）へ渡す。偽アプリが出力に書くだけでは ConPTY の中で止まり、ccnest はマウスモードを見ない。偽アプリでマウスモードのペインを作るときは、先に stdin の mode に 0x200 を足す（`click-extend-selection-shim.ps1`）
- WT の窓を起こすクリック（非アクティブな窓への 1 回目）もアプリへ届く
- 本物のマウス入力（`SetCursorPos`＋`mouse_event`＋`keybd_event`）を使うのは WT の実物確認だけ。`GetLastInputInfo` でゆうさんが 4 秒操作していないのを待ち、窓を最前面にして `WindowFromPoint` でクリック先がその窓だと確かめてから入れる。ポインタの位置と前面の窓は戻す
- E2E の出力を `Select-Object -First N` で切ると、スクリプトが finally の前に止められて使い捨ての ccnest が残る（`target\release\ccnest.exe` を掴んだままになり、次の `cargo build --release` が「アクセスが拒否されました」で失敗する）。出力は切らずに全部受ける

---

## 2026-11-18 — 放置中のまとめのあとも、裏の workflow 待ちは 🟢（v0.1.43）

ブランチ: `fix/waiting-line-after-idle-compaction`

### 背景

ゆうさんのスクショ（2026-11-18）: 裏で dynamic workflow（8/9・2h05m）が動いていて、判断待ちは「今は無し」のタブが 🟨 だった。

入力欄の上はこうなっていた（claude v2.1.327）:

```
✻ Waiting for 1 dynamic workflow to finish
  ⎿  Referenced file ..\28_Affilia\CLAUDE.md
  ⎿  Read ..\..\..\.claude\projects\…\memory\project_affilia.md (39 lines)
  ⎿  Plan file referenced (~\.claude\plans\….md)
  ⎿  Skills restored (deep-plan, workflow-authoring)

● Compacted while idle, before the prompt cache expired · turn off with "idleCompaction": false in settings.json
```

放置中のまとめ（idle compaction）は、ターンを始めずに、待ちの行の下へ子の行とお知らせを足す。v0.1.39 の判定は「最後の空でない行が待ちの行」だったので、最後がお知らせになって偽 → フッターに札も無い → NeedsAttention。

あわせて聞かれた「🔵 は廃止したはず」は、その窓が古い版だっただけ（11/15 15:51 起動＝v0.1.38。🔵 をやめた v0.1.40 は 16:53。exe を差し替えても、開いたままの窓は古い版で動き続ける）。

### 判定

`is_waiting_for_background`:

- 見るのは **0 桁目から始まる行**だけ（`starts_at_column_zero`）。Claude Code はターンの区切り（`●`／`✻`／`❯`）を必ず 0 桁目から書き、子の行（`  ⎿ …`）と折り返しの続きは字下げする
- 下から見て、放置中のまとめのお知らせ（`IDLE_COMPACTION_NOTICES`）は読み飛ばす。出だしだけを見る（後ろの `· turn off with …` は狭いペインで折り返す）
  - `Compacted while idle, before the prompt cache expired`
  - `Compacted using a summary written while you were away`
  - 文言は claude v2.1.327 の本体で確認。手で打つ `/compact` の `Conversation compacted` は入れない
- 残った行が待ちの行（完全一致・今までどおり）なら真
- お知らせの下に次のターン（`❯ …`／`● …`／`✻ Worked for …`）があれば偽（今までどおり）

フッターの `/workflows to stop` は目印にしていない（本体では「Large workflow」の警告のときだけ出る文字）。

### 変更点

| ファイル | 内容 |
|---|---|
| `src/pane/status.rs` ver1.10 | `is_waiting_for_background` を上のとおりに。`starts_at_column_zero`・`is_idle_compaction_notice`・`IDLE_COMPACTION_NOTICES`。テスト 7 件（スクショの画面・子の行だけ・折り返し・文言の別形・次のターン・待ちの行なし・判断待ちあり）。既存の字下げつきの待ちの行（実物に無い形）は例から外した |
| `scripts/e2e/idle-compaction-waiting.ps1`・`idle-compaction-shim.ps1`・`fixtures/idle-compaction-step*.txt` | 使い捨て ccnest に偽 claude で同じ画面を出させ、`CCNEST_STATUS_TRACE` の判定を見る（ConPTY → vt100 → `Screen::rows` の通り道）。ps1 は ASCII だけ、画面の文字は UTF-8 の fixtures |
| `scripts/e2e/background-marker.ps1` | claude v2.1.327 に合わせた（下の「本体 2.1.327 での E2E」）。`Replying`（経過秒つきのスピナー行・経過秒の無いスピナー行・フッターの `esc to interrupt`）で「返答が終わった」を見る。スピナー行が無いときに `.Trim()` で落ちていた表示を直した |
| `README.md`・`Cargo.toml`／`Cargo.lock` | 説明・0.1.43 |

### 本体 2.1.327 での E2E

claude v2.1.327 は、返答中のフッターに `esc to interrupt` をまた出す（`⏵⏵ bypass permissions on (shift+tab to cycle) · esc to interrupt · ← 8 agents`）。返答の出だしは経過秒の無いスピナー行（`✶ Bootstrapping…`）だけで、ccnest は `BUSY_MARKERS` で Busy と読む（判定は正しい）。

`background-marker.ps1` は「スピナー行（経過秒つき）が無い＝返答が終わった」と見ていたので 2 か所で外れた:

- Busy の画面に経過秒つきの行が無く、表示用の `.Trim()` が null で落ちた
- 「スピナー行は消えたが `esc to interrupt` は残っている」瞬間を「返答が終わった」と読み、その時点の判定（Busy）を Background と比べて FAIL

ccnest 側の判定は Busy → Background → NeedsAttention と正しく移っていた（2 秒ごとの trace を全部控えて確認）。スクリプトだけ直した。

PowerShell の変数は大文字小文字を区別しない: 直す途中で足した `$spin` が既存の `$SPIN`（正規表現）を上書きし、後ろの待ちが全部外れた。

### 確認

- `cargo test`: 全 442 件（status.rs 63 件。新しい 7 件のうち 5 件が実装前に赤）
- `scripts/e2e/idle-compaction-waiting.ps1`: PASS（待ちの行＋子の行＋お知らせ → Background／お知らせの下に次のターン → NeedsAttention）
- `scripts/e2e/background-marker.ps1`（なし／`-Agent`／`-Decision -SleepSec 150`）: 3 本とも PASS（claude v2.1.327・sonnet）

### 残る制限

- テストと E2E の画面は**スクショからの書き起こし**（本物は workflow を動かしたまま 1 時間ほど放置しないと出ない）。0 桁目・字下げの形が実物と違っていたら効かない → 次に同じ場面で 🟨 だったら `CCNEST_STATUS_TRACE` で実物を取る
- 放置中のまとめ以外のお知らせが待ちの行の下に 0 桁目から出たら、また 🟨（`IDLE_COMPACTION_NOTICES` に足す）
- フッターの下の一覧（`◯ <名前> … 8/9 · 2h05m`）は今回も判定に使っていない

---

## 2026-11-15 — 判断待ちがあるときは、裏で動いていても 🟨（v0.1.42）

ブランチ: `feature/decision-wait-attention`

### 背景

ゆうさんのスクショ（2026-11-15・2 枚目）: 裏でシェル 2 つとエージェントが動いているタブで、返答の最後が

```
▼ ゆうさんの判断待ち
・マーク: A〜F のどれにするか
・文字: 1／2／3 のどれにするか
```

なのに「裏で実行中」の色だった。「ゆうさんの判断待ちがあるときは、オレンジアイコンが良い」。1 枚目のスクショ（`・今はなし`）は裏で実行中のままでよい。

質問文言（"Would you like …"）を探す方式は誤検知が多くて v0.1.31 でやめている。今回は文言ではなく、レイナの報告の型（最後に「ゆうさんの判断待ち」の節・無ければ「今はなし」）を目印にする。

### 判定

`asks_for_decision`（会話の部分＝入力欄の上枠より前、にある**最後の**「判断待ち」の見出しを見る）:

- 見出し: 30 文字以内の行が `判断待ち`（＋コロン）で終わる。箇条書きの行（`・ロゴの反映はゆうさんの判断待ち`）は見出しではない
- 見出しのすぐ下の行（最初の項目）が「なし」の類（`なし`／`無し`／`ありません`／`None`、前に `今は`・`今のところ`・`特に` など）→ 偽。長い「今はなし（…）」が折り返して 2 行になっても、見るのは 1 行目だけ
- 見出しのすぐ下が空行（中身が無い）→ 偽
- 見出しより後ろにユーザーの発話（`❯ …`）がある → 偽（もう答えている）
- それ以外 → 真

`detect_status`: スピナー行 → Busy／（札 または 待ちの行）かつ 判断待ちでない → Background／それ以外 → NeedsAttention。返答中（Busy）は判断待ちの節が画面に残っていても Busy。

### 変更点

| ファイル | 内容 |
|---|---|
| `src/pane/status.rs` ver1.9 | `asks_for_decision`・`is_decision_heading`・`is_none_item`・`DECISION_*`・`BULLETS`。会話の部分の切り出しを `transcript` にして `is_waiting_for_background` と共用。`screen_text`（画面の各行を改行でつなぎ、行末の空白と末尾の空行を落とす）|
| `src/app.rs` ver0.16 | 判定に渡す画面の文字を `Screen::contents()` から `screen_text(Screen::rows(…))` に（下の「行のつながり」）。`CCNEST_STATUS_TRACE` に書く文字も同じもの |
| `scripts/e2e/background-marker.ps1` | `-Decision`（返答の文面は `reply1.txt`／`reply2.txt` から読ませる＝日本語をキー入力で送らない）|
| `README.md`・`Cargo.toml`／`Cargo.lock` | 説明・0.1.42 |

### 行のつながり（実機 E2E で見つけた食い違い）

最初の実装は単体テストが通ったのに、実機（`-Decision`）では Background のままだった。原因は vt100 の `Screen::contents()`: 最終列まで埋まった行（wrapped）のあとに改行を入れない。Claude Code が見出しの行を空白で最終列まで埋めて書いたとき、

```
● ▼ ゆうさんの判断待ち（空白 78 個）・マーク: A か B のどれにするか
```

と 1 行になり、見出しとして読めなかった（同じ実行の 2 つ目の返答は普通に 2 行だった＝つながるかどうかは書かれ方しだい）。v0.1.36 で見つけた「罫線とプロンプトがつながる」（`────…────❯ `）も同じ仕組み。

→ 判定に渡す文字を、行ごとに取って改行でつなぐ形（`Screen::rows` → `screen_text`）に変えた。行の区切りが必ず残る。罫線がつながった形のテストは、頑丈さの確認として残してある。

### 残る制限

- 「判断待ち」の節を使わない返答（文章だけの質問）は今までどおり 🟢 のまま
- 見出しが画面の外（スクロールで上に流れた）だと見えない。節は返答の最後に置くので、ふつうは入力欄のすぐ上にある
- 見出しの言葉は `判断待ち` だけ（`DECISION_HEADINGS`）。型の言い回しを変えるときはここに足す

---

## 2026-11-15 — タブ名を短く・何の話か分かる名前に（v0.1.41）

ブランチ: `feature/short-tab-title`

### 背景

ゆうさんの要望（2026-11-15）「タブの文字短くできる？」「『続きから再開』とかのタイトルになってるから何のことか不明」。

- タブは `N:<名前>` を 20 セルで切っていて、5 枚で画面の 7 割を使っていた
- `resume-p1-affilia-features`（Affilia の P1 の続き）のタブ名が「続きから再開」になっていた。Haiku への入力に「最後の依頼: 続きから再開して」を添えていて、内容の無い依頼文に引っぱられて対象（Affilia P1）が落ちていた

### 変更点

| ファイル | 内容 |
|---|---|
| `src/claude/jp_title.rs` ver0.2 | `SYSTEM_PROMPT` を作り直し: 目安は全角 6 文字（以前は 8）・対象（製品名・固有名詞）を必ず入れる・「再開」「続き」「修正」「確認」など動作だけの名前を禁止・「続きから」「進めて」「まだだめ」のような内容の無い依頼は無視・長いカタカナ語は言い換え。`PROMPT_VERSION`（`p2`）を保存キーの末尾に足し、古い文面で作った名前を作り直させる |
| `src/ui/mod.rs` ver0.20 | `TAB_LABEL_MAX` 20 → 16 セル（`NN:` ＋ 全角 6 文字が切れない幅）|
| `scripts/dev/try_title_prompt.py` | ソースの `SYSTEM_PROMPT` を読み、本体と同じ呼び方（`claude -p --model haiku`・設定やツール無し）でサンプル 12 件を言い換えて幅を出す |
| `scripts/e2e/background-marker.ps1` | `-Agent` でエージェントにさせる仕事を `ping -n <秒> 127.0.0.1` に（`sleep 60` も `Start-Sleep` も、フォアグラウンドの「待つだけのコマンド」としてツールに止められ、エージェントが 4 秒で終わっていた）。待ち中のスクショを判定の直後に撮る。`-Model`（既定 `sonnet`）を `ANTHROPIC_MODEL` で渡す＝使い捨ての claude が本人の既定モデル（Fable）の週の枠を 1 回で約 1% 使っていたため |
| `README.md`・`Cargo.toml`／`Cargo.lock` | 説明・0.1.41 |

### プロンプトの試行（Haiku・同じ 12 件）

| 話題 / 最後の依頼 | 旧プロンプト相当 | 新プロンプト |
|---|---|---|
| `resume-p1-affilia-features` / 続きから再開して | 続きから再開（実物）| Affilia P1 |
| `namegear-dns-change` | ネームギア DNS変更（実物）| ネームギアDNS |
| `move-business-payments-to-gmo` | 決済の移行を GMO …（実物・20 セルで切れ）| 決済GMO移行 |
| `fix-login-redirect-loop` / まだだめです | — | ログイン転送ループ |
| `ccnest-background-agent-blue-marker` / 続き | — | ccnest青マーカー |
| `continue-work` / 続きから再開 | — | 作業の続き（対象が無い話題は訳すだけ）|

字数の指定だけ（「全角 6 文字以内」）では Haiku は守らない（「ログインリダイレクトループ修正」= 30 セルが返った）。収まる例と言い換えの例を書くと 10〜18 セルに収まる。

### 残る制限

- Haiku の出力なので毎回同じとは限らず、18 セル（全角 9 文字）程度は返ることがある。はみ出した分はタブ側が 16 セルで「…」にする
- 古い版の ccnest の窓が開いたままだと、その窓が `jp-titles.json` を自分の内容で書き戻し、新しい名前が消えることがある（次に開いたとき作り直すだけ）
- `/rename` で付けた名前と、日本語の ai-title はそのまま（言い換えない）

---

## 2026-11-15 — 裏で実行中のマーカーを 🔵 → 🟢（v0.1.40）

ブランチ: `feature/background-marker-green`

### 背景

v0.1.39 を入れた直後のゆうさんの指示「やっぱり、青の判定時も緑アイコンにして欲しい」。v0.1.36 で「🟢 に混ぜず別マーカー 🔵」と決めていたのを改め、マーカーは **🟢 実行中（裏で実行中も含む）／🟨 対応が必要** の 2 つに戻す。

### 変更点

| ファイル | 内容 |
|---|---|
| `src/pane/status.rs` ver1.8 | `status_marker(Background)` を 🔵 → 🟢。判定（`ClaudeStatus::Background`・`has_background_work`・`is_waiting_for_background`）と畳み込みの順位はそのまま＝また分けるときは絵文字 1 か所 |
| `src/sidebar/panelist.rs` ver0.6 | サイドバーの行頭も 🟢（`status_marker` に追従）|
| `README.md`・`scripts/e2e/background-marker.ps1` | 説明を 🟢 に |
| `Cargo.toml`／`Cargo.lock` | 0.1.40 |

### 確認

- `cargo test`
- `scripts/e2e/background-marker.ps1 -Agent`: 判定は Background のまま、スクショのタブは 🟢

---

## 2026-11-15 — 裏のエージェント待ちのタブも 🔵（v0.1.39）

ブランチ: `feature/background-agent-wait-marker`

### 背景

ゆうさんのスクショ（2026-11-15）: 返答が `✻ Waiting for 1 background agent to finish` で終わり、裏のエージェント 1 つを待っているタブが 🟨 のままだった。「この画面でも青アイコンになってほしい」。

v0.1.36 の 🔵 はフッターの札（`1 shell`・`1 local agent` など）だけを見ていた。裏のエージェントは札を出さず、フッターの下の一覧（`● main`／`◯ general-purpose … 2s · ↓ 48.6k tokens`）に出る。

### 判定

- 入力欄の上枠より前の、最後の空でない行が `[記号 ]Waiting for <n> background agent(s) [and <n> dynamic workflow(s)] to finish` と完全に一致したら Background（🔵）
- 文言は Claude Code v2.1.325 の本体で確認。ターン終了の行（`✻ Worked for 9s · done 10:09` と同じ場所）の差し替えで、会話に残る文字
- 古い行に当たらない理由: エージェントが終わると通知で Claude が次のターンを始め、行の下に新しい内容が足される（実物でも、完了後の画面の上に古い待ちの行が残っていた）
- 入力欄（上枠と下枠の罫線 2 本）が無い画面は見ない（許可ダイアログは 🟨）

### 変更点

| ファイル | 内容 |
|---|---|
| `src/pane/status.rs` ver1.7 | `is_waiting_for_background`・`is_waiting_line`・`WAITING_NOUNS`。罫線探しを `last_rule`（3 個以上並んだ最後の所の開始・終了位置）に切り出して `has_background_work` と共用。`strip_leading_glyph` を切り出し、`is_count_and_noun` は名詞の表を引数に取る。`detect_status` はスピナー行 → Busy／札 **または** 待ちの行 → Background／それ以外 → NeedsAttention |
| `scripts/e2e/background-marker.ps1` | `-Agent` スイッチ（裏のエージェントで同じ 4 場面）。完了待ちは、経過秒の無いスピナー行（`* Tinkering…`）も待ち、同じ条件が 6 秒あけて 2 回続いたら落ち着いたとみなす。シェル版の `'\b1 shell\b'` に紛れていた制御文字（0x08）を正規表現の `\b` に直した |
| `README.md` | 🔵 の説明に待ちの行を追記・ver0.1.39 |
| `Cargo.toml`／`Cargo.lock` | 0.1.39 |

### 確認

- `cargo test`: status.rs の新旧テスト（実物 2 画面を含む）
- `scripts/e2e/background-marker.ps1 -Agent`: PASS。入力待ち NeedsAttention（🟨）→ 返答中 Busy（🟢）→ 返答が終わって待ちの行 Background（🔵）→ エージェントが終わって NeedsAttention（🟨・古い待ちの行は画面に残っている）。スクショで 🔵 を目視

### 残る制限

- フッターの下の一覧は判定に使っていない（終わったエージェントの行がどう残るかを確かめていない）
- Claude Code の完了行の表示（showTurnDuration）を切っていると待ちの行が出ず、🟨 のまま
- 裏のエージェントを手で止めた直後は、次の発話まで待ちの行が最後に残り 🔵 のまま
- 返答の出だしのスピナー行は経過秒が付く前（`* Tinkering…`）があり、その 1〜2 秒は Busy にならない（以前から）

---

## 2026-11-15 — 引いているタブを浮かせる（v0.1.38）

ブランチ: `feature/tab-drag-float`

### 背景

v0.1.37 でタブをドラッグで並べ替えられるようにした直後の、ゆうさんの要望「もうちょっとアニメーション追加できる？ドラッグしてるときの」「フローティングのアニメーションかな」。v0.1.37 は、ポインタが隣のタブに入った瞬間に位置がぱっと入れ替わるだけだった。

### 動き

- **浮く**: 押した桁から 1 桁でも動くと、引いているタブが定位置を離れてポインタの下についてくる（ほかのタブの上に重ねて描く。定位置は空けたまま）。クリックだけでは浮かない
- **すべる**: 隣を越えると、越えられたタブが空いた定位置へすべる（140 ms・ease-out・1 桁ずつ）
- **収まる**: 離すと、浮いていた位置から定位置へすべって収まる
- 浮いたタブは、見えているタブの帯（先頭タブの左端〜末尾タブの右端）から出ない
- `CCNEST_TAB_ANIM=off`（または `0`）で無効。v0.1.37 と同じ、その場での入れ替えになる

### 変更点

| ファイル | 内容 |
|---|---|
| `src/app.rs` ver0.15 | `tab_drag` を `TabDrag`（位置・押した桁・タブ内のつかんだ位置・今のポインタの桁・浮いているか）に。`Tab::slide: Option<TabSlide>`（定位置からのずれが 140 ms で 0 へ）。`slide_displaced`／`settle_tab`／`has_tab_slides`／`expire_tab_slides`。純粋関数 `slide_offset`（3 乗の ease-out）・`displaced_after_move`・`float_in_strip`。`tab_anim_enabled` |
| `src/event.rs` ver0.21 | Drag で `pointer_x` を更新し、押した桁から動いたら `floating`。`move_tab` のあと `slide_displaced`。Up で `float_in_strip` の位置から `settle_tab`。イベントループは、すべりの途中のタブがあるあいだだけ約 16 ms ごとに描き直す |
| `src/ui/mod.rs` ver0.19 | タブバーを 1 行の Paragraph ではなく、タブ 1 枚ずつ描く（`render_tab_items`／`put_tab_label`）。定位置 + すべりのずれに描き、浮いたタブは最後に重ねる |
| `src/ui/theme.rs` ver0.7 | `tab_floating` |
| `scripts/e2e/drag-reorder-tab.ps1` | 押したまま読む `hold`／`more`／`release`、`-Wt`（Windows Terminal でスクショ）、`-NoAnim` |

### 決めたこと

- **当たり判定は定位置のまま**: `tab_rects` は並び順どおりの定位置を記録し、アニメーション中の表示位置は使わない。入れ替えの判定 `tab_drop_target` も v0.1.37 のまま。見た目だけを足したので、往復しない条件は崩れない
- **仕組みは 1 つ**: 「定位置からのずれが時間で 0 へ近づく」だけ。押しのけられたタブも、離して収まるタブも同じ `TabSlide`。ずれは相対値なので、タブの定位置が変わっても足し引きで続けられる（すべりの途中でまた押しのけられたら、今いる所から続ける）
- **状態は `Tab` に持たせる**: タブに id が無いので、並べ替えでタブと一緒に動く `Tab::slide` にした
- **描画と離したときで同じ計算**: 浮いたタブの桁は純粋関数 `float_in_strip` 1 つで決め、描画と「離したときの収まり始め」が同じ値を使う
- **浮いたタブの色は前面のタブと同じ白帯**: 最初はオレンジの帯にしたが、実機のスクショで状態マーカー 🟨 が背景に溶けて見えなかったので白帯に戻した。色のパターンを増やさない（2026-11-08 のゆうさんの決定）にも合う

### はまった所

- **重ねると絵文字が割れる**: 浮いたタブの左端が、下のタブの絵文字（2 桁）の 2 桁目に当たると、ratatui の差分は 2 桁目のセルを飛ばすので、重ねたラベルの 1 桁目が出ない。重ねる前に、左隣のセルが 2 桁の文字なら空白に戻す（`put_tab_label`・テスト `tab_items_overlay_blanks_a_split_wide_char`）
- **E2E の桁の数え間違い**: `bravo` の終わりを名前 5 文字ぶんで数えていて、越えたつもりが越えていなかった（ccnest 側の不具合ではない）。cc のタブの位置から数え直した
- conhost は `…` を全角として描くので、conhost 越しに読んだタブバーは `…` のあとが 1 桁ずれる（v0.1.37 の E2E でも同じ）。Windows Terminal のスクショではずれない

### 検証

- `cargo test`: 単体 403 件（今回の追加 8 件）
- 実機 E2E `scripts/e2e/drag-reorder-tab.ps1`（3 通りとも PASS）
  - conhost: E（押したまま 6 桁右 → `:alpha` の桁が 5 → 11・並びは動かない → 離すと 5 に戻る・`move_tab` なし）＋ v0.1.37 の A〜D
  - `-NoAnim`: 押したまま引いても桁は 5 のまま（浮かない）。A〜D は同じ結果
  - `-Wt`: Windows Terminal の窓で、浮いた直後／隣を越えた後／離した後の 3 枚を PrintWindow で撮って目で確認

---

## 2026-11-15 — タブをドラッグで並べ替える（v0.1.37）

ブランチ: `feature/tab-drag-reorder`

### 背景

ゆうさんの要望（2026-11-15）「ccnest のタブってドラッグで順番変えるようにできる？」。タブの並びは開いた順のままで、変えるには閉じて開き直すしかなかった。

左ボタンの Down／Drag／Up はテキスト選択用にすでに届いていて、タブの当たり判定（`tab_rects`）もある。タブの実体は `App.tabs: Vec<Tab>` と `active_tab: usize` だけで、並びを変えても壊れる参照が無い（ペインは `PaneId` で引く・タブ番号は描くときに振り直す）。足りなかったのは、タブバーでの Drag を拾って入れ替える処理だけ。

### 仕様

- タブを左ボタンで押す → 今までどおりそのタブに切り替わる。そのまま左右に引くと、引いている最中にタブがついてくる（ブラウザと同じ。ドロップ位置の印は出さない）。離すと確定
- 引いているタブは常に前面のタブ（色で分かる）
- 見るのはポインタの横位置だけ。ペインの上まで下がっても並べ替えは続く
- 見えているタブの左端より左／右端より右まで引くと、見えている範囲の先頭／末尾へ
- リネーム中は始めない
- 対象外: 画面の右に収まらず描かれていないタブへは引けない（タブバーにスクロールが無い）

### 変更点

| ファイル | 内容 |
|---|---|
| `src/app.rs` ver0.14 | `tab_drag: Option<usize>`（引いているタブの今の位置）・`move_tab(from, to)`・純粋関数 `move_in_vec`／`active_after_move`（前面のタブは同じタブを指し続ける）。`remove_tab`／`reopen_closed_tab` は位置がずれるので `tab_drag` を消す |
| `src/event.rs` ver0.20 | タブ上の Down(Left) で `tab_drag` を立てる。立っている間の Drag(Left) は `try_forward_mouse` より前で取り、純粋関数 `tab_drop_target` が動かす先を決める。動かしたら `tab_rects.clear()`。Up(Left) で終わり。`CCNEST_INPUT_TRACE` に `move_tab from=A to=B` |
| `scripts/e2e/drag-reorder-tab.ps1` | 新規。使い捨て conhost に `WriteConsoleInputW` でマウスを入れる |
| `README.md`・`Cargo.toml` | キー表と Tabs 節・0.1.37 |

### 動かす条件（`tab_drop_target`）

2 つとも満たしたときだけ動かす。

1. ポインタが動かす先のタブに入っている（自分の上・区切りの上では動かさない）
2. 動かしたあと、引いているタブがポインタの下に来る

式にすると、右へは `mx >= x_j + max(0, w_j - w)`、左へは `mx < x_j + min(w_j, w)`（`w` は引いているタブの幅）。

- 1 だけだと: 狭いタブを広いタブの向こうへ引いたとき、入れ替えた直後もポインタが広いタブの上に残り、次の Drag で元へ戻る（往復してちらつく）
- 2 だけだと: 広いタブの真ん中を押しただけで、両隣の狭いタブに対して条件が成り立ち、動かしていないのに入れ替わる（設計中に気づいてテスト `tab_drop_target_wide_over_narrow_does_not_oscillate` にした）

### 検証

- `cargo test`: 単体 395 件（うち今回の追加 9 件）
- 実機 E2E `scripts/e2e/drag-reorder-tab.ps1`: 幅の違う 3 タブ（alpha／bravo-long-tab-name／cc）で 4 場面
  - A. alpha を 1 桁ずつ右端まで引く → bravo, cc, alpha。`move_tab` は `from=0 to=1`／`from=1 to=2` の 2 行だけ（往復なし）
  - B. alpha を 1 回の Drag で左端まで → alpha, bravo, cc。`from=2 to=0`
  - C. bravo を押してペインの行（6 行目）まで下げ、その行のまま右端まで → alpha, cc, bravo
  - D. クリックだけ → 並びは変わらない・`move_tab` なし・押したタブが前面
- 前面のタブは、タブバーのセル属性が 1 枚だけ違うことで確かめた

---

## 2026-11-14 — 裏で実行中のタブに 🔵（v0.1.36）

ブランチ: `feature/background-marker`

### 背景

返答が終わるとスピナー行（`… (2m 24s`）が消えるので、裏でシェル（レンダーなど）やエージェントが動いていてもタブは 🟨（対応が必要）になっていた。実際には何もしなくてよい（終われば Claude に通知が届いて自分で続きを始める）ので、🟨 の意味が薄まっていた。

ゆうさんの決定（2026-11-14）: 🟢 に混ぜず **🔵 の別マーカー**にする。裏に dev サーバーを置いたままのタブが「実行中」と見分けられなくなるため。マーカーは 🟢 実行中／🔵 裏で実行中／🟨 対応が必要 の 3 つ。

### 調べたこと（Claude Code v2.1.325 の本体）

- 裏で動いているものは、入力欄の下のフッターに札で出る: `  ⏵⏵ bypass permissions on · 1 shell · ← 8 agents          /rc`
- 札の文言は本体の 1 つの関数が作る: `1 shell`／`N shells`、`1 monitor`、`1 shell, 1 monitor`、`1 local agent`、`1 team`、`1 background dynamic workflow`、`1 MCP task`、`<記号> 1 cloud session`、`<記号> 1 remote dynamic workflow`、種類が混ざると `N background tasks`
- 完了行 `✻ Sautéed for 3s · done 18:08 · 1 shell still running` にも同じ文言が出るが、こちらは会話に残る文字。判定には使わない
- `← 8 agents` は札ではない（エージェント一覧への案内）

### 変更点

| ファイル | 内容 |
|---|---|
| `src/pane/status.rs` ver1.6 | `ClaudeStatus::Background`・`has_background_work`（最後の罫線 `─`×3 以上より後ろ＝フッターを ` · ` と空白 2 個以上で区切り、1 つが札の文言と完全一致）・`detect_status` はスピナー行 → Busy／札 → Background／どちらも無い → NeedsAttention・`aggregate_status` は NeedsAttention > Busy > Background > Idle・`status_marker` に 🔵 |
| `src/app.rs` ver0.13 | 開発用 `CCNEST_STATUS_TRACE=<path>`: 2 秒 tick ごとに、Claude ペインの判定結果と判定に使った画面の文字を書く |
| `src/sidebar/panelist.rs` ver0.5・`src/ui/mod.rs` ver0.18 | 表示は `status_marker` に追従（コードはコメントとテストだけ） |
| `scripts/e2e/background-marker.ps1` | 新規。WT の新しい窓に使い捨て ccnest → 本物の claude に裏で sleep を走らせる → 4 場面の判定とスクショ |

🔵 にしないもの: `1 Artifact comment monitor`（アーティファクト公開後ずっと出る見張り）、`dreaming`／`saving memories`／`memory import`／`auto-mode scan`（本体の後片付け）。

### はまった所

- **罫線の行で切れない**: vt100 の `contents()` は幅いっぱいの行を次の行と改行なしでつなぐことがある（実測 `────…────❯ `）。「罫線だけの行」を探すと外れるので、最後の `─` の位置で切る
- **テスト文字列は実物から**: v0.1.31〜33 は conhost 越しに読んだ（空白が潰れた）文字列でテストを書いて 3 回外した。今回は `CCNEST_STATUS_TRACE` で vt100 の文字をそのまま取り、`REAL_BACKGROUND_SCREEN`／`REAL_DONE_SCREEN` としてテストに入れた
- **WT は環境変数を引き継がないことがある**: E2E は窓の中で `run.cmd` を走らせて環境変数を決める。既定は plan モードで裏のコマンドを走らせないので `CCNEST_CLAUDE_PERMISSION_MODE=off`
- **PrintWindow が真っ黒（約 2 KB）を返すことがある**: 窓が最小化されたとき。`ShowWindow(SW_SHOWNOACTIVATE)` で戻して撮り直す

### 確認

- `cargo fmt --all`・`cargo clippy --all-targets -- -D warnings`・`cargo test --all`（lib 387 件）
- `scripts/e2e/background-marker.ps1`: PASS。入力待ち NeedsAttention（🟨）→ 返答中 Busy（🟢）→ 返答が終わって `1 shell` の札 Background（🔵）→ 裏の sleep が終わって NeedsAttention（🟨）。スクショで 🔵 と 🟨 を目視

### 残る制限

- 裏が動いている間に Claude が文章で質問して返答を終えた場合も 🔵（画面からは区別できない）。許可ダイアログは入力欄ごとフッターが消えるので 🟨
- ペインが狭くてフッターの札が切れると 🟨（今までどおりの側に倒れる）
- 札の文言が Claude Code の版で変わると 🟨 に戻る。そのときは `BACKGROUND_NOUNS` に足す

---

## 2026-11-14 — npm（ccnest-cli）の公開を Trusted Publishing（OIDC）に切り替え

ブランチ: `claude/npm-trusted-publishing`（11/11 に別セッションが作成）→ `fix/npm-trusted-publishing` として main にマージ

### 背景

npm の `ccnest-cli` が 0.1.3（2026-04-27）のまま止まっていた。GitHub の secret `NPM_TOKEN`（2026-04-26 登録）が期限切れで、v0.1.22／24／30／35 のタグ push は 4 回とも `publish-npm` だけ `E404 Not Found - PUT https://registry.npmjs.org/ccnest-cli` で落ちていた（npm は認証失敗を 404 で返す）。公式サイトの導入手順は `npm install -g ccnest-cli` なので、そこから入れた人には 7 か月前の版が入っていた。

トークンを作り直してもまた期限で切れる。npm 側も「2FA を迂回するトークンは制限していく」と告知しているので、トークンをやめて OIDC にした。

### 変更点（`.github/workflows/release.yml` だけ。Rust のコードと version は変えていない）

| 箇所 | 内容 |
|---|---|
| `publish-npm` の権限 | `permissions: id-token: write`・`contents: read` を追加。`NODE_AUTH_TOKEN: ${{ secrets.NPM_TOKEN }}` を削除 |
| Node | 20 → 24。続けて `npm install -g npm@latest`（Trusted Publishing は npm 11.5.1 以上・Node 22.14 以上が要る） |
| 入力 `npm_publish_tag` | `workflow_dispatch` に追加。Release がすでにあるタグを指定すると、ビルドせず npm だけ出し直す。失敗した run の再実行はタグ時点の古い workflow で動くので、main の workflow から出し直す道が要った |
| `publish-npm` の条件 | タグ push で `checksums` が成功、または `npm_publish_tag` 指定の手動実行（`!cancelled() && (…)`） |
| checkout | `RELEASE_TAG`（入力のタグ、無ければ push されたタグ）を checkout するので、`npm/` の中身はそのタグのもの |
| Release の確認 | publish の前に `releases/download/<tag>/` の `ccnest-windows-x64.exe` と `checksums.txt` があるか確かめる（postinstall が同じ版の Release から exe を落とすため。Release の無い版を npm に出さない） |
| `build` | `npm_publish_tag` 指定のときは回さない |

### npm 側の設定（npmjs.com → ccnest-cli → Settings → Trusted Publisher）

- Publisher: GitHub Actions ／ `mitama987` / `ccnest` ／ Workflow filename: `release.yml` ／ Environment: なし
- Allowed actions: `npm publish` を許可（`npm stage publish` は常に許可）。`npm dist-tag` は不許可
- この接続の必須項目はあとから変えられない（変えるときは消して作り直す）
- 登録にはアカウントの 2 段階認証が要る（このとき有効にした）

### 使い方

- ふだん: これまでどおり `vX.Y.Z` のタグを push すれば、Release と npm の両方が出る
- 既存タグを npm にだけ出し直す: `gh workflow run release.yml -R mitama987/ccnest --ref main -f npm_publish_tag=vX.Y.Z`

### 確認

- 登録前の試し実行（run 43570426250）: Release の確認・`npm version 0.1.35` までは通り、publish だけ E404（未登録なので想定どおり）
- 登録後（run 43571389832）: success。`+ ccnest-cli@0.1.35`、provenance 付き（sigstore logIndex 3872792419）。node v24.22.2・npm 12.2.2
- レジストリへの反映は publish の約 1 分半後（直後の `npm view` はまだ 0.1.3 を返す。「Your package is being processed」と出る）
- `npm view ccnest-cli version` → `0.1.35`
- 実際に入れて確認（PATH の `ccnest` には触らず、一時フォルダへ `npm install ccnest-cli@latest --prefix <一時フォルダ>`）: `Downloading ccnest v0.1.35 for win32-x64...` → `Checksum verified.` → `ccnest v0.1.35 installed.`。落ちてきた `bin/ccnest.exe` は 5,979,648 バイトで、SHA-256 `c013bd11…23ed8` が Release の `ccnest-windows-x64.exe.sha256` と一致

### 残り

- タグ push からの自動公開（`build` → `checksums` → `publish-npm` の順）は、次のタグ（v0.1.36 以降）で初めて通る。今回確かめたのは手動の出し直しの道
- secret `NPM_TOKEN` は使わなくなったので、同日に削除した（`gh secret delete NPM_TOKEN`。リポジトリの secret は 0 件）

---

## 2026-11-11 — 動いている窓にタブを足す `ccnest --add`（v0.1.35）

ブランチ: `feature/add-tab-remote`

### 背景

ゆうさん「対応必要な 4 本のセッションをこの ccnest 内で新タブで追加できたりする？」。v0.1.34 までの `--resume` は起動時にしか読まず、動いている窓へ外から「このセッションを開いて」を届ける口が無かった（Ctrl+T → `/resume` を人が打つしかない）。レイナ（タブの中の Claude）が自分でタブを足せるようにする。

### 仕組み

パイプやソケットは使わず、依頼ファイルの受け渡し。既存の「`pending_resumes` を 2 秒 tick で 1 タブずつ開く」流れに積むだけなので、スレッドも依存も増えない。

1. 窓側は起動時に `%APPDATA%\ccnest\requests\<自分の pid>\` を作る（ついでに、動いていない pid のフォルダを消す）。App と一緒に drop されて消える
2. 送る側 `ccnest --add [--to <pid>] --resume <uuid>[=<タブ名>]...` は raw mode に入らず、依頼を `.json.tmp` → rename で置き、`.done` を最大 10 秒待つ
3. 窓側は 2 秒 tick で `*.json` を拾い、検査して `pending_resumes` に積み、結果を `.done` に書く
4. 宛先は `--to <pid>` → 環境変数 `CCNEST_PID`。ccnest がペインの子へ `CCNEST_PID=<自分の pid>` を渡すので、タブの中から打てば「この窓」に届く
5. 開かずに理由を返すもの: その窓ですでに開いている／開き待ち（`already_open`）、その窓のフォルダに会話ログが無い（`no_session_log`＝開いてもすぐ終わる）
6. 終了コード: 頼んだセッションがすべてその窓のタブにある（開いた／開いていた）なら 0、それ以外は 1

### 変更点

| ファイル | 内容 |
|---|---|
| src/remote.rs | 新規。`Inbox`（pid ごとの依頼フォルダ・起動時に死んだ pid を片付け・Drop で削除）、`take_requests`／`plan_requests`／`write_reply`（窓側）、`resolve_target`／`send`／`format_reply`（送る側）、`pid_alive`（Windows は OpenProcess＋WaitForSingleObject）。テスト 19 件 |
| src/cli.rs | `Cli.add`・`Cli.to`、`--add`／`--to <pid>` の解析（`--add` で `--resume` 0 件・フォルダ指定・`--to` だけ、はエラー）。`ResumeSpec` に Serialize／Deserialize。テスト 3 件 |
| src/main.rs | `cli.add` なら raw mode の前に `run_add` → 結果表示 → 終了コード |
| src/app.rs | `App.inbox`、`accept_remote_requests()`（シェルに切り戻したペインは「開いている」に数えない） |
| src/event.rs | 2 秒 tick で `spawn_next_resume()` の前に `accept_remote_requests()` |
| src/claude/launcher.rs | `apply_env` が `CCNEST_PID` を自分の pid で上書き。テスト 1 件 |
| scripts/e2e/add-tab.ps1 | 新規。使い捨て ccnest（conhost・偽 claude）へ別プロセスの `ccnest --add` を送る |
| README.md / Cargo.toml | 「Add tabs to a running window」の節・0.1.35 |

### 確認

`cargo fmt --all -- --check`・`cargo clippy --all-targets -- -D warnings`・`cargo test`（lib 375 件 PASS・353 → 375）。`scripts/e2e/add-tab.ps1` PASS（18 項目）: 2 本送る → 終了コード 0・偽 claude が `--resume <id>` で 2 つ起動・タブバーに `first-tab` と `追加タブ`・表示中のタブは 1 のまま・3 ペインとも `CCNEST_PID` が窓の pid ／ 同じセッションをもう一度 → 「すでに開いています」で増えない（終了コード 0）／ 会話ログの無いセッション → 「会話ログがありません」で開かない（終了コード 1）／ 動いていない pid 宛て → 1 秒でエラー（終了コード 1）／ 依頼フォルダは空に戻る。

### 知っておくこと

- **動いている窓は旧 exe のまま**。この機能は v0.1.35 で起動した窓にしか届かない（旧版の窓には依頼フォルダが無く、送る側はすぐエラーになる）
- タブ名（`=<タブ名>`）は、Claude がタスク名（`/rename`・日本語タブ名・端末タイトル・最後の発話）を出すまでの表示。起動時の `--resume` と同じ
- セッションは窓の起動フォルダで再開する。別フォルダ（別リポジトリ）のセッションは `no_session_log` で断る
- 別の ccnest やターミナルで開いているセッションは検出しない（開くとそのタブがすぐ終わるだけで、会話は壊れない）
- E2E の偽 claude は `title claude` を出す（cmd 既定のタイトル `C:\WINDOWS\system32\cmd.exe` はタスク名として扱われ、タブ名を上書きするため）

---

## 2026-11-09 — 実行中判定がスピナー行を拾えていなかった修正（v0.1.34）

ブランチ: `fix/spinner-timer-minutes`

### 背景

ゆうさん「ccnest で CC が実行中も結局オレンジ四角なんだが」「そもそも、最初の 60 秒も緑になってないが」。スクショのスピナー行は `✢ Metamorphosing… (2m 24s · ↓ 4.4k tokens · thinking with high effort)`。v0.1.31 の `has_spinner_timer` は `…(` が直結し、かつ経過時間が秒だけ（`<n>s`）の形しか見ていなかった。実物は `…` と `(` の間に空白があり、60 秒を超えると `2m 24s`、1 時間超は `1h 2m 3s` になるので、一度も Busy にならず全タブ 🟨 のままだった（v0.1.31 の単体テストは conhost 読み取りで空白が落ちた文字列を正としていた）。Claude Code は昨日と同じ 2.1.319。

### 変更点

| ファイル | 内容 |
|---|---|
| src/pane/status.rs | `has_spinner_timer`: `…` の後ろの空白を読み飛ばして `(`、続く `elapsed_time_prefix`（`<n>h `? `<n>m `? `<n>s` → ` ` か `)`）。テスト `spinner_timer_with_minutes_and_space_is_busy` 追加・不一致側に `Worked for 2m 24s` / `…(2m)` / `…(2m24s)` 等を追加 |
| scripts/e2e/status-marker.ps1 | `$SPIN` を `… *\((\d+h )?(\d+m )?\d+s( \|\))` に・コメント |
| scripts/e2e/status-marker-wt.ps1 | 新規。使い捨て ccnest を WT の新しい窓で起こし、入力待ち／実行中／終了後の 3 枚を PrintWindow で撮る（conhost では絵文字が読めないため・隠れていても撮れる・起動フォルダは信頼済みリポ配下 target/） |
| README.md / Cargo.toml | 🟢 の説明に実物の例・0.1.34 |

### 確認

`cargo test` 353 件 PASS・`status-marker.ps1` PASS・`status-marker-wt.ps1` のスクショで実行中 🟢（`✶ Spelunking… (7s · ↓ 363 tokens · thought for 3s)`）→ 終了後 🟨 を目視。ConPTY（WT）経由の画面では `…` と `(` の間の空白がそのまま見え、conhost 直では `…(3s` と潰れる（conhost が `…` を全角扱い）＝ v0.1.31 のテスト文字列はこの潰れた形を写していた。

---

## 2026-11-09 — 「対応が必要」のマーカーを 🟨 に戻す（v0.1.33）

ブランチ: `fix/attention-marker-yellow`

### 背景

ゆうさん「ccnest の四角のオレンジは前のオレンジの色にして」。v0.1.31 で「対応が必要」を 🟧（U+1F7E7）にしたが、ゆうさんが「オレンジ」と呼んでいたのは v0.1.30 までの 🟨（U+1F7E8・Segoe UI Emoji では橙寄りの黄に見える）。絵文字の色はフォントが決めるので、ccnest 側は絵文字を差し替えるだけ。意味（質問も作業完了も＝実行中でなければ全部）と判定は変えない。幅はどちらも 2 でレイアウト不変。

### 変更点

| ファイル | 内容 |
|---|---|
| src/pane/status.rs | `status_marker`: `NeedsAttention => "🟨"`。テスト `marker_attention_is_yellow_square`・幅テスト |
| src/sidebar/panelist.rs | Panes 行のマーカー期待値を 🟨 に |
| src/ui/mod.rs | `tab_label_marked_width_bound` のマーカーを 🟨 に |
| scripts/e2e/status-marker.ps1 | コメントのみ（判定はセル属性で幅 2 を見るので不変） |
| README.md / Cargo.toml | 説明を 🟨 に・0.1.33 |

---

## 2026-11-08 — Shift+Enter で Claude の入力欄に改行（v0.1.32）

ブランチ: `feature/shift-enter-newline`

### 背景

ゆうさん「Claude Code のフォーム入力欄で Shift+Enter で改行できるようにできますか？」。ccnest は `Shift+Enter`／`Ctrl+Enter` の KEY_EVENT を `ESC CR`（Claude Code が改行として受ける列）に変換する実装を持っていた（README にも記載）。一方 Windows Terminal の settings.json には `shift+enter → sendInput "\u001b\r"`（Claude Code の `/terminal-setup` 相当・素の WT タブで効かせるための設定）が入っており、WT が先に Shift+Enter を横取りして文字列 `ESC CR` を ConPTY に流していた。

**実測**（`scripts/e2e/conpty-input-probe.py`・pywinpty の ConPTY に `CCNEST_INPUT_TRACE=1` の使い捨て ccnest を起こし、入力パイプに文字列を書く）:

| 入力パイプに書いた文字列 | ccnest（crossterm）が受けたイベント |
|---|---|
| `"\x1b\r"` を 1 回の write（WT の sendInput と同じ） | `Key(Enter, Press, ALT)` |
| `"\x1b"` と `"\r"` を別 write | `Key(Esc)` → `Key(Enter)` |
| `"\r"` | `Key(Enter)` |

つまり実運用の経路では ccnest に **Alt+Enter** として届き、`key_to_bytes` が Alt を見ていなかったため素の `\r`（送信）になっていた。

### 変更点

| ファイル | 内容 |
|---|---|
| src/event.rs | `key_to_bytes`: `KeyCode::Enter` で `shift || ctrl` → `shift || ctrl || alt` のとき `ESC CR`。テスト `key_to_bytes_enter_modifiers_insert_newline` |
| scripts/e2e/conpty-input-probe.py | 新規。ConPTY 入力の届き方を実測（`uv run --with pywinpty`） |
| scripts/e2e/shift-enter-newline.ps1 | 新規。使い捨て conhost ＋ 本物の claude に Shift／Alt／Ctrl 付き Enter を注入し、入力欄が 2 行になり送信されないことを確認 |
| README.md / Cargo.toml | キー表に Alt+Enter と WT の注記・ver0.1.32 |

Esc→Enter の 2 キーを束ねる案（計画の手順 2）は、実測で Alt+Enter として届くと分かったので実装していない。WT の `User.SendNewline` は残す（ccnest を使わない WT タブでも Claude Code の Shift+Enter が効く）。

### 検証

- `cargo fmt --all` → `cargo clippy --all-targets -- -D warnings` → `cargo test`
- `cargo test`: 352 passed（新規 `key_to_bytes_enter_modifiers_insert_newline` を含む）・clippy 警告 0
- E2E `scripts/e2e/shift-enter-newline.ps1`: **PASS**。Shift+Enter／Alt+Enter（WT の経路）／Ctrl+Enter のそれぞれで、`abc636` と `def405` のように前後に打った文字が入力欄の別の行に入り、2 秒待ってもスピナー行が出ない（送信されない）。ccnest プロセス before=1 after=1
- 残る未確認: WT の keybinding → ConPTY → ccnest の実運用経路は WT への実キー入力でしか発火しないため、ゆうさんに新しい ccnest 窓で Shift+Enter を 1 回押してもらう

## 2026-11-08 — タブの状態表示を 2 色に（v0.1.31）

ブランチ: `feature/two-color-status`

### 背景

ゆうさんの指摘「色が多すぎて把握できない。実行中＝緑、私の対応が必要＝オレンジの 2 種類でいい。実行してるのにオレンジが多い」。それまでは 4 状態（Busy／Idle／NeedsAttention／DoneUnseen）× 2 表示（タブ先頭の四角 🟩🟨🟪 ＋ タブ名の文字色 緑／黄／マゼンタ）に、フォーカス枠のオレンジが重なっていた。

**「実行中なのにオレンジ」の根本原因（E2E で判明）**: Claude Code 2.1.319 のスピナー行は `✶ Boondoggling…(6s · ↓302 tokens · thought for 1s)` で、v2.1.227 当時の `(esc to interrupt)` が消えている（本体に残る 6 箇所は再試行待ち・remote 送信の通知だけ）。ccnest はこの文言だけで Busy を判定していたので、実行中が一度も 🟩 にならず常に 🟨（黄の四角＝オレンジに見える）だった。質問判定（`Would you like` が本文に残るだけで黄の文字色）も重なっていた。

決定: 「対応が必要」＝ (1) 質問に答える (2) 作業が終了して次の指示か終了を判断する、の両方。実行中でなければ全部オレンジ。枠線とステータスバーのオレンジは据え置き。状態は四角（丸）だけで出し、文字色は変えない。緑は丸（🟢）、オレンジは四角（🟧）。

### 変更点

| ファイル | 内容 |
|---|---|
| src/pane/status.rs | `ClaudeStatus` を Idle／Busy／NeedsAttention の 3 値に（`DoneUnseen` 削除）。**`has_spinner_timer`**: `…(` の直後に `<数字>s` が続くスピナー行を実行中とみなす（完了行 `Worked for 9s · done` やタイマー無しの `Brewing…` は不一致）。`BUSY_MARKERS = ["esc to interrupt", "enter to interrupt"]` は旧 CLI 向けに残す。`ATTENTION_MARKERS` 削除。`status_marker`: 🟢／🟧。テスト書き換え（実機から取ったスピナー行 5 本・否定例 5 本・幅 2 の確認） |
| src/app.rs | `refresh_pane_state` の `active_leaves`／`tab_active` を削除。`mark_active_tab_seen` と呼び出し 4 箇所を削除 |
| src/event.rs | タブクリック時の `mark_active_tab_seen` 呼び出しを削除 |
| src/ui/mod.rs | `tab_label_style` とテスト 2 件を削除。タブ名は `base` のまま。Panes 行は `Span::raw`。幅テストのマーカーを 🟧 に |
| src/sidebar/panelist.rs | `PaneRow::display()` が Claude ペインの行頭に 🟢／🟧 を付ける。テスト 2 件追加 |
| src/ui/theme.rs | `status_busy`／`status_attention`／`status_done` を削除 |
| README.md / Cargo.toml | マーカー表を 2 行に・Panes の説明・ver0.1.31 |
| scripts/e2e/status-marker.ps1 | 新規。使い捨て conhost に本物の claude を起こし、WriteConsoleInputW で指示を入れて、入力待ち→実行中（スピナー行 `…(Ns`）→完了 の 3 段階でタブ行のマーカーを確認 |

### 検証

- `cargo fmt --all` → `cargo clippy --all-targets -- -D warnings`（警告 0）→ `cargo test`（351 passed）
- 実機 `scripts/e2e/status-marker.ps1`: PASS（入力待ち・実行中 `✶ Zesting…(2s · thinking)`・完了 の 3 段階でタブ行先頭に幅 2 のマーカーが 1 つ＝セル属性 LEADING 0x100／TRAILING 0x200、はみ出し無し。ccnest プロセス before=1 after=1）
- **制約**: conhost の `ReadConsoleOutputW`／`ReadConsoleOutputCharacterW` は非 BMP 文字（🟢 U+1F7E2・🟧 U+1F7E7）を U+FFFD に潰して返すので、どちらの絵文字かはこの経路では読めない。🟢／🟧 と状態の対応は `status.rs` の単体テストで固定（旧 🟩🟨🟪 も同じ制約だった）
- このPCの `ccnest` コマンドを差し替え（ハッシュ一致・次回起動から）。タグ push はしていない

## 2026-11-03 — work フォルダ番号振り直しに伴うパス参照の更新（テスト期待値含む）

- `src/ui/mod.rs` のテスト: cwd の例を `90_other\ccnest`→`80_ccnest`・`30_XTP3`→`20_XTP3` に。期待値のフォルダ名 3 箇所（`[1] 30_XTP3`）も `20_XTP3` に合わせた（機械置換はパスだけだったので落ちていた）
- `examples/model_probe.rs`・`scripts/capture-statusbar.ps1`・`scripts/e2e/mmb-close-tab.ps1`・`scripts/latency/measure-typing-latency.ps1`・この文書: 絶対パスを新名に。対応表は `work\README.md`
- 検証: cargo fmt / clippy / test（356 passed）

## 2026-10-31 — Ctrl+Shift+T で直前に閉じたタブを開き直す（v0.1.29）

ブランチ: `feature/reopen-closed-tab`

### 背景

ゆうさんの要望「Ctrl+Shift+T で直前に消したタブを開けるようにしたい」（ブラウザと同じ）。`--resume` で Claude のセッションを開き直す仕組みは v0.1.23 からある。Windows Terminal は既定で Ctrl+Shift+T を自分の「新しいタブ」に使っているので、WT 側の割り当てを外す（ゆうさん決定）。

### 変更点

| ファイル | 内容 |
|---|---|
| src/keymap.rs | `Action::ReopenClosedTab`。Ctrl+Shift+`t`/`T` を Ctrl+T（新しいタブ）より先に判定 |
| src/pane/grid.rs | `Layout::remap`: 分割の向き・比率を保ったまま葉の ID を付け替える |
| src/app.rs | `ClosedTab` / `ClosedPane` と `closed_tabs`（上限 20）。`close_tab` と、`close_focused_pane` でタブが空になるときに控えを取る（`snapshot_tab`。会話ログがあれば `resumable`）。`reopen_closed_tab`: 元の位置に同じ分割で開き直して前面へ。ログがあるペインは `--resume`、無ければ新しいセッション。途中で起動に失敗したら作ったペインを閉じて控えを戻す |
| src/event.rs | `ReopenClosedTab` の処理。閉じたタブが無ければステータス欄に「開き直せる閉じたタブはありません」 |
| scripts/e2e/reopen-tab.ps1 | 使い捨て conhost に WriteConsoleInputW で Ctrl+T → Ctrl+W → Ctrl+Shift+T を入れて確認 |
| README.md / Cargo.toml / Cargo.lock | 0.1.29 |

### 検証

- 追加テスト 5 件（キー割り当て・remap・控えの上限・開き直す位置・Resume/New の選択）。`cargo test --all` 通過
- 実機 E2E `scripts/e2e/reopen-tab.ps1`: タブ 2 を閉じると claude が終わり、Ctrl+Shift+T で `--resume <タブ 2 のセッション>` の claude が起動、もう 1 回押すと「ありません」→ PASS

### 既知の限界

- 分割中のペインを 1 つだけ Ctrl+W で閉じたものは戻せない（タブ単位）
- 最後のタブを閉じると ccnest 自体が終わるので戻せない
- 覚えておくのは ccnest を起動している間だけ（終了したら消える）

---

## 2026-10-31 — 折り返した URL を Ctrl+クリックすると途中までのリンクが開くのを直す（v0.1.28）

ブランチ: `fix/url-click-app-wrap`

### 背景

Claude Code の応答の中の Google ドキュメントの URL が右端で割られ、次行に字下げ 2 桁で続いていた。Ctrl+クリックすると 1 行目の `…kZVKeb8l` までしか開かなかった。コピーは v0.1.19 / v0.1.21 でアプリ折り返しをつなぐようにしていたが、Ctrl+クリックの `url_at_cell_in_screen` は端末のソフトラップ（`row_wrapped`）しか見ていなかった。最終列まで埋まった自動折り返しの形でも、続き行の字下げの空白で URL が切れていた。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/event.rs | 0.14 | `row_join`（`RowJoin::{Soft, SoftDropIndent, App}`）: 行のつながりをコピーと同じ `app_wrapped` / `app_wrapped_after_autowrap` で判定する。`url_at_cell_in_screen` はこれで上下に広げ、アプリ折り返しの境目では前の行の末尾の余白と次の行の字下げを落とす。全角の 2 セル目は飛ばす。URL の終わりは `is_url_char`（RFC 3986 の ASCII 文字）以外の文字（日本語・空白）。`open_url` は `CCNEST_OPEN_URL_LOG=<path>` があればブラウザを開かず URL を追記する（E2E 用） |
| scripts/e2e/url-click-wrap.ps1 | 新規 | 使い捨て conhost の ccnest に WriteConsoleInputW で Ctrl+クリックを入れ、開いた URL を確認する |
| README.md / Cargo.toml / Cargo.lock | 0.1.28 | 履歴・版 |

### 検証

- 追加テスト 5 件（アプリ折り返し・自動折り返し＋字下げ・日本語の手前で終わる・URL の一覧をつながない・短い行をつながない）
- 実機 E2E: `scripts/e2e/url-click-wrap.ps1`

### 既知の限界

- Windows Terminal 自身のホバー表示（吹き出し）は 1 行目までのまま（WT が画面を自分で読んでいるため。直すには OSC 8 を出す必要がある）
- 日本語を含む URL（IRI）は日本語の手前で切れる

---

## 2026-10-27 — 日本語の応答をコピーしたときの改行と字下げを消す（v0.1.27）

ブランチ: `feature/copy-jp-prose-dedent`

### 背景

ccnest のペインで Claude Code の日本語の返答をマウスで選んでコピーすると、(1) Claude Code が端末幅で折り返した位置に改行が入り、(2) 各行の頭に字下げ 2 桁（1 行目は `● `）が付いていた。お客さんへの返信をそのまま貼れない。従来のアプリ折り返し判定（v0.1.19 / v0.1.21）は「行末の語が行頭からの 1 語、またはパス・URL」のときだけつなぐので、`（@sx09s のポスト 20 件を確認）` のように半角の空白を含む日本語の行は拾えなかった。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/event.rs | 0.13 | `continues_wide_prose`: 右端に届いた行 a と次行 b の境目のどちらかが全角文字で、b が a の本文の列（`body_indent`、1 以上）からちょうど始まり、b が箇条書きでなければ、改行も空白も挟まずにつなぐ（CR + カーソル移動の形と、最終列まで埋まった自動折り返しの形の両方）。`AppWrapTraits` に `tail_wide` / `head_wide`。`starts_list_item_without_space`（`・` `※` `①` `1）` `１．` など、空白なしで本文が続く日本語の箇条書きの行頭）を `head_blocks_join` に追加。`dedent_copied_lines`: 空でない行に共通する字下げを落とす（行の途中から選んだときの 1 行目は対象外、行頭から選んだ 1 行目の `● ` は字下げ 2 桁扱い、空行と入れ子の相対字下げは残す） |
| src/pane/pty.rs | 0.3 | `CCNEST_PTY_DUMP=<path>` で全ペインの ConPTY 出力の生バイトを `<path>` に追記（fixture 用）。`1`・空・`true`・`on` は従来どおりエスケープ済みの `%APPDATA%\ccnest\pty-dump.log`。未設定なら OnceLock 判定のみ（`PtyDumpMode`） |
| README.md / Cargo.toml / Cargo.lock | 0.1.27 | 履歴・版 |

既存テストのうち、字下げや `● ` 付きの結果を期待していたもの（パス結合・自動折り返し・採取した実バイト列の再生など 20 件）は、共通の字下げが落ちた形に期待値を更新した（つなぐ／つながない判定は不変）。英文の単語折り返し（`keeps_newline_for_word_wrapped_prose`）は改行が残ることを引き続き確認している。

### 検証

- 追加テスト 14 件（日本語 10 件・PTY ダンプ 4 件）。日本語の応答は CAPTURED_REPLY と同じ出し方（`CSI r;3H` の絶対移動＋最終列まで埋まった直後の自動折り返し）を合成した fixture で再生（文面はダミー）
- `cargo fmt --all`・`cargo clippy --all-targets -- -D warnings` クリーン、`cargo test --all`: lib 343 件＋統合 9 件 pass
- 実機でのマウス選択によるコピーの確認は未実施（ドラッグ選択を自動で動かせないため）

### 既知の限界

- 境目が両側とも半角（例: `sx0` | `9s`）のときは英文と区別できないのでつながない（改行が残る）
- 元の文で境目にあった半角空白（例: `20 件` を `20` | `件` で割った形）は復元できず、詰めてつながる
- 字下げが同じで右端から 2 桁以内に届いた日本語の行が、実は別の行だった場合は誤ってつながる（まれ）
- 選択を `●` の右の空白から始めたなど、行の途中から始めた 1 行目は頭の空白が残る（仕様どおり手を付けない）

---

## 2026-10-25 — ウィンドウタイトルを起動フォルダ名にする（v0.1.26）

ブランチ: `feature/window-title-folder`

### 背景

タスクバーに並ぶ ccnest の窓がすべて起動元 cmd の既定タイトル「C:\Windows\System32\cmd.exe」で、どれがどのリポジトリか分からなかった。ccnest は端末タイトルを一度も設定しておらず、子の Claude Code が出す OSC タイトルは ccnest 内の vt100 がタブ名に使うだけで外の窓には届かない。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/main.rs | 0.3 | 起動時に `SetTitle(folder_title(&cwd))`（OSC 0）を出す。フォルダ名はタブ名と同じ `app::folder_title`。起動フォルダで固定（タブ切替では変えない） |
| src/app.rs | — | `folder_title` の単体テスト（末尾 `\` 付き・ルート）を追加 |
| README.md / Cargo.toml | 0.1.26 | 履歴 |

### 検証

- `cargo test`: 329 件 pass／`cargo fmt`・`cargo clippy --all-targets -D warnings` クリーン
- 実機: 使い捨て ccnest を `conhost.exe` で `26_XTP3_titletest` フォルダ指定・cwd=`C:\Windows\System32` で起動 → `Get-Process` の `MainWindowTitle=[26_XTP3_titletest]`、窓のスクショのタイトルバーも同じ。ユーザーの ccnest（3 プロセス）は前後で 3 のまま
- Windows Terminal の settings.json に `suppressApplicationTitle` は無い（アプリ側のタイトルが効く）

---

## 2026-10-24 — タブ名を日本語の短い名前にする（v0.1.25）

ブランチ: `feature/jp-tab-title`

### 背景

タブ名（`N:<task>`）は Claude Code の端末タイトル（OSC）を優先していたが、これは英語。Claude Code のセッション名は本体埋め込みの英語プロンプト（「Generate a short kebab-case name (2-4 words)…」）で作られ、会話ログの `ai-title` も直近 15 件中 13 件が `fix-user-name-issues` のような英語の kebab-case。設定では変えられないので ccnest 側で日本語にする。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/claude/jp_title.rs | 0.1（新規） | `JpTitler`: 英語の ai-title を `claude -p --model haiku --effort low --no-session-persistence --strict-mcp-config --tools "" --disable-slash-commands --setting-sources ""` で日本語の短い名詞句に言い換える。専用スレッド 1 本で 1 件ずつ・30 秒で打ち切り・コンソール無し（CREATE_NO_WINDOW）・親セッションの `CLAUDE*`／`AI_AGENT` env は渡さない。結果は `%APPDATA%\ccnest\jp-titles.json`（キー＝sessionId＋ai-title）。日本語の ai-title はそのまま。`CCNEST_JP_TITLE=off` で無効。`pick_task`（優先順位）・`clean_title`（引用符・句読点を落とす・40 字超は捨てる・16 字で切る） |
| src/claude/session.rs | 0.8 | `SessionInfo.ai_title`／`custom_title`（`ai-title`・`custom-title` 行、最後が勝つ）。Claude Code は数ターンごとに書き直すので末尾 64KB の窓で拾える（実測: 175MB のログでも最後の ai-title は末尾 19KB 以内） |
| src/app.rs | 0.8 | タブ名の優先順位 = `/rename` の名前 > 日本語の名前 > OSC タイトル（英語・つなぎ） > 最後の発話。生成の依頼は `--resume` のタブを開き終え、claude 起動から 10 秒後（`~/.claude.json` の同時書き込みを避ける） |
| src/claude/launcher.rs | — | PATH 探索を `claude_on_path()` に切り出し（シムを通さず本物の claude を呼ぶ） |
| README.md / Cargo.toml | 0.1.25 | 説明と履歴 |

### 検証

- `cargo test`: 328 件 pass（新規: jp_title 10 本・session 1 本）／`cargo fmt --check`・`cargo clippy --all-targets -D warnings` クリーン
- Haiku 単体: 入力 768 トークン・1 回 約 $0.0002・2〜3 秒。`~/.claude/projects` にセッションが増えないことを確認。例を入れたプロンプトで `update-x-account-limits` → 「X上限更新」、`landscape-app-preview-banner` → 「アプリ横長バナー化」
- 実機（使い捨て ccnest を conhost で起動 → そのセッション ID の会話ログに `ai-title: fix-login-redirect-loop` の偽ログを置く → 30 秒後にコンソール画面の 1 行目を ReadConsoleOutputCharacter で読む）: タブ行 `1:ログイン転送ルー…`、キャッシュ `ログイン転送ループの修正`。ユーザーの ccnest（3 プロセス）には触れず、偽ログのフォルダは削除
- 罠: 前面化（SetForegroundWindow）はユーザー操作中だと効かずスクショに別の窓が写る → 画面の文字はコンソールバッファから読む（`scripts/e2e/read-console-row.ps1`）

---

## 2026-10-21 — タブを閉じたら子プロセス木ごと終了させる（v0.1.24）

ブランチ: `fix/kill-process-tree-on-close`

### 背景

再起動前の保存スクリプト（`~/.claude/scripts/claude-sessions-snapshot.ps1`）を見直したところ、生きている claude.exe が 28 本あるのに本物の ccnest タブは 9 本だった。残り 19 本（約 5.5GB）は 10/19 の復元後にタブを閉じた分で、親のシム（`ccnest-claude-launcher.exe`）だけが終了し、孫の claude.exe が ConPTY を失ったまま生き残っていた。

原因は `Pane::terminate` → `PtyHandle::kill` → portable-pty `Child::kill` が直下の子を `TerminateProcess` するだけで、子孫には何もしないこと（`portable-pty-0.9.0/src/win/mod.rs`）。ConPTY のハンドルを閉じても node（claude）は終了しない。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| Cargo.toml | 0.1.24 | `windows-sys 0.52`（既に依存木にある版）を `cfg(windows)` 依存に追加（JobObjects / Threading / ToolHelp） |
| src/pane/pty.rs | 0.2 | `tree::ProcessTree`: spawn 直後に子を `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` の Job に入れる。`kill` は `TerminateJobObject` で木ごと終了、Job 化に失敗していれば Toolhelp で子孫を列挙して個別に `TerminateProcess`（`kill_descendants`）。ccnest 自体が終了・落ちてもハンドルが閉じて OS が木を片付ける。非 Windows は従来どおり |

### 検証

- `cargo test`: 新規 3 本（`descendants_in` の純粋関数、ConPTY で cmd→cmd→ping を起こして `kill` で孫まで消える、Job 無しのフォールバック `kill_descendants`）を含め全件 pass
- 旧 kill に一時的に戻して同じテストを回すと `still alive after kill: [16320, 16472]` で FAIL（= 修正前の症状を再現し、修正で直ることを確認）
- `cargo fmt` / `cargo clippy --all-targets -D warnings` クリーン

### 挙動の変化

- これまで Ctrl+Q やウィンドウを閉じたときに（事故的に）生き残っていた claude.exe も、今後は ccnest と一緒に終了する。セッションの会話ログは残るので `--resume` で戻せる。

---

## 2026-10-19 — 保存済みセッションを再開して開く `--resume`（v0.1.23）

ブランチ: `feature/resume-sessions`

### 背景

PC 再起動後の復元スクリプト（`~/.claude/scripts/claude-sessions-restore.ps1`）は 1 セッション 1 つの Windows Terminal タブで素の `claude --resume` を開いていた。ゆうさんの希望は「ccnest で、リポジトリごとに 1 つの ccnest にまとめて開く」。ccnest は常に新しい uuid の `--session-id` で起動するので、既存セッションを開く手段が無かった。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/cli.rs | 0.1 | 新規。`parse_args`（位置引数 cwd＋繰り返し `--resume <uuid>[=<タブ名>]`・未知のオプションはエラー）と `ResumeSpec` |
| src/claude/launcher.rs | 1.4 | `SessionStart { New, Resume }`。Resume は `--session-id` の代わりに `--resume <id>`（permission 系フラグは同じ） |
| src/pane/mod.rs | 0.2 | `Pane::spawn` が `SessionStart` を受け取る |
| src/app.rs | 0.7 | `App::with_resumes`。先頭のセッションで最初のタブ、残りは `pending_resumes` に積み `spawn_next_resume` で 1 タブずつ（アクティブタブは変えない） |
| src/event.rs | - | 2 秒 tick で `spawn_next_resume` を 1 回呼ぶ。失敗はステータス行へ |
| src/main.rs | 0.2 | `parse_args` → `App::with_resumes` |
| README.md | - | Launch 節に `--resume`、Version History |
| Cargo.toml | - | 0.1.22 → 0.1.23 |

設計メモ:
- 1 tick 1 タブにしたのは、並行起動した claude が `~/.claude.json` を同時に書いて壊すのを避けるため（旧スクリプトも 1.5 秒ずつ空けていた）。14 セッションなら約 28 秒で揃う
- `--resume` は fork しないので session id は不変 → サイドバーの残りコンテキスト（`session_path(cwd, id)`）はそのまま効く
- 副作用: `ccnest --help` など未知のオプションは raw mode に入る前にエラー終了する（以前は対話モードで起動していた）

---

## 2026-10-10 — ステータスバーの利用制限に解除までの残り時間を出す（v0.1.22）

ブランチ: `feature/usage-reset-countdown`

### 背景

v0.1.20 で利用制限 %（`5h 42% · wk 18% · Fable 7%`）は出るようになったが、「いつ解除されるか」が分からず結局 `/usage` を開いていた。API 応答の `resets_at` は v0.1.20 の時点で取得・保存済み（`Bucket.resets_at`）だったので、表示を足すだけでよい。

本人の決定: 形式はカウントダウン（絶対時刻ではない）・常に出す（幅が足りないときだけ自動で落とす）・週枠（wk と Fable）は解除が同じなら末尾に 1 回だけ。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/claude/usage.rs | 0.2 | `format_remaining`（1 時間未満 `59m`・1 日未満 `2h10m`・以上 `2d9h`・解除済みは None）、`format_usage_with_reset`（隣接する枠の `resets_at` が 60 秒以内なら 1 グループにして末尾に 1 回 ` ⏳…`）、`status_label` の戻りを `UsageLabel { full, bare, level }` に。`buckets()` で表示順の列挙を共通化 |
| src/app.rs | 0.6 | `usage_label()` が `UsageLabel` を返す |
| src/ui/mod.rs | 0.15 | `layout_status` に `usage_bare` を追加。削る順を cwd → ブランチ → 残り時間（full→bare 差し替え）→ 利用制限を丸ごと → モデル に |
| README.md | - | Plan usage 節に ⏳ の書式・グループ化・落とし順、Version History |
| Cargo.toml | - | 0.1.21 → 0.1.22 |

表示例: `5h 42% ⏳2h10m · wk 18% · Fable 7% ⏳2d9h`（wk と Fable の解除が違えば `wk 18% ⏳2d9h · Fable 7% ⏳4d1h`）。

設計メモ:

- 残り時間は `now` を引数に取る純粋関数なので、既存の 2 秒 tick の再描画でそのまま進む（タイマー追加なし）。タイムゾーン変換も不要
- `⏳`（U+231B）は unicode-width が 2・Windows Terminal も絵文字 2 桁で描くので行幅の計算と食い違わない（`hourglass_is_two_cells_wide` で固定）。ステータスバーの他の記号で起きた「申告 1 桁・描画 2 桁」のはみ出し（`draw_statusbar` のコメント）とは逆に、両方 2 で揃っている
- 実応答では wk が `18:00:00.254094`、Fable が `18:00:00` と秒以下だけ違うため、完全一致ではなく 60 秒の許容幅でまとめる

### 検証

- TDD: usage.rs に 8 件・ui/mod.rs に 2 件のテストを先に書いて赤を確認してから実装。`cargo fmt --all` 差分なし、`cargo clippy --all-targets -- -D warnings` 警告なし、`cargo test --all` 307 件（lib）＋ 9 件（統合）緑
- 実応答 FIXTURE（2026-10-06 10:00 UTC）で `5h 1% ⏳4h40m · wk 0% · Fable 0% ⏳6d8h`
- 幅 45 の描画バッファで `Fable 5.1 │ 5h 42% · wk 18% · Fable 7%`（残り時間だけ落ちて % が残る）

## 2026-10-10 — 最終列まで埋まった行のコピーで字下げの空白が混ざらないようにする（v0.1.21）

ブランチ: `fix/copy-soft-wrapped-indent`

### 背景

本人報告: Claude ペインで `auth_multi` の長い文字列（空白なし・約 340 字）をドラッグ選択してコピーすると、折り返し位置に半角 2 つが混ざる（`…247e  4b44…`）。改行は入らない。

v0.1.19 は Claude Code の自前改行（`CR` + `CSI n C` + `CSI 1 B`）を `app_wrapped` でつなぐようにしたが、**行が最終列まで埋まった**ときは ConPTY の出し方が変わる。実測（Claude Code v2.1.296・ペイン幅 118 桁・`CCNEST_PTY_DUMP=1`）では、同じ応答の中で 1 つ目の折り返しは `CSI 12;3H`（絶対カーソル移動・vt100 の `row_wrapped` は立たない）、2 つ目は最終列まで埋まった直後に `  210|…` と**字下げの空白ごと直接続けて**書かれていた（端末の自動折り返し・`row_wrapped` が立つ）。後者はソフトラップ経路（改行なし・trim なし・字下げも残す）に入るため、次行の字下げ 2 つがそのまま貼られていた。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/event.rs | 0.11 | `AppWrapTraits` に `body_indent`（箇条書き記号を飛ばした本文位置）を追加。`app_wrapped_after_autowrap(a, b)`: a がソフトラップ行で、a の行末の語が割られた長い文字列らしく（`tail_splittable`）、b の行頭が箇条書き・新しいパスでなく、a の本文位置が 1 桁以上で、b の行頭空白の幅が a の本文位置と同じなら、b の行頭空白を字下げとみなして落とす。結合ループのソフトラップ分岐で `strip_indent` に使う |
| README.md | - | Version History |
| Cargo.toml | - | 0.1.20 → 0.1.21 |

落とさない（空白を本文として残す）条件:

- a の本文位置が 0（字下げの無いシェル出力などの素のソフトラップ）
- b の行頭空白の幅が a の本文位置と違う（2 に対して 4 など）
- b が箇条書き記号・`C:\`・`http://` で始まる
- a の行末の語がパス風でも本文先頭からの 1 語でもない（英文の単語折り返し）

### 検証

- TDD: 新規テスト 8 件を先に書き、つなぐ 4 件が赤（出力に `  ` が混ざる＝報告と同じ症状）になることを確認してから実装した。つなぐケースは、字下げ 2 桁の段落・3 行版・`● ` 行・`  - ` の箇条書き・実測のバイト列どおりに `CSI r;3H` と自動折り返しが混ざった応答。残すケースは、字下げ無しの素のソフトラップ・次行が箇条書き・字下げ幅が違う行
- `cargo fmt --all` 差分なし、`cargo clippy --all-targets -- -D warnings` 警告なし、`cargo test --all` 297 件（lib）＋ 9 件（統合）緑
- 実バイトの再生テスト `extract_selected_text_replays_captured_claude_reply`: 上の実測で採取した応答の生バイト列（`CSI 11;1H ● … CSI 12;3H … 直接続く "  210|…"`）をそのまま 118 桁の vt100 に流し、3 行を選択してコピーすると改行も空白も入らず元のトークン列と一致する
- マウス E2E（新しい conhost 窓で本物の Claude ペインにトークン列を出させ、ドラッグ選択→Ctrl+C→クリップボード照合）は 2 回試みて **未完**。SendInput はフォーグラウンド窓が自分の窓であることを条件にしているが、本人がキーボード操作中（`GetLastInputInfo` でアイドル 0 ms）でフォーカスが外れ、2 回目は入力送信直後に出力が止まった（窓が閉じられたとみられる）。本人の作業を邪魔しないため打ち切った。スクリプトはセッションの scratchpad（`e2e-copy.ps1`）に残した
- 原因確定のための生バイト採取（`capture-wrap.ps1`・自分の conhost 窓・`CCNEST_PTY_DUMP=1`）は成功。採取・E2E とも自分で起動した窓の子孫プロセスだけを止め、本人の ccnest 2 本と Claude 6 本は無傷であることを `Get-Process` で確認した

## 2026-10-06 — ステータスバーに利用制限 %（5h・週・Fable）を出す（v0.1.20）

ブランチ: `feature/usage-in-statusbar`

### 背景

本人質問「ccnest の表示の中に、Claude Code のセッション、Weekly、Fable の制限を今何%か表示させられる？」。

- 公式のステータスライン（`rate_limits.five_hour` / `seven_day`）には Fable が無い。さらに、ステータスラインを設定すると Claude Code が `esc to interrupt` を出さなくなり、タブの 🟩🟨🟪 判定（`detect_status`）が壊れる。そのため使わない
- `/usage` は `GET /api/oauth/usage`（非公式・ドキュメント無し）を叩いている。2026-10-06 の実物では、`five_hour.utilization` / `seven_day.utilization`（0〜100）が返る。Fable は `limits[]` の `kind: "weekly_scoped"` の行（`scope.model.display_name: "Fable"`、`percent`）で返る。`/usage` の「Current week (Fable)」はこの行
- 本人が「非公式でも 3 つとも出す」「下のステータスバー」を選んだ

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/claude/usage.rs | 0.1 | 新規。応答の解析 `parse_usage`（5h・週と、`limits[]` のモデル別週枠。5h・週が null なら `kind: session` / `weekly_all` で補う）、表示文字列 `format_usage`（切り捨て・リセット時刻を過ぎた枠は 0%）、色の段階 `usage_level`（70% / 90%）、30 分より古い値を隠す `status_label`。問い合わせスレッド `spawn_usage_poller` は、トークンを `.credentials.json` から読むだけで更新しない。結果は `%APPDATA%\ccnest\usage-cache.json` で窓どうし共有し、問い合わせは全体で 5 分に 1 回。429 のあとは 15 分、トークン無し・期限切れのときは 60 秒あけて再確認する |
| src/app.rs | 0.5 | `usage_cell`（スレッドが書く）を 2 秒 tick で `try_lock` して `usage` にコピー。`usage_label()` |
| src/event.rs | 0.10 | 入力ポンプの隣で問い合わせスレッドを起動 |
| src/ui/mod.rs | 0.14 | ステータスバー 1 行目の 4 つ目のセグメント。削る順は cwd → ブランチ → 利用制限 %（丸ごと落とす）→ モデル |
| src/ui/theme.rs | 0.5 | `status_usage` / `status_usage_warn` / `status_usage_crit` |
| Cargo.toml | - | 0.1.19 → 0.1.20。`ureq` 2（rustls。OpenSSL 不要）を追加 |
| README.md | - | 「Plan usage in the status bar」節、Version History |

環境変数: `CCNEST_USAGE=off`（機能ごと無効）、`CCNEST_USAGE_POLL_SECS`（既定 300・最小 60）。

### 検証

- 応答の形は、実装前に本物の `/api/oauth/usage` を 1 回叩いて確かめた（200・2,235 文字）。テストのフィクスチャはこの実物から作った
- CI（windows-latest）: `cargo fmt --check` / `cargo clippy --all-targets -- -D warnings` は警告なし、`cargo test --all` 288 件緑。新規テストは usage.rs 18 件（解析・切り捨て・リセット済み 0%・色の段階・30 分で隠す・トークン期限・`CLAUDE_CONFIG_DIR`・間隔の env・失敗ごとの待ち・キャッシュの読み書き）と ui/mod.rs 5 件（並び順・削る順・丸ごと落とす・0〜160 桁ではみ出さない・色）
- release.yml をブランチで試し実行（`dry_run_tag=v0.1.20-rc1`）し、4 プラットフォームともビルド成功。Windows の exe は 3.7 MB → 5.7 MB（rustls と ring のぶん）
- 実機 E2E（Windows Terminal の新しいウィンドウ・shell ペイン・キー入力なし）
  - 起動 9 秒後のステータスバーが `cwd: C:\work\1_own\80_tools\80_ccnest │ shell │ ⎇ feature/usage-in-statusbar │ 5h 2% · wk 0% · Fable 0%`。`usage-cache.json` の値（5h 2.0 / 週 0.0 / Fable 0.0）と一致
  - `CCNEST_USAGE=off` では利用制限 % が出ない
  - 2 つ目の窓は共有キャッシュの値をそのまま出し、`fetched_at` は変わらなかった（問い合わせは増えない）
  - 3 回とも、自分で起動した ccnest だけを止め、WT はそのウィンドウだけ閉じた（残骸 0）

## 2026-10-04 — Claude Code が割った長いパスを改行なしでコピーする（v0.1.19）

ブランチ: `fix/copy-app-wrapped-path`

### 背景

ccnest で長いパスをドラッグ選択してコピーすると、`...\follow` と `  _list_fetch_ui_e2e\...` の 2 行に割れて貼られる、という本人報告。
2 行目の行頭に字下げがあるのが手がかりで、これは端末の自動折り返し（ソフトラップ）ではない。Claude Code が自分で幅を計算して改行と字下げを出している。
ConPTY 越しのバイト列を実測すると、右端まで埋めた行のあとに `CR` + `CSI 2 C` + `CSI 1 B` で次の行へ移っていた。LF も自動折り返しも使っていないので、vt100 の `row_wrapped` は立たない。v0.1.18 までのコピーは `row_wrapped`（と全角の遅延ラップ）しかつながないため、必ず `\n` が入っていた。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/event.rs | 0.9 | `extract_selected_text_from_parser` を行ごとの `RowShape`（抽出文字列・ソフトラップ・行末まで選択済みか・`AppWrapTraits`）で組み立てるように変更。隣り合う 2 行が `app_wrapped` なら、前の行の右余白と次の行の字下げを落として改行なしでつなぐ |
| README.md | - | Version History |
| Cargo.toml | - | 0.1.18 → 0.1.19 |

`app_wrapped(a, b)` の条件はすべて満たすこと:

- a がソフトラップ行ではなく、選択が a の右端まで届いている
- a の最後の文字が右端から `APP_WRAP_EDGE_SLACK = 2` 列以内にある。実測（Claude Code v2.1.289・89 桁）では、応答本文は右端の列まで埋めて割り、入力欄のエコーは右に 1 桁空けて割る。全角 1 文字ぶん（+1）を足して 2 にした
- a の行末の語が「割られた長い文字列」らしい。英数字か CJK を含み、かつ「行の本文の先頭（`●` `-` `1.` などの箇条書き記号を飛ばした位置）から始まる 1 語」か「`\` か `/` を含む」こと
- b の行頭が空行・箇条書き記号（1 文字の記号か `1.` `12)`）・新しいパス／URL の始まり（`C:\` `C:/` `\\` `http(s)://`）ではない
- b の字下げが a 以上

各行の特徴は画面セルだけから決まり、隣の行は見ない。そのため、scrollback を窓ごとに読む抽出ループの境目でも判定が変わらない。

### 検証

- TDD: 新規テスト 13 件を先に書いて 8 件が赤になることを確認してから実装した。内訳は、つなぐケース 7 件（字下げ 2 桁の段落、`● ` 行で ConPTY の実バイト形、`保存先:` の後ろから始まるパス、箇条書きの中、3 行に割れたもの、右端から 1 桁内側で割れたもの、scrollback の窓の境目）と、改行を残す回帰ケース 6 件（次の箇条書き、パスの一覧、右端に届かない行、罫線、字下げが浅くなる行、英文の単語折り返し）
- `cargo test --all` 265 件ほか全件緑。`cargo clippy --all-targets -- -D warnings` は警告なし
- 本物の Claude Code の出力でも確認した。89 桁の ConPTY で Claude Code（Haiku）にパスを 3 通りの形で表示させ、生バイトを ccnest の vt100 に流してコピーした結果、3 つとも 1 行につながった（行頭のパス、`保存先:` の後ろのパス、`- item` の後ろのパス）。3 行をまとめて選択したときは各行の間の改行が残った
- 実機 E2E: conhost（120×30）で ccnest を起動し、本物の Claude Code ペインに長いパスを表示させた。2 行にわたってマウスでドラッグ選択し、Ctrl+C を注入した。クリップボードの中身は改行なしの 1 行で、元のパスと完全に一致した（`has_newline: False` / `match: True`）
  - 注意: 日本語ロケールの conhost は `●` を全角で描くので、ccnest 内部の桁と画面上の見た目が 1 桁ずれる。座標は ccnest 側の桁で指定した

## 2026-09-27 — 空き行と細線枠を撤回して v0.1.15 の見た目に戻す（v0.1.18）

ブランチ: `fix/restore-pane-frame-look`

### 背景

v0.1.17（細線枠・空き行 1 行）を実機で見た本人から「微妙だったから空き行なし、設定も元に戻して」
「線も元に戻して」。タブ行の真下に通常の箱線の枠と「[1] フォルダ名」が来る v0.1.15 の見た目に戻す。
枠タイトルのフォルダ名表示（v0.1.15）はそのまま。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/ui/mod.rs | 0.13 | `main_layout` から空き行（`TABBAR_GAP_ROWS`）を削除、`pane_block` から `border_set(ONE_EIGHTH_TALL)` を削除。描画は v0.1.15 と同じ（縦割り 1 / Min(3) / 2、`Borders::ALL` の箱線）。純関数 2 つとテストは残す |
| README.md | - | Version History |
| Cargo.toml | - | 0.1.17 → 0.1.18 |

教訓: 行単位の端末で「半行」を 1/8 ブロックで擬似的に作ると、枠全体の線種が変わって見た目の印象が大きく変わる。
見た目の微調整はプレビューだけでなく実機で並べて見てもらってから確定する。

### 検証

- `cargo test --all` 252 件緑（`main_layout_puts_panes_right_below_tabbar` / `main_layout_rows_are_contiguous_at_various_heights`
  を空き行なしに、`pane_block_draws_plain_box_lines` で上辺 `┌ [1] 30_XTP3 ─────────┐`・側面・下辺と色を検証）、
  `cargo clippy --all-targets -- -D warnings` 警告なし。v0.1.15（`7d75099`）との差分はコメント・関数の切り出し・テストのみ
- 実機: Windows Terminal の新規ウィンドウで `ccnest C:\Users\mitam\Desktop\work\1_own\20_x\20_XTP3` を起動しスクリーンショットで確認

## 2026-09-27 — ペイン枠を細線（McGugan 式）にして上辺を半行上げる（v0.1.17）

ブランチ: `feature/pane-border-one-eighth`

### 背景

v0.1.16 の空き行 1 行に対して「空き行を 1 行の半分にできる？もうちょい上が良い」という本人依頼。
文字は行単位でしか置けないので、半行ぴったりの空き行は作れない。箱線 `─` は行の真ん中に引かれるが、
1/8 ブロック文字（`▔` は行の上端、`▁` は行の下端）で枠を描けば線だけを半行動かせる。
4 案（線だけ半行上／線を半行上・名前は線の上／空き行なしに戻す／今のまま）をプレビュー付きで確認し、
**「線だけ半行上げる」**（空き行は残し、上辺をフォルダ名の行の上端へ）に決定。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/ui/mod.rs | 0.12 | 純関数 `pane_block(title, style)` に Claude ペインの枠を切り出し、ratatui 標準の `border::ONE_EIGHTH_TALL` で描く（上辺 `▔`・左右 `▕` `▏`・下辺 `▁`）。`render_layout` はこれを使う |
| README.md | - | Version History |
| Cargo.toml | - | 0.1.16 → 0.1.17 |

- 線の高さ: タブ行の下端から上辺まで 1.5 行 → 1 行（空き行 1 行はそのまま）。フォルダ名は上辺のすぐ下の行（v0.1.16 と同じ行）
- 左右の線は各ペインの内側の縁、下辺は最終行の下端。内側（中身）の座標とサイズは `Block::inner` のまま変わらない
- 左右に並べた分割では左右の線の間に 2 列ぶんの余白、上下に並べた分割では上のペインの下辺と下のペインの上辺が接して少し太い線になる
- 非フォーカスのグレーとフォーカス中のオレンジはそのまま。シェルペイン（枠なし）は影響なし
- 1/8 ブロック文字は Windows Terminal では内蔵グリフで描かれる（フォント非依存）

### 検証

- `cargo test --all` 252 件緑（新規 `pane_block_draws_one_eighth_tall_lines`: 24×4 の TestBackend で
  上辺 `▕ [1] 30_XTP3 ▔▔▔▔▔▔▔▔▔▏`・側面・下辺 `▕▁…▁▏` と色を 1 文字単位で検証。既存の
  `pane_frame_renders_folder_title_in_top_border` も `pane_block` 経由に変更）、`cargo clippy --all-targets -- -D warnings` 警告なし
- 実機: Windows Terminal の新規ウィンドウで `ccnest C:\Users\mitam\Desktop\work\1_own\20_x\20_XTP3` を起動しスクリーンショットで確認

## 2026-09-27 — タブバーとペイン枠の間に空き行を 1 行（v0.1.16）

ブランチ: `feature/pane-top-gap`

### 背景

v0.1.15 でペイン枠のタイトルをフォルダ名にした直後、「わずかにオレンジのフォルダ名の表示含めて、
オレンジ線を下に下げられません？」という本人依頼。タブ行（例「30_XTP3」）の真下にオレンジの上枠と
「[1] 30_XTP3」が貼り付いていて窮屈に見える。端末の最小単位は 1 行なので、1 行下げる。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/ui/mod.rs | 0.11 | 純関数 `main_layout(area)` にメイン列の縦割りを切り出し（タブバー 1 行 → 空き `TABBAR_GAP_ROWS`=1 行 → ペイン領域 → ステータスバー 2 行）。`draw` はこれを使う。空き行には何も描かない |
| README.md | - | Version History |
| Cargo.toml | - | 0.1.15 → 0.1.16 |

- 空き行はペイン領域全体の上に 1 行だけ。分割したペイン同士の間には入らない
- シェルペイン（枠なし）もタブ行の下に 1 行空く
- サイドバーは左列で全高のまま（位置は変わらない）
- マウスはすべて描画した矩形（`pane_rects` / `tab_rects`）で判定しているため、空き行のクリックやホイールはどこにも当たらず無反応。ペイン内の座標変換と PTY サイズは描画後の矩形から自動で追従（ペイン高さは 1 行減る）

### 検証

- `cargo test --all` 251 件緑（新規 `main_layout_leaves_one_blank_row_below_tabbar` /
  `main_layout_rows_are_contiguous_at_various_heights`）、`cargo clippy --all-targets -- -D warnings` 警告なし
- 実機: conhost 独立窓で `ccnest C:\Users\mitam\Desktop\work\1_own\20_x\20_XTP3` を起動しスクリーンショットで確認
  （1 行目タブ、2 行目空き、3 行目にオレンジの上枠と「[1] 30_XTP3」）

## 2026-09-27 — ペイン枠のタイトルを exe 名からフォルダ名へ（v0.1.15）

ブランチ: `feature/pane-title-folder-name`

### 背景

Claude ペインの枠タイトルが「[1] ccnest-claude-launcher.exe」になっていた。`Pane.command`（spawn した
実行ファイル名）をそのまま出しており、実運用では `CCNEST_CLAUDE_BIN` のシム名になるため、どのプロジェクトの
ペインか枠だけでは分からない。「フォルダパスの名前にしてほしい」という本人依頼。表示形式は
「~ 短縮パス／フォルダ名だけ／フルパス」の 3 択で確認し、**フォルダ名だけ**（`[1] 30_XTP3`）に決定。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/ui/mod.rs | 0.10 | 純関数 `pane_title(pid, cwd)` = `" [id] {folder_title(cwd)} "`（タブ初期名と同じ `app::folder_title` を再利用）。`render_layout` の Claude ペイン枠タイトルを `p.command` からこれに差し替え。`(gone)` フォールバックは据え置き |
| docs/index.html | 0.6 | モックアップのペインタイトル `[1] claude.exe` / `[2] claude.exe` → `[1] ccnest` / `[2] ccnest` |
| README.md | - | Version History |
| Cargo.toml | - | 0.1.14 → 0.1.15 |

`Pane.cwd` は spawn 時に固定（split／新タブは親ペインの cwd を継承）で、ステータスバーの `cwd:` と同じ値。
シェルペインは v0.1.14 から枠もタイトルも描かないので影響なし。サイドバーの Panes 行は `command`
表示のまま（cwd を括弧で併記済み）。

申し送り: README の「`F2` でタブ名変更」は実装が `Alt+F`（keymap.rs）でズレている（今回は対象外）。

### 検証

- `cargo test --all` 249 件緑（新規 `pane_title_shows_folder_name_not_exe` /
  `pane_title_falls_back_to_full_path_at_drive_root` / `pane_frame_renders_folder_title_in_top_border`）、
  `cargo clippy --all-targets -- -D warnings` 警告なし
- 実機: conhost 独立窓で `ccnest C:\Users\mitam\Desktop\work\1_own\20_x\20_XTP3` を起動しスクリーンショットで確認
  （上枠が「[1] 30_XTP3」）

## 2026-09-26 — シェルペインの枠線とタイトル行を描かない（v0.1.14）

ブランチ: `feature/shell-pane-no-border`

### 背景

Ctrl+C×2 で Claude ペインをシェル (cmd.exe) に戻すと、フォーカス中シェルペインの水色の枠線と
「[4] C:\WINDOWS\system32\cmd.exe」のタイトル行が付く。「通常の cmd に戻ってほしい（青枠やめて）」という
本人フィードバック。確認の結果「見た目の話。ccnest の中に留まるのは OK」だったので、シェルペインだけ
枠もタイトル行も描かない。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/ui/mod.rs | 0.9 | 純関数 `pane_frame_style`: シェルペイン (claude_running=false) は None → `render_layout` が枠もタイトルも描かず `area` 全体をペインに使う（pane_rects / PTY サイズも全域）。Claude ペインはフォーカスでオレンジ、非フォーカスで暗いグレーのまま |
| README.md | - | Version History |
| Cargo.toml | - | 0.1.13 → 0.1.14 |

`theme.border_focused`（水色）はサイドバー枠とコンテキストメニューで引き続き使用。
分割中にシェルペイン同士が隣り合うと境界線が無くなる（Claude ペインが隣なら Claude 側の枠が境界になる）。
必要になったら分割時だけ細い区切りを足す。

### 検証

- `cargo test --all` 246 件緑（新規 `pane_frame_style_table`）、`cargo clippy --all-targets -- -D warnings` 警告なし
- 実機: conhost 独立窓でシェルペインの ccnest を起動しスクリーンショットで確認（枠線・タイトル行なし、
  cmd のバナーが 1 行目から表示）

## 2026-09-26 — タブバーの中クリック（ホイールクリック）でタブを閉じる（v0.1.13）

ブランチ: `feature/middle-click-close-tab`

### 背景と設計

タブ見出しは左クリックで切替できたが、閉じる手段は `Ctrl+W`（フォーカス中ペインのみ）だけだった。
ブラウザと同じく中ボタンでタブを丸ごと閉じる。

- **Down(Middle) で確定**。対の Up(Middle) は追跡しない（`classify_menu_mouse` と同じ方針。
  中ボタンから `mouse_local_drag` を立てない）
- **タブ丸ごと**（分割中の全ペインを terminate）。確認ダイアログ無し（Ctrl+W / Ctrl+Q と統一）
- リネーム中・コンテキストメニュー表示中は無視（リネームのコミット先がアクティブタブのため）
- **描画矩形は閉じた瞬間に無効化**: `tab_rects` を `&mut Vec` にして `clear()`。同一バッチ内の次クリックが
  旧 index を踏まない（`menu_rect = None` と同じ考え方）。左クリック切替にも `i < tabs.len()` ガードを追加
- **quit 後の残イベント不処理**: 最後のタブを閉じた／Ctrl+Q の直後に同一バッチの残りや保留矢印 flush が
  `current_tab()` を踏む潜在 panic（Ctrl+W でも起き得た）を、`process_batch` と `run_event_loop` の
  `if app.quit { break; }` で塞いだ

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/event.rs | 0.8 | 純関数 `tab_at` / `classify_tab_mouse`（`TabMouseAction`）。`Down(Left)` のインライン切替を置換、`Down(Middle)` → `App::close_tab`。`tab_rects` を `&mut Vec` にして閉じた直後に `clear()`。quit ガード。`CCNEST_INPUT_TRACE` に `close_tab idx=N tabs_left=M` |
| src/app.rs | 0.4 | `close_tab(idx)`（配下全ペイン terminate）、`remove_tab`、純関数 `active_after_close`。`close_focused_pane` の空タブ分岐と共用（挙動差: Ctrl+W でタブが消えた時も新アクティブタブに `mark_active_tab_seen` が掛かる。次 tick で収束する処理の前倒し） |
| README.md | - | キー表に左クリック／中クリック行、Tabs 節に 1 文、Version History |
| scripts/e2e/mmb-close-tab.ps1 | - | 実機 E2E（新規）。conhost 独立窓 + WT 新規窓で SendInput の中クリックを注入し、input-trace の `close_tab` 行と子プロセス数で判定 |
| Cargo.toml | - | 0.1.12 → 0.1.13 |

守った不変条件: 保留矢印 flush は drain + `process_batch` 直後（quit 経路だけ手前で抜ける）。
ホイール簿記（`last_wheel_at` / `pending_arrow`）と `mouse_local_drag` は中ボタンから触らない。
閉じる処理は `TerminateProcess` のみでループを止めない。

### 検証

- `cargo fmt --all -- --check` 差分なし、`cargo clippy --all-targets -- -D warnings` 警告なし、
  `cargo test --all` 245 件緑（新規 4: `active_after_close_table` / `tab_at_table` /
  `tab_at_returns_recorded_index` / `classify_tab_mouse_table`）
- 実機（`scripts/e2e/mmb-close-tab.ps1`、`CCNEST_INPUT_TRACE=1`、シェルペイン）:
  - conhost 独立窓: `Ctrl+T`×2 + `Ctrl+D` で 3 タブ 4 ペイン（cmd.exe 4）→ 左端タブを中クリック ×3 →
    `close_tab idx=0 tabs_left=2` / `tabs_left=1` / `tabs_left=0`、cmd.exe 4→3→2→0、最後で ccnest が
    panic 無く終了（crash log なし）、`pending_arrow_flush` 0 件
  - Windows Terminal 新規窓（`wt -w <unique>`）: `Mouse(Down(Middle)@2,0)` が WT→ConPTY 経由で届き
    `close_tab idx=0 tabs_left=0` → ccnest 終了 → WT 窓が閉じる（WT が中ボタンを横取りしない実証）
  - 本物の Claude ペイン（launcher 経由）でも同じ 3 クリックで同じ `close_tab` 行と正常終了を確認（初回実行）

### 教訓（E2E ハーネス）

- ユーザー環境は `CCNEST_CLAUDE_BIN` が launcher シムを指しているので、PATH を隠しても本物の Claude が起動する。
  シェルペインにしたいときは `CCNEST_CLAUDE_BIN` を存在しないパスで上書きし、かつ PATH から claude を外す
- WT は `-w <一意な名前>` で新規窓になるが**既存の WindowsTerminal.exe プロセス内**に作られる。
  プロセス kill は不可。前面ウィンドウのタイトル（`--title` + `--suppressApplicationTitle`）で注入先を必ず照合する
- マウス注入は `SetProcessDPIAware()` が必須（PowerShell 5.1 は DPI 非対応で座標が仮想化される）。
  セル幅の較正は 2 点プローブだと量子化誤差が大きい（4 行差か 5 行差かで 25%）ので、trace が返す `@col,row` で
  狙いを補正する反復にした
- PowerShell の `@($a + 240, $b + 120)` は `$a + @(240, $b) + 120` と解釈される（カンマが `+` より強い）

## 2026-09-07 — 「Claude の処理中／処理後も打鍵がかくかくする」の調査と対策（v0.1.12）

ブランチ: `fix/typing-while-processing`

### 報告と調査

v0.1.11（アイドル時の打鍵）を本人が「直った気がする」と確認した直後の報告:
**「Claude Code が処理中だと入力表示が遅い。処理が終わってもかくかくしたままになる」**。

読み取り専用監査（3 レンズ → 12 候補 → 反証チェック 22 エージェント）の結論は
「ccnest 側に >20ms を単独で説明できる機構は無い。既知の寄与は合計 +13ms 程度で、
未計測の大物は Claude Code 側」。そこで**処理中に信用できる計測**を作った。

### 計測ハーネス（`scripts/latency/`）

打鍵ごとに `child_render`（子がエコーを返すまで）と `present`（ccnest が描くまで）を
分離する。エコーの同定は PTY 生バイトから行い、注入文字は非 ASCII（`♠♥♦…`）にして
VT エスケープ列との誤検出を無くした。処理前・処理中・処理後の 3 相を 1 プロセスで測る。

**ハーネス作りで踏んだ罠（すべて実害あり）**:

- `wt -w new` は Windows Terminal がプロセスを再利用すると**ユーザーの既存ウィンドウの
  タブ**として開く。13:08 の実行では注入した 19 打が全て別ウィンドウへ行った
  （ccnest の入力トレース 0 件）。以後 `conhost.exe <bat>` で独立ウィンドウにし、
  **前面ウィンドウが自分のプロセスツリーに属することを検証**してから打つようにした
- 1 打ごとにもフォーカスを検証する。13:32 の実行では途中で前面を奪われ 19 打中 17 打が
  他所へ流れていた
- 最初の 1 打が ccnest に届かなければ即中止（プロンプト文字列を未知の窓へ打たない）
- `~ [ ? > %` 等の ASCII 記号は VT シーケンス内にも現れるためエコー同定に使えない
- `tool` / `flood` はプランモードだと承認待ちで止まる → 権限モードを外す

### 計測結果（2026-09-07、before = v0.1.11、after = 本版。各相 19 打、p50/p90 ms）

**マウスを動かしながら打つ（アイドル・API 不要）**

| | 同一入力での描画回数 | 打鍵→画面 p50 / p90 |
|---|---|---|
| before | 376 | 11 / 22 |
| after | **151** | 11 / **17** |

**Claude が忙しいとき（40 秒間じわじわ出力するツール実行）**

| 相 | before total | after total | before ccnest 分 | after ccnest 分 |
|---|---|---|---|---|
| 処理前 idle | 12 / 23 | 10 / 19 | 2 / 6 | 2 / 4 |
| 処理中 busy | 9 / 30 | 8 / 28 | 2 / 3 | 2 / 6 |
| 処理後 idle | 8 / 12 | 10 / 13 | 2 / 5 | 2 / 6 |

- **ccnest 側（`present`）はどの状態でも 2ms（p50）/ 3〜6ms（p90）**。処理中に伸びるのは
  `child_render`（21 → 29ms p90）＝ **Claude Code 自身の描画**。監査の R2（Ink の
  レンダ throttle 16ms）と一致する
- **「処理後も遅いまま」は新規セッションでは再現しなかった**（処理後 idle は処理前と同等）。
  本人環境との差は、長い会話履歴・同時に走る 4 つの ccnest と 5 つの claude・
  Windows Terminal ホスト・**そして 4 窓のうち 2 窓が v0.1.10 のまま**（2026-09-06 22:06 の
  exe 差し替え以前に起動）であること

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/event.rs | 0.7 | `echo_pending`: キー書き込みから既定 100ms 以内に届く最初の出力は出力フレーム cap を免除して即描く（ストリーミング中だけエコーが遅れる非対称を解消）。Moved だけのバッチでは再描画しない（メニュー・ドラッグ中を除く）。`parse_ms_override` で 3 定数を env 上書き可能に |
| src/app.rs | 0.3 | `echo_pending` / `last_forwarded_move` を保持 |
| src/claude/launcher.rs | 1.3 | `should_pass_env`: `WT_SESSION` / `TERM_PROGRAM` / `ConEmu*` / `TMUX` 等を子へ渡さない |
| scripts/latency/ | - | 計測ハーネス一式（新規） |

守った不変条件: 保留矢印 flush は drain + `process_batch` 直後、`last_output_draw` の更新は
出力起因のときのみ（ストリーミングの束ね方を変えない）、`is_paste_candidate` の Press/Release 許容。

### 検証

- `cargo test --all` 241 件緑、`cargo clippy --all-targets -- -D warnings` 警告なし
- 上表の実測（`scripts/latency`）。処理中の打鍵は 19/19 エコー同定、取りこぼし 0

## 2026-09-06 — 文字入力のもっさり／かくかく表示の修正（v0.1.11）

ブランチ: `fix/typing-latency`

### 症状と根本原因

Claude Code ペインでの文字入力が、素の Windows Terminal + claude より明らかに
遅く、表示がかくかくする（常に一定のもっさり。サイドバー非表示・スクロールは問題なし）。

- **主因 1**: イベントループが `draw → event::poll(30ms) → drain` の単一スレッドで、
  PTY reader スレッドがループを起こす手段を持たなかった。キーを子へ書いた直後に
  poll で寝るため、エコーは次のタイムアウトまで描かれない。Windows の既定タイマー
  分解能 15.6ms で待ちが切り上げられ、実質 31〜47ms。出力中の描画も約 25〜31fps 上限
- **主因 2**: バッチ末尾が Char/Enter/Tab なら毎回 `event::poll(5ms)` でペースト
  burst を待ってから転送していた（実質 16ms／打）。単発キーは `classify_run` で
  絶対にペーストにならないのに待っていた
- 副次: 描画クロージャから毎フレーム `pane.resize`（同サイズでも ResizePseudoConsole
  + vt100 set_size×2）、無条件 33fps 描画とセルごとの String 確保、1KB LineWriter
- 計測: PowerShell / Node の両方で `Wait(5ms)`≈16ms・`Wait(30ms)`≈33ms を実測。
  4 レンズ並列監査 → 10 候補 → 2 視点の反証チェックで主因 1 だけが生存、主因 2 は加算

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/wake.rs | 0.1 | 新規。`now_us` / `OutputStamp`（計測）/ `LoopMsg` / `OutputWaker`（未処理 1 通に間引く出力通知） |
| src/event.rs | 0.6 | ループを `recv_timeout` 一本に。入力ポンプスレッド `spawn_input_pump`（read + poll(0) drain で 1 通に束ねる）、`absorb`、`should_extend_burst`（Press 2 つ以上 or Event::Paste のときだけ burst 延長）、`extend_paste_burst`（出力通知では窓を延長しない）、`sync_pane_sizes`。dirty ゲート描画（出力は 8ms で束ね、入力は即描画）。`CCNEST_LATENCY_TRACE` |
| src/app.rs | 0.2 | wake チャネルの生成・配布、`pane_visible`、計測用フィールド |
| src/pane/mod.rs | 0.1 | `waker` / `last_size` / `resize_if_changed`（純関数 `next_size`）。respawn で last_size リセット |
| src/pane/pty.rs | 0.1 | `ReaderHooks`（stamp + waker）。reader は parser 更新後・ロック外で通知。`CCNEST_PTY_DUMP` で生バイト記録 |
| src/ui/mod.rs | 0.8 | 描画クロージャから `pane.resize` を撤去。`PaneCells` のセル文字列をスクラッチ再利用 |
| src/main.rs | 0.1 | stdout を 1MB BufWriter で包む |
| src/claude/launcher.rs | 1.2 | `spawn_claude` / `spawn_shell` が `ReaderHooks` を受け取る |
| vendor/vt100-0.15.2 | - | `Cell::write_contents`、`Grid::set_size` の同サイズ早期 return |
| Cargo.toml | - | 0.1.10 → 0.1.11 |

守った不変条件: 保留矢印 flush は drain + `process_batch` 直後（v0.1.10）。
`is_paste_candidate` の Press/Release 許容。classic モード既定。

### 検証

- 単体: `should_extend_burst` 6 件、`OutputWaker` 2 件、`next_size` 3 件、
  `format_latency_line` 2 件、vt100 パッチ 2 件を追加（計 246 件緑）
- E2E: `CCNEST_LATENCY_TRACE=1` で修正前後のバイナリに同じ 30 打鍵（SendInput、
  60ms 押下 + 120ms 間隔）を送り、`%APPDATA%\ccnest\latency-trace.log` の p50/p90/p99 を比較

### 計測結果（2026-09-06、Windows 11 26200 / WT 1.24 / Claude Code 2.1.263）

| 条件（打鍵→画面 total, ms） | 修正前 p50 / p90 / p99 | 修正後 p50 / p90 / p99 |
|---|---|---|
| Claude ペイン | 14.6 / 46.5 / 55.8 | **9.1 / 12.0 / 23.7**（うち約 7ms は Claude Code 自身の描画） |
| Claude ペイン burst_wait（ペースト判定待ち） | 10.0 / 13.9 / 14.2 | 0 / 0 / 0 |
| cmd.exe ペイン（ccnest 自身の遅延） | 14.4 / 46.7 / 47.4 | **1.3 / 1.7 / 2.0** |
| アイドル CPU（5 秒平均） | 1.6〜2.5% | 0.0〜0.3% |

修正前の p90 側の山（31〜47ms）が「かくかく」の正体（30ms poll の量子化。キーを離す
イベントがループを起こした打鍵だけ速く、残りはタイムアウト待ち）。

### 計測ハーネスの教訓（scratchpad `lat/measure.ps1`）

- `System.Windows.Forms.SendKeys` はジャーナルフック経由で打鍵が数百 ms 単位に束ねて
  届く。打鍵間隔を制御したいときは `SendInput`（KEYEVENTF_UNICODE、down/up 別送）を使う
- 押下→離すを連続で送ると、離すイベントが旧ループを起こして 30ms 待ちが隠れる。
  人間と同じく 60ms 程度ホールドしてから離す
- Claude Code は初見のフォルダで「trust this folder?」ダイアログを出し、打鍵はそこに
  吸われる（エコーが 1〜1.5 秒おきにしか来ず、conhost が出力を溜めていると誤診した）。
  計測用 cwd は `~/.claude.json` で信頼済みのフォルダにする。`CCNEST_PTY_DUMP` で
  生バイトを見れば一発で分かる
- 同サイズ `ResizePseudoConsole` を送ると conhost は毎回 viewport を再送してくる
  （旧ビルドは 33 回/秒これを受け取って描画していた）

## 2026-08-11 — ホイールで Claude 履歴が開く回帰の修正（v0.1.10）

ブランチ: `fix/wheel-history-regression`

### 症状と根本原因

ペイン上のホイール回転で Claude Code のプロンプト履歴（`History N/100`）が開く。
2026-05〜06 に修正済みだった問題の再発。

- Windows ConPTY はホイール 1 ノッチを `Mouse(ScrollUp/Down)` と幻の
  `Key(Up/Down)`（ファントム矢印）の両方として順不同・別バッチで配信する
- 防御（`classify_arrow` の Drop/Defer + `PAIR_WINDOW`=70ms のフラッシュ）は
  無傷だったが、フラッシュ判定が `event::poll` の**前**にあったため、
  ループ 1 周が 70ms を超えて停滞すると対のホイールが**キューに未読のまま**
  保留矢印が実キー化され `\x1bOA` が子へ漏れていた
- 停滞源 = 2 秒 tick の重量化: v0.1.7 の毎 tick libgit2 `Repository::discover`、
  v0.1.8 の全ペイン `parser.lock()`（PTY リーダースレッドと競合）+
  `session.refresh()` JSONL パース、さらに非表示サイドバーの毎 tick
  フル git status walk（従来から）

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| src/event.rs | 0.5 | フラッシュを drain + process_batch 直後へ移動（停滞しても未読ホイールが先に相殺する不変条件を構造で保証）。純関数 `pending_arrow_expired` 抽出。`pending_arrow_flush` トレース追加。サイドバー非表示中は git walk スキップ + 表示遷移で即時 refresh |
| src/app.rs | 0.1 | `refresh_pane_state` を `try_lock` 化（競合時は前回値据え置き）。ブランチ探索を 10s TTL キャッシュ化（純関数 `plan_branch_refresh`） |
| Cargo.toml | - | 0.1.6 → 0.1.10（README の 0.1.7〜0.1.9 に追いつき） |

### 検証

- 単体: `pending_arrow_expired` 境界 3 件 + `plan_branch_refresh` 5 件を追加
- E2E: `CCNEST_INPUT_TRACE=1` で Claude ストリーミング中にホイール連打 →
  履歴が開かず、input-trace.log に `pending_arrow_flush` が 0 件であること

---

## 2026-07-20 — ステータスバーにモデル名 / git ブランチを常時表示

ブランチ: `feature/status-model-branch`

### きっかけ

「今このペインの Claude はどのモデルか」「今どのブランチか」が画面から分からなかった。
ブランチは `sidebar/git.rs` に実装済みだったが、サイドバーを開いて Git セクションに
切り替えたときだけ表示され、しかも参照 cwd が ccnest 起動時のものに固定されていた。

### 実装前に判明した既存バグ（本題より重い）

**`session.rs::encode_project_dir` の変換規則が実データと一致していなかった。**

```
cwd     : C:\Users\mitam\Desktop\work\1_own\10_ops\10_ClaudeCompany
実在dir : C--Users-mitam-Desktop-work-1-own-10-ops-10-ClaudeCompany
旧ccnest: C-Users-mitam-Desktop-work-90_other-ClaudeCompany   ← 不一致
```

正しい規則は「**英数字以外はすべて `-` に置換**」（非 ASCII も 1 文字 = `-` 1 個）。
`~/.claude/projects/` の実ディレクトリ 8 件すべてで旧規則は不一致（0/8）。

結果、`session_path()` は常に存在しないパスを返し、`claude_ctx.rs` の `.ok()` が
握り潰していたため、**サイドバーの Claude コンテキスト表示は恒久的に
`(no session yet)`** だった＝機能が動いていなかった。単体テスト
`encodes_windows_path` が誤った期待値 `"C-Users-me-proj"` を固定していたため
CI でも検出できていなかった。

### 変更点

| ファイル | ver | 内容 |
|---|---|---|
| `claude/session.rs` | 0.2 | encode 規則の修正 / `message.model` 抽出（`<synthetic>` 除外）/ バイト読み + 可変ウィンドウの `SessionTailer`（差分追記読み）/ `pretty_model()` |
| `sidebar/git.rs` | — | `branch_of()`（status 全走査をしない軽量版）/ unborn ブランチを `(detached)` と誤表示していたのを修正 |
| `pane/mod.rs` | — | `Pane.session: SessionTailer`。`respawn_as_shell` で `disable()` |
| `app.rs` | — | `branch_cache` / `refresh_pane_state()` / `focused_model_label()` / `focused_branch()` |
| `event.rs` | — | 2 秒 tick から `refresh_pane_state()` を呼ぶ |
| `sidebar/claude_ctx.rs` | — | 描画パスのディスク I/O を撤去（キャッシュ参照に）。`(no session yet)` と `(read error)` を分離 |
| `ui/mod.rs` | 0.4 | ステータスバー 1 行目に `cwd │ model │ ⎇ branch`。表示幅ベースの切り詰め |
| `ui/theme.rs` | 0.3 | `status_model` / `status_branch` |

### 設計上のポイント

- **描画パスから I/O を完全に排除**。`claude_ctx::rows()` は 30ms tick の描画から
  ペインごとに `read_to_string` + 全行 JSON パースをしていた（実測: 最大 18.7MB /
  約 0.15 秒）。取得は 2 秒 tick に移し、`ui::draw` はメモリを読むだけにした。
- **tail 読みは固定ウィンドウ不可**。実測で 1 行が最大 5.1MB、非 ASCII 率 37.7%。
  64KB から倍々に広げ、`b'\n'` で切ってから文字列化するので UTF-8 境界は壊れない。
- **`<synthetic>` の除外は `model` 文字列の完全一致で判定**。`message.id` が `msg_`
  始まりかどうかで判定する案は、現データでは同じ集合を返すが因果が逆なので不採用。
- **モデル名の短縮はテーブルではなく規則**（`claude-` を剥がし、末尾 8 桁日付を落とし、
  先頭を family、残る数値を `.` で連結）。将来のモデルにも効く。
- 切り詰めは cwd → ブランチ → モデルの順に削る（今回追加した情報を最後まで守る）。

### 既知の制約

- `/model` 切替は**次の assistant 応答が返るまで**表示に反映されない
  （モデル変更専用レコードが JSONL に無いため。実測で最大 80 秒の例あり）。
- rewind でセッションが別 UUID のファイルに分岐した場合は追従しない（表示が固まる）。
  `~/.claude/sessions/<pid>.json` を使う案は、ccnest が `CCNEST_CLAUDE_BIN` シム
  経由で claude を起動しており **PTY の子はシム、claude は孫**のため pid が
  一致せず不採用。mtime 追従案は同一 cwd の別ペインを掴む危険があるため不採用。
---

## 2026-07-20 — コンテキストウィンドウの自動判定（追補）

`session.rs` ver0.3。上の作業で「200k 固定なので 1M セッションだと
`237/200k (100%)` と嘘の表示になる」という制約が残っていたのを解消した。

### 調べたこと（結論: 直接の手がかりは無い）

セッションが 200k / 1M どちらの窓で動いているかを**ディスクから知る手段は無い**。

| 候補 | 判定 |
|---|---|
| transcript の `message.model` | `[1m]` サフィックスを**落として**記録される |
| transcript の他フィールド | `context_management` は常に `null`、`context_window`/`max_tokens`/`betas` は存在しない。`effort` は thinking effort であって窓ではない |
| `~/.claude/sessions/<pid>.json` | model フィールド自体が無い |
| `~/.claude.json` の `lastModelUsage` | `[1m]` は入るが「前回セッションの複数モデル合算」。当該プロジェクトでは `{}` で空、`lastSessionId` も稼働中セッションと不一致 |
| `additionalModelOptionsCache` | モデル選択メニューの中身であって選択結果ではない（実際 Opus 稼働中に Fable を載せていた） |
| `.toolUseResult.resolvedModel` | `[1m]` 付きで存在するが、直近25セッション中**7件(28%)にしか無く**、しかも親と別モデルを指す実例あり（親 `fable-5` / resolvedModel `opus-4-8[1m]`）。使うと誤情報になる |

> 補足: 生ログに対する `grep '[1m]'` は 25/25 件ヒットするが全て偽陽性。
> 注入される skill 一覧の `claude-api` 説明文に `[1m]` が文字列として含まれるため。
> JSON をパースして `.toolUseResult.resolvedModel` を読む以外に手は無い。

### 採った方針: 片方向にだけ確実な推論

累計使用量が 200k を**超えた**なら、その窓は物理的に 200k ではありえない
（プロンプトが自分の窓に収まらない）。よって収まる最小の段階まで繰り上げる。
逆向き（200k を超えていない → 200k の窓だ）は**言えない**ので推論しない。

- `CONTEXT_WINDOW_TIERS = [200_000, 1_000_000]`
- `SessionInfo.peak_used` は単調増加。compact で使用量が落ちても窓は 1M のまま
- `CCNEST_CONTEXT_WINDOW` の明示指定は推論より優先

実データでの効果:

```
227664 / 1000000 ( 23%)  Opus 4.8     ← 従来は 227664/200000 = 100%
358647 / 1000000 ( 36%)  Opus 4.8     ← 同上
121287 /  200000 ( 61%)  Opus 4.8     ← 判断材料が無いので据え置き（正しい挙動）
```

### 残る制約

- セッション開始直後〜200k を超えるまでは 1M セッションでも 200k と表示される。
  これは「知らないことを知らないと言う」正しい挙動だが、正確さが要るなら
  `CCNEST_CONTEXT_WINDOW=1000000` を明示する。
- ccnest を再起動した直後、compact 済みで使用量が 200k を下回っているセッションは
  200k と再推定される（tail 読みの窓に過去のピークが入らないため）。
