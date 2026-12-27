# エージェントツール全量カタログ・ループ制御・JSON Schema 検証仕様

対象コード:
- `frontend-rs/src/windows/main_app/agent_tools.rs`
- `frontend-rs/src/windows/main_app/agent_tools/{project,writing,craft,common_sense,genre}.rs`
- `frontend-rs/src/windows/genre_chat/{mod,tools}.rs`
- `frontend-rs/src/data/genres/knowledge.rs`
- `frontend-rs/src/ai/tool_validation.rs`

---

## 1. メインチャット全 57 ツール一覧とゲーティング

`available_definitions(direct_creative_edit, has_episode)` による公開フィルタ:
- `direct_creative_edit == true`（直接執筆モード ON）: **`continuePassage`, `rewritePassage`, `lineEditPassage` を非公開・実行拒否**
- `has_episode == false`（エピソード未選択）: **`editEpisode`, `editEpisodeBatch` を非公開・実行拒否**
- プロジェクト未選択 (`current_project == None`): ツールループ自体を通らず単発 `ai::generate_with("chat", ...)` で応答

### A. ルート定義ツール (`main_app/agent_tools.rs` — 14 ツール)
1. **原稿・エピソード・検索・編集ログ（12 ツール）**:
   - `listEpisodes` `()` → Tauri `list_episodes_with_summaries`
   - `retrieveEpisode` `(episodeId, type: "summary"|"fullText")` → Tauri `retrieve_episode_content`
   - `searchEpisodes` `(query, limit?)` → Tauri `search_episodes`（Tantivy 全文検索）
   - `rebuildSearchIndex` `()` → Tauri `rebuild_search_index`
   - `getEpisodeLines` `(episodeId, startLine?, endLine?)` → WASM `hashline_tools::ground_episode_lines`（`[episodeId#TAG]` + `seen_lines` 記録）
   - `findEpisodeLines` `(episodeId, query, contextLines?, maxMatches?, caseSensitive?)` → WASM `hashline_tools::ground_find_episode_lines`（`seen_lines` 記録）
   - `editEpisode` `(input, reason)` `[has_episode 必須]` → WASM `hashline_tools::apply_hashline_edit` + `append_edit_log` + `rebuild_search_index`
   - `editEpisodeBatch` `(edits: 1..=50, episodeId?)` `[has_episode 必須]` → Tauri `edit_episode_text_batch` + `rebuild_search_index`
   - `getEditLog` `(episodeId?, limit?)` → Tauri `get_edit_log`
   - `saveEpisodeSummary` `(episodeId, content)` → Tauri `save_episode_summary`
   - `saveEpisodeOneLiner` `(episodeId, oneLiner)` → Tauri `save_episode_one_liner`
   - `saveEpisodeSummaryAndOneLiner` `(episodeId, content, oneLiner)` → Tauri `save_episode_summary_and_one_liner` + `rebuild_search_index`
2. **Web 調査（2 ツール）**:
   - `webSearch` `(query, numResults?, livecrawl?, type?, contextMaxCharacters?)` → Tauri `web_search`（Exa MCP。プロバイダーのネイティブ検索が優先選択されている間はバックエンド `should_send_tool` がワイヤー送信から除外し、ネイティブ検索 HTTP 失敗時のフォールバック用に待機）
   - `webFetch` `(url, format?: "text"|"markdown"|"html", timeout?)` → Tauri `web_fetch`（5 MiB 上限）

### B. 作品設定・正史・メモ (`agent_tools/project.rs` — 17 ツール)
- キャラクター: `listCharacters`, `createCharacter(name, reading?, alias?)`, `updateCharacter(characterId, updates?)`（削除ツールは意図的に非公開）
- 世界観: `listWorldEntries`, `createWorldEntry(name, category)`, `updateWorldEntry(entryId, updates?)`（削除ツールは非公開）
- 人間関係: `listRelationships`, `createRelationship(episodeId, characterAId, characterBId, direction: "a-to-b"|"b-to-a"|"mutual", description)`, `updateRelationship(relationshipId, updates?)`, `deleteRelationship(relationshipId)`（`characterAId == characterBId` 拒否）
- エピソードメモ: `listEpisodeMemos`, `getEpisodeMemo(episodeId)`, `saveEpisodeMemo(episodeId, content)`
- 作品メモ: `listProjectMemos`, `getProjectMemo(memoId)`, `createProjectMemo(title)`, `updateProjectMemo(memoId, title?, content?)`

