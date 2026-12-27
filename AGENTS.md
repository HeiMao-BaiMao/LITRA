# Project-Specific Agent Instructions

LITRA は **Rust/WASM フロントエンド (`frontend-rs/`) + Tauri 2 バックエンド (`src-tauri/`)** で構成される小説執筆アプリケーションです（Node/Vite 構成ではありません）。

## AI・プロンプト・エージェントツール開発用 Skills & Workflows

AI 通信、小説生成プロンプト、Craft/品質監査、エージェントツール、hashline 編集を調査・変更・レビューする際は、作業領域に対応する `.agents/skills/` 配下の Skill を必ず参照してください。
（※これらはリポジトリ開発用の Skill / 監査ワークフローであり、LITRA アプリ内の実行時プラグイン機構ではありません。登場人物設定の `skills` / `specialSkills` は作品メタデータです。）

| Skill / Slash Command | 対象領域と用途 |
| --- | --- |
| [`litra-ai-workflows`](.agents/skills/litra-ai-workflows/SKILL.md) | プロバイダー接続 (`default-providers.json` / `providers.json`)、4 ロール解決 (`chat`/`writing`/`judgment`/`background`)、Thinking/Effort ワイヤー制御 (`effort_control.rs`)、OAuth & `chunks:v2` 資格情報保存、SSE ストリーム解析・マルチターン再生、Web 検索フォールバック、`scripts/ai-connection-tests` |
| [`litra-prompts-and-craft`](.agents/skills/litra-prompts-and-craft/SKILL.md) | 多段執筆パイプライン (`continue_story`, `rewrite_passage`, `line_edit`, `feedback`, `summary`)、`ai::prompt_data` (`format_reference_data`, `render_template`)、小説原理 (Craft)・品質・常識監査、POV Modes 1–4 (A/B 知覚・思考境界)、`craft-notes`、取り込み分類/再照合プロンプト |
| [`litra-agent-tools`](.agents/skills/litra-agent-tools/SKILL.md) | メインチャット（57 ツール）・ジャンルチャット（23 ツール）のループ制御、`ai::tool_validation` の JSON Schema サブセット、hashline 原稿編集 (`[episodeId#TAG]`, `seen_lines`)、UTF-16/UTF-8 境界、`RefCell` 非同期安全、設定 ID 不変性 |
| [`litra-genre-workflows`](.agents/skills/litra-genre-workflows/SKILL.md) | 渡された文章からのジャンル帰納（4段階分析＋実測 `StyleFingerprint`＋6層 `GenreBlueprint` 統合）、知識候補の `create`/`update`/`disable` 承認境界、プロジェクトへのジャンル紐づけ (`"genre-binding"`, `prompt_context.rs`) |
| [`litra-ai-audit`](.agents/skills/litra-ai-audit/SKILL.md) (`/litra-ai-audit`) | 全領域横断の高速・決定論的契約チェック (`run_all_checks.py`)、オフライン回帰試験スイート、および `run_workflow` ツール用のマルチエージェント並列監査スクリプト (`workflows/audit_ai_changes.py`, `workflows/audit_prompt_and_tool_surface.py`) |

### 編集前に必ず意識する Dead / Live 境界（誤編集防止）

- **AI 設定解決・ワイヤー構築の正本**: バックエンド `src-tauri/src/ai/{config,types}.rs` が本番経路です。`frontend-rs/src/ai/{role_settings,provider_options}.rs` は本番リクエスト未接続の TS 移植コードです。
- **プロンプトの正本**: `frontend-rs/src/windows/main_app/generation/old_prompts.rs`（Rust 本体）は **現役本番コード** ですが、`generation/old_prompts/*.txt` のうち 12 個は未参照の死蔵ファイルです（編集禁止・一覧は `litra-prompts-and-craft` 参照）。ジャンルプロンプトの正本は `frontend-rs/src/data/genres/prompts.rs` です。
- **文脈構築・原稿行編集の正本**: WASM 側の `main_app/prompt_context.rs` と `main_app/hashline_tools.rs` が現役です。`src-tauri/src/context/*` 全ファイルと `src-tauri/src/tools.rs` の旧単発編集 3 コマンド (`edit_episode_text`, `get_episode_lines`, `find_episode_lines`) は未接続です。

### クイック検証コマンド（ライブ API 通信なし）

- 静的契約チェック一括実行（毎回の変更後に推奨）:
  `python .agents/skills/litra-ai-audit/scripts/run_all_checks.py --report-advisories`
- フロント単体テスト・WASM 型検査・ヘッドレス AI 通信回帰試験まで一括実行:
  `python .agents/skills/litra-ai-audit/scripts/run_all_checks.py --cargo`

## ツールの積極的な活用

コードの探索・理解・変更を行う際は、以下のツールを積極的に使用してください。

- **ccc（CocoIndex Code）**: セマンティックなコード検索やインデックス管理に使用します。
  - 概念や機能に関連するコードを探す場合は `ccc search <query>` を優先して使ってください。
  - インデックスが古くなっている可能性がある場合は `ccc index` または `ccc search --refresh` で更新してください。
  - `ccc` が未初期化でエラーになった場合は、プロジェクトルートで `ccc init` してから `ccc index` を実行し、元の作業を再試行してください。
- **Serena（MCP ツールセット）**: シンボル検索、定義・参照の探索、診断情報の取得、シンボル単位の編集などに使用します。
  - プロジェクトメモリは `mem:core`（`.serena/memories/core.md`）を起点グラフとして参照してください。
  - 特定の関数・クラス・モジュールを探す場合は `mcp__serena__find_symbol` などを優先的に使ってください。
  - 影響範囲を調べる場合は `mcp__serena__find_referencing_symbols` や `mcp__serena__find_implementations` を活用してください。
  - ファイル全体を書き換える必要がない限り、`mcp__serena__replace_symbol_body` などシンボル単位の編集を優先してください。

## ccc の探索対象制限に関する許可

ccc の探索対象（含める / 除外するパス、言語設定、その他の設定ファイル）については、作業に最適な範囲になるよう**自由に編集・調整して構いません**。ユーザーへの追加確認は不要です。

ただし、以下に注意してください。

- `.env`、署名鍵（`.updater/`）、資格情報、API キー、トークンなどの機密情報が含まれるファイルは除外対象とし、検索・インデックスに含めないようにしてください。
- ビルド成果物（`dist/`、`target/`、`node_modules/`、`public/rust-ui/`、`scripts/ui-preview/.build/` など）が誤って含まれていないか確認し、必要に応じて除外してください。
