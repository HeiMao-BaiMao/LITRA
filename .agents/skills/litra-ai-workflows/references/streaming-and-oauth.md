# SSE ストリーム状態機械・マルチターン再生・OAuth 資格情報契約

対象コード:
- `src-tauri/src/ai/stream/{mod,state,openai,anthropic,google}.rs`
- `src-tauri/src/ai/messages/{mod,openai,anthropic,google}.rs`
- `frontend-rs/src/runtime/ai.rs`
- `frontend-rs/src/windows/main_app/agent_tools.rs` (`append_native_tool_context`, `push_responses_assistant`)
- `src-tauri/src/ai/auth/store.rs`, `src-tauri/src/secrets.rs`
- `src-tauri/src/ai/oauth/{flow,copilot}.rs`, `src-tauri/src/codex_oauth.rs`
- `frontend-rs/src/windows/main_app/settings/oauth_ui.rs`

---

## 1. SSE フレーミングと `StreamState` の完了条件

### バイト境界でのフレーム切り出し (`stream::take_events`)
- TCP チャンクは日本語 UTF-8 の 3〜4 バイト文字の途中で分割され得るため、**必ず `Vec<u8>` のまま** `\r\n\r\n`（4 bytes）または `\n\n`（2 bytes）を探してフレームを切り出してから UTF-8 デコードする。文字列へ先に変換して分割してはならない。
- 複数行の `data:` は `\n` で結合し、`data: [DONE]` で `finish(channel, state, None)` を呼ぶ。
- HTTP EOF 到達時に `buffer` に未処理の末尾データが残っていれば 1 回フラッシュした上で、`stream::validate_completion` を実行する。

### 異常終了・未完了ツールの厳格拒否 (`StreamState`)
1. **エラー封筒検出 (`stream_error`)**:
   - `event == "error" | "response.failed"`、`value["type"] == "error" | "response.failed"`、`value["error"] != null`、または Gemini の `promptFeedback.blockReason` を検出した時点で `AiStreamEvent::Error` を送出し `Err` で中断する。
2. **未完了ツールの拒否 (`state.has_pending_tools()`)**:
   - `PendingToolCall` が `start` されたまま `finish` / `finish_all` されずに終了イベントへ到達した場合、空オブジェクト `{}` として実行せず `"AI ストリームが未完了のツール呼び出しを残して終了しました。"` を返す。
   - ツール引数は JSON Object (`input.is_object()`) かつ `id`・`name` 非空を強制する（引数文字列が空 `""` の場合のみ `{}` として許可）。並列ツール呼び出しは `pending_order: Vec<String>` で到着順を維持する。
3. **完了イベントの冪等性と途中切断検知**:
   - `state.mark_finished()` は `Finished` を最大 1 回だけ送出する（`finish_reason` 到着後の末尾 `usage` チャンクは継続処理可能）。
   - HTTP ストリームが EOF になった時点で `!state.is_finished()` の場合、`validate_completion` が `"AI ストリームが完了通知前に切断されました…"` で失敗させ、途中切れの文章を正常応答として保存させない。

### `AiStreamEvent` 一覧（Tauri `Channel` ワイヤー形式）
`started`, `text_delta`, `reasoning_delta`, `tool_input_start`（フロント未消費）, `tool_input_delta`（フロント未消費）, `tool_call`, `responses_reasoning`, `responses_tool_context`, `anthropic_tool_context`, `anthropic_thinking`, `google_tool_context`, `usage`（フロント未消費）, `finished`, `cancelled`, `error`。

---

## 2. プロトコル別のストリーム解析と次ターン再生契約

ツール呼び出しを含むマルチターン会話では、思考ブロックやサーバー側検索アイテムを次ラウンドの履歴へ正確に巻き戻さないと API 400 エラーや思考文脈喪失が起きる。

| プロトコル | ストリーム受信 (`src-tauri/src/ai/stream/`) | フロント保持 (`agent_tools.rs` / `genre_chat/tools.rs`) | 次ターン送信変換 (`src-tauri/src/ai/messages/`) |
| --- | --- | --- | --- |
| `openai-chat` | `delta.content`（文字列または `type:"text"` 配列）→ `TextDelta`<br>`delta.reasoning_content` / `deepseek_reasoning` / `reasoning` → `ReasoningDelta`<br>`delta.tool_calls[*].index` で結合、`finish_reason == "tool_calls"` で `finish_all` | assistant `content` 配列に `{"type": "reasoning", "text": turn.reasoning}` と `{"type": "tool-call", ...}` を格納 | `"reasoning"` パートを連結し assistant メッセージの **`reasoning_content` フィールド**へ復元（DeepSeek Thinking のツール継続で必須） |
| `openai-responses` | `output_item.added` (`function_call`) で内部キー `item.id` (`fc_*`) と公開 ID `item.call_id` (`call_*`) を分離記録（`arguments.done` は `call_id` を省略するため上書き禁止）。<br>`encrypted_content` 付き `reasoning` → `ResponsesReasoning`<br>`web_search_call` → `ResponsesToolContext` | `push_responses_assistant` が `message["responsesItems"] = [reasoning_item, ...responses_tool_items]` を付与 | `responses_items` を assistant テキスト・`function_call` より**前**に出力。`store: false` 再送で拒否されるため `type == "reasoning"` からレスポンス固有の `"id"` を除去する |
| `anthropic-messages` | `thinking` ブロックの `thinking_delta` + `signature_delta` を結合し `content_block_stop` で `AnthropicThinking`。<br>`server_tool_use` / `web_search_tool_result` はクライアント `ToolCall` にせず `AnthropicToolContext` として送出 | `{"type": "anthropic-thinking-block", "block": ...}` と `{"type": "anthropic-server-block", "block": ...}` を格納 | `.block` をそのまま展開（暗号署名 `signature` を改変しない）。`role: "tool"` は `role: "user"` の `tool_result` 配列へ変換 |
| `google-generate-content` | `parts` 内の `thought == true` / `thoughtSignature` / `toolCall` / `toolResponse` / `functionCall` を `GoogleToolContext { part }` として丸ごと保全 | `{"type": "google-server-part", "part": ...}` を格納 | `google-server-part` が存在する場合はそれを優先再生して `thoughtSignature` とサーバーツール文脈を維持し、重複する合成 `functionCall` の二重出力を防ぐ |

