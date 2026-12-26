# プロンプトテンプレート全量インベントリと既知の罠

## 1. 現役（LIVE）`.txt` テンプレート一覧（全 27 ファイル）

すべての現役 `.txt` は Rust の `include_str!` でコンパイル時に埋め込まれ、プレースホルダーを持つものは `ai::prompt_data::render_template`（`{{key}}` 形式）で単一パス展開される。

### A. システムプロンプト（1 ファイル）
| パス | 読み込み箇所 | 役割 |
| --- | --- | --- |
| `frontend-rs/src/windows/main_app/system_prompt.txt` | `ai_actions.rs::EDITORIAL_PARTNER_SYSTEM_PROMPT` | 編集パートナー姿勢、日本語出力強制、3軸評価、POV Mode 1–4 と A/B 知覚・思考規則、`<reference_data>` 受動データ境界 |

### B. `generation/old_prompts/*.txt` の現役 9 ファイル
| ファイル名 | Rust 関数 (`old_prompts.rs`) | `{{placeholder}}` | `<reference_data name="...">` | 出力契約 / パーサー |
| --- | --- | --- | --- | --- |
| `scene_state_section.txt` | `build_scene_state_section` | `{{scene_state}}` | `scene_state` | `draft`/`review`/`revise` 注入用セクション |
| `character_voice_section.txt` | `build_character_voice_section` | `{{character_voice_cards}}` | `character_voice_cards` | `draft`/`review`/`revise` 注入用セクション |
| `beat_directive_section.txt` | `build_beat_directive_section` | `{{index}}`, `{{total}}`, `{{beat}}`, `{{ending_rule}}` | なし（内部ビート指示） | `draft_beats` 注入用セクション |
| `targeted_revision.txt` | `targeted_revision` | `{{fiction_direction}}`, `{{metacognition}}`, `{{extra_sections}}`, `{{reference_section}}`, `{{context_block}}`, `{{draft_block}}`, `{{review_block}}` | `text_immediately_before_continuation`, `draft_to_review`, `review` (+ optional) | `【置換なし】` または最大 8 個の `【置換N】\n対象:\n...\n修正:\n...` → `parse_targeted_revision` |
| `feedback.txt` | `feedback` | `{{reference_and_selection}}` | `fiction_text_for_feedback` (+ opt `story_reference`) | `【総評】` / `【良い点】` / `【優先して直す点】` / 任意 `【修正例】` |
| `summary.txt` | `summary_episode` | `{{episode_metadata}}`, `{{episode_source_text}}` | `episode_metadata`, `episode_source_text` | JSON `{"episodeId","content","oneLiner"}` または `【要約】`/`【一行要約】` → `parse_summary_output` |
| `line_edit_review.txt` | `line_edit_review` | `{{instruction_section}}`, `{{fiction_direction}}`, `{{reference_and_context}}`, `{{passage_block}}` | `surrounding_context`, `passage_to_edit` (+ opt `story_reference`) | 1行目 `【総合判定】要修正` / `問題なし` → `review::requires_revision` |
| `line_edit_revision.txt` | `line_edit_revision` | `{{instruction_section}}`, `{{fiction_direction}}`, `{{metacognition}}`, `{{reference_and_context}}`, `{{passage_block}}`, `{{review_block}}` | `surrounding_context`, `passage_to_edit`, `review` (+ opt `story_reference`) | `【置換なし】` または最大 12 個の `【置換N】` → `parse_targeted_revision` |
| `tool_call_need.txt` | `tool_call_need` | `{{available_tools}}`, `{{user_request_block}}`, `{{assistant_response_block}}` | `user_request`, `assistant_response` | 構造化出力 `{ needsTools: bool, missingTools?: string[], reason: string }` |

