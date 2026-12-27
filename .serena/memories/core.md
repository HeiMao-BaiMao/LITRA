# LITRA Core Architecture & Domain Index

- Stack: Rust/WASM frontend (`frontend-rs/`, Trunk) + Tauri 2 native backend (`src-tauri/`). No Node/Vite runtime bundler (`node` is used only for `scripts/generate-licenses.mjs` and `scripts/ui-preview/fixture-smoke.cjs`).
- Multi-window architecture: `frontend-rs/src/lib.rs` dispatches by `data-rust-window` across `index.html`, `chat-window.html`, `summary-window.html`, `memo-window.html`, `project-memo-window.html`, `settings-window.html`, `genre-library.html`, `genre-chat-window.html`.
- User data invariants: Projects live in `Documents/litra/projects`, genres in `Documents/litra/genres`. Settings live in `%APPDATA%/org.hmbm.litra/{litra-settings.json,providers.json,ai-model-catalog.json}`; plaintext secrets live exclusively in OS keyring service `"org.hmbm.litra"`.
- Fast offline contract check across AI/prompts/tools: `python .agents/skills/litra-ai-audit/scripts/run_all_checks.py --report-advisories`.

## Domain Memories

- Read `mem:ai/transport_and_roles` for backend vs frontend AI config/wire boundaries, 4-role resolution (`chat`/`writing`/`judgment`/`background`), protocol serialization (`openai-responses`, `openai-chat`, `anthropic-messages`, `google-generate-content`), `effort_control`, SSE replay, OAuth `chunks:v2`, and `scripts/ai-connection-tests` sync rules.
- Read `mem:ai/prompts_and_pipelines` for `ai::prompt_data` (`format_reference_data`, `render_template`), live `generation/old_prompts.rs` vs quarantined dead `.txt` files, the 12-stage `continue_story` pipeline, 18 pipeline flags, Craft/quality/common-sense audits, POV Modes 1–4 Type A/B rules, and `prompt_context.rs` budgets.
- Read `mem:ai/tools_and_hashline` for the 57 main-chat tools and 23 genre-chat tools, `tool_validation` JSON Schema subset restrictions, WASM `hashline` (`[episodeId#TAG]`, `seen_lines`, LCS stale-tag recovery), UTF-16 `<textarea>` selection boundaries, `RefCell<State>` borrow safety across `.await`, entity ID immutability, and dead backend modules (`src-tauri/src/context/*`).
- Read `mem:ai/genre_induction` for text-to-genre induction (`data/genres/*`), LF byte-offset segmentation, 3-stage source analysis + quantitative `StyleFingerprint` + Stage 4 `GenreBlueprint` (`blueprint.json`), `create|update|disable` candidate approval rules, and project `"genre-binding"` injection into `prompt_context.rs`.
