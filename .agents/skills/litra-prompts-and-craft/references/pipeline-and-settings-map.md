# 小説生成・監査パイプラインと文脈予算マップ

対象コード:
- `frontend-rs/src/windows/main_app/generation/{mod,prompts,old_prompts,craft,quality,common_sense,review}.rs`
- `frontend-rs/src/windows/main_app/{ai_actions,prompt_context}.rs`
- `frontend-rs/src/ai/{draft_checks,plan_beats,style_fingerprint,text_stats}.rs`
- `frontend-rs/src/windows/main_app/imports/{classify,review}.rs`

---

## 1. パイプライン設定フラグ一覧（全 18 フラグ）

すべて既定値 `false`（`settings.get(key).and_then(Value::as_bool).unwrap_or(false)`）。

### 設定画面 UI にチェックボックスがあるフラグ（12 個）
| 設定キー (`litra-settings.json`) | DOM ID (`index.html` / `settings/form.rs`) | 効果 |
| --- | --- | --- |
| `twoStageContinuation` | `#setting-two-stage-continuation` | `continue_story` で執筆前に `prompts::plan` (`judgment`) を実行 |
| `continuationReviewEnabled` | `#setting-continuation-review` | 初稿後の査読・**全 Craft/品質/常識監査**・改稿・回帰比較を有効化するマスターゲート |
| `continuationSceneStateEnabled` | `#setting-continuation-scene-state` | 構想/執筆前に場面状態カード (`prompts::scene_state`, `judgment`) を作成 |
| `continuationCharacterVoiceEnabled` | `#setting-continuation-character-voice` | 言及キャラがいる場合、話し方カード (`prompts::character_voices`, `judgment`) を作成 |
| `continuationBestOfTwo` | `#setting-continuation-best-of-two` | 2案生成＋`judgment` 比較選択（`continue_story` ではビート分割より優先、`rewrite`・`line_edit` にも適用） |
| `continuationTargetedRevision` | `#setting-continuation-targeted-revision` | 改稿時に `【置換N】` 部分置換 (`targeted_revision.txt`) を優先し、失敗時のみ全文 `revise` にフォールバック |
| `continuationBeatSplitEnabled` | `#setting-continuation-beat-split` | 構想の `主要ビート` を分割し、`>= 2` ビートかつ `!continuationBestOfTwo` のとき順次執筆 |
| `commonSensePlanCheckEnabled` | `#setting-common-sense-plan-check` | 構想が空でないとき `common_sense::plan_check` (`judgment`) を実行し `【常識点検の報告】` を構想へ追記 |
| `commonSenseAuditEnabled` | `#setting-common-sense-audit` | `continuationReviewEnabled` 内で `common_sense::audit` (`judgment`, 構造化) を実行 |
| `craftQualityDensityEnabled` | `#setting-quality-density` | `continuationReviewEnabled` 内で文章密度監査 (`quality::density_audit`, 並列) を実行 |
| `craftQualityPovEnabled` | `#setting-quality-pov` | `continuationReviewEnabled` 内で視点・再描写監査 (`quality::pov_audit`, 並列) を実行 |
| `craftQualityLogicEnabled` | `#setting-quality-logic` | `continuationReviewEnabled` 内で論理・関係・感情根拠監査 (`quality::logic_audit`, 並列) を実行 |

### JSON 設定専用の拡張 Craft フラグ（6 個 — UI チェックボックス未設置）
- `craftStructureCheckEnabled`: 構想後に `craft::structure_check` (`judgment`) を実行し `【構成点検の報告】` を構想へ追記
- `continuationCraftCardEnabled`: `craft::craft_card` (`judgment`) を生成し、査読を `craft_review` に切り替え、執筆・改稿へ注入
- `craftReaderSimEnabled`: `continuationReviewEnabled` 内で初読者シミュレーション (`craft::reader_sim`, 構造化) を実行
- `craftPacingAuditEnabled`: `continuationReviewEnabled` 内で緩急監査 (`craft::pacing_audit`, 構造化) を実行
- `craftThemeAuditEnabled`: `continuationReviewEnabled` 内で主題・伏線監査 (`craft::theme_audit`, 構造化) を実行
- `craftCompareRevisionsEnabled`: `review::prefer_revision` で `craft::compare_revisions` (`"A" | "B" | "tie"`) を優先使用（`"tie"` または失敗時は `choose_candidate` へフォールバック）

### 2 段階 Prompt Scaffold (`"light"` vs Heavy)
- `generation::scaffold(settings)`（執筆用）: `writingOverrides.promptScaffold` > `promptScaffold` > `writingModelDefaultScaffold`（カタログ既定）。`Some("light")` のとき軽量版（`principles_core_light.txt`・短い指示）、それ以外（`None` / `"full"` 等）は標準 Heavy 版（`principles_core.txt`）。
- `generation::judgment_scaffold(settings)`（判断用）: `judgmentOverrides.promptScaffold` > `promptScaffold` > `judgmentModelDefaultScaffold`。

