use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use js_sys::Date;
use serde_json::{json, Map, Value};
use wasm_bindgen::JsValue;
use web_sys::Document;

use super::State;
use crate::{
    ai::prompt_data,
    data::{
        genre_store,
        genres::{
            analyzer::{self, AnalyzeOptions},
            chat, knowledge,
            models::{
                GenreUpdate, KnowledgeCandidate, SourceCreateOptions, SourceMetadataUpdate,
                KNOWLEDGE_CATEGORIES, PROPOSED_IMPORTANCE_VALUES, SOURCE_PREFERENCES, SOURCE_ROLES,
                SOURCE_TYPES,
            },
            repository, segmentation, sources,
        },
    },
    runtime::{ai, invoke, tauri},
};

const MAX_TOOL_ROUNDS: usize = 12;
const MAX_DUPLICATE_CALLS: usize = 2;

pub async fn run(
    document: &Document,
    state: &Rc<RefCell<State>>,
    genre_id: &str,
    thread_id: &str,
    mut system: String,
    mut messages: Vec<Value>,
    provider: Option<&str>,
    model: Option<&str>,
    pending_index: usize,
    cancellation_epoch: u64,
) -> Result<ai::GeneratedText, JsValue> {
    ai::ensure_not_cancelled(cancellation_epoch)?;
    system.push_str(GUIDANCE);
    let definitions = definitions();
    let search_priority = invoke::invoke::<_, Value>("ai_settings_snapshot", &json!({}))
        .await
        .ok()
        .and_then(|settings| settings.get("webSearchPriority").cloned())
        .and_then(|value| value.as_array().cloned())
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let mut recent_calls: Vec<(String, String)> = Vec::new();
    let mut forced_tool_choice: Option<String> = None;
    let mut tool_result_continuations = 0usize;
    let mut empty_answer_retries = 0usize;

    for round in 0..MAX_TOOL_ROUNDS {
        ai::ensure_not_cancelled(cancellation_epoch)?;
        if round > 0 {
            if let Some(msg) = state.borrow_mut().messages.get_mut(pending_index) {
                msg.content.clear();
                msg.thinking = None;
            }
        }
        let progress_document = document.clone();
        let progress_state = Rc::clone(state);
        let turn = ai::agent_turn_observed(
            "chat",
            system.clone(),
            messages.clone(),
            definitions.clone(),
            provider,
            model,
            search_priority.clone(),
            forced_tool_choice.clone(),
            Some(&format!("thread:{thread_id}")),
            move |update| {
                if let Some(msg) = progress_state.borrow_mut().messages.get_mut(pending_index) {
                    match update {
                        ai::AgentStreamUpdate::TextDelta(delta) => {
                            msg.content.push_str(&delta);
                        }
                        ai::AgentStreamUpdate::ReasoningDelta(delta) => {
                            msg.thinking
                                .get_or_insert_with(String::new)
                                .push_str(&delta);
                        }
                    }
                }
                super::render::schedule(&progress_document, &progress_state);
            },
        )
        .await?;
        ai::ensure_not_cancelled(cancellation_epoch)?;

        if turn.tool_calls.is_empty() {
            let has_tool_result = messages
                .iter()
                .any(|message| message.get("role").and_then(Value::as_str) == Some("tool"));
            if turn.text.trim().is_empty() && has_tool_result && tool_result_continuations == 0 {
                tool_result_continuations += 1;
                forced_tool_choice = Some("none".into());
                continue;
            }
            if turn.text.trim().is_empty() && empty_answer_retries == 0 {
                empty_answer_retries += 1;
                continue;
            }
            let final_text = if turn.text.trim().is_empty() {
                if has_tool_result {
                    "（ツールの実行結果を受け取りましたが、最終応答の生成に失敗しました。もう一度送信してください。）".into()
                } else {
                    "（応答がありませんでした）".into()
                }
            } else {
                turn.text
            };
            return Ok(ai::GeneratedText {
                text: final_text,
                provider: turn.provider,
                model: turn.model,
                finish_reason: turn.finish_reason,
            });
        }

        // Duplicate-call circuit breaker
        for call in &turn.tool_calls {
            let input_str = serde_json::to_string(&call.input).unwrap_or_default();
            let signature = (call.name.clone(), input_str);
            let duplicate_count = recent_calls
                .iter()
                .filter(|s| s.0 == signature.0 && s.1 == signature.1)
                .count();
            if duplicate_count >= MAX_DUPLICATE_CALLS {
                return Err(JsValue::from_str(&format!(
                    "ジャンルチャットのツール '{}' が同一引数で繰り返し呼び出されたため中断しました。",
                    call.name
                )));
            }
            recent_calls.push(signature);
        }
        if recent_calls.len() > 8 {
            let drop_count = recent_calls.len() - 8;
            recent_calls.drain(0..drop_count);
        }

        let mut assistant_parts = Vec::new();
        if !turn.text.trim().is_empty() {
            assistant_parts.push(json!({"type":"text","text":turn.text}));
        }
        append_native_tool_context(&mut assistant_parts, &turn);
        for call in &turn.tool_calls {
            assistant_parts.push(json!({
                "type":"tool-call", "toolCallId":call.id,
                "toolName":call.name, "input":call.input,
            }));
        }
        push_responses_assistant(
            &mut messages,
            json!(assistant_parts),
            turn.responses_reasoning.as_ref(),
            &turn.responses_tool_items,
        );
        let mut results = Vec::new();
        for call in turn.tool_calls {
            ai::ensure_not_cancelled(cancellation_epoch)?;
            if let Some(msg) = state.borrow_mut().messages.get_mut(pending_index) {
                msg.content = format!("（ツール実行中: {} …）", call.name);
            }
            super::render::schedule(document, state);

            let output = match crate::ai::tool_validation::validate_call(
                &definitions,
                &call.name,
                &call.input,
            ) {
                Ok(()) => execute(
                    document,
                    state,
                    genre_id,
                    thread_id,
                    provider,
                    model,
                    pending_index,
                    &call.name,
                    call.input,
                )
                .await
                .unwrap_or_else(|error| json!({"error":js_error(&error)})),
                Err(error) => json!({"error": error}),
            };
            ai::ensure_not_cancelled(cancellation_epoch)?;
            results.push(json!({
                "type":"tool-result", "toolCallId":call.id, "toolName":call.name,
                "output":{"type":"json","value":output},
            }));
        }
        messages.push(json!({"role":"tool","content":results}));
        forced_tool_choice = None;
    }
    Err(JsValue::from_str(
        "ジャンルチャットのツール実行回数が上限を超えました。",
    ))
}

