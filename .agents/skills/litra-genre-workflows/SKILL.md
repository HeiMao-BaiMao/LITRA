---
name: litra-genre-workflows
description: >-
  LITRA のジャンル構築アーキテクチャ（渡された文章からのジャンル帰納、セグメント分割、3段階構造分析＋実測文体指紋計測、6層ジャンル設計図 Blueprint 統合、知識候補の create/update/disable 承認境界、作品プロジェクトへのジャンル紐づけと執筆プロンプト注入）を調査・変更・検証する開発用 Skill。
  Build, debug, and audit LITRA's text-to-genre induction pipeline (data/genres/*), Genre Library UI, Genre Chat (23 tools), Main Chat genre tools (15 tools), GenreBlueprint synthesis, and Project-Genre prompt_context integration.
---

# LITRA ジャンル帰納・設計図統合・執筆適用 (`litra-genre-workflows`)

渡された参考文章（代表例・部分手本・対比例/反面教師・評論資料）から「再利用可能な小説ジャンル」を帰納・構築し、作品プロジェクトの執筆・推敲・査読パイプラインへ適用するジャンル基盤の開発用 Skill。

関連領域を変更する場合は以下も併用する:
- AI 通信・ロール解決: [`litra-ai-workflows`](../litra-ai-workflows/SKILL.md)
- 執筆パイプライン・`<reference_data>` 囲み・`prompt_context.rs`: [`litra-prompts-and-craft`](../litra-prompts-and-craft/SKILL.md)
- チャットエージェントループ・`tool_validation`: [`litra-agent-tools`](../litra-agent-tools/SKILL.md)

---

## 1. 「文章からジャンルを作る」ための 6 層モデルと設計思想

LITRA におけるジャンルとは「1 作品の固有名詞や筋書きの要約」ではなく、以下の **6 層の機能的契約** である（`frontend-rs/src/data/genres/prompts.rs::RESEARCH_BASE`）:

1. **読者との約束 (`reader_contract` / `emotional_effect`)**: 読者が求める認知的・感情的報酬と、裏切ってはいけない一線。
2. **構造・情報開示ペース (`narrative_structure` / `scene_pattern`)**: 必須場面（Obligatory Scenes）、謎と開示の速度、緊張と緩和の周期。
3. **世界法則と人物機能 (`worldbuilding_function` / `character_function`)**: 世界の因果律の硬さと、人物の欲望・役割が生む摩擦の型。
4. **文体レジスターと実測文体指紋 (`prose_style` + `StyleFingerprint`)**: `ai::style_fingerprint::measure_style_fingerprint` で機械計測した平均文長・漢字率・会話行率・段落文数・文末分布と、視点距離・感覚描写の統合。
5. **負の輪郭 — 境界条件と禁則 (`boundary_condition` / `genre_differentiator` / `prohibition`)**: 何をすると隣接ジャンルへ変質してしまうか。**対比例 (`counter_example` / `avoid`)** からは正の模倣規則ではなく、この境界条件・禁則だけを抽出する。
6. **AI 模倣時の失敗パターンと検証基準 (`failure_mode` / `generation_guidance` / `evaluation_criterion`)**: LLM が陥りやすい過剰説明や記号的反復の回避策。

---

## 2. 現役コード構成とデータの流れ

- **データモデル・語彙定数の正本**: `frontend-rs/src/data/genres/models.rs`
  - 17 `KNOWLEDGE_CATEGORIES`、5 `PROPOSED_IMPORTANCE_VALUES`、3 `CANDIDATE_ACTIONS` (`create` / `update` / `disable`)、7 `SOURCE_TYPES`、4 `SOURCE_ROLES`、3 `SOURCE_PREFERENCES`、`GenreBlueprint`、`BoundGenreSnapshot`。
- **LF 正規化・UTF-8 安全セグメント分割・検索**: `frontend-rs/src/data/genres/segmentation.rs`, `sources.rs`
  - `sources::create_with_options` は保存前に改行を LF 正規化し、`segmentation::build_segment_spans` が先頭空白トリム後の正確な UTF-8 バイト境界 (`start_offset..end_offset`) を記録する。
  - 資料検索は `to_lowercase()` のバイト長変化でパニックしない `find_case_insensitive_snippet` を使用する。
- **多段階分析＋横断設計図合成 (`GenreBlueprint`)**: `frontend-rs/src/data/genres/{analyzer,prompts}.rs`
  - 単一資料分析 (`analyze_with_options`): セグメント分析 → 実測文体指紋計測 → 資料全体総括（36,000字 40/25/35 予算抜粋） → 役割・単一資料過学習ガード付き候補抽出。
  - 横断設計図統合 (`synthesize_blueprint`): 全分析済み資料＋手本統合文体指紋＋採用済み知識から `blueprint.json` と横断候補を帰納。
  - 一括構築 (`build_genre_from_texts`): 1〜N 件の入力テキストから「登録→分析→設計図統合」を一気通貫で実行。
