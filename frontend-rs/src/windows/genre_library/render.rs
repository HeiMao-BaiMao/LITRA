use serde_json::Value;
use wasm_bindgen::JsValue;
use web_sys::Document;

use crate::data::genres::models::{GenreBlueprint, GenreSource, KnowledgeDocument};

use super::{State, Tab};

pub fn all(document: &Document, state: &State) -> Result<(), JsValue> {
    render_list(document, state)?;
    render_chrome(document, state)?;
    render_content(document, state)
}

fn render_list(document: &Document, state: &State) -> Result<(), JsValue> {
    let Some(container) = document.get_element_by_id("genre-list") else {
        return Ok(());
    };
    let html = state
        .genres
        .iter()
        .map(|genre| {
            let active = if state.current_genre_id.as_deref() == Some(&genre.id) {
                " active selected"
            } else {
                ""
            };
            format!(
                r#"<div class="nav-episode-item genre-list-item{active}" data-genre-id="{id}">
          <div class="nav-episode-title-container genre-list-title-container">
            <button type="button" class="nav-episode-title genre-list-item-name" data-action="select" data-id="{id}" title="{description}">{name}</button>
            <div class="genre-list-item-meta">資料 {sources}・知識 {knowledge}・候補 {candidates}</div>
          </div>
          <button type="button" class="nav-episode-edit genre-list-item-rename" data-action="rename" data-id="{id}" title="ジャンル名を変更">✎</button>
          <button type="button" class="nav-episode-delete genre-list-item-delete" data-action="delete" data-id="{id}" title="ジャンルを削除">×</button>
        </div>"#,
                id = escape(&genre.id),
                name = escape(if genre.name.is_empty() {
                    "（無題）"
                } else {
                    &genre.name
                }),
                description = escape(&genre.description),
                sources = genre.source_count,
                knowledge = genre.accepted_knowledge_count,
                candidates = genre.candidate_knowledge_count
            )
        })
        .collect::<String>();
    container.set_inner_html(&html);
    if let Some(count) = document.get_element_by_id("genre-count") {
        count.set_text_content(Some(&state.genres.len().to_string()));
    }
    Ok(())
}

fn render_chrome(document: &Document, state: &State) -> Result<(), JsValue> {
    let has_genre = state.current_genre_id.is_some();
    if let Some(title) = document.get_element_by_id("toolbar-genre-name") {
        title.set_text_content(Some(
            &state
                .genre
                .as_ref()
                .map(|genre| format!("ジャンルライブラリ / {}", genre.name))
                .unwrap_or_else(|| "ジャンルライブラリ".into()),
        ));
    }
    for (id, tab) in [
        ("tab-overview", Tab::Overview),
        ("tab-sources", Tab::Sources),
        ("tab-analysis", Tab::Analysis),
        ("tab-knowledge", Tab::Knowledge),
    ] {
        if let Some(button) = document.get_element_by_id(id) {
            button
                .class_list()
                .toggle_with_force("active", state.current_tab == tab)?;
            button.set_attribute("aria-disabled", if has_genre { "false" } else { "true" })?;
        }
    }
    for id in ["btn-import-source", "btn-open-genre-chat"] {
        if let Some(button) = document.get_element_by_id(id) {
            button.set_attribute("aria-disabled", if has_genre { "false" } else { "true" })?;
        }
    }
    if let Some(button) = document.get_element_by_id("btn-analyze-source") {
        let can_analyze =
            !state.is_analyzing && (state.current_source_id.is_some() || !state.sources.is_empty());
        button.set_attribute("aria-disabled", if can_analyze { "false" } else { "true" })?;
    }
    if let Some(spinner) = document.get_element_by_id("analysis-spinner") {
        spinner
            .class_list()
            .toggle_with_force("hidden", !state.is_analyzing)?;
    }
    Ok(())
}

