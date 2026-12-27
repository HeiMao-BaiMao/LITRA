# ジャンル保存構造・ツール一覧・ウィンドウ同期仕様

## 1. ディスク保存レイアウト (`Documents/litra/genres/`)

バックエンド `src-tauri/src/genre_store.rs` がパストラバーサル（`..`, `/`, `\`, `:`）を検証した上で読み書きする:

- `Documents/litra/genres/index.json`: `GenreIndex`（全ジャンルの `sourceCount`, `acceptedKnowledgeCount` [`status == "active"` のみ], `candidateKnowledgeCount` [`status == "pending"` のみ], `chatThreadCount` [`status != "archived"` のみ], `revision`）
- `Documents/litra/genres/{genre_id}/`:
  - `genre.json`: `Genre`（`schemaVersion: 1`, `id`, `name`, `aliases`, `description`, `userDefinition`, `notes`, `tags`, `status`, `revision`, `createdAt`, `updatedAt`）
    ※ `src-tauri/src/storage.rs::is_valid_legacy_genre_dir` がこれらのキーと型を検査するため、既存キーの削除・型変更は厳禁。
  - `blueprint.json`: `GenreBlueprint`（6層統合ジャンル設計図＋手本統合 `styleProfileSummary`＋`coverageGaps`）
  - `sources/index.json`: `SourceList`（`GenreSource` 配列: `sourceType`, `sourceRole`, `preference`, `sourceNote`, `userInterpretation`, `analysisStatus`, `latestAnalysisRunId` 等）
  - `sources/{source_id}.md`: LF 正規化済み資料本文
  - `sources/segments/{source_id}.json`: `SegmentDocument`（UTF-8 バイトオフセット `startOffset` / `endOffset` + SHA-256 `contentHash`）
  - `analyses/index.json` & `analyses/{run_id}.json`: 分析履歴と各実行結果（`styleFingerprint`, `styleSummary`, `segmentResults`, `synthesis`, `candidatesAdded`）
  - `knowledge/current.json` & `knowledge/history/{revision}.json`: `KnowledgeDocument`（`items` と `candidates`。候補追加だけでは `revision` を増やさず、採用/編集/有効無効切替/削除のコミット時のみ `revision` を増やして `history/` にスナップショット保存し、`genre.json` の `revision` とも同期する）
  - `chats/index.json`, `chats/{thread_id}.json`, `chats/attachments/{thread_id}/{message_id}/{attachment_id}.md`: ジャンル専用チャット履歴と自動退避された長文/小説添付

### 作品側のジャンル紐づけ保存先 (`Documents/litra/projects/{project_id}/`)
- `projects::write_document(project_id, "genre-binding", &{"schemaVersion": 1, "genreIds": [...]})`

---

## 2. ジャンルチャット全 23 ツール (`windows/genre_chat/tools.rs`)

- ループ上限: `MAX_TOOL_ROUNDS = 12`、重複呼び出し遮断 `MAX_DUPLICATE_CALLS = 2`、ツール結果後の空応答合成リトライ (`forced_tool_choice = "none"`)、長文添付メッセージの自動プレビュー圧縮（`collect_genre_chat_messages`, 直近 24 件）。
- ツール一覧:
  - **文章登録・分析・設計図構築 (4)**:
    - `registerGenreSource(title, content?, fromMessageId?, attachmentId?, author?, sourceType?, sourceRole?, preference?, sourceNote?, userInterpretation?)`
    - `updateGenreSourceMetadata(sourceId, ...)`
    - `analyzeGenreSource(sourceId)`
    - `synthesizeGenreBlueprint(applyDescriptionIfEmpty?)`
  - **ジャンル定義・メタデータ更新 (3)**:
    - `updateGenreUserDefinition(userDefinition)`
    - `updateGenreNotes(notes)`
    - `updateGenreMetadata(description?, aliases?, tags?)`
  - **資料・セグメント・分析参照 (6)**:
    - `listGenreSources`, `readGenreSourceMetadata`, `readGenreSourceSegment`, `searchGenreSourceText`, `listGenreAnalyses`, `readGenreAnalysis`
  - **知識参照・候補提案 (6)**:
    - `listGenreKnowledge`, `readGenreKnowledgeItem`, `listGenreKnowledgeCandidates`
    - `proposeGenreKnowledgeItem` (`action="create"`, `sourceSegmentIds` から実 `sourceId` を逆引き解決)
    - `proposeGenreKnowledgeUpdate` (`action="update"`, `targetKnowledgeItemId` 保持)
    - `proposeGenreKnowledgeDisable` (`action="disable"`, `targetKnowledgeItemId` 保持)
  - **会話・添付・結論整理 (4)**:
    - `readGenreChatHistory`, `readGenreChatAttachment`, `proposeThreadSummary`, `proposeChatConclusions`

---

## 3. メインチャット全 15 ジャンルツール (`windows/main_app/agent_tools/genre.rs`)

- **文章からのジャンル構築・強化 (3)**:
  - `createGenreFromTexts(name, description?, userDefinition?, notes?, sources: 1..=10, bindToProject?)`: 新規ジャンル作成→全資料の分割・3段階分析・文体指紋計測→6層 `GenreBlueprint` 統合→現在作品への紐づけまで一括実行
  - `addTextToGenre(genreId, title, content, ..., analyzeAndSynthesize?)`
  - `synthesizeGenreBlueprint(genreId, applyDescriptionIfEmpty?)`
- **作品プロジェクトとのジャンル紐づけ (2)**:
  - `getProjectGenres()`, `setProjectGenres(genreIds: 0..=5)`
- **ジャンル・設計図・知識・資料・分析の参照 (10)**:
  - `listGenres`, `getGenreOverview`, `getGenreBlueprint`, `listGenreKnowledge`, `getGenreKnowledgeItem`, `listGenreSources`, `getGenreSource`, `searchGenreSourceText`, `listGenreAnalyses`, `getGenreAnalysis`

---

## 4. マルチウィンドウ同期イベント

- `genre-updated` (`{ genreId }`): `repository::update` / `remove` / `rebuild_counts` や `synthesize_blueprint` 完了時に発火。`genre-chat`（非ストリーミング時）と `main_app`（`State.bound_genres` の自動再読込）が購読する。
- `genre-chat-sync`: `genre-chat` のターン完了・ツール更新時に発火。`genre-library`（現在表示中ジャンルの再読込）と `main_app`（紐づけジャンルの再読込）が購読する。
- `genre-selected` (`{ genreId }`): 対象ジャンルの切り替え通知。