fn push_responses_assistant(
    messages: &mut Vec<Value>,
    content: Value,
    reasoning_item: Option<&Value>,
    responses_tool_items: &[Value],
) {
    let mut message = json!({"role":"assistant","content":content});
    let mut response_items = Vec::new();
    if let Some(item) = reasoning_item {
        response_items.push(item.clone());
    }
    response_items.extend(responses_tool_items.iter().cloned());
    if !response_items.is_empty() {
        message["responsesItems"] = Value::Array(response_items);
    }
    messages.push(message);
}

fn append_native_tool_context(parts: &mut Vec<Value>, turn: &ai::AgentTurn) {
    if !turn.reasoning.trim().is_empty() {
        parts.push(json!({
            "type": "reasoning",
            "text": turn.reasoning,
        }));
    }
    for block in &turn.anthropic_thinking {
        parts.push(json!({
            "type": "anthropic-thinking-block",
            "block": block,
        }));
    }
    for part in &turn.google_tool_context {
        parts.push(json!({
            "type": "google-server-part",
            "part": part,
        }));
    }
    for block in &turn.anthropic_tool_context {
        parts.push(json!({
            "type": "anthropic-server-block",
            "block": block,
        }));
    }
}

fn validate_id_segment_pure<'a>(raw: &'a str, label: &str) -> Result<&'a str, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
    {
        return Err(format!("{label} の形式が不正です。"));
    }
    Ok(trimmed)
}

fn validate_id_segment<'a>(raw: &'a str, label: &str) -> Result<&'a str, JsValue> {
    validate_id_segment_pure(raw, label).map_err(|msg| JsValue::from_str(&msg))
}