fn render_content(document: &Document, state: &State) -> Result<(), JsValue> {
    let Some(container) = document.get_element_by_id("main-content") else {
        return Ok(());
    };
    let Some(genre) = state.genre.as_ref() else {
        container.set_inner_html(
            r#"<p class="empty-state">ジャンルを選択するか、新規作成してください。</p>"#,
        );
        return Ok(());
    };
    match state.current_tab {
        Tab::Overview => {
            let bp_preview = state
                .blueprint
                .as_ref()
                .map(render_blueprint_card)
                .unwrap_or_else(|| {
                    r#"<div class="analysis-summary"><p>まだジャンル設計図（Blueprint）がありません。「資料」タブで参考文章（代表例・部分例・対比例など）を追加して分析を実行するか、リトラチャットに文章を貼り付けてジャンル構築を依頼してください。</p></div>"#
                        .into()
                });
            container.set_inner_html(&format!(
                r#"<div class="genre-overview">
          <form class="genre-overview-form">
            {fields}
            <div class="genre-overview-meta"><p>改訂番号: {revision} · 作成日時: {created} · 更新日時: {updated}</p></div>
          </form>
          <h3>統合ジャンル設計図（Blueprint）</h3>
          {bp_preview}
        </div>"#,
                fields = [
                    field("ジャンル名", "name", &genre.name, false),
                    field(
                        "別名（カンマ区切り）",
                        "aliases",
                        &genre.aliases.join(", "),
                        false
                    ),
                    field("説明", "description", &genre.description, true),
                    field(
                        "ユーザー定義（最優先の正本ルール）",
                        "userDefinition",
                        &genre.user_definition,
                        true
                    ),
                    field("補足メモ", "notes", &genre.notes, true),
                    field(
                        "タグ（カンマ区切り）",
                        "tags",
                        &genre.tags.join(", "),
                        false
                    ),
                ]
                .join(""),
                revision = genre.revision,
                created = escape(&genre.created_at),
                updated = escape(&genre.updated_at),
                bp_preview = bp_preview,
            ));
        }
        Tab::Sources => {
            container.set_inner_html(&render_sources_tab(state));
        }
        Tab::Analysis => {
            container.set_inner_html(&render_analysis_tab(state));
        }
        Tab::Knowledge => {
            let Some(knowledge) = state.knowledge.as_ref() else {
                container.set_inner_html("");
                return Ok(());
            };
            container.set_inner_html(&render_knowledge_tab(knowledge));
        }
    }
    Ok(())
}