### C. `generation/craft/*.txt`（全 12 ファイル LIVE）
| ファイル名 | Rust 関数 (`craft.rs`) | `{{placeholder}}` | `<reference_data name="...">` | 出力契約 / スキーマ |
| --- | --- | --- | --- | --- |
| `principles_core.txt` | `principles(None)` | なし | なし | Heavy scaffold 用の小説 6 原理 |
| `principles_core_light.txt` | `principles(Some("light"))` | なし | なし | Light scaffold・メインチャット常駐用の凝縮原理 |
| `principles_full.txt` | `full_system()` | なし | なし | 詳細 Craft 監査・`recordCraftNote` 用の全 9 章原理 |
| `craft_card.txt` | `craft_card` | `{{principles}}`, `{{plan_section}}`, `{{reference_section}}`, `{{context_block}}` | `text_immediately_before_continuation`, opt `plan`, `story_reference` | 見出し `【この場面の目的】` 等 (`craft-card/v1`) |
| `structure_check.txt` | `structure_check` | `{{context_block}}`, `{{summaries_block}}`, `{{plan_block}}` | `text_immediately_before_continuation`, opt `episode_summaries`, `plan` | 見出し `【構成上の位置】` 等 (`structure-check/v1`) |
| `craft_review.txt` | `craft_review` | `{{principles}}`, `{{craft_card_section}}`, `{{extra_sections}}`, `{{reference_section}}`, `{{context_block}}`, `{{draft_block}}` | `text_immediately_before_continuation`, `draft_to_review`, opt `craft_card` 他 | 1行目 `【総合判定】` (`修正なしで採用可` 等) → `review::requires_revision` |
| `craft_advice.txt` | `craft_advice` | `{{principles}}`, `{{context_block}}`, `{{reference_section}}`, `{{consultation_block}}` | `surrounding_context`, `consultation`, opt `story_reference` | 見出し `【診断】` / `【選択肢】` / `【推奨】` |
| `reader_sim.txt` | `reader_sim` | `{{context_block}}`, `{{draft_block}}` | `context_summary`, `draft_to_read` | `reader_sim_schema()`: `events[{ line, type: "hooked"\|"confused"\|"stalled"\|"moved"\|"disbelieved"\|"anticipated", reason }]`, `summary` |
| `pacing_audit.txt` | `pacing_audit` | `{{context_block}}`, `{{draft_block}}` | `context_summary`, `draft_to_review` | `pacing_audit_schema()`: `findings[{ line, type: "too-early"\|"too-late"\|"never"\|"long-hold"\|"early-release", reason }]`, `summary` |
| `theme_audit.txt` | `theme_audit` | `{{context_block}}`, `{{theme_notes_block}}`, `{{summaries_block}}`, `{{draft_block}}` | `context_summary`, opt `theme_notes`, `episode_summaries`, `draft_to_review` | `theme_audit_schema()`: `findings[{ line, type: "advanced"\|"paid-off"\|"contradicted"\|"ignored-and-now-due", reason }]`, `summary` |
| `compare_revisions.txt` | `compare_revisions` | `{{context_block}}`, `{{original_block}}`, `{{revised_block}}` | `surrounding_context`, `original`, `revised` | `{ overall: "A"\|"B"\|"tie", dimensions?: { canon, prose, structure, emotional }, reason }` |
| `record_craft_note.txt` | `record_craft_note` | `{{session_record_block}}`, `{{existing_notes_block}}` | `session_record`, opt `existing_notes` | `record_craft_note_schema()`: `notes[{ title, statement, category: "technique"\|"failure"\|"voice", evidence, confidence: "adopted-and-praised"\|"adopted"\|"flagged-once" }]` |

### D. `generation/quality/*.txt`（全 3 ファイル LIVE）と `generation/common_sense/*.txt`（全 2 ファイル LIVE）
| ファイル名 | Rust 関数 | `{{placeholder}}` | `<reference_data name="...">` | 出力契約 / スキーマ |
| --- | --- | --- | --- | --- |
| `quality/quality_density.txt` | `quality::density_audit` | `{{context_block}}`, `{{draft_block}}` | `text_immediately_before_continuation`, `draft_to_review` | `quality_schema(&["repetition","paragraph_delta","over_explanation","vocabulary_density"])`, `severity: "issue"\|"suggestion"` |
| `quality/quality_pov.txt` | `quality::pov_audit` | `{{context_block}}`, `{{reference_block}}`, `{{previous_block}}`, `{{draft_block}}` | `text_immediately_before_continuation`, `draft_to_review`, opt `story_reference`, `previous_episode_sample` | `quality_schema(&["pov_style","redescription"])`, `severity: "issue"\|"suggestion"` |
| `quality/quality_logic.txt` | `quality::logic_audit` | `{{context_block}}`, `{{reference_block}}`, `{{related_block}}`, `{{draft_block}}` | `text_immediately_before_continuation`, `draft_to_review`, opt `story_reference`, `related_scenes` | `quality_schema(&["scene_entry","relationship","unconfirmed_fact","emotion_basis"])` |
| `common_sense/common_sense_audit.txt` | `common_sense::audit` | `{{context_block}}`, `{{reference_block}}`, `{{draft_block}}` | `text_immediately_before_continuation`, `draft_to_review`, opt `story_reference` | `common_sense_schema()`: `findings[{ line, category: "calendar"\|"season"\|"causality"\|"society"\|"era", severity: "major"\|"minor", reason, suggestion }]`, `summary` |
| `common_sense/common_sense_plan.txt` | `common_sense::plan_check` | `{{context_block}}`, `{{plan_block}}`, `{{reference_block}}` | `text_immediately_before_continuation`, `plan`, opt `story_reference` | 見出し `【常識上の問題】` / `【構想への助言】` |

