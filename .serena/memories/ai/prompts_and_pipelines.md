# Novel Generation Pipelines, Prompt Framing & Craft Contracts

- Live vs dead prompt sources:
  - `frontend-rs/src/windows/main_app/generation/old_prompts.rs` is LIVE (29/30 functions active; `prompts.rs` is a thin wrapper). Core prompts (`scene_state`, `character_voices`, `plan`, `draft`, `review`, `revise`, `rewrite`, `select_drafts`, `candidate_selection`) are inline Rust strings in `old_prompts.rs`.
  - `generation/old_prompts/*.txt`: ONLY 9 are live (`scene_state_section`, `character_voice_section`, `beat_directive_section`, `targeted_revision`, `feedback`, `summary`, `line_edit_review`, `line_edit_revision`, `tool_call_need`). The other 12 `.txt` files in `old_prompts/` and all 5 in `windows/genre_chat/old_genre_prompts/` are dead TS leftovers (never `include_str!`'d).
  - All `.txt` files in `generation/craft/` (12), `generation/quality/` (3), `generation/common_sense/` (2), and `main_app/system_prompt.txt` are 100% live. Live genre prompts are in `frontend-rs/src/data/genres/prompts.rs`.
- `ai::prompt_data` rules:
  - Wrap all passive inputs (manuscripts, canon settings, summaries, memos, `craft-notes`, imported files, retrieved/web snippets, intermediate plans/cards/reviews) with `format_reference_data(label, content)`.
  - Use `escape_reference_delimiters` (replaces leading `<` of `(?i)<\s*/?\s*reference_data\b` with `＜`) on direct author instructions/focus strings. Never hand-assemble `<reference_data>` outside `prompt_data.rs`.
  - Always expand multi-placeholder templates via single-pass `render_template`; never chain `.replace("{{...", ...)`.
- Language & parser contracts:
  - Keep schema keys, tool names, IDs, `[episodeId#TAG]`, enum literals, and exact-match anchors (`対象:`, `expectedText`, `quote`) untranslated verbatim.
  - All user-visible replies, persisted fields, and fiction outputs must be natural Japanese; fiction output starts on character 1 with prose (no preambles, headings, or code fences).
  - Match prompt formats to parsers: `review::requires_revision` (`【総合判定】`, clean = `修正なしで採用可` | `問題なし`), `parse_targeted_revision` (`【置換なし】` | `【置換N】\n対象:\n...\n修正:\n...`), `parse_selection` (`【採用】案N`), `parse_plan_beats` (`主要ビート`), `parse_summary_output` (JSON `{episodeId,content,oneLiner}` or `【要約】`/`【一行要約】`).
- POV Modes 1–4 (`system_prompt.txt`, `old_prompts.rs`, `quality_pov.txt`):
  - Lock POV from manuscript before writing (Mode 1 first-person, Mode 2 close third-person, Mode 3 omniscient, Mode 4 camera-eye).
  - Modes 1 & 2 require every narration sentence to be strictly Type A (immediate perception/interoception; no unseen own-face without mirror) or Type B (viewpoint character's own diction thought; no conjectural `だろう`/`十中八九` on own immediate emotion; other minds inferred only from A cues; knowledge bounded by social/experiential attributes).
- Context & pipeline notes:
  - `prompt_context.rs` computes `usable_chars` from `max_context_tokens` (`1.6` chars/token), assembling 8 canon sections; `craft_notes` truncates from `"tail"` to preserve recent lessons.
  - Character fields (18 keys) and World fields (16 keys) must stay synchronized across `prompt_context.rs`, `windows/settings/render.rs`, and `imports/classify.rs`.
