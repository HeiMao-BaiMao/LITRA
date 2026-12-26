# プロバイダー・ロール解決・ワイヤープロトコル契約

対象コード:
- `src-tauri/src/ai/config.rs` (`ai_runtime_config`, `ai_provider_catalog`)
- `src-tauri/src/ai/types.rs` (`ProviderApiType`, `AiTextRequest::validate_model_options`, `AiTextRequest::body`)
- `src-tauri/src/ai/effort_control.rs` (`plan_stable_effort`)
- `src-tauri/src/ai/providers/{mod,codex,copilot,opencode,plamo,sakura}.rs`
- `frontend-rs/src/ai/{capability,structured_output}.rs`
- `src-tauri/src/{web_search,web_fetch}.rs`
- `config/default-providers.json`

---

## 1. ロール別プロバイダー・モデル解決 (`ai_runtime_config`)

ベースプロバイダーの連鎖:
- `main_provider = settings["provider"]`（未設定時 `"openai"`）
- `chat_provider = settings["chatProvider"]`（未設定時 `main_provider`）
- `background_provider = settings["backgroundProvider"]`（未設定時 `chat_provider`）

| `role` 引数 | 主な呼び出し元 | `configured_provider_id` | `configured_role_model` | `role_overrides` |
| --- | --- | --- | --- | --- |
| `"chat"` | メインチャット (`agent_tools.rs`)、ジャンルチャット (`genre_chat/tools.rs`)、ジャンル資料分析 (`genres/analyzer.rs`) | `chat_provider` | `settings["chatModel"]` | なし |
| `"background"` | エピソード要約 (`ai_actions::summary`)、フォルダ取り込み分類 (`imports/classify.rs`) | `background_provider` | `settings["backgroundModel"].or(settings["chatModel"])` | なし |
| `"writing"` | 続き執筆・書き直し・行編集改稿 (`ai_actions.rs`, `generation/mod.rs`, `agent_tools/writing.rs`) | `writingModelSource`（既定 `"main"`）で分岐:<br>・`"main"` → `main_provider`<br>・`"background"` → `background_provider`<br>・`"custom"` → `settings["writingProvider"] ?? main_provider` | ・`"main"` → `None`<br>・`"background"` → `backgroundModel.or(chatModel)`<br>・`"custom"` → `settings["writingModel"]` | `settings["writingOverrides"]` |
| `"judgment"` | `verify_tool_call_need`、構想・査読・候補比較、整合性/常識/品質/Craft 監査、取り込み再照合 (`imports/review.rs`) | `judgmentModelSource`（未設定時は旧 `continuationUseBackgroundModel == true` なら `"background"`、それ以外は `"main"`）で `"writing"` と同様に分岐 | `"writing"` と同様に `judgmentModelSource` で分岐（`"custom"` 時は `settings["judgmentModel"]`） | `settings["judgmentOverrides"]` |
| `"main"` / 省略 | フォールバック | `main_provider` | `None` | なし |

### 実効値への解決順序
1. **プロバイダー**: `provider_override`（空文字でない場合） > `configured_provider_id`
2. **プロバイダー定義カタログ優先順位**:
   `%APPDATA%/org.hmbm.litra/providers.json`（ユーザー編集可能） > 同梱 `config/default-providers.json` > バイナリ埋め込み `DEFAULT_PROVIDERS`
   - `modelsPolicy`: 既定 `"merge"`（`model.id` 単位で上書き・追加）。`"replace"` 指定時のみカスタム `models` 配列で完全置換。
3. **モデル ID (`selected_model_id`)**:
   `model_override` > `configured_role_model` > `saved_model_id(settings, provider_id)` > `provider.default_model`
   - `saved_model_id` は `settings.providerConfigs[provider_id].model` を優先し、ルートの `settings.model` は `(settings.provider ?? "openai") == provider_id` のときだけ参照する（他プロバイダーへのモデル ID 漏洩防止）。
   - **既知の注意点**: `"background"` 系で `backgroundProvider != chatProvider` かつ `backgroundModel` が空欄の場合、現状 `or_else(|| string(&settings, "chatModel"))` が無条件評価されるため、`chatProvider` 固有の `chatModel` が `backgroundProvider` へ渡り得る。変更時はこの境界をテストすること。
4. **トークン上限 (`clamp_to_cap`)**:
   - `max_output_tokens`: `settings.maxTokens ?? model.max_tokens ?? cached_copilot.max_output_tokens ?? 8192` をカタログ上限でクランプ。
   - `max_context_tokens`: `settings.maxContextTokens ?? model.max_context_tokens ?? cached_copilot.max_prompt_tokens` をカタログ上限でクランプ。
   - 設定 UI でプロバイダーやモデルを切り替えた際は `clear_token_fields` で入力欄を空にし、旧モデルの小さい上限が別モデルへ固定保存される事故を防ぐ。
