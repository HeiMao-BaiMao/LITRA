---
name: litra-ai-workflows
description: >-
  LITRA の AI 通信基盤・プロバイダー接続・ロール別モデル解決・Thinking/Effort 制御・OAuth/資格情報保存・SSE ストリーム解析・Web 検索フォールバックを調査・修正・検証する開発用 Skill。
  Trace, repair, and test LITRA's AI transport, provider catalog (default-providers.json / providers.json), role resolution (chat/writing/judgment/background), reasoning/thinking wire serialization, Codex/Copilot OAuth & keyring chunks:v2 storage, SSE stream parsers, and headless connection tests.
  小説執筆パイプラインやプロンプト文面は litra-prompts-and-craft、チャット用ツールや hashline 編集は litra-agent-tools を併用すること。
---

# LITRA AI 通信・認証・ストリーム基盤 (`litra-ai-workflows`)

LITRA は **Rust/WASM フロントエンド (`frontend-rs/`) + Tauri 2 バックエンド (`src-tauri/`)** 構成の執筆アプリであり、Node/Vite アプリではない。この Skill は開発・保守用の手順書であり、LITRA アプリ内の実行時プラグイン機構ではない（登場人物設定の `skills` / `specialSkills` は作品メタデータ）。

関連領域を変更する場合は以下の Skill も参照する:
- 生成パイプライン・プロンプト・`<reference_data>`・Craft/品質監査: [`litra-prompts-and-craft`](../litra-prompts-and-craft/SKILL.md)
- チャットエージェントループ・51/18 ツール定義・`tool_validation`・hashline 原稿編集: [`litra-agent-tools`](../litra-agent-tools/SKILL.md)
- 静的契約検査・ヘッドレス試験・マルチエージェント監査の実行: [`litra-ai-audit`](../litra-ai-audit/SKILL.md)

---

## 1. 最初に確認する実行経路と「未接続ポート」の罠

編集前に必ず `ccc search` またはコード検索で**実際にリクエスト経路へ接続されている実装**を確認する。TS 版からの移植ファイルの一部は単体テストのみで本番通信に接続されていない。

### 本番で動作している経路（LIVE）
- **フロントエンド通信入口**: `frontend-rs/src/runtime/ai.rs`
  - `catalog()` → Tauri `ai_provider_catalog`
  - `selection(role)` / `role_defaults(role)` / `forced_tool_choice(...)` → Tauri `ai_runtime_config`
  - `generate` / `generate_with` / `generate_streaming` / `agent_turn` / `agent_turn_observed` → inline JS `streamTauriAi` 経由で Tauri `ai_stream_text`（`Channel<AiStreamEvent>`）を呼び出し
  - `cancel_active()` → `CANCELLATION_EPOCH` を進め、`ACTIVE_REQUESTS` 全件へ Tauri `ai_cancel` を送信
- **フロントエンドで有効な AI 補助モジュール**:
  - `frontend-rs/src/ai/capability.rs::resolve_forced_tool_choice`（強制ツール選択のプロバイダー互換判定）
  - `frontend-rs/src/ai/structured_output.rs::generate_structured_object`（`submit_structured_output` ツール＋テキスト JSON フォールバック）
- **バックエンド実効解決・通信・認証・ストリーム**:
  - ロール・プロバイダー・モデル・上限解決: `src-tauri/src/ai/config.rs` (`ai_runtime_config`, `ai_provider_catalog`, `ai_settings_snapshot/save/reset`)
  - リクエスト検証・プロトコル別 JSON ボディ構築: `src-tauri/src/ai/types.rs` (`AiTextRequest::validate_model_options`, `body`), `src-tauri/src/ai/effort_control.rs`
  - レート制御・リトライ・ストリーム先頭検査: `src-tauri/src/ai/transport.rs`, `src-tauri/src/ai/providers/*.rs`
  - マルチターン履歴変換: `src-tauri/src/ai/messages/{openai,anthropic,google}.rs`
  - SSE フレーム分割・状態機械: `src-tauri/src/ai/stream/{mod,state,openai,anthropic,google}.rs`
  - OAuth・資格情報チャンク保存: `src-tauri/src/ai/auth/store.rs`, `src-tauri/src/ai/oauth/{flow,copilot}.rs`, `src-tauri/src/codex_oauth.rs`, `src-tauri/src/secrets.rs`
  - Web 検索・取得: `src-tauri/src/web_search.rs`, `src-tauri/src/web_fetch.rs`
  - 初期プロバイダー定義: `config/default-providers.json`

