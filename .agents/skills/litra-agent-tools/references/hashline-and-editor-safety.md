# Hashline 原稿編集・UTF-8/UTF-16 境界・状態安全契約

対象コード:
- `frontend-rs/src/hashline/{mod,format,input,tokenizer,parser,apply,snapshots,patcher,recovery,mismatch,normalize}.rs`
- `frontend-rs/src/windows/main_app/hashline_tools.rs`
- `frontend-rs/src/windows/main_app/{ai_actions,events}.rs`
- `src-tauri/src/{tools,settings}.rs`, `src-tauri/src/settings/updates.rs`

---

## 1. Hashline パッチ仕様 (`[episodeId#TAG]`)

LITRA の `editEpisode` は行番号ずれや未読範囲の盲目的書き換えを防ぐため、WASM 内の `hashline` エンジンを使う。

### スナップショットタグと行フォーマット
- ヘッダー: `[episodeId#TAG]`
  - `TAG` は `hashline::format::compute_file_hash` で算出される **4桁大文字 16進数**（各行末の `[ \t\r]+` を除去して LF 正規化したバイト列に対する `xxh32(bytes, 0) & 0xffff`、空文字は `"5D05"`）。CRLF/LF 差や行末空白でタグがぶれない。
- 読み取り出力 (`getEpisodeLines`, `findEpisodeLines`): 1 始まりの `LINE:TEXT`（例: `12:「行こう」`）。

### パッチ命令文法
- `SWAP N.=M:`（または単一行 `SWAP N:`）+ `+TEXT` 行群: `N..=M` 行を置換（本体 `+` 行を省略した場合は削除として動作）。
- `DEL N.=M`（または `DEL N`）: `N..=M` 行を削除。**末尾コロン `:` や `+` 本体行を付けてはならない**（混入エラーで拒否）。
- `INS.PRE N:` / `INS.POST N:` + `+TEXT` 行群: `N` 行の直前 / 直後に挿入。
- `INS.HEAD:` / `INS.TAIL:` + `+TEXT` 行群: エピソード先頭 / 末尾に挿入。
- ペイロード行:
  - `+` プレフィックスが正規形式（空行は単独 `+`、`-` で始まる本文行は `+- ...`）。
  - Unified diff の `-` 行、`@@ ... @@`、`*** Update File:` などは汚染検出 (`detect_apply_patch_contamination`) により即拒否。
  - 同一ファイル内の複数ハンクは 1 始まり行番号の**降順（下から上）**でバケット適用されるため、上部の編集で下部の行番号がずれない。同一アンカー行への重複削除は拒否される。
  - `SWAP` 本体が行範囲の直前・直後の未変更行を誤って重複エコーしている場合、曖昧さのない境界エコーのみ警告付きで自動トリムし、曖昧な短い片側エコーは拒否する (`repair_replacement_boundaries`)。

### `seen_lines` 未読編集ガードと Stale Tag 自動復旧
- スレッドローカル `STORE: RefCell<InMemorySnapshotStore>` が最大 30 エピソード × 各 4 世代のスナップショットと、実際に閲覧済みの行集合 `seen_lines` を保持する（16-bit ハッシュ衝突対策として `hash` と全文一致の両方で照合）。
- **未読行ガード (`enforce_seen_lines = true`)**:
  - `#TAG` が最新でも、`getEpisodeLines` / `findEpisodeLines` で表示していないアンカー行を編集しようとすると `unseen_lines_message` で拒否する。
  - エラー応答内で最大 40 行（各 512 文字上限）の実テキストを開示し、切り詰めが発生しなかった行は自動的に `seen_lines` へ登録されるため、直後のリトライでは再読み取りなしで安全にパッチ適用できる。
- **Stale Tag からの LCS 自動復旧 (`Recovery::try_recover`)**:
  - ファイルが変更されて `#TAG` が古くなっていた場合、(a) `INS.HEAD:` / `INS.TAIL:` のみならそのまま適用、(b) 行アンカー付き編集なら履歴内の旧スナップショットと現在本文の LCS 差分 (`similar::TextDiff`) を計算する。
  - **全アンカー行が未変更行にマップされ、前後の隣接行も同じオフセットで一致し、かつセクション内の全アンカーが単一の一定オフセットだけ平行移動している場合のみ**自動リマップして適用する。それ以外（アンカー付近が書き換わっている・複数箇所で非一様にずれている・セッション外で捏造された未知 `#TAG`）は一切書き込まず `MismatchError` でフェイルクローズする。