fn render_sources_tab(state: &State) -> String {
    let import_form = if state.show_import_form || state.sources.is_empty() {
        r#"<section class="analysis-summary" style="margin-bottom: 1rem;">
          <h4 style="margin-top: 0;">参考文章・資料からジャンルを構築</h4>
          <p style="font-size: 0.85rem; color: var(--text-secondary);">小説本文・短編・対比例（反面教師）・解説文を貼り付けるかファイル（.txt / .md）を読み込んで登録します。複数作品を登録すると「1作品固有の要素」と「ジャンル共通の法則」を分離できます。</p>
          <div style="display: grid; gap: 0.5rem; margin-bottom: 0.5rem;">
            <label class="genre-form-label"><span>ファイルから読み込む（任意: .txt / .md）</span><input id="source-file-input" type="file" accept=".txt,.md,.markdown" class="genre-form-input"></label>
            <div style="display: grid; grid-template-columns: 2fr 1fr; gap: 0.5rem;">
              <label class="genre-form-label"><span>資料タイトル（必須）</span><input id="import-source-title" class="genre-form-input" placeholder="例: 海辺の図書館（代表作1）"></label>
              <label class="genre-form-label"><span>著者・出典（任意）</span><input id="import-source-author" class="genre-form-input" placeholder="著者名"></label>
            </div>
            <div style="display: grid; grid-template-columns: 1fr 1fr 1fr; gap: 0.5rem;">
              <label class="genre-form-label"><span>ジャンル研究での役割</span>
                <select id="import-source-role" class="genre-form-input">
                  <option value="primary_example" selected>代表的な実例（核となる手本）</option>
                  <option value="partial_example">部分的な実例（文体や一部要素のみ）</option>
                  <option value="counter_example">対比例・反面教師（境界条件・禁則の抽出）</option>
                  <option value="reference">解説・評論・理論資料</option>
                </select>
              </label>
              <label class="genre-form-label"><span>扱い（好み）</span>
                <select id="import-source-preference" class="genre-form-input">
                  <option value="emulate" selected>手本にしたい</option>
                  <option value="neutral">中立（観察資料）</option>
                  <option value="avoid">避けたい（禁止・警戒パターンの抽出）</option>
                </select>
              </label>
              <label class="genre-form-label"><span>文書種別</span>
                <select id="import-source-type" class="genre-form-input">
                  <option value="novel" selected>小説（長編・連載話）</option>
                  <option value="short_story">短編・掌編</option>
                  <option value="essay">随筆・評論</option>
                  <option value="manual">手引き・作劇メモ</option>
                  <option value="other">その他</option>
                </select>
              </label>
            </div>
            <label class="genre-form-label"><span>注目観点メモ（例: 「会話の間と説明しない余韻だけを抽出」「謎解きの過剰説明を反面教師にする」）</span>
              <input id="import-source-note" class="genre-form-input" placeholder="この文章のどこを手本・比較対象にするか（任意）">
            </label>
            <label class="genre-form-label"><span>資料本文（Markdown / プレーンテキスト）</span>
              <textarea id="import-source-content" class="genre-form-input source-content-input" placeholder="ここに文章を貼り付けてください（見出し・章・空行で自動セグメント分割されます）"></textarea>
            </label>
          </div>
          <div class="knowledge-actions">
            <button type="button" data-action="save-and-analyze-source">保存して分析＋設計図を更新</button>
            <button type="button" data-action="save-imported-source">資料のみ保存</button>
            <button type="button" data-action="cancel-import-source">閉じる</button>
          </div>
        </section>"#
    } else {
        r#"<div class="source-list-header" style="display:flex; gap:0.5rem; margin-bottom:0.75rem;">
          <button type="button" data-action="import-source">＋ 文章・資料を追加</button>
          <button type="button" data-action="build-blueprint-all">未分析資料を一括分析＋ジャンル設計図を統合</button>
        </div>"#
    };

    let rows = state
        .sources
        .iter()
        .map(|source| {
            let note_line = if source.source_note.trim().is_empty() {
                String::new()
            } else {
                format!(
                    r#"<div class="source-meta">注目観点: {}</div>"#,
                    escape(&source.source_note)
                )
            };
            format!(
                r#"<div class="source-list-item" data-id="{id}">
              <div style="flex:1; min-width:0;">
                <div class="source-list-item-title" style="font-weight:600;">{title}</div>
                <div class="source-meta">{role}（{pref}） · {kind} · {chars}文字 · {segments}セグメント · {status}</div>
                {note_line}
              </div>
              <div class="source-list-item-actions" style="display:flex; gap:0.35rem; flex-shrink:0;">
                <button type="button" data-action="choose-source" data-id="{id}">分析画面へ</button>
                <button type="button" data-action="view-source" data-id="{id}">本文確認</button>
                <button type="button" data-action="delete-source" data-id="{id}">削除</button>
              </div>
            </div>"#,
                id = escape(&source.id),
                title = escape(&source.title),
                role = role_label(&source.source_role),
                pref = preference_label(&source.preference),
                kind = type_label(&source.source_type),
                chars = source.character_count,
                segments = source.segment_count,
                status = analysis_status_label(&source.analysis_status),
                note_line = note_line,
            )
        })
        .collect::<String>();

    format!("{import_form}{rows}")
}