#[allow(clippy::too_many_arguments)]
async fn execute(
    document: &Document,
    state: &Rc<RefCell<State>>,
    genre_id: &str,
    thread_id: &str,
    provider: Option<&str>,
    model: Option<&str>,
    pending_index: usize,
    name: &str,
    input: Value,
) -> Result<Value, JsValue> {
    let input = input.as_object().cloned().unwrap_or_default();
    match name {
        "readGenreChatHistory" => {
            let doc = chat::load(genre_id, thread_id).await?;
            let include_attachments = input
                .get("includeAttachments")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut messages = Vec::new();
            for message in doc.messages {
                let attachments = message.attachments.clone();
                let mut value = serde_json::to_value(message)
                    .map_err(|error| JsValue::from_str(&error.to_string()))?;
                if include_attachments {
                    let mut contents = Vec::new();
                    let msg_id = value["id"].as_str().unwrap_or_default();
                    if validate_id_segment(msg_id, "messageId").is_ok() {
                        for attachment in attachments {
                            let Some(id) = attachment.get("id").and_then(Value::as_str) else {
                                continue;
                            };
                            if validate_id_segment(id, "attachmentId").is_err() {
                                continue;
                            }
                            let path = format!("chats/attachments/{thread_id}/{msg_id}/{id}.md");
                            if let Some(content) = genre_store::read_text(genre_id, &path).await? {
                                contents.push(json!({
                                    "id": id,
                                    "name": attachment.get("name").and_then(Value::as_str).unwrap_or_default(),
                                    "content": prompt_data::format_reference_data("chat_attachment", &content),
                                }));
                            }
                        }
                    }
                    value["attachmentContents"] = Value::Array(contents);
                }
                messages.push(value);
            }
            Ok(json!({"messages":messages}))
        }
        "readGenreChatAttachment" => {
            let message_id = validate_id_segment(required_str(&input, "messageId")?, "messageId")?;
            let attachment_id =
                validate_id_segment(required_str(&input, "attachmentId")?, "attachmentId")?;
            let path = format!("chats/attachments/{thread_id}/{message_id}/{attachment_id}.md");
            let raw = genre_store::read_text(genre_id, &path)
                .await?
                .unwrap_or_default();
            Ok(json!({
                "messageId": message_id,
                "attachmentId": attachment_id,
                "characterCount": raw.chars().count(),
                "content": prompt_data::format_reference_data("chat_attachment", &raw),
            }))
        }
        "updateGenreUserDefinition" | "updateGenreNotes" => {
            let mut changes = GenreUpdate::default();
            if name == "updateGenreUserDefinition" {
                changes.user_definition = Some(required_str(&input, "userDefinition")?.into());
            } else {
                changes.notes = Some(required_str(&input, "notes")?.into());
            }
            let genre = repository::update(genre_id, changes).await?;
            state.borrow_mut().genre = Some(genre);
            tauri::emit("genre-chat-sync", &js_sys::Object::new());
            Ok(json!({"success":true,"message":"ジャンル情報を更新しました。"}))
        }
        "updateGenreMetadata" => {
            let mut changes = GenreUpdate::default();
            let mut changed = false;
            if let Some(desc) = optional_str(&input, "description") {
                changes.description = Some(desc.to_owned());
                changed = true;
            }
            if let Some(aliases) = input.get("aliases").and_then(Value::as_array) {
                changes.aliases = Some(
                    aliases
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect(),
                );
                changed = true;
            }
            if let Some(tags) = input.get("tags").and_then(Value::as_array) {
                changes.tags = Some(
                    tags.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect(),
                );
                changed = true;
            }
            if !changed {
                return Ok(json!({"error":"更新する項目（description / aliases / tags）を1つ以上指定してください。"}));
            }
            let genre = repository::update(genre_id, changes).await?;
            state.borrow_mut().genre = Some(genre);
            tauri::emit("genre-chat-sync", &js_sys::Object::new());
            Ok(json!({"success":true,"message":"ジャンルのメタデータ（説明・別名・タグ）を更新しました。"}))
        }
        "registerGenreSource" => {
            let title = required_str(&input, "title")?;
            let content = if let Some(direct) = optional_str(&input, "content") {
                direct.to_owned()
            } else if let (Some(msg_id), Some(att_id)) = (
                optional_str(&input, "fromMessageId"),
                optional_str(&input, "attachmentId"),
            ) {
                let msg_id = validate_id_segment(msg_id, "fromMessageId")?;
                let att_id = validate_id_segment(att_id, "attachmentId")?;
                let path = format!("chats/attachments/{thread_id}/{msg_id}/{att_id}.md");
                genre_store::read_text(genre_id, &path)
                    .await?
                    .ok_or_else(|| JsValue::from_str("指定されたチャット添付テキストが見つかりません。"))?
            } else {
                return Ok(json!({
                    "error": "`content`（資料本文）または `fromMessageId` + `attachmentId`（チャット添付）を指定してください。"
                }));
            };
            let opts = SourceCreateOptions {
                author: optional_str(&input, "author").unwrap_or_default().to_owned(),
                source_type: optional_str(&input, "sourceType").map(str::to_owned),
                source_role: optional_str(&input, "sourceRole").map(str::to_owned),
                preference: optional_str(&input, "preference").map(str::to_owned),
                source_note: optional_str(&input, "sourceNote")
                    .unwrap_or_default()
                    .to_owned(),
                user_interpretation: optional_str(&input, "userInterpretation")
                    .unwrap_or_default()
                    .to_owned(),
            };
            let created = sources::create_with_options(genre_id, title, &content, opts).await?;
            tauri::emit("genre-chat-sync", &js_sys::Object::new());
            Ok(json!({
                "success": true,
                "sourceId": created.metadata.id,
                "title": created.metadata.title,
                "sourceType": created.metadata.source_type,
                "sourceRole": created.metadata.source_role,
                "preference": created.metadata.preference,
                "characterCount": created.metadata.character_count,
                "segmentCount": created.metadata.segment_count,
                "message": "資料を登録・セグメント分割しました。続けて analyzeGenreSource で構造分析を実行できます。",
            }))
        }
        "updateGenreSourceMetadata" => {
            let source_id = validate_id_segment(required_str(&input, "sourceId")?, "sourceId")?;
            let updated = sources::update_metadata(
                genre_id,
                source_id,
                SourceMetadataUpdate {
                    title: optional_str(&input, "title").map(str::to_owned),
                    author: optional_str(&input, "author").map(str::to_owned),
                    source_type: optional_str(&input, "sourceType").map(str::to_owned),
                    source_role: optional_str(&input, "sourceRole").map(str::to_owned),
                    preference: optional_str(&input, "preference").map(str::to_owned),
                    source_note: optional_str(&input, "sourceNote").map(str::to_owned),
                    user_interpretation: optional_str(&input, "userInterpretation")
                        .map(str::to_owned),
                },
            )
            .await?;
            tauri::emit("genre-chat-sync", &js_sys::Object::new());
            Ok(json!({
                "success": true,
                "source": updated,
                "message": "資料の役割・メタデータを更新しました。",
            }))
        }
        "analyzeGenreSource" => {
            let source_id = validate_id_segment(required_str(&input, "sourceId")?, "sourceId")?;
            let genre_name = state
                .borrow()
                .genre
                .as_ref()
                .map(|g| g.name.clone())
                .unwrap_or_default();
            let cancelled = Rc::new(Cell::new(false));
            let progress_doc = document.clone();
            let progress_state = Rc::clone(state);
            let mut on_progress = |done: usize, total: usize, failed: usize| {
                if let Some(msg) = progress_state.borrow_mut().messages.get_mut(pending_index) {
                    msg.content = format!(
                        "（資料分析中: セグメント {done}/{total}{} …）",
                        if failed > 0 {
                            format!(", 失敗 {failed}")
                        } else {
                            String::new()
                        }
                    );
                }
                super::render::schedule(&progress_doc, &progress_state);
            };
            let added = analyzer::analyze_with_options(
                genre_id,
                source_id,
                &genre_name,
                AnalyzeOptions {
                    role: Some("chat"),
                    provider_override: provider.map(str::to_owned),
                    model_override: model.map(str::to_owned),
                },
                &mut on_progress,
                &cancelled,
            )
            .await?;
            let updated_source = sources::list(genre_id)
                .await?
                .into_iter()
                .find(|s| s.id == source_id);
            tauri::emit("genre-chat-sync", &js_sys::Object::new());
            Ok(json!({
                "success": true,
                "sourceId": source_id,
                "analysisStatus": updated_source.as_ref().map(|s| s.analysis_status.as_str()).unwrap_or("completed"),
                "latestAnalysisRunId": updated_source.and_then(|s| s.latest_analysis_run_id),
                "candidatesAdded": added,
                "message": format!("資料の3段階構造分析＋文体指紋計測が完了し、新規知識候補を {added} 件抽出しました（未承認候補として保存済み）。"),
            }))
        }
        "synthesizeGenreBlueprint" => {
            let apply_desc = input
                .get("applyDescriptionIfEmpty")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let cancelled = Rc::new(Cell::new(false));
            let (blueprint, added) = analyzer::synthesize_blueprint(
                genre_id,
                apply_desc,
                AnalyzeOptions {
                    role: Some("chat"),
                    provider_override: provider.map(str::to_owned),
                    model_override: model.map(str::to_owned),
                },
                &cancelled,
            )
            .await?;
            if let Ok(reloaded_genre) = repository::load(genre_id).await {
                state.borrow_mut().genre = Some(reloaded_genre);
            }
            tauri::emit("genre-chat-sync", &js_sys::Object::new());
            Ok(json!({
                "success": true,
                "blueprint": blueprint,
                "consolidatedCandidatesAdded": added,
                "message": format!("全分析済み資料と採用済み知識からジャンル設計図（Blueprint）を統合生成し、横断候補を {added} 件追加しました。"),
            }))
        }
        "listGenreSources" => {
            let items = sources::list(genre_id).await?;
            Ok(json!({"sources":items.into_iter().map(|item| json!({
                "id": item.id,
                "title": item.title,
                "author": item.author,
                "sourceType": item.source_type,
                "sourceRole": item.source_role,
                "preference": item.preference,
                "sourceNote": item.source_note,
                "characterCount": item.character_count,
                "segmentCount": item.segment_count,
                "analysisStatus": item.analysis_status,
                "latestAnalysisRunId": item.latest_analysis_run_id,
            })).collect::<Vec<_>>() }))
        }
        "readGenreSourceMetadata" => {
            let id = validate_id_segment(required_str(&input, "sourceId")?, "sourceId")?;
            let item = sources::list(genre_id)
                .await?
                .into_iter()
                .find(|item| item.id == id);
            Ok(item
                .map(|source| json!({"source":source}))
                .unwrap_or_else(|| json!({"error":"資料が見つかりません。"})))
        }
        "readGenreSourceSegment" => {
            let source_id = validate_id_segment(required_str(&input, "sourceId")?, "sourceId")?;
            let source = sources::load(genre_id, source_id).await?;
            let segment_id = required_str(&input, "segmentId")?;
            let Some(segment) = source
                .segments
                .into_iter()
                .find(|item| item.id == segment_id)
            else {
                return Ok(json!({"error":"資料セグメントが見つかりません。"}));
            };
            let content = segmentation::extract_segment_content(&source.content, &segment);
            Ok(json!({"segment":{
                "id": segment.id,
                "sourceId": segment.source_id,
                "ordinal": segment.ordinal,
                "heading": segment.heading,
                "content": prompt_data::format_reference_data("source_segment", &content),
            }}))
        }
        "searchGenreSourceText" => search_sources(genre_id, &input).await,
        "listGenreAnalyses" => {
            let index = read_json(genre_id, "analyses/index.json").await?;
            let source_id = optional_str(&input, "sourceId");
            let runs = index
                .get("runs")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|run| source_id.is_none_or(|id| run["sourceId"] == id))
                .map(|run| {
                    json!({
                        "id": run["id"],
                        "sourceId": run["sourceId"],
                        "sourceTitle": run["sourceTitle"],
                        "status": run["status"],
                        "totalSegments": run["totalSegments"],
                        "completedSegments": run["completedSegments"],
                        "failedSegments": run["failedSegments"],
                        "styleSummary": run["styleSummary"],
                        "startedAt": run["startedAt"],
                        "completedAt": run["completedAt"],
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({"runs":runs}))
        }
        "readGenreAnalysis" => {
            let id = validate_id_segment(required_str(&input, "analysisRunId")?, "analysisRunId")?;
            Ok(json!({"run":read_json(genre_id, &format!("analyses/{id}.json")).await?}))
        }
        "listGenreKnowledge" => {
            let category = optional_str(&input, "category");
            let items = knowledge::load(genre_id)
                .await?
                .items
                .into_iter()
                .filter(|item| {
                    item.status == "active" && category.is_none_or(|value| item.category == value)
                })
                .map(|item| {
                    json!({"id":item.id,"category":item.category,"title":item.title,
                    "statement":item.statement,"importance":item.importance})
                })
                .collect::<Vec<_>>();
            Ok(json!({"items":items}))
        }
        "readGenreKnowledgeItem" => {
            let id = required_str(&input, "itemId")?;
            let item = knowledge::load(genre_id)
                .await?
                .items
                .into_iter()
                .find(|item| item.id == id);
            Ok(item
                .map(|item| json!({"item":item}))
                .unwrap_or_else(|| json!({"error":"知識項目が見つかりません。"})))
        }
        "listGenreKnowledgeCandidates" => {
            let candidates = knowledge::load(genre_id)
                .await?
                .candidates
                .into_iter()
                .filter(|item| item.status == "pending")
                .collect::<Vec<_>>();
            Ok(json!({"candidates":candidates}))
        }
        "proposeGenreKnowledgeItem" => {
            let candidate = candidate_from_input(genre_id, thread_id, &input).await?;
            let id = candidate.id.clone();
            let added = knowledge::append_candidates(genre_id, vec![candidate]).await?;
            tauri::emit("genre-chat-sync", &js_sys::Object::new());
            Ok(json!({
                "success": true,
                "candidateId": id,
                "added": added,
                "message": if added > 0 {
                    "知識候補を作成しました。ジャンルライブラリの「知識」タブで承認してください。"
                } else {
                    "同一内容の採用済み知識または未承認候補が既に存在するため、重複追加をスキップしました。"
                }
            }))
        }
        "proposeGenreKnowledgeUpdate" => propose_update(genre_id, thread_id, &input, false).await,
        "proposeGenreKnowledgeDisable" => propose_update(genre_id, thread_id, &input, true).await,
        "proposeThreadSummary" => Ok(
            json!({"success":true,"proposedSummary":required_str(&input,"summary")?,"message":"スレッド要約案を作成しました。"}),
        ),
        "proposeChatConclusions" => {
            let doc = chat::load(genre_id, thread_id).await?;
            let transcript = doc
                .messages
                .iter()
                .map(|m| format!("[{}] {}", m.role, m.content))
                .collect::<Vec<_>>()
                .join("\n\n");
            Ok(json!({
                "transcript": prompt_data::format_reference_data("chat_thread_transcript", &transcript),
                "instruction": "合意済みの新規結論だけを抽出し、各結論を proposeGenreKnowledgeItem で候補化してください。既存知識の変更は proposeGenreKnowledgeUpdate、無効化は proposeGenreKnowledgeDisable を使ってください。未解決事項や特定作品の固有名詞は候補化しないでください。"
            }))
        }
        _ => Ok(json!({"error":format!("未知のジャンルツールです: {name}")})),
    }
}

async fn search_sources(genre_id: &str, input: &Map<String, Value>) -> Result<Value, JsValue> {
    let query = required_str(input, "query")?;
    let ids = input
        .get("sourceIds")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        });
    let limit = input
        .get("maxResults")
        .and_then(Value::as_u64)
        .unwrap_or(10)
        .clamp(1, 30) as usize;
    let mut results = Vec::new();
    for metadata in sources::list(genre_id).await? {
        if ids
            .as_ref()
            .is_some_and(|ids| !ids.is_empty() && !ids.contains(&metadata.id))
        {
            continue;
        }
        let source = sources::load(genre_id, &metadata.id).await?;
        for segment in source.segments {
            let content = segmentation::extract_segment_content(&source.content, &segment);
            if let Some(snippet) = segmentation::find_case_insensitive_snippet(&content, query, 200)
            {
                results.push(json!({
                    "sourceId": metadata.id,
                    "segmentId": segment.id,
                    "title": metadata.title,
                    "heading": segment.heading,
                    "snippet": prompt_data::format_reference_data("source_search_snippet", &snippet),
                }));
                if results.len() >= limit {
                    return Ok(json!({"count": results.len(), "results": results}));
                }
            }
        }
    }
    Ok(json!({"count": results.len(), "results": results}))
}

