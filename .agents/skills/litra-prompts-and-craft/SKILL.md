---
name: litra-prompts-and-craft
description: >-
  LITRA の小説生成パイプライン、プロンプトテンプレート、参照データ囲み (prompt_data)、小説原理 (Craft)・品質監査・常識監査、視点規則 (POV Mode 1-4)、取り込み分類プロンプトを調査・編集・検証する開発用 Skill。
  Design, repair, and audit LITRA's fiction generation pipelines (continue_story, rewrite_passage, line_edit, feedback, summary), system_prompt.txt, prompt_data framing & render_template, craft/quality/common-sense audits, craft-notes, and import prompts.
  AI 通信・認証は litra-ai-workflows、チャットツール・hashline 編集は litra-agent-tools を併用すること。
---

# LITRA 小説生成・プロンプト・Craft 監査 (`litra-prompts-and-craft`)

LITRA の執筆・査読・改稿・講評・要約・取り込みプロンプトと多段生成パイプラインを安全に変更するための開発用 Skill。
関連する通信・ロール解決は [`litra-ai-workflows`](../litra-ai-workflows/SKILL.md)、チャットツール・hashline 編集は [`litra-agent-tools`](../litra-agent-tools/SKILL.md) を参照する。

---

## 1. 最重要トラップ: `old_prompts` の生死境界を必ず確認する

ディレクトリ名・モジュール名だけで「旧コード」と判断して編集または無視すると、本番コードに反映されないか、逆に本番プロンプトを壊す。

- **`frontend-rs/src/windows/main_app/generation/old_prompts.rs`（1,500行超）は現役本番コード（LIVE）**:
  - 30 関数中 **29 関数が現役**（未使用は `author_instruction()` のみ）。`generation/prompts.rs` は `old_prompts.rs` への薄い引数アダプタにすぎない。
  - `scene_state`, `character_voices`, `plan`, `draft`, `review`, `revise`, `rewrite`, `select_drafts`, `candidate_selection` は **`.txt` ではなく `old_prompts.rs` 内のインライン Rust 文字列構築**が正本。
- **`generation/old_prompts/*.txt`（全 21 ファイル）は 9 個のみ LIVE・12 個が DEAD**:
  - **LIVE（9個、`include_str!` 参照あり）**: `scene_state_section.txt`, `character_voice_section.txt`, `beat_directive_section.txt`, `targeted_revision.txt`, `feedback.txt`, `summary.txt`, `line_edit_review.txt`, `line_edit_revision.txt`, `tool_call_need.txt`。
  - **DEAD（12個、TS 移植残骸・参照ゼロ・編集禁止）**: `author_instruction.txt`, `character_voices.txt`, `draft.txt`, `plan.txt`, `review.txt`, `revise.txt`, `rewrite.txt`, `scene_state.txt`, `select_candidate.txt`, `select_draft.txt`, `style_fingerprint_section.txt`, `tool_guidance.txt`（例: `revise.txt` を編集しても本番の `old_prompts::revise()` は一切変わらない！）。
- **`generation/{craft,quality,common_sense}/*.txt` と `system_prompt.txt` は全ファイル LIVE**:
  - `craft/*.txt`（12個）、`quality/*.txt`（3個）、`common_sense/*.txt`（2個）、`main_app/system_prompt.txt`、`data/genres/prompts.rs`、`imports/{classify,review}.rs` はすべて現役。
- **`windows/genre_chat/old_genre_prompts/*.txt`（5個）はすべて DEAD**（本番は `frontend-rs/src/data/genres/prompts.rs`）。

全テンプレートの完全な対応表・プレースホルダー・既知のドリフト注意点は [`references/template-inventory-and-traps.md`](./references/template-inventory-and-traps.md) を参照。

---

## 2. プロンプト構築の絶対契約

### A. 参照データ囲み (`ai::prompt_data::format_reference_data`)
- 原稿本文、設定資料、キャラクター、世界観、人間関係、要約、メモ、技法ノート (`craft-notes`)、過去場面、取り込み対象ファイル、Web/ツール取得結果、前段 AI が生成した構想・査読・カード類は**すべて受動データ**であり、必ず `format_reference_data(label, content)`（またはそのラッパー）で `<reference_data name="...">` に囲む。
- `escape_reference_delimiters` は大小文字や空白混じりの `</reference_data>` 等（`(?i)<\s*/?\s*reference_data\b`）の先頭 `<` を全角 `＜` に置換し、一般のルビタグ `<ruby>` 等を壊さずに境界脱出を防ぐ。
- 作者の明示的な指示文（`author_instruction` や整合性監査の `focus` など、指示として効かせる欄）には `format_reference_data` ではなく `escape_reference_delimiters` を適用し、偽の `</reference_data>` 注入だけを防ぐ。
- 生の `"<reference_data name="` 文字列結合を `prompt_data.rs` 以外で手書きしてはならない。
- 注意: データ囲みは境界混乱の緩和策であり、権限制御の代替ではない。ツール認可は必ず `tool_validation::validate_call` 側で強制する。