### C. 多段執筆・整合性・提案キャッシュ (`agent_tools/writing.rs` — 7 ツール)
- 多段生成・推敲（`!direct_creative_edit` 時のみ）:
  - `continuePassage(instruction)` → 多段生成して `"passage-proposals"`（上限 100 件）へキャッシュ保存
  - `rewritePassage(targetText, instruction?)` → 原稿内一意一致時に前後文脈付きで書き直し案を返す（未保存）
  - `lineEditPassage(passageText, instruction?)` → 判断モデル査読＋執筆モデル `【置換N】` 提案を返す（未保存）
- 常時利用可能:
  - `checkConsistency(episodeId?, focus?)` → 行番号付き本文と設定を `<reference_data>` で囲み、`"judgment"` 構造化出力で矛盾のみを報告
  - `listPassageProposals(includeApplied?)`, `getPassageProposal(proposalId)`, `applyPassageProposal(proposalId)`（対象話を開いているときのみ末尾へ追記保存）

### D. 作劇相談・技法ノート (`agent_tools/craft.rs` — 3 ツール) と常識監査 (`common_sense.rs` — 1 ツール)
- `craftAdvice(consultation)` → `"judgment"` で診断・選択肢・推奨を生成（1 回リトライ後、再失敗時は会話を壊さず `success: false` を返す）
- `recordCraftNote(record)` → `"judgment"` 構造化出力で再利用可能な技法教訓を抽出し `"craft-notes"`（最大 100 件）へ追記
- `getCraftNotes()` → `"craft-notes"` 一覧取得
- `checkCommonSense(passage)` → `"judgment"` 構造化出力で暦・季節・学年・物理因果・制度の破綻を検査（特に `direct_writing` での `editEpisode` 後に使用）

### E. ジャンル構築・作品紐づけ・知識参照 (`agent_tools/genre.rs` — 15 ツール)
- 文章からのジャンル構築・設計図統合: `createGenreFromTexts(name, sources: 1..=10, description?, userDefinition?, notes?, bindToProject?)`, `addTextToGenre(genreId, title, content, ..., analyzeAndSynthesize?)`, `synthesizeGenreBlueprint(genreId, applyDescriptionIfEmpty?)`
- 作品プロジェクトへの紐づけ: `getProjectGenres()`, `setProjectGenres(genreIds: 0..=5)`
- 参照・検索: `listGenres`, `getGenreOverview`, `getGenreBlueprint`, `listGenreKnowledge`, `getGenreKnowledgeItem`, `listGenreSources`, `getGenreSource`, `searchGenreSourceText`, `listGenreAnalyses`, `getGenreAnalysis`

---

## 2. メインチャットのエージェントループ制御詳細

1. **最大ラウンド数**: `MAX_TOOL_ROUNDS = 16`。超過時はフォールバックメッセージを積んで中断。
2. **重複呼び出しサーキットブレーカー (`MAX_DUPLICATE_CALLS = 2`)**:
   - 直近 8 件のスライディングウィンドウ `recent_calls` で `(tool_name, serialized_input)` を監視。
   - 副作用を実行する前にバッチ内も含めてカウントし、同一入力での **3 回目**（`duplicate_count >= 2`）を検出した時点で即座にループを遮断する。
3. **空応答リカバリ**:
   - ツール結果送信後に `text` が空かつ `tool_calls` が空になった場合、1 回だけ `forced_tool_choice = Some("none")` で最終回答の合成を強制する（`tool_result_continuations`）。
   - ツール結果が無い状態で空応答になった場合（Reasoning モデルが思考だけでストリームを閉じたケース等）も 1 回だけ再試行する（`empty_answer_retries`）。
4. **ツール呼び出し漏れ監査 (`verify_tool_call_need`)**:
   - `turn.tool_calls.is_empty()` のとき、`"judgment"` ロールの構造化出力 (`old_prompts/tool_call_need.txt`) で「本来ツールを呼ぶべき依頼だったのに呼ばずに答えていないか」を判定。
   - `needsTools == true` なら催促メッセージを積み、`capability::resolve_forced_tool_choice`（思考モード競合時は `"auto"`、それ以外は `"required"`、OpenCode は `None`）を **1 ラウンド限定**でセットして再試行する。
5. **進捗カードと履歴除外**:
   - `upsert_tool_card` が追加する `【ツール実行中/成功/失敗: ...】` メッセージは `exclude_from_context: true` が付いており、`collect_chat_messages`（直近 30 件の `user`/`assistant` 抽出）から除外される。
6. **出力長上限での自動継続 (`ai_actions::chat`)**:
   - `agent_tools::run` 完了時の `finish_reason` が `"length" | "max_tokens" | "max_output_tokens"` かつ非空テキストなら、最大 2 回まで `LENGTH_CONTINUATION_PROMPT` を追加して継続する。`direct_writing` 有効時は継続のたびに最新の `editor_text` 末尾 12,000 字を `<reference_data name="current_manuscript_tail">` として再注入する。