async fn propose_update(
    genre_id: &str,
    thread_id: &str,
    input: &Map<String, Value>,
    disable: bool,
) -> Result<Value, JsValue> {
    let target_id = required_str(input, "targetKnowledgeItemId")?;
    let item = knowledge::load(genre_id)
        .await?
        .items
        .into_iter()
        .find(|item| item.id == target_id)
        .ok_or_else(|| JsValue::from_str("対象の知識項目が見つかりません。"))?;
    let reason = required_str(input, "reason")?;
    let (action, category, title, statement, explanation, importance, confidence) = if disable {
        (
            "disable".into(),
            item.category,
            format!("{}（無効化提案）", item.title),
            format!("既存知識「{}」を無効化する提案", item.title),
            format!("【無効化理由】\n{reason}"),
            "boundary".into(),
            0.5,
        )
    } else {
        (
            "update".into(),
            item.category,
            item.title.clone(),
            required_str(input, "proposedStatement")?.into(),
            format!("【修正理由】\n{reason}\n\n【元の文面】\n{}", item.statement),
            item.importance,
            0.65,
        )
    };
    let mut candidate = new_candidate(
        genre_id,
        thread_id,
        action,
        Some(target_id.to_owned()),
        category,
        title,
        statement,
        explanation,
        importance,
        confidence,
    );
    candidate.source_references = item.source_references;
    let id = candidate.id.clone();
    let added = knowledge::append_candidates(genre_id, vec![candidate]).await?;
    tauri::emit("genre-chat-sync", &js_sys::Object::new());
    Ok(json!({
        "success": true,
        "candidateId": id,
        "added": added,
        "message": "変更候補を作成しました。ジャンルライブラリの「知識」タブで承認すると既存項目へ適用されます。",
    }))
}