fn render_analysis_tab(state: &State) -> String {
    if state.sources.is_empty() {
        return r#"<p class="empty-state">「資料」タブから参考文章を登録してください。</p>"#.into();
    }
    let selected: Option<&GenreSource> = state
        .current_source_id
        .as_ref()
        .and_then(|id| state.sources.iter().find(|s| &s.id == id))
        .or_else(|| state.sources.first());
    let Some(source) = selected else {
        return String::new();
    };

    let options_html = state
        .sources
        .iter()
        .map(|s| {
            let sel = if s.id == source.id { " selected" } else { "" };
            format!(
                r#"<option value="{}"{sel}>{}（{} / {}）</option>"#,
                escape(&s.id),
                escape(&s.title),
                role_label(&s.source_role),
                analysis_status_label(&s.analysis_status)
            )
        })
        .collect::<String>();

    let action_buttons = if state.is_analyzing {
        r#"<button type="button" data-action="cancel-analysis">分析を停止</button>"#.to_owned()
    } else {
        format!(
            r#"<button type="button" data-action="analyze-source" data-id="{id}">選択中の資料を分析</button>
               <button type="button" data-action="build-blueprint-all">未分析を一括分析＋設計図統合</button>
               <button type="button" data-action="synthesize-blueprint">分析済み資料から設計図を再統合</button>"#,
            id = escape(&source.id)
        )
    };

    let blueprint_html = state
        .blueprint
        .as_ref()
        .map(render_blueprint_card)
        .unwrap_or_default();

    let run_html = state
        .latest_analysis
        .as_ref()
        .filter(|run| run.get("sourceId").and_then(Value::as_str) == Some(&source.id))
        .map(render_analysis_run)
        .unwrap_or_else(|| {
            r#"<p style="color: var(--text-secondary);">この資料はまだ分析結果がありません。「選択中の資料を分析」または「未分析を一括分析＋設計図統合」を実行してください。</p>"#
                .into()
        });

    format!(
        r#"<section class="analysis-review">
          <div style="display:flex; flex-wrap:wrap; gap:0.5rem; align-items:center; margin-bottom:1rem;">
            <select id="analysis-source-select" class="genre-form-input" style="max-width:340px;">{options_html}</select>
            {action_buttons}
          </div>
          {blueprint_html}
          <h3>資料別分析: {title}（{status}）</h3>
          <div id="rust-analysis-result">{run_html}</div>
        </section>"#,
        options_html = options_html,
        action_buttons = action_buttons,
        blueprint_html = blueprint_html,
        title = escape(&source.title),
        status = analysis_status_label(&source.analysis_status),
        run_html = run_html,
    )
}

fn render_blueprint_card(bp: &GenreBlueprint) -> String {
    let style_line = bp
        .style_profile_summary
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            format!(
                r#"<p style="font-size:0.85rem; color:var(--text-secondary);"><strong>実測文体指紋:</strong> {}</p>"#,
                escape(s)
            )
        })
        .unwrap_or_default();

    format!(
        r#"<div class="analysis-summary">
          <h4 style="margin-top:0;">ジャンル設計図（分析資料 {} 件から帰納）</h4>
          <p><strong>要約定義:</strong> {summary}</p>
          <p><strong>読者との約束（Reader Contract）:</strong> {contract}</p>
          {style_line}
          <p><strong>文体・語りの指針:</strong> {prose}</p>
          {mech}
          {bounds}
          {failures}
          {gaps}
        </div>"#,
        bp.analyzed_source_ids.len(),
        summary = escape(&bp.summary),
        contract = escape(&bp.reader_contract),
        style_line = style_line,
        prose = escape(&bp.prose_and_voice),
        mech = html_bullet_section("構造・情報開示メカニクス", &bp.structural_mechanics),
        bounds = html_bullet_section("境界条件・禁則（別ジャンル化防止）", &bp.boundaries_and_prohibitions),
        failures = html_bullet_section("AI模倣時の失敗パターンと回避策", &bp.ai_failure_modes),
        gaps = html_bullet_section("現在の資料群の不足・次に渡すとよい文章", &bp.coverage_gaps),
    )
}

fn render_analysis_run(run: &Value) -> String {
    let style = run
        .get("styleSummary")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| format!(r#"<p><strong>実測文体指紋:</strong> {}</p>"#, escape(s)))
        .unwrap_or_default();
    let syn = &run["synthesis"];
    let summary = syn["sourceSummary"].as_str().unwrap_or_default();
    let get_arr = |key: &str| -> Vec<String> {
        syn.get(key)
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };

    let seg_cards = run
        .get("segmentResults")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .enumerate()
                .map(|(idx, seg)| {
                    let heading = seg["heading"].as_str().unwrap_or("（見出しなし）");
                    let seg_sum = seg["summary"].as_str().unwrap_or_default();
                    let conf = seg["overallConfidence"]
                        .as_f64()
                        .map(|c| format!("{:.0}%", c * 100.0))
                        .unwrap_or_else(|| "—".into());
                    format!(
                        r#"<div class="analysis-segment">
                          <div class="analysis-segment-header"><span>セグメント #{num}: {heading}</span><span>確信度 {conf}</span></div>
                          <p style="margin:0;">{seg_sum}</p>
                        </div>"#,
                        num = idx + 1,
                        heading = escape(heading),
                        conf = conf,
                        seg_sum = escape(seg_sum),
                    )
                })
                .collect::<String>()
        })
        .unwrap_or_default();

    format!(
        r#"<div class="analysis-summary">
          {style}
          <p><strong>全体総括:</strong> {summary}</p>
          {contrib}
          {expect}
          {struct_pat}
          {style_pat}
          {risks}
          {work_spec}
        </div>
        <h4>セグメント別分析</h4>
        {seg_cards}"#,
        style = style,
        summary = escape(summary),
        contrib = html_bullet_section("ジャンルへの寄与（抽出可能な法則）", &get_arr("contributionToGenre")),
        expect = html_bullet_section("読者期待・約束", &get_arr("readerExpectations")),
        struct_pat = html_bullet_section("構造パターン", &get_arr("structuralPatterns")),
        style_pat = html_bullet_section("文体・修辞パターン", &get_arr("stylisticPatterns")),
        risks = html_bullet_section("AI模倣時の失敗リスク", &get_arr("failureRisks")),
        work_spec = html_bullet_section("この作品固有の要素（ジャンル規則から除外）", &get_arr("workSpecificElements")),
        seg_cards = seg_cards,
    )
}