### キャンセル世代 (`CANCELLATION_EPOCH`)
- `frontend-rs/src/runtime/ai.rs` は `CANCELLATION_EPOCH: Cell<u64>` と `ACTIVE_REQUESTS: RefCell<BTreeSet<String>>` を持つ。
- ツール待機中やステージ切替中（HTTP リクエストが存在しない隙間）に停止ボタンが押された場合でも、`CANCELLATION_EPOCH` が進むため直後の `ensure_not_cancelled(epoch)` で確実に `"AI_GENERATION_CANCELLED"` となり、次のツール実行や次ラウンドへ進まない。

---

## 3. OAuth と OS 資格情報ストア (`chunks:v2`)

### キー名前空間（Service: `"org.hmbm.litra"`）
- `apikey:<provider_id>`: 各プロバイダーの API キー（`litra-settings.json` 側は保存時に必ず `"apiKey": ""` に消去）
- `oauth:codex`: `{"access", "refresh", "expires", "accountId"}`
- `oauth:github-copilot`: `{"token", "enterpriseUrl", "apiEndpoint"}`
- `websearch:exaApiKey` / `webdav:password`

### `chunks:v2` 段階的コミット仕様 (`src-tauri/src/ai/auth/store.rs`)
Windows 資格情報マネージャーの UTF-16 パスワード長上限を超えないよう、`credential_chunks` がサロゲートペアを考慮した `ch.len_utf16()` 単位で `<= 1000` UTF-16 units（最大 32 チャンク）に分割し、プロセス全体ロック `STORE_LOCK` 下で更新する:
1. 新世代 ID `generation`（32桁 hex UUIDv4）を採番し、`oauth:<provider>:<generation>:0..N-1` をすべて先に書き込む。
2. 書き込み完了後にもう一度キャンセル `check()?` を評価する。
3. ルートポインタ `oauth:<provider>` を `"chunks:v2:<generation>:<N>"` に切り替える。
4. 切替成功後に旧世代チャンク（旧 `"chunks:v1:<N>"` 形式を含む）を削除する。途中失敗・キャンセル時は**旧ルートポインタを一切壊さず**、書きかけの新世代チャンクだけを掃除する。
5. ログアウト (`delete_raw`) は**ルートポインタを最初に削除**してからチャンクを消す。トークン更新 (`replace_json`) は `previous` と現在値を照合（CAS）し、更新通信中にログアウトや再ログインが起きていた場合は上書きを中止する。

### Codex / GitHub Copilot OAuth フローの境界
- **試行分離 (`OAuthFlow` / `OAuthAttempt`, `ai/oauth/flow.rs`)**: 同時に 1 試行のみ許可し、各試行が専用の `CancellationToken` を持つ。古い試行のキャンセルや終了が新しい試行のトークンを解除することはない。
- **Codex Browser PKCE (`src-tauri/src/codex_oauth.rs`)**:
  - `127.0.0.1:1455` をバインドするが、`redirect_uri` は厳密に `"http://localhost:1455/auth/callback"` を送る（ホストやポートを変えると認可サーバー側で `authorize_hydra_invalid_request` になる）。
  - 無関係パス (`404`) や `state` 不一致 (`400`) でリスナーを落とさず継続待機し、終了時は `worker.join()` でポート `1455` の解放を保証する。
  - 実行時 (`providers/codex.rs`) は期限 30 秒前に `REFRESH_LOCK` 下でリフレッシュする。
- **GitHub Copilot Device Flow (`src-tauri/src/ai/oauth/copilot.rs`)**:
  - `domain == "github.com"` のときのみ `https://api.github.com/copilot_internal/user` で `apiEndpoint` を検出し、GitHub Enterprise のトークンを `api.github.com` へ漏洩させない。
  - 実行時 (`providers/copilot.rs`) は末尾メッセージ種別に応じて `x-initiator` (`"user"` / `"agent"`) と画像有無に応じた `Copilot-Vision-Request: true` を付与する。

### 既知のフロントエンド UI 注意点 (`settings/oauth_ui.rs`)
- `setting-oauth-status` やログイン/ログアウト/キャンセルボタンは `codex` と `github-copilot` で単一 DOM ID を共有しており、認証待ち中の高速なプロバイダー切替やキャンセル直後の `start_oauth` エラー解決で表示状態の競合（ログイン・ログアウト両ボタンの同時表示など）が起き得る（`docs/reviews/ai-runtime-audit.md` 記載の残課題）。
- `oauth_ui::provider_changed` は `is_oauth == true` のときだけ `setting-api-key-row` を隠すこと（`is_oauth == false` で無条件表示に戻すと `llamacpp` など `requiresApiKey: false` のプロバイダー表示を壊す）。
