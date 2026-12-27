# 文章からのジャンル帰納パイプラインとプロンプト契約

対象コード:
- `frontend-rs/src/data/genres/{analyzer,prompts,segmentation,sources}.rs`
- `frontend-rs/src/ai/style_fingerprint.rs`
- `frontend-rs/src/windows/main_app/prompt_context.rs`

---

## 1. なぜ「1作品を要約するだけ」ではジャンルが作れないのか

小説テキストからジャンルを構築する際、単純な要約プロンプトでは以下の 3 つの破綻が起きる:
1. **表層設定・固有名詞の混入**: 題材作品の登場人物名・舞台（例:「海辺の図書館」）をジャンル必須条件として誤抽出してしまう。
2. **単一作品の癖の過学習（Single-Source Overfitting）**: 1 作品の語り口や偶然の展開を「ジャンルの絶対法則 (`core`)」と誤認する。
3. **負の輪郭（境界条件・禁則）の欠落**: 「何をすると隣接ジャンルへ変質するか」「AI が真似るとどこが陳腐化するか」が定義されないため、実際の執筆時にジャンルらしさが崩れる。

LITRA はこれを防ぐため、**資料の役割メタデータ (`sourceRole` / `preference`) ＋ 定量的文体指紋 (`StyleFingerprint`) ＋ 4 段階帰納パイプライン** を採用している。

---

## 2. 4 段階帰納パイプラインの実行順序 (`analyzer.rs`)

### Stage 0: LF 正規化・構造セグメント分割 (`sources.rs`, `segmentation.rs`)
- 入力テキストは保存前に `\r\n` / `\r` → `\n` へ正規化される。
- 見出し (`# ...`)、章見出し (`第X話/章/節`)、場面転換記号 (`***`, `---`, `◆` 等)、空行段落境界で分割し、`max_chars = 8000` bytes 超は段落→文→UTF-8 文字境界で再分割、`min_chars = 100` bytes 未満は隣接セグメントへ統合する。
- `trimmed_subspan` により先頭空白除去後の正確な UTF-8 バイト範囲 (`start_offset..end_offset`) が保存される。

### Stage 1: セグメント別構造・修辞分析 (`prompts::segment_analysis` / `segment_schema`)
- 各セグメントから 16 種類の機能特徴配列（`proseFeatures`, `rhythmFeatures`, `dialogueFeatures`, `pacingFeatures`, `informationDisclosureFeatures`, `genreSignals`, `nonGenreSignals`, `workSpecificFeatures`, `possibleFailureModes`, `generationGuidance` 等）と `scenePatterns` を構造化抽出する。
- 成功した各結果には `segmentId`, `ordinal`, `heading` が付与される。
- **全セグメント失敗ガード**: `completed == 0` の場合は空配列で次段へ進まず、資料状態を `"failed"` にしてエラー中断する（一部失敗時は `"partial"` として記録）。

### Stage 2: 実測文体指紋 ＋ 資料全体総括 (`prompts::source_synthesis` / `synthesis_schema`)
- 物語テキスト（160文字以上かつ `source_role != "reference"`）に対して `style_fingerprint::measure_style_fingerprint` を実行し、平均文長・漢字率・会話行率・段落文数・文末トップ 5 を機械算出して `<reference_data name="measured_prose_fingerprint">` として注入する。
- 長大な原稿（`SYNTHESIS_SOURCE_CHAR_BUDGET = 36,000` 文字超）は `budget_source_excerpt` により **冒頭 40% ＋ 中盤 25% ＋ 結末 35%**（間に `【中略】`）で抜粋し、マクロ構造（導入・転換・結末）を失わずにコンテキスト超過を防ぐ。

### Stage 3: 役割・証拠幅に応じた知識候補抽出 (`prompts::candidate_extraction` / `candidate_schema`)
- 厳格スキーマ（`additionalProperties: false`）で `action` (`create|update|disable`)、17 `category` enum、5 `proposedImportance` enum、`confidence` (`0..=1`)、`evidenceSegmentIds`、`targetKnowledgeItemId` を検証する。
- **役割ゲーティング**:
  - `counter_example` / `avoid` 資料からは `boundary_condition`, `prohibition`, `failure_mode`, `genre_differentiator`, `evaluation_criterion` の負の輪郭のみを抽出する。
  - 分析済み資料が 1 件のみの間は、作品固有の癖を `core` に過大評価せず `frequent` / `optional` / `work_specific` に抑えるようプロンプト側で較正する。
- **参照解決と重複排除**:
  - `evidenceSegmentIds` を実セグメントへ照合して `source_references` (`sourceId`, `sourceTitle`, `segmentId`, `heading`) を記録。
  - `targetKnowledgeItemId` が実在しない `"disable"` 候補は破棄し、実在しない `"update"` は `"create"` へ安全に降格させた上で `knowledge::append_candidates` の正規化重複排除を通す。

### Stage 4: 横断ジャンル設計図の統合 (`analyzer::synthesize_blueprint` / `blueprint_synthesis_schema`)
- ジャンル内の全分析済み資料の `synthesis`、全手本資料の統合実測文体指紋、`userDefinition` / `notes`、および採用済み知識を横断比較し、`{genre_id}/blueprint.json` (`GenreBlueprint`) を生成する:
  - `summary`: 2〜3文のジャンル定義要約（`genre.description` が空欄で `apply_description_if_empty == true` の場合は自動反映、`user_definition` は決して自動上書きしない）
  - `reader_contract`: 読者との約束
  - `structural_mechanics`: 構造・情報開示メカニクス
  - `prose_and_voice`: 実測文体指紋を統合した文体・視点指針
  - `boundaries_and_prohibitions`: 隣接ジャンルとの境界・禁則
  - `ai_failure_modes`: AI 模倣時の失敗パターンと回避策
  - `coverage_gaps`: 現在の資料構成の偏り（例:「1作品のみ」「対比例が未登録」）と次に渡すべき文章の提案
- 同時に、複数資料で裏付けられた横断候補 `consolidatedCandidates` を重複排除付きで `pending` キューへ追加する。

---

## 3. 作品執筆パイプラインへの注入契約 (`prompt_context.rs`)

- プロジェクト文書 `"genre-binding"` (`{"schemaVersion": 1, "genreIds": [...]}`) に紐づけられたジャンルは、`main_app::load_project_bound_genres` によって `State.bound_genres` (`Vec<BoundGenreSnapshot>`) に読み込まれる。
- `prompt_context::build_settings_context` が `prompts::format_bound_genres_for_writing` を呼び出し、専用予算 `budgets.genre_context` (`max(0.06 * usable_chars, 3500)`) 内で **`【採用ジャンル定義・ジャンル知識】`** セクションを出力する。
- これにより、`continue_story`・`rewrite_passage`・`line_edit`・`feedback_selection`・`craftAdvice`・`checkConsistency`・メインチャット（`<reference_data name="story_reference">` 内）のすべてに、承認済みジャンル規則と設計図が自動的に効く。