fn render_knowledge_tab(knowledge: &KnowledgeDocument) -> String {
    let item_titles: std::collections::HashMap<&str, &str> = knowledge
        .items
        .iter()
        .map(|i| (i.id.as_str(), i.title.as_str()))
        .collect();

    let pending_list: Vec<_> = knowledge
        .candidates
        .iter()
        .filter(|item| item.status == "pending")
        .collect();

    let candidates = if pending_list.is_empty() {
        r#"<p style="color: var(--text-secondary);">未確認の候補はありません。</p>"#.into()
    } else {
        pending_list
            .into_iter()
            .map(|item| {
                let action_badge = match item.action.as_str() {
                    "update" => {
                        let target_name = item
                            .target_knowledge_item_id
                            .as_deref()
                            .and_then(|id| item_titles.get(id).copied())
                            .unwrap_or("既存項目");
                        format!("既存修正 → {}", escape(target_name))
                    }
                    "disable" => {
                        let target_name = item
                            .target_knowledge_item_id
                            .as_deref()
                            .and_then(|id| item_titles.get(id).copied())
                            .unwrap_or("既存項目");
                        format!("無効化提案 → {}", escape(target_name))
                    }
                    _ => "新規追加".into(),
                };
                let conf = format!("{:.0}%", item.confidence * 100.0);
                format!(
                    r#"<div class="knowledge-candidate">
                      <div class="knowledge-candidate-header">
                        <span class="knowledge-category">{action_badge}</span>
                        <span class="knowledge-category">{category}</span>
                        <span class="knowledge-title">{title}</span>
                        <span class="knowledge-importance">{importance} · 確信度 {conf}</span>
                      </div>
                      <p class="knowledge-statement">{statement}</p>
                      <p class="knowledge-explanation">{explanation}</p>
                      <div class="knowledge-actions">
                        <button type="button" data-action="accept-candidate" data-id="{id}">採用</button>
                        <button type="button" data-action="hold-candidate" data-id="{id}">保留</button>
                        <button type="button" data-action="reject-candidate" data-id="{id}">却下</button>
                      </div>
                    </div>"#,
                    action_badge = action_badge,
                    category = escape(category_label(&item.category)),
                    title = escape(&item.title),
                    importance = escape(importance_label(&item.proposed_importance)),
                    conf = conf,
                    statement = escape(&item.statement),
                    explanation = escape(&item.explanation),
                    id = escape(&item.id)
                )
            })
            .collect::<String>()
    };

    let items = if knowledge.items.is_empty() {
        r#"<p style="color: var(--text-secondary);">採用済みの知識はまだありません。</p>"#.into()
    } else {
        knowledge
            .items
            .iter()
            .map(|item| {
                format!(
                    r#"<div class="knowledge-item {disabled}">
                      <div class="knowledge-item-header">
                        <span class="knowledge-category">{category}</span>
                        <span class="knowledge-title">{title}</span>
                        <span class="knowledge-importance">{importance} · {status_ja}</span>
                      </div>
                      <p class="knowledge-statement">{statement}</p>
                      <p class="knowledge-explanation">{explanation}</p>
                      <div class="knowledge-actions">
                        <button type="button" data-action="edit-knowledge" data-id="{id}">編集</button>
                        <button type="button" data-action="toggle-knowledge" data-id="{id}" data-status="{next}">{toggle}</button>
                        <button type="button" data-action="delete-knowledge" data-id="{id}">削除</button>
                      </div>
                    </div>"#,
                    disabled = if item.status == "disabled" {
                        "disabled"
                    } else {
                        ""
                    },
                    category = escape(category_label(&item.category)),
                    title = escape(&item.title),
                    importance = escape(importance_label(&item.importance)),
                    status_ja = if item.status == "active" {
                        "有効"
                    } else {
                        "無効"
                    },
                    statement = escape(&item.statement),
                    explanation = escape(&item.explanation),
                    id = escape(&item.id),
                    next = if item.status == "active" {
                        "disabled"
                    } else {
                        "active"
                    },
                    toggle = if item.status == "active" {
                        "無効化"
                    } else {
                        "再有効化"
                    }
                )
            })
            .collect::<String>()
    };

    format!(
        r#"<div class="knowledge-header" style="display:flex; gap:0.5rem; margin-bottom:1rem;">
          <button type="button" data-action="create-knowledge">＋ 手動で知識を追加</button>
          <button type="button" data-action="accept-high-confidence">高確信度の候補を一括採用（75%以上）</button>
        </div>
        <div class="knowledge-section"><h4>未確認候補</h4>{candidates}</div>
        <div class="knowledge-section"><h4>採用済み知識（小説執筆・査読プロンプトへ適用）</h4>{items}</div>"#
    )
}