### 本番リクエスト未接続の TS 移植コード（DEAD / Test-Only Trap）
以下のファイルを変更しても**実際の HTTP ペイロードや設定解決は変わらない**。仕様変更時は必ず `src-tauri/src/ai/config.rs` / `types.rs` を正本として修正すること:
- `frontend-rs/src/ai/role_settings.rs`（`#![allow(dead_code)]`。実効解決は `src-tauri/src/ai/config.rs::ai_runtime_config`）
- `frontend-rs/src/ai/provider_options.rs`（`#![allow(dead_code)]`。ワイヤー構築は `src-tauri/src/ai/types.rs` と `providers/*.rs`）
- `frontend-rs/src/ai/capability.rs` の UI 制御ヘルパー群（`get_control_type` 等。設定画面 `windows/main_app/settings/mod.rs` は現在 `provider_id` で表示行を切替）
- `frontend-rs/src/ai/cache_observability.rs` の集計関数（`runtime/ai.rs` は `AiStreamEvent::Usage` を無視）
- `src-tauri/src/context/` 配下すべて（Tauri コマンド未公開・呼び出し元ゼロ）

---

## 2. 絶対に壊してはならない契約（Invariants）

1. **ロール分離 (`chat` / `writing` / `judgment` / `background`) の維持**:
   - チャットバーの一時選択（`selected_provider` / `selected_model`）を `provider_override` / `model_override` として渡してよいのは `"chat"` ロール（および選択範囲講評 `feedback_selection`）のみ。`"background"`（要約・取り込み分類）、`"writing"`、`"judgment"` にチャットの一時モデルを上書きしてはならない。
   - `openaiReasoningEffort` と `deepseekReasoningEffort` を相互に漏洩させない。
   - 詳細な優先順位・フォールバック規則は [`references/provider-and-role-contracts.md`](./references/provider-and-role-contracts.md) を参照。
2. **Reasoning / Thinking モデルの出力上限とプロトコル制約**:
   - `max_output_tokens` に 8,192 や 32,768 などの固定ハードキャップを再導入しない（思考トークンが出力枠を消費し、本文が空で途中終了する）。
   - `gpt-6-astra` の `OpenaiResponses` では `effort_control::plan_stable_effort` によりトップレベル `reasoning.effort` を初回値に固定し、変更時は `input` 配列へ `configuration_update` を挿入してプロンプトキャッシュを維持する。
   - DeepSeek V4 系や Anthropic adaptive thinking 系では `tool_choice: "required"` / `"any"` が API エラーになるため、`resolve_forced_tool_choice` と `validate_model_options` の整合を保つ。
3. **ストリームのチャンク境界・未完了ツール・マルチターン再生**:
   - SSE 分割（`stream::take_events`）は UTF-8 デコード前のバイト列で `\r\n\r\n` / `\n\n` を切り出す（マルチバイト日本語文字の分断破壊を防ぐ）。
   - 未完了の `PendingToolCall` を残した終了や、`Finished` 未到達の EOF 切断を正常完了として扱わない（`validate_completion`）。
   - ツール実行後の次ラウンドへ `responsesItems`（`id` を除去した encrypted reasoning + hosted search）、`anthropic-thinking-block`（`signature` 保持）、`google-server-part`、DeepSeek 用 `reasoning_content` を欠落なく再生する。
   - 詳細は [`references/streaming-and-oauth.md`](./references/streaming-and-oauth.md) を参照。