async fn candidate_from_input(
    genre_id: &str,
    thread_id: &str,
    input: &Map<String, Value>,
) -> Result<KnowledgeCandidate, JsValue> {
    let mut candidate = new_candidate(
        genre_id,
        thread_id,
        "create".into(),
        None,
        required_str(input, "category")?.into(),
        required_str(input, "title")?.into(),
        required_str(input, "statement")?.into(),
        required_str(input, "explanation")?.into(),
        required_str(input, "proposedImportance")?.into(),
        0.75,
    );
    let segment_ids: Vec<String> = input
        .get("sourceSegmentIds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    candidate.source_references = sources::resolve_segment_references(genre_id, &segment_ids).await?;
    Ok(candidate)
}

#[allow(clippy::too_many_arguments)]
fn new_candidate(
    genre_id: &str,
    thread_id: &str,
    action: String,
    target_knowledge_item_id: Option<String>,
    category: String,
    title: String,
    statement: String,
    explanation: String,
    importance: String,
    confidence: f64,
) -> KnowledgeCandidate {
    let timestamp = Date::new_0()
        .to_iso_string()
        .as_string()
        .unwrap_or_default();
    KnowledgeCandidate {
        id: tauri::random_uuid(),
        genre_id: genre_id.into(),
        action,
        target_knowledge_item_id,
        category,
        title,
        statement,
        explanation,
        proposed_importance: importance,
        status: "pending".into(),
        confidence,
        origin: "genre_chat".into(),
        source_references: Vec::new(),
        chat_references: vec![json!({"threadId":thread_id,"messageIds":[]})],
        created_by: "ai".into(),
        created_at: timestamp.clone(),
        updated_at: timestamp,
    }
}

async fn read_json(genre_id: &str, path: &str) -> Result<Value, JsValue> {
    let text = genre_store::read_text(genre_id, path)
        .await?
        .ok_or_else(|| JsValue::from_str(&format!("{path} が見つかりません。")))?;
    serde_json::from_str(&text).map_err(|error| JsValue::from_str(&error.to_string()))
}

fn required_str<'a>(input: &'a Map<String, Value>, key: &str) -> Result<&'a str, JsValue> {
    input
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| JsValue::from_str(&format!("{key} は必須です。")))
}
fn optional_str<'a>(input: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    input
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
}
fn js_error(error: &JsValue) -> String {
    error.as_string().unwrap_or_else(|| format!("{error:?}"))
}