fn html_bullet_section(heading: &str, items: &[String]) -> String {
    if items.is_empty() {
        return String::new();
    }
    let lis = items
        .iter()
        .map(|s| format!("<li>{}</li>", escape(s)))
        .collect::<String>();
    format!(
        r#"<div style="margin-top:0.5rem;"><strong>{}:</strong><ul style="margin:0.25rem 0 0 1.25rem; padding:0;">{lis}</ul></div>"#,
        escape(heading)
    )
}

fn role_label(role: &str) -> &'static str {
    match role {
        "primary_example" => "代表的な実例",
        "partial_example" => "部分的な実例",
        "counter_example" => "対比例・反面教師",
        "reference" => "解説・参考資料",
        _ => "資料",
    }
}

fn preference_label(pref: &str) -> &'static str {
    match pref {
        "emulate" => "手本",
        "avoid" => "回避",
        _ => "中立",
    }
}

fn type_label(kind: &str) -> &'static str {
    match kind {
        "novel" => "小説",
        "short_story" => "短編",
        "essay" => "評論・随筆",
        "review" => "レビュー",
        "interview" => "インタビュー",
        "manual" => "手引き",
        _ => "その他",
    }
}

fn analysis_status_label(status: &str) -> &'static str {
    match status {
        "completed" => "分析済み",
        "partial" => "一部失敗",
        "analyzing" => "分析中",
        "failed" => "失敗",
        _ => "未分析",
    }
}

fn category_label(cat: &str) -> &str {
    match cat {
        "definition" => "定義",
        "core_requirement" => "中核要件",
        "frequent_feature" => "頻出要素",
        "optional_feature" => "任意要素",
        "boundary_condition" => "境界条件",
        "genre_differentiator" => "差別化要素",
        "prose_style" => "文体",
        "narrative_structure" => "物語構造",
        "scene_pattern" => "場面パターン",
        "character_function" => "人物機能",
        "worldbuilding_function" => "世界構築機能",
        "reader_contract" => "読者との約束",
        "emotional_effect" => "感情効果",
        "generation_guidance" => "生成指針",
        "prohibition" => "禁止事項",
        "failure_mode" => "AI失敗パターン",
        "evaluation_criterion" => "評価基準",
        other => other,
    }
}

fn importance_label(imp: &str) -> &str {
    match imp {
        "core" => "中核",
        "frequent" => "頻出",
        "optional" => "任意",
        "boundary" => "境界",
        "work_specific" => "作品固有",
        other => other,
    }
}

fn field(label: &str, name: &str, value: &str, multiline: bool) -> String {
    let control = if multiline {
        format!(
            r#"<textarea class="genre-form-input" data-genre-field="{name}">{}</textarea>"#,
            escape(value)
        )
    } else {
        format!(
            r#"<input class="genre-form-input" data-genre-field="{name}" value="{}">"#,
            escape(value)
        )
    };
    format!(r#"<label class="genre-form-label"><span>{label}</span>{control}</label>"#)
}

pub fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
