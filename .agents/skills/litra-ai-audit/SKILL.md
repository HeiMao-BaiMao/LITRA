---
name: litra-ai-audit
description: >-
  LITRA の AI 基盤・小説生成プロンプト・Craft 監査・エージェントツールの契約検査、ヘッドレス回帰試験、および run_workflow を用いたマルチエージェント並列監査を実行するワークフロー Skill（/litra-ai-audit で呼び出し可能）。
  Run LITRA's unified AI contract checks, headless regression tests, and dynamic multi-agent audit workflows (audit_ai_changes.py / audit_prompt_and_tool_surface.py via run_workflow).
---

# LITRA AI 統合検証・マルチエージェント監査ワークフロー (`litra-ai-audit`)

AI 通信基盤（[`litra-ai-workflows`](../litra-ai-workflows/SKILL.md)）、小説生成・Craft プロンプト（[`litra-prompts-and-craft`](../litra-prompts-and-craft/SKILL.md)）、エージェントツール・hashline 編集（[`litra-agent-tools`](../litra-agent-tools/SKILL.md)）、およびジャンル帰納・設計図統合（[`litra-genre-workflows`](../litra-genre-workflows/SKILL.md)）のすべてを横断して検証・監査するための実行用 Skill。

ライブ API 課金や実資格情報アクセスを行わずに、以下の **3 段階（Tier 1〜3）** で検証・監査を実行する。

---

## Tier 1: 高速・決定論的 静的契約チェック（約 1〜2 秒・毎回の編集後に実行）

4 領域すべての静的検証スクリプトと `git diff --check` を一括実行する:

```powershell
python .agents/skills/litra-ai-audit/scripts/run_all_checks.py --report-advisories
```

検査される契約:
1. **AI 基盤 (`verify_ai_infra.py`)**:
   - `scripts/ai-connection-tests/build.rs` と `src-tauri/src/ai/mod.rs` のサブモジュール一覧・`"use std::"` 切り出しアンカーの一致
   - `config/default-providers.json` の `apiType`・`defaultConnection`・固定カタログ `defaultModel`・OpenAI/DeepSeek reasoning 設定分離
   - バックエンド `#[tauri::command]` と `src-tauri/src/lib.rs` 登録およびフロント `invoke` の整合
2. **プロンプト & Craft (`verify_prompt_contracts.py`)**:
   - 全 `.txt` テンプレートの LIVE (`include_str!` 27 個) / DEAD 隔離 (12 個) 境界と TS 残骸（`${...}` 等）の混入防止
   - `{{placeholder}}` と Rust `render_template` キーの対応、および連鎖 `.replace("{{` の禁止
   - `<reference_data>` タグ構築の `ai::prompt_data` への閉じ込め
   - キャラクター（18 項目）・世界観（16 項目）キーの 3 箇所一致、設定画面チェックボックスと `index.html` の一致
3. **エージェントツール (`verify_agent_tools.py`)**:
   - メインチャット 57 ツール・ジャンルチャット 23 ツールの `definitions()` ↔ `NAMES` ↔ `execute()` 完全一致と重複防止
   - `tool_validation.rs` 非対応 JSON Schema キーワード（`anyOf`/`oneOf`/配列 `type` 等）と不正な `additionalProperties: true` の混入防止
   - `direct_creative_edit` / `has_episode` のモード別ツール除外契約
4. **ジャンル帰納 & 作品紐づけ (`verify_genre_contracts.py`)**:
   - 17 カテゴリ / 5 重要度 / 3 アクション (`create`/`update`/`disable`) / 資料役割・種別 enum の `data/genres/models.rs` 一元参照と厳格スキーマ（`additionalProperties: false`）
   - `knowledge::apply_candidate_decision` の `update` / `disable` in-place 適用、`prompt_context.rs` の `【採用ジャンル定義・ジャンル知識】` 注入、旧 `old_genre_prompts` 除去維持

---

## Tier 2: オフライン Rust 単体試験・WASM 型検査・ヘッドレス通信回帰スイート

コード変更を伴う作業の完了前に実行する:

```powershell
python .agents/skills/litra-ai-audit/scripts/run_all_checks.py --cargo --report-advisories
```

オプション:
- `--cargo`: Tier 1 に加え、以下の 3 つを連続実行する:
  1. `cargo test --locked --manifest-path frontend-rs/Cargo.toml --lib`
  2. `cargo check --locked --manifest-path frontend-rs/Cargo.toml --target wasm32-unknown-unknown`
  3. `cargo test --locked --manifest-path scripts/ai-connection-tests/Cargo.toml`
- `--tauri`: OS 依存ライブラリがある環境で `src-tauri` の `cargo clippy --all-targets -- -D warnings` と `cargo test` も追加実行する。
- `--licenses`: `Cargo.lock` 更新時に `node scripts/generate-licenses.mjs` によるサードパーティライセンスドリフトを検証する。

---

## Tier 3: `run_workflow` マルチエージェント並列監査ワークフロー

複雑な PR レビュー、リリース前監査、または「AI・プロンプト・ツール周りの隠れたバグや契約ドリフトを徹底的に洗い出したい」ときに、`run_workflow` ツールで同梱の Python ワークフロースクリプトを実行する（事前に `run-workflow` Skill の仕様に沿った並列・予算制限付きスクリプトとして構築済み）。

### ワークフロー A: 差分・変更コミットに対する 4 視点並列監査 (`audit_ai_changes.py`)
現在の未コミット変更または指定ベースブランチからの差分を、4 つの専門エージェント（通信・ロール・認証 / プロンプト囲み・スキーマ / ツール認可・hashline・RefCell 安全 / 回帰テスト網羅性）で並列監査し、統合レポートを生成する:

```text
run_workflow(
  ScriptPath="<repo_root>/.agents/skills/litra-ai-audit/workflows/audit_ai_changes.py",
  Args={"base_ref": "HEAD"},
  Description="LITRA AI changes 4-angle parallel contract audit"
)
```
- `Args`（すべて省略可）:
  - `base_ref` (string, default `"HEAD"`): 比較対象の Git ref（例: `"HEAD"`, `"HEAD~3"`, `"origin/main"`）
  - `max_tokens` (int, default `600000`): `with_budget` の合計トークン上限（キャッシュ読み取りを含む）
  - `max_seconds` (int, default `420`): タイムアウト秒数

### ワークフロー B: リポジトリ全体の AI・プロンプト・ツール網羅監査 (`audit_prompt_and_tool_surface.py`)
特定の差分ではなく、現行コードベースの AI 5 領域（バックエンド設定・Effort制御 / ストリーム・OAuth / 生成パイプライン・Craft / メインチャット・Hashline / ジャンル・取り込み）を並列エージェントで横断監査し、契約ドリフトやサイレント障害を抽出する:

```text
run_workflow(
  ScriptPath="<repo_root>/.agents/skills/litra-ai-audit/workflows/audit_prompt_and_tool_surface.py",
  Args={"focus": ""},
  Description="LITRA full AI, prompt, craft, and tool surface audit"
)
```
- `Args`（すべて省略可）:
  - `focus` (string, default `""`): 特に重点確認したい観点（例: `"DeepSeek V4 thinking と structured output"`, `"POV Mode 1/2 と改稿ゲート"`）
  - `max_tokens` (int, default `900000`)
  - `max_seconds` (int, default `600`)