fn definitions() -> Vec<Value> {
    vec![
        tool(
            "readGenreChatHistory",
            "現在のジャンルチャット履歴を読みます。",
            object([("includeAttachments", boolean())], &[]),
        ),
        tool(
            "readGenreChatAttachment",
            "チャット添付の長文・小説テキスト全文を読みます。",
            object(
                [("messageId", string()), ("attachmentId", string())],
                &["messageId", "attachmentId"],
            ),
        ),
        tool(
            "updateGenreUserDefinition",
            "ユーザーが明示したジャンル定義を保存します。",
            object([("userDefinition", string())], &["userDefinition"]),
        ),
        tool(
            "updateGenreNotes",
            "作業メモや未整理事項を保存します。",
            object([("notes", string())], &["notes"]),
        ),
        tool(
            "updateGenreMetadata",
            "ジャンルの説明文・別名・タグを更新します。",
            object(
                [
                    ("description", string()),
                    ("aliases", array(string())),
                    ("tags", array(string())),
                ],
                &[],
            ),
        ),
        tool(
            "registerGenreSource",
            "渡された文章（content 直接指定、またはチャット長文添付の fromMessageId + attachmentId）をジャンル資料として登録し自動セグメント分割します。",
            object(
                [
                    ("title", string()),
                    ("content", string()),
                    ("fromMessageId", string()),
                    ("attachmentId", string()),
                    ("author", string()),
                    ("sourceType", enum_string(SOURCE_TYPES)),
                    ("sourceRole", enum_string(SOURCE_ROLES)),
                    ("preference", enum_string(SOURCE_PREFERENCES)),
                    ("sourceNote", string()),
                    ("userInterpretation", string()),
                ],
                &["title"],
            ),
        ),
        tool(
            "updateGenreSourceMetadata",
            "登録済み資料の役割（代表例・部分例・対比例・解説）・好み（手本・中立・回避）・注目メモを更新します。",
            object(
                [
                    ("sourceId", string()),
                    ("title", string()),
                    ("author", string()),
                    ("sourceType", enum_string(SOURCE_TYPES)),
                    ("sourceRole", enum_string(SOURCE_ROLES)),
                    ("preference", enum_string(SOURCE_PREFERENCES)),
                    ("sourceNote", string()),
                    ("userInterpretation", string()),
                ],
                &["sourceId"],
            ),
        ),
        tool(
            "analyzeGenreSource",
            "登録済み資料に対して3段階構造分析＋定量的文体指紋計測を実行し、知識候補を抽出します。",
            object([("sourceId", string())], &["sourceId"]),
        ),
        tool(
            "synthesizeGenreBlueprint",
            "分析済み資料群と採用済み知識を横断統合し、6層ジャンル設計図（Blueprint）と横断知識候補を生成します。",
            object([("applyDescriptionIfEmpty", boolean())], &[]),
        ),
        tool(
            "listGenreSources",
            "登録資料を一覧します。",
            object([], &[]),
        ),
        tool(
            "readGenreSourceMetadata",
            "資料メタデータを読みます。",
            object([("sourceId", string())], &["sourceId"]),
        ),
        tool(
            "readGenreSourceSegment",
            "資料の指定セグメントを読みます。",
            object(
                [("sourceId", string()), ("segmentId", string())],
                &["sourceId", "segmentId"],
            ),
        ),
        tool(
            "searchGenreSourceText",
            "登録資料本文を検索します。",
            object(
                [
                    ("query", string()),
                    ("sourceIds", array(string())),
                    ("maxResults", integer()),
                ],
                &["query"],
            ),
        ),
        tool(
            "listGenreAnalyses",
            "資料の分析履歴を一覧します。",
            object([("sourceId", string())], &[]),
        ),
        tool(
            "readGenreAnalysis",
            "指定分析結果を読みます。",
            object([("analysisRunId", string())], &["analysisRunId"]),
        ),
        tool(
            "listGenreKnowledge",
            "採用済みジャンル知識を一覧します。",
            object([("category", string())], &[]),
        ),
        tool(
            "readGenreKnowledgeItem",
            "採用済み知識の全文を読みます。",
            object([("itemId", string())], &["itemId"]),
        ),
        tool(
            "listGenreKnowledgeCandidates",
            "未承認の知識候補を一覧します。",
            object([], &[]),
        ),
        tool(
            "proposeGenreKnowledgeItem",
            "新規知識を未承認候補として保存します。",
            object(
                [
                    ("category", enum_string(KNOWLEDGE_CATEGORIES)),
                    ("title", string()),
                    ("statement", string()),
                    ("explanation", string()),
                    (
                        "proposedImportance",
                        enum_string(PROPOSED_IMPORTANCE_VALUES),
                    ),
                    ("sourceSegmentIds", array(string())),
                ],
                &[
                    "category",
                    "title",
                    "statement",
                    "explanation",
                    "proposedImportance",
                ],
            ),
        ),
        tool(
            "proposeGenreKnowledgeUpdate",
            "既存知識の修正案を未承認候補（action=update）として保存します。",
            object(
                [
                    ("targetKnowledgeItemId", string()),
                    ("proposedStatement", string()),
                    ("reason", string()),
                ],
                &["targetKnowledgeItemId", "proposedStatement", "reason"],
            ),
        ),
        tool(
            "proposeGenreKnowledgeDisable",
            "既存知識の無効化案を未承認候補（action=disable）として保存します。",
            object(
                [("targetKnowledgeItemId", string()), ("reason", string())],
                &["targetKnowledgeItemId", "reason"],
            ),
        ),
        tool(
            "proposeThreadSummary",
            "スレッド要約案を提示します（自動保存しません）。",
            object([("summary", string())], &["summary"]),
        ),
        tool(
            "proposeChatConclusions",
            "会話から合意済み結論を抽出するため全履歴を取得します。",
            object([], &[]),
        ),
    ]
}
fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({"name":name,"description":description,"inputSchema":input_schema})
}
fn object<const N: usize>(properties: [(&str, Value); N], required: &[&str]) -> Value {
    let properties = properties
        .into_iter()
        .map(|(key, value)| (key.into(), value))
        .collect::<Map<String, Value>>();
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}
fn string() -> Value {
    json!({"type":"string"})
}
fn integer() -> Value {
    json!({"type":"integer"})
}
fn boolean() -> Value {
    json!({"type":"boolean"})
}
fn array(items: Value) -> Value {
    json!({"type":"array","items":items})
}
fn enum_string(values: &[&str]) -> Value {
    json!({"type":"string","enum":values})
}