4. **資格情報と OAuth の原子性 (`chunks:v2`)**:
   - `litra-settings.json` には API キー平文を絶対に書き込まず（保存時に `""` へ消去）、OS 資格情報ストア（service `"org.hmbm.litra"`）へ保存する。
   - OAuth 資格情報は Windows Credential Manager の UTF-16 長制限対策として `<= 1000` UTF-16 units ごとに分割し、全チャンク書き込み＋キャンセル確認後にマニフェスト `oauth:<provider> = "chunks:v2:<generation>:<count>"` を切り替える。
5. **`scripts/ai-connection-tests` との同期義務**:
   - `scripts/ai-connection-tests/build.rs` は `src-tauri/src/ai/mod.rs` を `"use std::"` 位置で切り出し、固定配列 `["auth", "config", "effort_control", "messages", "models", "oauth", "providers", "stream", "transport", "types"]` を `#[path = ...]` で直接取り込む。
   - `src-tauri/src/ai/` に新サブモジュールや外部クレート依存を追加した場合、`scripts/ai-connection-tests/build.rs` と `scripts/ai-connection-tests/Cargo.toml` を必ず同時更新する。

---

## 3. 安全な検証手順（本番副作用なし）

実 API キーの読み取り、実 OAuth ログイン、課金が発生するライブ通信、公開・push はユーザーの明示指示がない限り行わない。ローカルのモック HTTP とヘッドレス回帰ハーネスで検証する。

1. **AI 基盤の静的契約チェック（最初に実行）**:
   ```powershell
   python .agents/skills/litra-ai-workflows/scripts/verify_ai_infra.py
   ```
2. **ヘッドレス AI 通信・認証・ストリーム回帰テスト（GTK/Tauri 不要・本番 `src-tauri/src/ai/` を直接コンパイル）**:
   ```powershell
   cargo test --locked --manifest-path scripts/ai-connection-tests/Cargo.toml
   ```
3. **フロントエンド単体テストと WASM 型検査**:
   ```powershell
   cargo test --locked --manifest-path frontend-rs/Cargo.toml --lib
   cargo check --locked --manifest-path frontend-rs/Cargo.toml --target wasm32-unknown-unknown
   ```
4. **Tauri バックエンド全体テストと Clippy（OS 依存ライブラリがある環境）**:
   ```powershell
   cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
   cargo test --locked --manifest-path src-tauri/Cargo.toml
   ```
   ※ `src-tauri` は CI で `clippy -D warnings` が必須。`Cargo.lock` が変わった場合は `node scripts/generate-licenses.mjs` でライセンスファイルのドリフトがないかも確認する。

報告時は「静的検査・モック/ヘッドレス単体テストで検証した範囲」と「実プロバイダー通信・OS 資格情報ストア・実デスクトップ UI で未検証の範囲」を明確に区別して記載すること。

---

## 4. 詳細リファレンスと付属スクリプト

- [`references/provider-and-role-contracts.md`](./references/provider-and-role-contracts.md): 4ロール解決表、`providers.json` マージ仕様、プロトコル別 URL/ボディ変換、Thinking/Effort と `effort_control.rs`、構造化出力、Web 検索フォールバック詳細
- [`references/streaming-and-oauth.md`](./references/streaming-and-oauth.md): `AiStreamEvent` 一覧、SSE 状態機械とプロトコル別マルチターン再生、`chunks:v2` 資格情報ストア、Codex/Copilot OAuth フロー、`oauth_ui.rs` の競合注意点
- [`scripts/verify_ai_infra.py`](./scripts/verify_ai_infra.py): `ai-connection-tests/build.rs` 同期・`default-providers.json` 整合・Tauri AI コマンド対応の自動検査スクリプト