---

## 3. ジャンルチャット（全 23 ツール）と知識承認モデル (`windows/genre_chat/`)

- **エージェントループ (`windows/genre_chat/tools.rs`)**:
  - `MAX_TOOL_ROUNDS = 12`、重複遮断 `MAX_DUPLICATE_CALLS = 2`、ツール結果後の空応答合成リトライ (`forced_tool_choice = "none"`)、構造化メッセージ履歴（長文添付の `<reference_data>` プレビュー自動圧縮）、`"chat"` ロール、`tool_validation::validate_call` 適用あり。二重送信防止は `State.chat_in_flight` で同期的にロックする。
- **23 ツール内訳**（詳細は [`litra-genre-workflows`](../../litra-genre-workflows/SKILL.md) 参照）:
  - 会話・添付 (2): `readGenreChatHistory`, `readGenreChatAttachment`
  - メタデータ直接更新 (3): `updateGenreUserDefinition`, `updateGenreNotes`, `updateGenreMetadata`
  - 文章登録・分析・設計図統合 (4): `registerGenreSource`, `updateGenreSourceMetadata`, `analyzeGenreSource`, `synthesizeGenreBlueprint`
  - 資料・分析参照 (6): `listGenreSources`, `readGenreSourceMetadata`, `readGenreSourceSegment`, `searchGenreSourceText`, `listGenreAnalyses`, `readGenreAnalysis`
  - 知識参照・候補提案 (6): `listGenreKnowledge`, `readGenreKnowledgeItem`, `listGenreKnowledgeCandidates`, `proposeGenreKnowledgeItem` (`action="create"`), `proposeGenreKnowledgeUpdate` (`action="update"`), `proposeGenreKnowledgeDisable` (`action="disable"`)
  - スレッド整理補助 (2): `proposeThreadSummary`, `proposeChatConclusions`
- **権限境界 (`data/genres/knowledge.rs`)**:
  - AI ツール（および `analyzer::analyze` の 3 段資料分析）が作成できるのは `status: "pending"` の候補のみ（`revision` は増えない）。
  - ジャンルライブラリ画面でのユーザー承認 (`set_candidate_status(..., "accepted")`) だけが `status: "active"` の `KnowledgeItem` を生成し、`revision` をインクリメントして `knowledge/history/{revision}.json` を保存する（その際 `proposed_importance == "work_specific"` は `"optional"` にマップされる）。

---

## 4. `tool_validation.rs` の検証規則マトリクス

| JSON Schema キーワード | `tool_validation.rs` の挙動 | プロバイダー互換・注意事項 |
| --- | --- | --- |
| `"type": "<string>"` | `"object"`, `"array"`, `"string"`, `"boolean"`, `"integer"` (`i64`/`u64`、小数は拒否), `"number"`, `"null"` を厳密検査。未知文字列は常時エラー | **必ず単一文字列**にする。`["string", "null"]` のような配列にすると `as_str()` が `None` になりローカル型検査が完全にスキップされ、Gemini API でも 400 エラーになる |
| `"enum": [...]` | `serde_json::Value` 完全一致で検査 | 要素の型を `"type"` と一致させる |
| `"required": [...]` | オブジェクト内のキー存在を検査（空文字 `""` は通る） | 非空文字列必須チェックは Rust 側の `required(input, key)` ヘルパーで行う |
| `"properties": {...}` | 各キーを再帰検査（最大ネスト深さ `64`） | 全キー camelCase で統一 |
| `"additionalProperties"` | `false`: 未知キーを拒否<br>`{...}`: 未知キー値をサブスキーマで検査<br>`true` / 省略: 未知キー無検査 | 原則すべての `object` に **`false` を明示**する（例外は任意拡張フィールドを受け取る `updateCharacter.updates` と `updateWorldEntry.updates` のみ） |
| `"items"` / `"minItems"` / `"maxItems"` | `"items"` は単一スキーマオブジェクトとして全要素を再帰検査。要素数上下限を検査 | タプル配列 `"items": [...]` は非対応（無検査になるため禁止） |
| `"minimum"` / `"maximum"` | `as_f64()` で両端含む数値範囲を検査 | `exclusiveMinimum` / `exclusiveMaximum` は未実装のため使わない |
| `anyOf` / `oneOf` / `allOf` / `not` / `$ref` | **未実装（完全に無視される）** | `additionalProperties: false` と組み合わせると全バリアント項目が `unknown argument` で拒否されるため**使用禁止** |