- **知識候補の承認ライフサイクル**: `frontend-rs/src/data/genres/knowledge.rs`
  - `append_candidates` は既存 `active` 知識・既存 `pending` 候補との重複を自動除外する。
  - `apply_candidate_decision` は承認 (`accepted`) 時に `action == "create"` なら新規追加、`action == "update"` なら対象 ID を in-place 更新、`action == "disable"` なら対象 ID を `"disabled"` に変更し、`KnowledgeDocument.revision` と `Genre.revision` を同期インクリメントして `knowledge/history/{rev}.json` を保存する。
- **UI とエージェントツール接続**:
  - ジャンルライブラリ画面: `frontend-rs/src/windows/genre_library/{mod,render,events}.rs`（複数行テキスト/ファイル取込・役割指定・一括分析/設計図統合・停止制御・75%以上一括採用）
  - ジャンルチャット画面（23 ツール）: `frontend-rs/src/windows/genre_chat/{mod,tools,events,render}.rs`（構造化履歴＋長文添付プレビュー圧縮、`registerGenreSource` / `analyzeGenreSource` / `synthesizeGenreBlueprint`）
  - メイン画面・作品連携（15 ジャンルツール）: `frontend-rs/src/windows/main_app/{mod,prompt_context}.rs`, `agent_tools/genre.rs`（プロジェクト文書 `"genre-binding"` と `【採用ジャンル定義・ジャンル知識】` の自動プロンプト注入、`createGenreFromTexts` / `addTextToGenre` / `setProjectGenres`）

---

## 3. 絶対に壊してはならない契約（Invariants）

1. **知識承認の権限境界**:
   - AI ツールや分析パイプラインが直接 `status: "active"` の `KnowledgeItem` を作成・書き換え・削除してはならない。AI が生成するルールはすべて `status: "pending"` の `KnowledgeCandidate`（`action: "create" | "update" | "disable"`）として積み、ジャンルライブラリ UI のユーザー承認操作のみで `active` へ昇格させる。
   - `prompt_context.rs` の執筆・査読コンテキスト（`format_bound_genres_for_writing`）には `Genre` 概要・`GenreBlueprint`・`status == "active"` の知識のみを含め、`pending` / `rejected` / `disabled` を混入させない。
2. **固有名詞の抽象化と対比例 (`counter_example`) の反転規則**:
   - 参考作品の登場人物名・地名・固有設定語をジャンル規則文 (`statement` / `blueprint`) に残さない。
   - `sourceRole == "counter_example"` または `preference == "avoid"` の資料から正の模倣ルールを生成させず、必ず `boundary_condition` / `prohibition` / `failure_mode` / `genre_differentiator` に限定する。
3. **LF バイトオフセットと `<reference_data>` 囲み**:
   - 資料本文・セグメント・添付テキスト・検索抜粋をプロンプトやツール応答へ渡す際は、必ず `ai::prompt_data::format_reference_data` で囲む。
   - 全構造化スキーマ（`segment_schema`, `synthesis_schema`, `candidate_schema`, `blueprint_synthesis_schema`）およびツール `inputSchema` は `"additionalProperties": false` を維持する。
4. **オンディスク後方互換 (`storage.rs::is_valid_legacy_genre_dir`)**:
   - `genre.json` と `knowledge/current.json` の必須キーおよび `schemaVersion: 1` を壊さない。新規フィールドには必ず `#[serde(default)]` を付ける。

---

## 4. 検証手順

1. **ジャンル契約・スキーマ・enum 一致の静的検証**:
   ```powershell
   python .agents/skills/litra-genre-workflows/scripts/verify_genre_contracts.py
   ```
2. **ジャンル単体テスト（セグメント境界・Unicode 検索・update/disable 承認・重複排除・フレーミング・文脈注入）と WASM 型検査**:
   ```powershell
   cargo test --locked --manifest-path frontend-rs/Cargo.toml --lib genres
   cargo test --locked --manifest-path frontend-rs/Cargo.toml --lib prompt_context
   cargo check --locked --manifest-path frontend-rs/Cargo.toml --target wasm32-unknown-unknown
   ```

---

## 5. 詳細リファレンスと付属スクリプト

- [`references/genre-induction-and-prompts.md`](./references/genre-induction-and-prompts.md): 文章からの 4 段階帰納パイプライン、単一資料過学習の防止、実測 `StyleFingerprint` 統合、プロンプトと構造化スキーマ仕様
- [`references/genre-storage-and-tools.md`](./references/genre-storage-and-tools.md): `Documents/litra/genres` 保存構造、`"genre-binding"` 作品連携、ジャンルチャット 23 ツール・メインチャット 15 ツール一覧、ウィンドウ間同期イベント
- [`scripts/verify_genre_contracts.py`](./scripts/verify_genre_contracts.py): 17 カテゴリ / 5 重要度 / 3 アクションの横断一致、厳格スキーマ、`prompt_context` 接続の自動検証スクリプト
