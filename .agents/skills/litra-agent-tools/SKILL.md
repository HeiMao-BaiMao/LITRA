---
name: litra-agent-tools
description: >-
  LITRA のチャットエージェントループ、ツール定義・JSON Schema 検証 (tool_validation)、hashline 原稿編集 ([episodeId#TAG])、エディタ UTF-8/UTF-16 境界、設定エンティティ ID 不変性、ジャンルチャット知識候補フローを調査・追加・検証する開発用 Skill。
  Build, debug, and validate LITRA's main chat tools (57 tools), genre chat tools (23 tools), tool_validation JSON Schema subset, hashline manuscript patching, direct_writing mode gating, and Tauri tool commands.
  AI 通信・認証は litra-ai-workflows、生成プロンプト・Craft 監査は litra-prompts-and-craft、文章からのジャンル構築・設計図統合は litra-genre-workflows を併用すること。
---

# LITRA エージェントツール・Hashline 原稿編集・ジャンルチャット (`litra-agent-tools`)

LITRA のメインチャット（57 ツール）・ジャンルチャット（23 ツール）のエージェント実行ループ、ツール引数スキーマ検証、hashline パッチ編集、および設定・ジャンルデータの整合性を安全に変更するための開発用 Skill（文章からのジャンル帰納パイプラインの詳細は [`litra-genre-workflows`](../litra-genre-workflows/SKILL.md) を参照）。

---

## 1. 現役 WASM 実装とバックエンド旧コード（DEAD Trap）の境界

編集前に必ず以下の生死境界を確認すること。

### 本番で動作している経路（LIVE）
- **メインチャットエージェントループ（最大 16 ラウンド）**:
  - `frontend-rs/src/windows/main_app/agent_tools.rs`（ループ本体、`available_definitions`, `verify_tool_call_need`, 重複呼び出し遮断、進捗カード描画、ルート 14 ツール）
  - サブモジュール: `agent_tools/{project,writing,craft,common_sense,genre}.rs`
  - 呼び出し元: `frontend-rs/src/windows/main_app/ai_actions.rs::chat`（`/clear`, `/new`, `direct_writing` 時の末尾 12,000 字注入、出力上限時の最大 2 回自動継続）
- **ツール許可リスト・引数スキーマ検証**:
  - `frontend-rs/src/ai/tool_validation.rs::validate_call`（メインチャット・ジャンルチャット双方で `execute()` 前に必ず実行）
- **Hashline 原稿読み取り・パッチ編集（すべて WASM 側で実行）**:
  - `frontend-rs/src/hashline/`（トークナイザ、パーサ、`[episodeId#TAG]` xxh32 指紋、`InMemorySnapshotStore`、`seen_lines` 検査、LCS 行ずれ自動復旧）
  - `frontend-rs/src/windows/main_app/hashline_tools.rs`（`getEpisodeLines`, `findEpisodeLines`, `editEpisode` → `projects::write_episode` + Tauri `append_edit_log`）
- **ジャンルチャット・ジャンル知識管理（最大 12 ラウンド）**:
  - `frontend-rs/src/windows/genre_chat/{mod,tools}.rs`, `frontend-rs/src/data/genres/{prompts,knowledge,analyzer,segmentation,repository}.rs`（詳細は [`litra-genre-workflows`](../litra-genre-workflows/SKILL.md)）
- **現役のバックエンド Tauri コマンド**:
  - `src-tauri/src/tools.rs`: `edit_episode_text_batch`（`editEpisodeBatch` 用）、`append_edit_log`、`get_edit_log`、`list_episodes_with_summaries`、`retrieve_episode_content`、`save_episode_summary*`
  - `src-tauri/src/settings.rs` & `settings/updates.rs`: キャラクター・世界観 CRUD と ID 不変マージ

### 呼び出し元ゼロのバックエンド旧コード（DEAD — 編集しても無効）
- `src-tauri/src/context.rs` および `src-tauri/src/context/*` 全ファイル（本番の文脈構築は WASM `main_app/prompt_context.rs`）
- `src-tauri/src/tools.rs` の旧 3 コマンド: `edit_episode_text`, `get_episode_lines`, `find_episode_lines`（WASM `hashline_tools.rs` に置換済み）
- `src-tauri/src/genre_search.rs`: `rebuild_genre_search_index`, `search_genre`（本番の `searchGenreSourceText` は WASM メモリ内スキャン）
- `frontend-rs/src/windows/main_app/generation/old_prompts/tool_guidance.txt`（本番は `agent_tools.rs::build_tool_guidance`）

---

## 2. 絶対に壊してはならない契約（Invariants）

### A. ターンの広告ツール一覧 ＝ 実行許可リスト（Mode & Episode Gating）
- `available_definitions(direct_creative_edit, has_episode)` がそのターンに広告した `definitions` をそのまま `tool_validation::validate_call(&definitions, &call.name, &call.input)` に渡す。モデルがモードで隠されたツール名を返しても `execute()` 前に拒否する。
  - `direct_creative_edit == true`（直接執筆モード）: `continuePassage`, `rewritePassage`, `lineEditPassage` を除外し、`editEpisode`（hashline）による直接編集のみ許可する。
  - `has_episode == false`（エピソード未選択）: `editEpisode`, `editEpisodeBatch` を除外する。
- モデルのテキスト応答だけで「保存・編集しました」と扱わない。必ずツールが実際に成功結果を返したときのみ状態更新・完了表示を行う。

### B. `tool_validation.rs` の JSON Schema サブセット厳守
`tool_validation.rs` が検証でき、かつ OpenAI / Anthropic / Gemini 全プロバイダーのワイヤー仕様で拒否されない**制限サブセットのみ**をツール `inputSchema` に使用すること:
- **使用可能**: 単一文字列 `"type"`（`"object" | "array" | "string" | "boolean" | "integer" | "number" | "null"`）、`"enum"`、`"required"`、`"properties"`、`"additionalProperties"`（原則 `false`。任意拡張フィールドを許す `updateCharacter.updates` と `updateWorldEntry.updates` のみ `true`）、`"items"`（単一オブジェクトスキーマのみ）、`"minItems"` / `"maxItems"`、`"minimum"` / `"maximum"`。
- **使用禁止（ローカル検証素通り＋Gemini 等で HTTP 400 の原因）**:
  - 配列型 `"type": ["string", "null"]`（ローカルの `as_str()` が `None` になり型検査が完全にスキップされる！）
  - `anyOf`, `oneOf`, `allOf`, `not`, `$ref`, `if`/`then`/`else`, タプル配列 `items: [...]`
  - 未実装制約 `minLength`, `maxLength`, `pattern`, `format`, `uniqueItems` 等に依存したセキュリティ境界（空文字禁止は必ず Rust 実行関数内の `required()` で検査する）

### C. Hashline 編集・UTF-16 境界・`RefCell` 借用安全
- `editEpisode` は `[episodeId#TAG]`（4桁 16進 xxh32 指紋）と `seen_lines`（同セッションの `getEpisodeLines` / `findEpisodeLines` で実際に表示した行番号）を検証する。未読行へのアンカー編集や未知 `#TAG` は書き込みゼロで拒否する。
- ブラウザ `<textarea>` の `selection_start()` / `selection_end()` は **UTF-16 コード単位**であるため、Rust の `&str` をスライスする前に必ず `utf16_to_byte` で UTF-8 バイト境界へ変換する。
- 非同期 `.await`（Tauri `invoke` や AI ストリーム待機）を跨いで `Rc<RefCell<State>>` の `borrow()` / `borrow_mut()` を保持してはならない（ストリームコールバックやウィンドウイベントが再入してパニックする）。詳細は [`references/hashline-and-editor-safety.md`](./references/hashline-and-editor-safety.md) を参照。

### D. エンティティ ID 不変性とジャンル知識の承認境界
- `updateCharacter` / `updateWorldEntry`（`src-tauri/src/settings/updates.rs::merge_updates`）および `updateRelationship` は**レコード `id` の変更を拒否**する（人間関係の参照破壊を防ぐ）。同一 `id` の再送と `customFields` / 拡張項目は維持する。
- ジャンルチャットの AI ツール（`proposeGenreKnowledge*`）はすべて `status: "pending"` の**未承認候補 (`KnowledgeCandidate`)** を追加するのみとし、採用済み知識 (`KnowledgeItem`, `status: "active"`) への昇格・履歴リビジョン更新はジャンルライブラリ UI でのユーザー承認操作だけに限定する。

---

## 3. 新規ツール追加・既存ツール変更チェックリスト

1. サブモジュールの `NAMES` 定数、`handles()`、`definitions()`、`execute()`（および必要なら `agent_tools.rs` の `summarize_tool_input` / `summarize_tool_output` / `build_tool_guidance`）を漏れなく更新したか。
2. `inputSchema` のすべての `object` ノードに `"additionalProperties": false` を設定し、禁止キーワード（`anyOf`/`oneOf`/配列 `type` 等）を使っていないか。
3. 実行中のキャンセル（`let epoch = ai::cancellation_epoch();` → `.await` 前後の `ai::ensure_not_cancelled(epoch)?`）を入れ、停止操作後に後続の保存や次ラウンドが走らないようにしたか。
4. 原稿や要約を変更するツールで、`state` 同期と必要に応じた `rebuild_search_index` / `append_edit_log` を呼んでいるか。

---

## 4. 検証手順

1. **ツール定義・ディスパッチ・JSON Schema サブセット・Tauri コマンド対応の静的検査**:
   ```powershell
   python .agents/skills/litra-agent-tools/scripts/verify_agent_tools.py
   ```
2. **フロントエンド単体テスト（`tool_validation`, `hashline`, `agent_tools` 各モジュール）と WASM 型検査**:
   ```powershell
   cargo test --locked --manifest-path frontend-rs/Cargo.toml --lib
   cargo check --locked --manifest-path frontend-rs/Cargo.toml --target wasm32-unknown-unknown
   ```
3. **バックエンド `tools.rs` / `settings/updates.rs` を変更した場合**:
   ```powershell
   cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
   cargo test --locked --manifest-path src-tauri/Cargo.toml
   ```

---

## 5. 詳細リファレンスと付属スクリプト

- [`references/tool-catalog-and-loop.md`](./references/tool-catalog-and-loop.md): メインチャット全 51 ツール＋ジャンルチャット全 18 ツールの完全カタログ、モード別ゲーティング表、ループ制御（`verify_tool_call_need`・重複遮断・空応答回復・長さ継続）、`tool_validation.rs` 詳細仕様、ジャンル候補承認階層
- [`references/hashline-and-editor-safety.md`](./references/hashline-and-editor-safety.md): Hashline 文法（`SWAP`/`DEL`/`INS.*`）、`[episodeId#TAG]` と `seen_lines`・LCS 自動復旧の仕組み、`editEpisodeBatch`、UTF-16/UTF-8 境界、`RefCell` 非同期安全、ID 不変性規則
- [`scripts/verify_agent_tools.py`](./scripts/verify_agent_tools.py): 全ツールの定義↔ディスパッチ双方向一致、JSON Schema サブセット準拠、Tauri `invoke` 対応を検証するスクリプト