---

## 2. `continue_story` 全 12 ステージの実行順序 (`generation/mod.rs`)

> **入口による非対称性に注意**:
> - エディタの「続きを書く」ボタン (`ai_actions::continue_story`): 直前エピソード本文 `previous_episode_text` を読み込んで渡し、エディタへリアルタイムストリーミング後、`base_len`（ストリーミング開始前の `editor_text.len()` バイト位置）まで `truncate` してからサニタイズ済み最終稿を確定保存する。
> - チャットツール `continuePassage` (`agent_tools/writing.rs`): `previous_episode_text = None` で呼び出し、原稿は書き換えずプロジェクト文書 `"passage-proposals"`（最大 100 件）に提案保存する。

1. **文体指紋の機械計測 (`style_fingerprint::measure_style_fingerprint`)** `[LLM なし]`:
   - `context` が 2,000 文字未満かつ `previous_episode_text` があれば結合して計測（平均文長、漢字率、会話行率、段落あたり文数、文末トップ 5）。
2. **場面状態カード (`prompts::scene_state`)** `[optional_judgment]`: `continuationSceneStateEnabled` 時。失敗時はスキップ継続。
3. **人物の話し方カード (`prompts::character_voices`)** `[optional_judgment]`: `continuationCharacterVoiceEnabled` かつ言及キャラ非空時。
4. **構想作成 (`prompts::plan`)** `[judgment, 失敗時は即エラー]`: `twoStageContinuation` 時。
5. **構成点検 (`craft::structure_check`)** `[optional_judgment]`: `craftStructureCheckEnabled` かつ `plan` 非空時。`plan` に追記。
6. **構想の常識点検 (`common_sense::plan_check`)** `[optional_judgment]`: `commonSensePlanCheckEnabled` かつ `plan` 非空時。`plan` に追記。
7. **文学目標カード (`craft::craft_card`)** `[optional_judgment]`: `continuationCraftCardEnabled` 時。
8. **ビート抽出 (`plan_beats::parse_plan_beats`)** `[LLM なし]`: `continuationBeatSplitEnabled` かつ `!continuationBestOfTwo` で 2 ビート以上抽出できた場合のみビート分割モードになる。
9. **初稿生成 (`draft` または `draft_beats`)** `[writing]`:
   - `finish_reason` が `"length" | "max_tokens" | "max_output_tokens"` の場合、最大 2 回まで `ai::agent_turn("writing", ...)` で自動継続。
   - 完了後に必ず `draft_checks::sanitize_draft_text` でコードフェンス・前置き会話文・見出し `#`・冒頭ラベル（`【続き】` 等）を機械除去。
10. **Best-of-Two 候補生成・比較 (`review::choose_draft`)** `[writing + judgment]`: `continuationBestOfTwo` 時。`parse_selection` が `Some(1)`（案2）を返したときだけ第 2 候補を採用。
11. **機械ドラフト検査と自動再生成 (`draft_checks::check_draft`)** `[LLM なし → 必要時 writing 1回]`:
    - `hard` 違反: (a) `context` 末尾 200 字と `draft` 冒頭 200 字に 18 字以上の共通部分文字列（オウム返し重複）、(b) `draft` 内に 10 字以上の完全同一文が 2 回以上出現。
    - `soft` 違反: `context` 末尾 1,500 字の主要一人称代名詞が `draft` で 0 回になり別の一人称へ変化。
    - `hard` がある場合のみ 1 回だけ `draft` を再実行し、`retry_check.hard.len() < mechanical.hard.len()` の場合のみ差し替える。
12. **査読・各種監査・改稿・回帰防止ゲート**（**`continuationReviewEnabled == true` のときのみ実行**）:
    - **12a. 主査読**: `craft_card` が空なら `review::inspect` (`old_prompts::review`)、非空なら `review::inspect_craft` (`craft_review.txt`) `[judgment]`。
    - **12b. 逐次構造化監査 (`run_craft_audit`)** `[judgment, 失敗時スキップ]`: `reader_sim` → `pacing_audit` → `theme_audit` → `common_sense::audit`。結果は `【craft検証による指摘】` として連結。
    - **12c. 並列品質構造化監査 (`join_all`)** `[judgment, 失敗時スキップ]`: `density_audit` / `pov_audit` / `logic_audit`。結果は `【品質検査による指摘】` として連結。
    - **12d. 再機械検査と改稿判定ゲート**: `review::requires_revision(&findings) || has_hard_mechanical`。
      ※ **注意**: `requires_revision` は先頭付近の `【総合判定】` 行（または JSON `verdict`）のみを見るため、主査読が `修正なしで採用可` / `問題なし` かつ `hard` 機械違反ゼロの場合、後続監査の指摘が追記されていても改稿ステップはスキップされる。
    - **12e. 改稿 (`revise_with_review`)** `[writing]`: `continuationTargetedRevision` 有効時は `targeted_revision` の一意・非重複マッチ適用を試み、解析失敗または 0 件一致なら全文 `revise` に自動フォールバック。
    - **12f. 回帰チェック (`review::prefer_revision`)** `[judgment]`: 改稿前と改稿後を比較し、改稿後が明確に優れると判定された場合のみ採用する（悪化時は初稿を維持）。