const GUIDANCE: &str = r#"

GENRE CHAT TOOL GUIDANCE — follow in this exact order:
1. BUILDING A GENRE FROM SUPPLIED TEXTS:
   - When the user pastes or attaches sample texts (novels, short stories, essays, or counter-examples) to construct or enrich a genre:
     a. Call `registerGenreSource` for each text (use `fromMessageId` + `attachmentId` if the message shows `【長文添付メッセージ】`, otherwise pass `content`). Set `sourceRole` (`primary_example`, `partial_example`, `counter_example`, or `reference`) and `preference` (`emulate`, `neutral`, or `avoid`) accurately based on why the user supplied that text.
     b. Call `analyzeGenreSource` on each newly registered source to run 3-stage structural extraction + quantitative prose fingerprinting.
     c. Call `synthesizeGenreBlueprint` to induce/update the 6-layer Genre Blueprint across all analyzed sources and surface coverage gaps.
2. GROUND BEFORE ANSWERING:
   - Before answering questions about stored definitions, accepted knowledge, pending candidates, sources, segments, or analyses, call the matching read/list/search tool. Never guess IDs or stored contents.
3. RESPECT KNOWLEDGE AUTHORITY & ABSTRACTION:
   - Accepted knowledge (`listGenreKnowledge`) represents the user's canonical genre definition.
   - Reference texts, analyses, pending candidates, and chat messages are NOT automatically accepted knowledge.
   - Strip all source-work character names, place names, and plot particulars from genre statements; express transferable narrative mechanics and reader contracts.