---

## 2. 隔離対象（DEAD）`.txt` ファイル一覧（全 17 ファイル — 参照ゼロ）

以下のファイルは TypeScript 版からの移植残骸（未展開の `${...}` や `{formatPromptDataBlock(...)}` を含む）であり、Rust バイナリには一切取り込まれていない。**これらを編集してもアプリの挙動は変わらない**:

- **`frontend-rs/src/windows/main_app/generation/old_prompts/` 内の 12 ファイル**:
  - `author_instruction.txt` → 正本は `old_prompts::build_author_instruction_section`
  - `character_voices.txt` → 正本は `old_prompts::character_voices`
  - `draft.txt` → 正本は `old_prompts::draft`
  - `plan.txt` → 正本は `old_prompts::plan`
  - `review.txt` → 正本は `old_prompts::review`
  - `revise.txt` → 正本は `old_prompts::revise`
  - `rewrite.txt` → 正本は `old_prompts::rewrite`
  - `scene_state.txt` → 正本は `old_prompts::scene_state`
  - `select_candidate.txt` → 正本は `old_prompts::candidate_selection`
  - `select_draft.txt` → 正本は `old_prompts::select_drafts`
  - `style_fingerprint_section.txt` → 正本は `old_prompts::style_fingerprint_section`
  - `tool_guidance.txt` → 正本は `windows/main_app/agent_tools.rs::build_tool_guidance`
- **`frontend-rs/src/windows/genre_chat/old_genre_prompts/` 内の全 5 ファイル**:
  - `chat_messages_text.txt`, `genre_chat_messages.txt`, `knowledge_extraction.txt`, `segment_analysis.txt`, `source_synthesis.txt` → 正本はすべて `frontend-rs/src/data/genres/prompts.rs`

---

## 3. 調査・改修時に注意すべき既知の微妙なドリフト箇所（Advisories）

プロンプト周りのバグ調査や品質改善を行う際は、以下の現存する非対称・ドリフト箇所を把握しておくこと（`verify_prompt_contracts.py --report-advisories` でも検出可能）:

1. **`continue_story_full` → `draft()` への `craft_card` 渡し方 (`generation/mod.rs`)**:
   - 改稿 (`revise_extras`) では `craft::craft_card_section(&craft_card)` で `<reference_data name="craft_card">` に包んで渡しているが、初稿 `draft()` / `draft_beats()` 呼び出しでは生の `&craft_card` を渡しており、`old_prompts::draft` は受け取った文字列をそのまま連結している。`continuationCraftCardEnabled` を改修する際は `craft_card_section` 経由に揃えること。
2. **全文改稿 `old_prompts::revise()` と部分改稿 `targeted_revision.txt` の監査見出し記載差**:
   - `targeted_revision.txt` と `FICTION_REPAIR_OUTPUT_SELF_CHECK` には `【品質検査による指摘】`・`【craft検証による指摘】` の扱い（`issue` は必須反映、`suggestion` は任意）が書かれているが、インライン構築の `old_prompts::revise()` 本体にはまだ旧文言（`査読の【修正必須】と…【機械検査による指摘】`）のみ記載されている（過去の修正が DEAD な `old_prompts/revise.txt` 側に入ってしまった典型例）。
3. **`format_craft_finding` (`generation/mod.rs`) のタグキー参照**:
   - `format_craft_finding` は `item.get("type").or_else(|| item.get("check"))` を読むため、`common_sense_schema` の `"category"` フィールドは整形文字列の `[tag]` に表示されず `[major]` / `[minor]` のみ出力される。
4. **キャラクター・世界観フィールド定義の 3 箇所同期**:
   - キャラクター 18 項目（`name`, `reading`, `alias`, `role`, `gender`, `age`, `birthday`, `bloodType`, `height`, `weight`, `appearance`, `personality`, `individuality`, `skills`, `specialSkills`, `upbringing`, `background`, `notes`）と世界観 16 項目（`name`, `category`, `era`, `geography`, `climate`, `population`, `politics`, `laws`, `economy`, `military`, `religion`, `language`, `culture`, `history`, `technology`, `notes`）は、`prompt_context.rs`・`windows/settings/render.rs`・`imports/classify.rs` の 3 箇所で完全一致していなければならない。