---

## 3. その他の生成・取り込みパイプライン要点

- **`rewrite_passage` (`generation/mod.rs`)**:
  - UI `rewrite_selection` は UTF-16→UTF-8 変換後に `【直前】...【対象直後】...` を渡して選択範囲へストリーミング置換。
  - ツール `rewritePassage` は `passage_context` で `targetText` が原稿内に**一意出現**するときのみ前後全文を `[選択部分]` 付きで渡し、複数一致または不一致時は前後文脈なし (`contextFound: false`) で提案テキストのみ返す。
  - `continuationReviewEnabled` 時は主査読→改稿→`prefer_revision` のみ実行（Craft/品質/常識監査と `draft_checks` は走らない）。
- **`line_edit` (`agent_tools/writing.rs::line_edit`)**:
  - `old_prompts::line_edit_review` (`judgment`) → 要修正なら `old_prompts::line_edit_revision` (`writing`, `continuationBestOfTwo` 対応) → `parse_targeted_revision` で `{ targetText, replacementText, reason }` 配列を返す（原稿は直接書き換えない）。
- **`feedback_selection` (`ai_actions.rs`)**:
  - `old_prompts::feedback` を `"judgment"` ロール＋UI 選択中 `selected_provider`/`selected_model` 上書きで呼び出し、チャット欄へストリーミング表示。
- **`summary` (`ai_actions.rs`)**:
  - `old_prompts::summary_episode` を `"background"` ロール（**override なし**）で呼び出し、`parse_summary_output` 成功時のみ `"summaries"` 保存＋`rebuild_search_index` を実行。
- **フォルダ取り込み (`imports/classify.rs`, `imports/review.rs`)**:
  - `classify.rs`: `"background"` ロールの構造化出力で各ファイルを分類（`settings_only == true` のときは `episode`/`memo`/`projectMemo` をスキーマ・フォールバック双方で禁止）。AI 失敗時はパス名ヒューリスティック `infer_type` にフォールバック。
  - `review.rs`（`#chk-import-double-check` 有効時）: `"judgment"` ロールの構造化出力で最大 80,000 文字の `project_snapshot` を横断照合し、ID 検証付きで不足属性・人間関係・メモを補完。

---

## 4. `prompt_context.rs` の動的文字数予算と設定組み立て

### トークン→文字数換算式 (`prompt_context.rs`)
- `DEFAULT_MAX_CONTEXT_TOKENS = 65_536.0`, `CONTEXT_CHAR_PER_TOKEN = 1.6`, `CONTEXT_OVERHEAD_TOKENS = 2_048.0`
- `reserved = min(max(max_output, 1024) + 2048, floor(max_context * 0.5))`
- `usable_chars = max(floor(max(max_context - reserved, 2048) * 1.6), 4096)`
- セクション別上限（超過時は `"\n\n【中略】\n\n"` を挟んで切り詰め）:
  - 各個別フィールド: `max(0.015 * usable_chars, 800)` (`head`)
  - 世界観 / キャラクター / 人間関係の各セクション全体: `max(0.12 * usable_chars, 8_000)` (`head`)
  - 作品メモ (`project_memos`): `max(0.08 * usable_chars, 5_000)` (`head`)
  - **技法ノート (`craft_notes`)**: `max(0.04 * usable_chars, 2_500)` (**`tail` — 最新の教訓を優先保持**)
  - 直近 3 話の各あらすじ: `max(0.035 * usable_chars, 2_200)` (`head`)
  - 本章の覚え書き: `max(0.06 * usable_chars, 3_500)` (`head`)
  - ※ 小さいコンテキスト上限（8K 等）のローカルモデルでは各セクションの最小床値合計がモデル上限を超え得る点に注意（`docs/reviews/ai-runtime-audit.md` の残課題）。

### `build_settings_context` の出力順と過去場面検索
1. `【世界観設定】`（16 標準項目＋`customFields`）
2. `【キャラクター設定】`（18 標準項目＋`customFields`）
3. `【人間関係】`（エピソード別グループ対応、`a-to-b`→`→`、`b-to-a`→`←`、`mutual`→`↔`）
4. `【作品メモ】`
5. `【技法ノート（この作品の文体・作劇ルール）】`（`technique`→`技法`、`failure`→`禁則・失敗例`、`voice`→`作品の声`）
6. `【直近3話のあらすじ】`
7. `【本章の覚え書き】`
8. `【現在の本文・会話で言及された項目】`
- `build_related_scenes`: `context` 末尾 3,000 文字で言及された上位 3 キャラクター名（1文字名 `蓮` 等も `name` なら許容、`reading`/`alias` は 2 文字以上）で Tauri `search_episodes` を引き、現在話以外の `fullText` ヒットを優先して過去場面抜粋を組み立てる。