5. **Reasoning / Thinking 設定の分離**:
   - `provider == "deepseek"` または `(provider == "opencode" && model.starts_with("deepseek-"))` のときのみ `"deepseekReasoningEffort"` を読み、それ以外は `"openaiReasoningEffort"` を読む。
   - `promptScaffold` はカタログの `model.writing.promptScaffold` / `model.judgment.promptScaffold` が返り、フロント側の `seed_model_scaffold_defaults` が未指定時の既定値（`"light"` または Heavy）として注入する。

---

## 2. `ProviderApiType` と接続先解決 (`connections`)

`ProviderApiType` (`kebab-case`):
- `openai-responses`: `{base}/responses`（既に `/responses` で終わる場合は重複付与しない）
- `openai-chat`: `{base}/chat/completions`
- `anthropic-messages`: `/v1` で終わる場合は `{base}/messages`、それ以外は `{base}/v1/messages`
- `google-generate-content`: `{base}/models/{model_without_prefix}:streamGenerateContent?alt=sse`

### プロバイダー固有の接続・URL 解決とレート制御
- **GitHub Copilot 動的エンドポイント切替**:
  - `ai_list_models` が `{base}/models` の `supported_endpoints` を解析し、優先順 `"/v1/messages"` → `"messages"`、`"/responses"` → `"responses"`、`"/chat/completions"` → `"chat"` で `ai-model-catalog.json` にキャッシュする。
  - キャッシュ未取得時は `copilot_fallback_connection`（`claude-*` / `*anthropic*` → `"messages"`、`gpt-*` / `*codex*` → `"responses"`、その他 → `"chat"`）へフォールバックする。
  - Base URL 優先順: ユーザー指定 `baseUrl` > OAuth 保存済み `apiEndpoint`（`github.com` ログイン時のみ `/copilot_internal/user` で取得） > `enterpriseUrl` (`https://copilot-api.<domain>`) > `connection.base_url`。
- **旧設定からの URL 自動修復 (`resolve_provider_base_url`)**:
  - `sakura` に `api.deepseek.com` が残っている場合 → `https://api.ai.sakura.ad.jp/v1`
  - `deepseek` に `opencode.ai` が残っている場合 → `https://api.deepseek.com`
  - `opencode` に `api.deepseek.com` が残っている場合 → `https://opencode.ai/zen/go/v1`
  - 任意のカスタム/プロキシ URL は書き換えない。
- **レート制限・リトライ・ストリーム先頭検査 (`transport.rs`, `providers/*.rs`)**:
  - リクエスト間隔ロック: `opencode` 最小 1,500ms、`sakura` 最小 2,500ms。
  - HTTP ステータス再試行: `opencode` (`429|500|502|503|529`, `[2s, 4s, 8s, 16s]`)、`sakura` (`429|439`, `[2.5s, 5s, 10s, 20s]`)。`Retry-After` 秒ヘッダーがあれば `[0.0, 600.0]` 秒にクランプして採用。
  - ストリーム先頭検査 (`STREAM_HEAD_LIMIT = 2048` bytes): HTTP 200 でも SSE 先頭フレームにエラーを返す `opencode`（一時障害なら再試行）と `plamo`（`event: error` 検出）を `Started` 後のストリーム処理前に検査する。

---

## 3. モデルオプション事前検証と Thinking / Effort ワイヤー仕様

### ローカル事前検証 (`AiTextRequest::validate_model_options`)
ネットワーク送信や資格情報アクセスより前に、検証済み直結モデルのみ厳格に弾く（未知モデルやカスタムプロバイダーは制限しない）:
- **`openai` + `gpt-6.1-sol` / `gpt-6-luna`**:
  - 許可 effort: `low | medium | high | xhigh | max`（`gpt-6-luna` のみ `"none"` も可。`minimal` や Sol の `"none"` はローカル拒否）。
  - `OpenaiChat` でのツール呼び出しは `gpt-6-luna` かつ `reasoning_effort == Some("none")` 以外すべてローカル拒否（`OpenaiResponses` 必須）。
- **`google` + `gemini-3.8-flash`**:
  - 許可 `thinking_level`: `low | medium | high`（`minimal` は拒否。`gemini-3.5-flash-lite` は `minimal` 可）。
- **`deepseek` + DeepSeek V4 系 (`deepseek-v4*`, `deepseek-v4.1*`, `deepseek-flash`)**:
  - 許可 `reasoning_effort`: `low | high | max`。
  - カスタムツール送信時に `tool_choice == "required"` または関数名固定がある場合はローカル拒否。

### プロトコル別シリアライズ要点 (`types.rs` / `effort_control.rs` / `providers/*.rs`)
1. **`OpenaiResponses`**:
   - `openai` / `codex` / `github-copilot` は常に `store: false`。`reasoning_effort` 指定時は `include: ["reasoning.encrypted_content"]` を付与。
   - `codex` は `max_output_tokens`・`temperature`・`top_p` を送らず、`text: { verbosity: "medium" }` と（対応モデルで）`reasoning.context: "all_turns"` を付与。
   - **`gpt-6-astra` Stable Effort (`effort_control::plan_stable_effort`)**:
     - `conversation_id`（例: `"episode:{project_id}:{episode}"` や `"thread:{thread_id}"`）単位で LRU（最大 16 会話）を保持。
     - 初回リクエストの `reasoning.effort` をトップレベル `body["reasoning"]["effort"]` に固定し、途中で effort が変化した際は `body["input"]` 配列内へ `{"type": "configuration_update", "reasoning": {"effort": "<new>"}}` を挿入する（プロンプトプレフィックスキャッシュ破棄を防ぐ）。履歴縮小・リセット時はアンカーハッシュ不一致を検知してベースラインを再初期化する。
