# Text-to-Genre Induction, Blueprint Synthesis & Project Genre Binding

- Six-layer genre model (`frontend-rs/src/data/genres/prompts.rs::RESEARCH_BASE`):
  1. `reader_contract` / `emotional_effect`
  2. `narrative_structure` / `scene_pattern`
  3. `worldbuilding_function` / `character_function`
  4. `prose_style` + deterministic `ai::style_fingerprint::measure_style_fingerprint`
  5. `boundary_condition` / `genre_differentiator` / `prohibition` (negative space; `counter_example` / `avoid` sources MUST emit only negative-space rules, never positive emulation rules)
  6. `failure_mode` / `generation_guidance` / `evaluation_criterion`
- Canonical vocabulary (`frontend-rs/src/data/genres/models.rs`):
  - Single source of truth for `KNOWLEDGE_CATEGORIES` (17), `PROPOSED_IMPORTANCE_VALUES` (5), `CANDIDATE_ACTIONS` (`create|update|disable`), `SOURCE_TYPES` (7), `SOURCE_ROLES` (4), `SOURCE_PREFERENCES` (3).
  - All structured schemas in `data/genres/analyzer.rs` (`segment_schema`, `synthesis_schema`, `candidate_schema`, `blueprint_synthesis_schema`) set `additionalProperties: false`.
- Segmentation & search safety (`segmentation.rs`, `sources.rs`):
  - `sources::create_with_options` normalizes CRLF/CR -> LF before hashing, segmenting, and writing `sources/{id}.md`; `sources::load` also normalizes in memory for legacy files.
  - `trimmed_subspan` computes exact UTF-8 byte spans after leading-whitespace trim; `find_case_insensitive_snippet` maps lowercased `char`s back to original UTF-8 byte spans (never slicing original `&str` with `to_lowercase()` byte offsets).
- 4-stage induction (`analyzer.rs`):
  - `analyze_with_options`: segment analyses -> quantitative `StyleFingerprint` -> whole-source synthesis (`budget_source_excerpt` 36,000-char 40/25/35 head/mid/tail window) -> role/breadth-calibrated `candidate_extraction` (fails with `"failed"` if `completed == 0`, records `"partial"` if `failed > 0`).
  - `synthesize_blueprint`: cross-source induction writing `{genre_id}/blueprint.json` (`GenreBlueprint`) + deduplicated `consolidatedCandidates`.
  - `build_genre_from_texts`: end-to-end text registration -> analysis -> blueprint synthesis (invoked by `createGenreFromTexts`, `addTextToGenre`, and Genre Library batch builder).
- Candidate lifecycle & authority (`knowledge.rs`, `repository.rs`):
  - AI tools and analyzer only append deduplicated `status: "pending"` `KnowledgeCandidate`s.
  - User approval (`apply_candidate_decision`) handles `"create"` (new `active` item), `"update"` (in-place update of `target_knowledge_item_id`), and `"disable"` (sets target `status = "disabled"`), bumping both `KnowledgeDocument.revision` (`knowledge/history/{rev}.json`) and `Genre.revision`.
  - `repository::rebuild_counts` counts only `status == "active"` items in `accepted_knowledge_count`.
- Project writing integration (`main_app/mod.rs`, `prompt_context.rs`):
  - Project doc `"genre-binding"` (`{ "schemaVersion": 1, "genreIds": [...] }`) loads `State.bound_genres` (`BoundGenreSnapshot`: `Genre` + `GenreBlueprint` + `active` `KnowledgeItem`s, refreshed on `genre-updated` / `genre-chat-sync`).
  - `prompt_context::build_settings_context` injects `【採用ジャンル定義・ジャンル知識】` (`budgets.genre_context`), feeding active genre contracts into all writing, editing, critique, and chat flows while excluding `pending` candidates.