- **編集後の自動再グラウンディング**:
  - 元の BOM と改行コード（CRLF/LF）を維持して `projects::write_episode` で保存し、`append_edit_log` と `rebuild_search_index` を実行、現在開いている話なら `state.editor_text` も同期する。
  - 保存後の新 `#TAG` と変更箇所周辺（`changed_line - 3 ..= changed_line + 10`）を即座に `seen_lines` に登録して返すため、連続編集が可能。

---

## 2. 一括完全一致編集 (`editEpisodeBatch` → `src-tauri/src/tools.rs::edit_episode_text_batch`)

Hashline とは独立したバックエンド側の厳密範囲置換（1〜50 件）:
- 各要素 `{ startLine, endLine, expectedText, replacementText, reason }` を受け取る。
- 書き込み前に**全要素**について行範囲境界、対象行の `actual_text == expected_text` 完全一致、および範囲の非重複を一括検証する。
- **1 件でも不一致・範囲重複があればディスクを一切変更せず** `success: false, applied_edits: 0` と各要素の `actualText` を返す（All-or-Nothing）。全件成功時のみ降順適用して保存・編集ログ記録を行う。

---

## 3. UTF-8 / UTF-16 境界とストリーミングエディタ安全規則

1. **`<textarea>` の選択範囲は UTF-16 オフセット (`utf16_to_byte`)**:
   - Web API `HtmlTextAreaElement::selection_start()` / `selection_end()` は UTF-16 コード単位を返す（絵文字やサロゲートペア漢字は UTF-16 で 2 単位・UTF-8 で 4 バイト、通常の日本語 BMP 文字は UTF-16 で 1 単位・UTF-8 で 3 バイト）。
   - `ai_actions::rewrite_selection` や `feedback_selection` のようにエディタ選択範囲を切り出す際は、必ず `utf16_to_byte(&text, offset)` を通し、サロゲート境界途中や範囲外の `None` をエラー処理してから `&text[start..end]` を取る。
2. **ストリーミング追記の切り詰め基準 (`base_len`)**:
   - `ai_actions::continue_story` は生成中にチャンクを `state.editor_text` へリアルタイム追記し、最後にサニタイズ済み確定稿で置き換える。
   - このとき `truncate` するバイト長は必ず**ストリーミング開始前の `state.editor_text.len()` 全長 (`base_len`)** でなければならない。プロンプト用に切り出した末尾スライス `context.len()` を使うと、長編原稿の途中（さらにマルチバイト文字の途中）を切り落としてパニックまたは原稿破壊を起こす。
3. **バイトオフセットからの抜粋切り出し (`safe_slice`)**:
   - ジャンル資料検索 (`searchGenreSourceText`) などバイトオフセット `± 160` で前後抜粋を作る箇所では、必ず `text.is_char_boundary(idx)` を満たす位置までインデックスを戻してからスライスする。
4. **`Rc<RefCell<State>>` を `.await` 越しに保持しない**:
   - `{ let current = state.borrow(); ... }` のブロックを `.await` の手前で確実に閉じる（または必要な値を `clone` してから `drop(current)` する）。`borrow()` / `borrow_mut()` を握ったまま Tauri IPC や AI ストリームを `.await` すると、ストリーム進捗コールバックや分離ウィンドウ同期イベントが同じ `State` を `borrow_mut()` して実行時パニックになる。

---

## 4. 設定エンティティの ID 不変性と人間関係の整合性

- **ID 変更拒否 (`src-tauri/src/settings/updates.rs::merge_updates`)**:
  - `updateCharacter` / `updateWorldEntry` で `updates` に `"id"` が含まれており、既存レコードの `"id"` と異なる場合は、**1 フィールドも変更せず** `"設定の ID は変更できません。内容の項目だけを更新してください。"` を返す（UI 保存のように同一 `"id"` が再送されるケースと `customFields` 等の拡張キーはそのまま通す）。
  - AI ツールからはキャラクター・世界観の削除機能を提供しない（誤削除による作品設定崩壊防止）。
- **人間関係 (`"relationships"` 文書)**:
  - `{ "groups": [{ "episodeId": "...", "relationships": [{ "id", "characterAId", "characterBId", "direction", "description" }] }] }` 形式（旧フラット配列からの自動マイグレーション `ensure_groups` 付き）。
  - `createRelationship` / `updateRelationship` は自己参照 (`characterAId == characterBId`) を拒否し、`updateRelationship` はホワイトリスト 4 キーのみ更新して `id` を保護する。
  - UI 側でキャラクターやエピソードを削除した際 (`main_app/events.rs`) は関連する人間関係エントリ・グループもカスケード削除される。一方、AI ツールの `createRelationship` / `updateRelationship` 自体は渡された `characterAId` / `characterBId` の存在チェックを強制していないため、ツールガイダンス通り必ず事前に `listCharacters` で実在 ID を確認させること。