4. PROPOSE RATHER THAN OVERWRITE:
   - Add new rules via `proposeGenreKnowledgeItem` (`action="create"`).
   - Refine or retire existing accepted items via `proposeGenreKnowledgeUpdate` (`action="update"`) or `proposeGenreKnowledgeDisable` (`action="disable"`) with a verified `targetKnowledgeItemId`.
   - Call `updateGenreUserDefinition`, `updateGenreNotes`, or `updateGenreMetadata` ONLY when the user explicitly requests updating the genre overview fields.
5. LANGUAGE & REPORTING:
   - Write all natural-language tool fields and your final reply in natural Japanese.
   - Keep `category`, `proposedImportance`, `sourceType`, `sourceRole`, `preference` enum values and IDs in English verbatim.
   - Never claim a tool action succeeded unless the tool returned success in this turn.
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genre_tool_names_are_unique_and_schemas_valid() {
        let tools = definitions();
        assert_eq!(tools.len(), 23);
        let mut names = tools
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect::<Vec<_>>();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
        for t in &tools {
            assert_eq!(t["inputSchema"]["additionalProperties"], json!(false));
        }
    }

    #[test]
    fn id_segment_validator_rejects_traversal() {
        assert!(validate_id_segment_pure("abc-123", "sourceId").is_ok());
        assert!(validate_id_segment_pure("../genre.json", "sourceId").is_err());
        assert!(validate_id_segment_pure("a/b", "sourceId").is_err());
        assert!(validate_id_segment_pure(r"a\b", "sourceId").is_err());
    }
}