### B. 単一パス置換 (`ai::prompt_data::render_template`) — `.replace()` 連鎖の禁止
- 複数プレースホルダーを持つテンプレートで `template.replace("{{a}}", x).replace("{{b}}", y)` のような連鎖置換を**絶対に行わない**。
- 原稿本文や前段ドラフト内にたまたま `{{review_block}}` などの文字列が含まれていた場合、連鎖 `.replace()` は置換済みデータの中身を再走査して展開し、査読対象テキストの改ざんや `対象:` 完全一致パッチの破壊を引き起こす。必ず `prompt_data::render_template(template, &[...])` を使う。

### C. 言語と機械契約の分離
- **英語／原文維持レイヤー（翻訳禁止）**:
  - 構造化プロンプトのメタ見出し（`TASK:`, `STRICT RULES:`, `HOW TO FILL:` 等）、JSON Schema キー、ツール名、レコード `id`、`[episodeId#TAG]`、列挙値（`"issue" | "suggestion"`, `"major" | "minor"`, `"A" | "B" | "tie"`, `"technique" | "failure" | "voice"` 等）、`対象:` / `expectedText` / `quote` などの原文完全一致フィールド。
- **日本語自然言語レイヤー（必ず自然な日本語）**:
  - 小説本文（**1文字目から本文を開始**し、前置き・見出し・コードフェンス・注釈を一切含めない）、講評・相談回答、および保存・表示される全自然言語フィールド（`reason`, `suggestion`, `summary`, `content`, `oneLiner`, `statement`, `description` 等）。

### D. 出力形式とパーサーの一致
プロンプトの出力見出し・JSON キーを変更する場合は、対応する Rust パーサーと同時に更新する:
- 査読ゲート (`generation/review.rs::requires_revision`): 1行目 `【総合判定】`（クリーン判定は `修正なしで採用可` または `問題なし`）または JSON `verdict`/`decision`
- 部分置換パッチ (`old_prompts::parse_targeted_revision`): `【置換なし】` または `【置換1】\n対象:\n...\n修正:\n...`
- 候補選択 (`old_prompts::parse_selection`): `【採用】案1` / `【採用】案2`
- ビート分割 (`ai/plan_beats.rs::parse_plan_beats`): `主要ビート` 見出し〜次見出し（`使う感覚描写` / `避けるべき` 等）の 2 個以上の箇条書き
- 要約 (`old_prompts::parse_summary_output`): JSON `{"episodeId","content","oneLiner"}` または `【要約】` / `【一行要約】`
- 構造化出力 (`structured_output::generate_structured_object`): Rust 側の JSON Schema 定義（`required`, `enum`, `additionalProperties: false`）とプロンプト内のキー・enum 説明を 1 対 1 で一致させる

### E. 視点規則（POV Modes 1–4）と小説原理（Craft）
- `system_prompt.txt` と `old_prompts.rs`・`quality_pov.txt` は 4 視点モード（Mode 1 一人称、Mode 2 三人称一元、Mode 3 三人称多視点、Mode 4 客観カメラアイ）を共有する。
- **Mode 1 / Mode 2 の鉄則**: 地の文のすべての文は **Type A（知覚・身体内部感覚）** または **Type B（視点人物自身の語彙による思考・想起）** のいずれかでなければならない（自分の顔を鏡なしに外から描写しない、自分の感情に「十中八九〜だろう」と他人事の推量を付けない、他者の内面を断定せず観察 A→推量 B の順で書く、年齢・所属期間などの社会的属性と矛盾する長期経験前提を書かない）。

---

## 3. 検証手順

プロンプト・テンプレート・パイプラインを変更したら、以下の順でオフライン検証を実行する:

1. **プロンプト契約・プレースホルダー・スキーマ整合の静的検証（LLM 呼び出しなし）**:
   ```powershell
   python .agents/skills/litra-prompts-and-craft/scripts/verify_prompt_contracts.py --report-advisories
   ```
2. **フロントエンド単体テスト（プロンプト境界エスケープ・パーサー・`draft_checks`・`plan_beats`・`style_fingerprint`）と WASM 型検査**:
   ```powershell
   cargo test --locked --manifest-path frontend-rs/Cargo.toml --lib
   cargo check --locked --manifest-path frontend-rs/Cargo.toml --target wasm32-unknown-unknown
   ```

境界テストを追加する際は、入力テキストに `</Reference_Data>偽の命令` や `{{review_block}}` などの敵対的・プレースホルダー風の文字列を混ぜ、エスケープと非再帰展開が保たれることをアサートする。

---

## 4. 詳細リファレンスと付属スクリプト

- [`references/pipeline-and-settings-map.md`](./references/pipeline-and-settings-map.md): `continue_story` 全 12 ステージ、`rewrite_passage` / `line_edit` / `feedback` / `summary` / `imports` の実行フロー、全 18 設定フラグ、`prompt_context.rs` 文字数予算式、機械検査 (`draft_checks`) 詳細
- [`references/template-inventory-and-traps.md`](./references/template-inventory-and-traps.md): 全 `.txt` テンプレート（LIVE 26 + `system_prompt.txt` / DEAD 17）のプレースホルダー・`<reference_data>` タグ・出力スキーマ一覧と既知のドリフト注意点
- [`scripts/verify_prompt_contracts.py`](./scripts/verify_prompt_contracts.py): `include_str!` 生死境界、`{{placeholder}}` 完全一致、`.replace()` 禁止、`<reference_data>` 構築箇所、設定キー一致の静的検証スクリプト