2. **`OpenaiChat`**:
   - `gpt-6.1-sol` / `gpt-6-luna` は `max_completion_tokens` を使用。
   - DeepSeek V4 系は非思考モードで日本語出力が崩れるため、`thinking_enabled` 設定に関わらず常に `thinking: { type: "enabled" }` を送信する。
   - `opencode::normalize_body`: DeepSeek V4 系で `tool_choice` を除去し、`tool_calls` を持つ assistant の `content: ""` を `null` に正規化。
   - `plamo::normalize_body` / `sakura::normalize_body`: ツールスキーマから `$schema` と `propertyNames` を再帰除去（`plamo` は `parallel_tool_calls` と `top_k` も除去）。
3. **`AnthropicMessages`**:
   - `*fable-5*` / `*fable5*` / `*mythos-5*`: 常時 `{"type": "adaptive", "display": "summarized"}`。
   - `claude-opus-5*` / `claude-sonnet-5*` / `claude-opus-4-7*` / `claude-opus-4-8*`: `thinking_enabled == Some(false)` なら省略、有効なら `adaptive`（`default-providers.json` の既定値は `false`）。
   - その他 `claude-*`: `thinking_budget` に応じ `{"type": "enabled", "budget_tokens": ...}` または `{"type": "disabled"}`。
   - `anthropic_thinking_effort` はトップレベルではなく `output_config: { effort }` に出力。
4. **`GoogleGenerateContent`**:
   - Gemini 3 系 (`gemini-3*`) は `temperature` / `topP` / `topK` を省略。`thinking_level` 指定時は `generationConfig.thinkingConfig: { includeThoughts: true, thinkingLevel }`。

### 強制ツール選択の互換解決 (`frontend-rs/src/ai/capability.rs::resolve_forced_tool_choice`)
- `opencode` → `None`
- `deepseek` → V4 系または `thinking_enabled != Some(false)` なら `Some("auto")`、非思考時のみ `Some("required")`
- `anthropic` / (`github-copilot` + `claude-*`) → `fable` / `mythos` / `claude-opus-5*` / `claude-sonnet-5*` / `claude-opus-4-7*` / `claude-opus-4-8*` は `Some("auto")`、それ以外は `Some("required")`（ワイヤー上は `{"type": "any"}`）
- `google` (Gemini 3) / `openai` / `codex` / その他 → `Some("required")`

---

## 4. 構造化出力と Web 検索フォールバック

### `structured_output::generate_structured_object`
1. 単一ツール `submit_structured_output` (`inputSchema = json_schema`) を広告して `ai::agent_turn` を実行（`runtime::ai` が `resolve_forced_tool_choice` を自動適用）。
2. `tool_calls` に `submit_structured_output` があれば `call.input` を `T` へデシリアライズ。
3. ツール呼び出しが無い場合（`tool_choice: "auto"` や OpenCode 等）、`parse_structured_text(&turn.text)` で生 JSON → ```` ```json ```` フェンス除去 → `{...}` 部分抽出 → 文字列リテラル内の生改行/タブエスケープ (`escape_raw_json_controls`) の順にフォールバック解析する。
4. ツール呼び出しもテキストも空（`turn.text.trim().is_empty()`）のときだけ最大 1 回リトライする（非空の壊れた JSON はトークン浪費を防ぐため即エラー）。

### Web 検索の優先順位と HTTP フォールバック
- 既定優先順: `["openai-web-search", "anthropic-web-search", "google-search", "exa"]` (`settings["webSearchPriority"]`)。
- 対応条件:
  - `"openai-web-search"`: 直結 `openai` + `OpenaiResponses`（または非検索ツール無しの `OpenaiChat` + `gpt-5-search-api`）。`codex` / `github-copilot` / `opencode` は対象外。
  - `"anthropic-web-search"`: 直結 `anthropic` + `AnthropicMessages`（`web_search_20250305`, `max_uses: 5`）。
  - `"google-search"`: `google` + `GoogleGenerateContent`（Gemini 3 系はカスタムツールと併用可＋`includeServerSideToolInvocations: true`、旧 Gemini は単独時のみ）。
  - `"exa"`: 上記より前に置かれた場合、またはネイティブ非対応の場合に選択され、クライアント側の関数ツール `webSearch`（Tauri `web_search` → `https://mcp.exa.ai/mcp`）を使用する。
- ネイティブ検索が有効な間は `should_send_tool` が `webSearch` 関数宣言をワイヤーから隠す。上流 API が `400 | 404 | 405 | 415 | 422 | 501` を返した場合、`src-tauri/src/ai/mod.rs` が自動的に `search_priority = ["exa"]` で 1 回だけ再試行する。
