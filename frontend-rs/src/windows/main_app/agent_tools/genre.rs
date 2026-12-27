use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use serde_json::{json, Map, Value};
use wasm_bindgen::JsValue;

use super::super::{load_project_bound_genres, State};
use super::{boolean, enum_string, integer, string, tool};
use crate::{
    ai::prompt_data,
    data::{
        genre_store,
        genres::{
            analyzer::{self, AnalyzeOptions, SuppliedTextInput},
            knowledge,
            models::{
                GenreUpdate, SourceCreateOptions, SOURCE_PREFERENCES, SOURCE_ROLES, SOURCE_TYPES,
            },
            repository, segmentation, sources,
        },
        projects,
    },
};

const NAMES: &[&str] = &[
    "listGenres",
    "getGenreOverview",
    "getGenreBlueprint",
    "listGenreKnowledge",
    "getGenreKnowledgeItem",
    "listGenreSources",
    "getGenreSource",
    "searchGenreSourceText",
    "listGenreAnalyses",
    "getGenreAnalysis",
    "getProjectGenres",
    "setProjectGenres",
    "createGenreFromTexts",
    "addTextToGenre",
    "synthesizeGenreBlueprint",
];

pub fn handles(name: &str) -> bool {
    NAMES.contains(&name)
}

fn validate_id_segment<'a>(raw: &'a str, label: &str) -> Result<&'a str, JsValue> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
    {
        return Err(JsValue::from_str(&format!("{label} の形式が不正です。")));
    }
    Ok(trimmed)
}

pub async fn execute(
    state: &Rc<RefCell<State>>,
    project_id: &str,
    name: &str,
    input: Value,
    on_progress: &mut dyn FnMut(&str),
) -> Result<Value, JsValue> {
    let input = input.as_object().cloned().unwrap_or_default();
    match name {
        "listGenres" => {
            let query = optional(&input, "query").map(str::to_lowercase);
            let filtered = repository::list()
                .await?
                .into_iter()
                .filter(|genre| {
                    query.as_ref().is_none_or(|query| {
                        genre.name.to_lowercase().contains(query)
                            || genre.description.to_lowercase().contains(query)
                    })
                })
                .collect::<Vec<_>>();
            let genres = filtered
                .iter()
                .map(|genre| {
                    json!({
                        "id": genre.id,
                        "name": genre.name,
                        "description": genre.description,
                        "revision": genre.revision,
                        "sourceCount": genre.source_count,
                        "acceptedKnowledgeCount": genre.accepted_knowledge_count,
                        "candidateKnowledgeCount": genre.candidate_knowledge_count,
                        "updatedAt": genre.updated_at,
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({"count":genres.len(),"genres":genres}))
        }
        "getGenreOverview" => {
            let id = validate_id_segment(required(&input, "genreId")?, "genreId")?;
            let genre = repository::load(id).await?;
            let knowledge = knowledge::load(id).await?;
            let blueprint = repository::load_blueprint(id).await.ok().flatten();
            let sources = sources::list(id).await?;
            let analyses = read_json(id, "analyses/index.json")
                .await
                .unwrap_or_else(|_| json!({"runs": []}));
            let active_knowledge = knowledge
                .items
                .iter()
                .filter(|item| item.status == "active")
                .collect::<Vec<_>>();
            let genre_value = serde_json::to_value(&genre)
                .map_err(|error| JsValue::from_str(&error.to_string()))?;
            let key_knowledge = active_knowledge
                .iter()
                .take(20)
                .map(|item| {
                    json!({
                        "id": item.id,
                        "category": item.category,
                        "importance": item.importance,
                        "title": item.title,
                        "statement": item.statement,
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({
                "genre": genre_value,
                "hasBlueprint": blueprint.is_some(),
                "blueprintSummary": blueprint.as_ref().map(|bp| bp.summary.clone()),
                "counts": {
                    "sources": sources.len(),
                    "acceptedKnowledge": active_knowledge.len(),
                    "pendingKnowledgeCandidates": knowledge.candidates.iter().filter(|candidate| candidate.status == "pending").count(),
                    "analyses": analyses["runs"].as_array().map(Vec::len).unwrap_or(0),
                },
                "keyKnowledge": key_knowledge,
            }))
        }
        "getGenreBlueprint" => {
            let id = validate_id_segment(required(&input, "genreId")?, "genreId")?;
            let blueprint = repository::load_blueprint(id).await?;
            Ok(match blueprint {
                Some(bp) => json!({ "hasBlueprint": true, "blueprint": bp }),
                None => json!({
                    "hasBlueprint": false,
                    "message": "このジャンルにはまだ統合設計図（Blueprint）がありません。synthesizeGenreBlueprint で生成できます。"
                }),
            })
        }
        "listGenreKnowledge" => {
            let genre_id = validate_id_segment(required(&input, "genreId")?, "genreId")?;
            let document = knowledge::load(genre_id).await?;
            let category = optional(&input, "category");
            let include_disabled = input
                .get("includeDisabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let max_items = input
                .get("maxItems")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 100) as usize;
            let revision = document.revision;
            let items = document
                .items
                .into_iter()
                .filter(|item| {
                    (include_disabled || item.status == "active")
                        && category.is_none_or(|category| item.category == category)
                })
                .take(max_items)
                .map(|item| {
                    json!({
                        "id": item.id,
                        "category": item.category,
                        "importance": item.importance,
                        "status": item.status,
                        "confidence": item.confidence,
                        "title": item.title,
                        "statement": item.statement,
                        "explanation": item.explanation,
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({
                "genreId":genre_id,
                "revision":revision,
                "count":items.len(),
                "items":items,
            }))
        }
        "getGenreKnowledgeItem" => {
            let gid = validate_id_segment(required(&input, "genreId")?, "genreId")?;
            let document = knowledge::load(gid).await?;
            let id = required(&input, "itemId")?;
            let item = document.items.into_iter().find(|item| item.id == id);
            Ok(item
                .map(|item| {
                    json!({
                        "item": {
                            "id": item.id,
                            "genreId": item.genre_id,
                            "category": item.category,
                            "title": item.title,
                            "statement": item.statement,
                            "explanation": item.explanation,
                            "importance": item.importance,
                            "status": item.status,
                            "confidence": item.confidence,
                            "authority": item.authority,
                            "sourceReferences": item.source_references,
                            "chatReferences": item.chat_references,
                        }
                    })
                })
                .unwrap_or_else(|| json!({"error":"ジャンル知識が見つかりません。"})))
        }
        "listGenreSources" => {
            let gid = validate_id_segment(required(&input, "genreId")?, "genreId")?;
            let items = sources::list(gid).await?;
            let sources = items
                .iter()
                .map(|source| {
                    json!({
                        "id": source.id,
                        "title": source.title,
                        "author": source.author,
                        "sourceType": source.source_type,
                        "sourceRole": source.source_role,
                        "preference": source.preference,
                        "sourceNote": source.source_note,
                        "userInterpretation": source.user_interpretation,
                        "characterCount": source.character_count,
                        "segmentCount": source.segment_count,
                        "analysisStatus": source.analysis_status,
                        "latestAnalysisRunId": source.latest_analysis_run_id,
                        "updatedAt": source.updated_at,
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({"count":sources.len(),"sources":sources}))
        }
        "getGenreSource" => {
            let gid = validate_id_segment(required(&input, "genreId")?, "genreId")?;
            let sid = validate_id_segment(required(&input, "sourceId")?, "sourceId")?;
            let source = sources::load(gid, sid).await?;
            let metadata = source.metadata;
            let segments = source.segments;
            let content = source.content;
            let include_content = input
                .get("includeContent")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut output = json!({
                "source": metadata,
                "segments": segments,
            });
            if include_content {
                output["content"] =
                    Value::String(prompt_data::format_reference_data("genre_source", &content));
            }
            Ok(output)
        }
        "searchGenreSourceText" => search(&input).await,
        "listGenreAnalyses" => {
            let genre_id = validate_id_segment(required(&input, "genreId")?, "genreId")?;
            let index = read_json(genre_id, "analyses/index.json").await?;
            let source_id = optional(&input, "sourceId");
            let runs = index["runs"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|run| source_id.is_none_or(|id| run["sourceId"] == id))
                .collect::<Vec<_>>();
            let analyses = runs
                .iter()
                .map(|run| {
                    json!({
                        "id": run["id"],
                        "sourceId": run["sourceId"],
                        "status": run["status"],
                        "provider": run["provider"],
                        "model": run["model"],
                        "totalSegments": run["totalSegments"],
                        "completedSegments": run["completedSegments"],
                        "failedSegments": run["failedSegments"],
                        "styleSummary": run["styleSummary"],
                        "hasSynthesis": run.get("synthesis").is_some_and(|value| !value.is_null()),
                        "startedAt": run["startedAt"],
                        "completedAt": run["completedAt"],
                        "error": run["error"],
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({"count":analyses.len(),"analyses":analyses}))
        }
        "getGenreAnalysis" => {
            let genre_id = validate_id_segment(required(&input, "genreId")?, "genreId")?;
            let id = validate_id_segment(required(&input, "analysisRunId")?, "analysisRunId")?;
            let mut analysis = read_json(genre_id, &format!("analyses/{id}.json")).await?;
            let max_segments = input
                .get("maxSegments")
                .and_then(Value::as_u64)
                .unwrap_or(5)
                .clamp(1, 20) as usize;
            if let Some(results) = analysis
                .get_mut("segmentResults")
                .and_then(Value::as_array_mut)
            {
                results.truncate(max_segments);
            }
            Ok(json!({"analysis":analysis}))
        }
        "getProjectGenres" => {
            let (ids, snaps) = load_project_bound_genres(project_id).await;
            let bound = snaps
                .iter()
                .map(|s| {
                    json!({
                        "id": s.genre.id,
                        "name": s.genre.name,
                        "description": s.genre.description,
                        "userDefinition": s.genre.user_definition,
                        "hasBlueprint": s.blueprint.is_some(),
                        "activeKnowledgeCount": s.active_items.len(),
                    })
                })
                .collect::<Vec<_>>();
            {
                let mut cur = state.borrow_mut();
                cur.genre_ids = ids.clone();
                cur.bound_genres = snaps;
            }
            Ok(json!({
                "projectId": project_id,
                "genreIds": ids,
                "genres": bound,
            }))
        }
        "setProjectGenres" => {
            let raw_ids = input
                .get("genreIds")
                .and_then(Value::as_array)
                .ok_or_else(|| JsValue::from_str("genreIds 配列は必須です。"))?;
            let mut verified_ids = Vec::new();
            for item in raw_ids {
                let Some(raw_id) = item.as_str() else {
                    continue;
                };
                let gid = validate_id_segment(raw_id, "genreId")?;
                // 実在確認
                let _ = repository::load(gid).await?;
                if !verified_ids.iter().any(|existing| existing == gid) {
                    verified_ids.push(gid.to_owned());
                }
            }
            projects::write_document(
                project_id,
                "genre-binding",
                &json!({
                    "schemaVersion": 1,
                    "genreIds": verified_ids,
                }),
            )
            .await?;
            let (ids, snaps) = load_project_bound_genres(project_id).await;
            let names: Vec<String> = snaps.iter().map(|s| s.genre.name.clone()).collect();
            {
                let mut cur = state.borrow_mut();
                cur.genre_ids = ids.clone();
                cur.bound_genres = snaps;
            }
            Ok(json!({
                "success": true,
                "projectId": project_id,
                "genreIds": ids,
                "genreNames": names,
                "message": if names.is_empty() {
                    "この作品のジャンル紐づけを解除しました。".to_owned()
                } else {
                    format!("この作品にジャンル（{}）を紐づけました。以降の執筆・推敲・査読プロンプトに自動反映されます。", names.join("、"))
                }
            }))
        }
        "createGenreFromTexts" => {
            let genre_name = required(&input, "name")?;
            let raw_sources = input
                .get("sources")
                .and_then(Value::as_array)
                .filter(|arr| !arr.is_empty())
                .ok_or_else(|| JsValue::from_str("sources（1件以上のテキスト配列）は必須です。"))?;
            let mut supplied = Vec::with_capacity(raw_sources.len());
            for (idx, entry) in raw_sources.iter().enumerate() {
                let obj = entry.as_object().ok_or_else(|| {
                    JsValue::from_str(&format!("sources[{idx}] がオブジェクトではありません。"))
                })?;
                let title = required(obj, "title")?.to_owned();
                let content = required(obj, "content")?.to_owned();
                let opts = SourceCreateOptions {
                    author: optional(obj, "author").unwrap_or_default().to_owned(),
                    source_type: optional(obj, "sourceType").map(str::to_owned),
                    source_role: optional(obj, "sourceRole").map(str::to_owned),
                    preference: optional(obj, "preference").map(str::to_owned),
                    source_note: optional(obj, "sourceNote").unwrap_or_default().to_owned(),
                    user_interpretation: String::new(),
                };
                supplied.push(SuppliedTextInput {
                    title,
                    content,
                    options: opts,
                });
            }

            on_progress("新規ジャンルを作成中");
            let created_genre = repository::create(genre_name).await?;
            let gid = created_genre.id.clone();

            let desc = optional(&input, "description").map(str::to_owned);
            let user_def = optional(&input, "userDefinition").map(str::to_owned);
            let notes = optional(&input, "notes").map(str::to_owned);
            if desc.is_some() || user_def.is_some() || notes.is_some() {
                let _ = repository::update(
                    &gid,
                    GenreUpdate {
                        description: desc,
                        user_definition: user_def,
                        notes,
                        ..Default::default()
                    },
                )
                .await?;
            }

            let cancelled = Rc::new(Cell::new(false));
            let report = analyzer::build_genre_from_texts(
                &gid,
                supplied,
                true,
                AnalyzeOptions::default(),
                on_progress,
                &cancelled,
            )
            .await?;

            let bind = input
                .get("bindToProject")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if bind {
                let mut next_ids = state.borrow().genre_ids.clone();
                if !next_ids.contains(&gid) {
                    next_ids.push(gid.clone());
                }
                projects::write_document(
                    project_id,
                    "genre-binding",
                    &json!({
                        "schemaVersion": 1,
                        "genreIds": next_ids,
                    }),
                )
                .await?;
                let (ids, snaps) = load_project_bound_genres(project_id).await;
                let mut cur = state.borrow_mut();
                cur.genre_ids = ids;
                cur.bound_genres = snaps;
            }

            Ok(json!({
                "success": true,
                "genreId": gid,
                "genreName": genre_name,
                "boundToCurrentProject": bind,
                "registeredSourceIds": report.registered_source_ids,
                "analyzedSources": report.analyzed_sources,
                "pendingCandidatesAdded": report.total_candidates_added,
                "blueprint": report.blueprint,
                "message": format!(
                    "ジャンル「{}」を作成し、{}件の文章から6層ジャンル設計図（Blueprint）と知識候補 {}件を抽出しました。ジャンルライブラリの「知識」タブで候補を確認・採用できます。",
                    genre_name, report.analyzed_sources, report.total_candidates_added
                ),
            }))
        }
        "addTextToGenre" => {
            let gid = validate_id_segment(required(&input, "genreId")?, "genreId")?;
            let title = required(&input, "title")?.to_owned();
            let content = required(&input, "content")?.to_owned();
            let opts = SourceCreateOptions {
                author: optional(&input, "author").unwrap_or_default().to_owned(),
                source_type: optional(&input, "sourceType").map(str::to_owned),
                source_role: optional(&input, "sourceRole").map(str::to_owned),
                preference: optional(&input, "preference").map(str::to_owned),
                source_note: optional(&input, "sourceNote").unwrap_or_default().to_owned(),
                user_interpretation: String::new(),
            };
            let run_pipeline = input
                .get("analyzeAndSynthesize")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if run_pipeline {
                let cancelled = Rc::new(Cell::new(false));
                let report = analyzer::build_genre_from_texts(
                    gid,
                    vec![SuppliedTextInput {
                        title,
                        content,
                        options: opts,
                    }],
                    true,
                    AnalyzeOptions::default(),
                    on_progress,
                    &cancelled,
                )
                .await?;
                if state.borrow().genre_ids.iter().any(|id| id == gid) {
                    let (ids, snaps) = load_project_bound_genres(project_id).await;
                    let mut cur = state.borrow_mut();
                    cur.genre_ids = ids;
                    cur.bound_genres = snaps;
                }
                Ok(json!({
                    "success": true,
                    "genreId": gid,
                    "registeredSourceIds": report.registered_source_ids,
                    "pendingCandidatesAdded": report.total_candidates_added,
                    "blueprint": report.blueprint,
                    "message": "資料を追加分析し、ジャンル設計図（Blueprint）を更新しました。",
                }))
            } else {
                let created = sources::create_with_options(gid, &title, &content, opts).await?;
                Ok(json!({
                    "success": true,
                    "genreId": gid,
                    "sourceId": created.metadata.id,
                    "segmentCount": created.metadata.segment_count,
                    "message": "資料を登録しました（分析未実行）。",
                }))
            }
        }
        "synthesizeGenreBlueprint" => {
            let gid = validate_id_segment(required(&input, "genreId")?, "genreId")?;
            let apply_desc = input
                .get("applyDescriptionIfEmpty")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            on_progress("ジャンル設計図（Blueprint）を統合中");
            let cancelled = Rc::new(Cell::new(false));
            let (blueprint, added) = analyzer::synthesize_blueprint(
                gid,
                apply_desc,
                AnalyzeOptions::default(),
                &cancelled,
            )
            .await?;
            if state.borrow().genre_ids.iter().any(|id| id == gid) {
                let (ids, snaps) = load_project_bound_genres(project_id).await;
                let mut cur = state.borrow_mut();
                cur.genre_ids = ids;
                cur.bound_genres = snaps;
            }
            Ok(json!({
                "success": true,
                "genreId": gid,
                "blueprint": blueprint,
                "consolidatedCandidatesAdded": added,
                "message": "ジャンル設計図（Blueprint）を更新しました。",
            }))
        }
        _ => Ok(json!({"error":format!("未知のジャンルツールです: {name}")})),
    }
}

async fn search(input: &Map<String, Value>) -> Result<Value, JsValue> {
    let genre_id = validate_id_segment(required(input, "genreId")?, "genreId")?;
    let query = required(input, "query")?;
    let limit = input
        .get("maxResults")
        .and_then(Value::as_u64)
        .unwrap_or(10)
        .clamp(1, 20) as usize;
    let source_ids = input
        .get("sourceIds")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>());
    let mut results = Vec::new();
    for metadata in sources::list(genre_id).await? {
        if source_ids
            .as_ref()
            .is_some_and(|ids| !ids.is_empty() && !ids.contains(&metadata.id.as_str()))
        {
            continue;
        }
        let source = sources::load(genre_id, &metadata.id).await?;
        for segment in source.segments {
            let text = segmentation::extract_segment_content(&source.content, &segment);
            if let Some(snippet) = segmentation::find_case_insensitive_snippet(&text, query, 160) {
                results.push(json!({
                    "sourceId": metadata.id,
                    "title": metadata.title,
                    "segmentId": segment.id,
                    "heading": segment.heading,
                    "snippet": prompt_data::format_reference_data("genre_search_snippet", &snippet),
                }));
                if results.len() >= limit {
                    return Ok(json!({"count":results.len(),"results":results}));
                }
            }
        }
    }
    Ok(json!({"count":results.len(),"results":results}))
}

async fn read_json(genre_id: &str, path: &str) -> Result<Value, JsValue> {
    let text = genre_store::read_text(genre_id, path)
        .await?
        .ok_or_else(|| JsValue::from_str(&format!("{path} が見つかりません。")))?;
    serde_json::from_str(&text).map_err(|error| JsValue::from_str(&error.to_string()))
}
fn required<'a>(input: &'a Map<String, Value>, key: &str) -> Result<&'a str, JsValue> {
    input
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| JsValue::from_str(&format!("{key} は必須です。")))
}
fn optional<'a>(input: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    input
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
}

fn object<const N: usize>(properties: [(&str, Value); N], required: &[&str]) -> Value {
    let properties = properties
        .into_iter()
        .map(|(key, value)| (key.into(), value))
        .collect::<Map<String, Value>>();
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

fn source_input_item_schema() -> Value {
    object(
        [
            ("title", string()),
            ("content", string()),
            ("author", string()),
            ("sourceType", enum_string(SOURCE_TYPES)),
            ("sourceRole", enum_string(SOURCE_ROLES)),
            ("preference", enum_string(SOURCE_PREFERENCES)),
            ("sourceNote", string()),
        ],
        &["title", "content"],
    )
}

pub fn definitions() -> Vec<Value> {
    vec![
        tool(
            "listGenres",
            "ジャンルライブラリを検索・一覧します。",
            object([("query", string())], &[]),
        ),
        tool(
            "getGenreOverview",
            "ジャンルの定義・設計図有無・概要を読みます。",
            object([("genreId", string())], &["genreId"]),
        ),
        tool(
            "getGenreBlueprint",
            "ジャンルの6層統合設計図（Blueprint: 読者との約束・構造・文体・境界禁則・AI失敗パターン・不足領域）を読みます。",
            object([("genreId", string())], &["genreId"]),
        ),
        tool(
            "listGenreKnowledge",
            "採用済みジャンル知識を一覧します。",
            object(
                [
                    ("genreId", string()),
                    ("category", string()),
                    ("includeDisabled", boolean()),
                    ("maxItems", integer()),
                ],
                &["genreId"],
            ),
        ),
        tool(
            "getGenreKnowledgeItem",
            "ジャンル知識項目の全文を読みます。",
            object(
                [("genreId", string()), ("itemId", string())],
                &["genreId", "itemId"],
            ),
        ),
        tool(
            "listGenreSources",
            "ジャンル資料を一覧します。",
            object([("genreId", string())], &["genreId"]),
        ),
        tool(
            "getGenreSource",
            "ジャンル資料本文を読みます。",
            object(
                [
                    ("genreId", string()),
                    ("sourceId", string()),
                    ("includeContent", boolean()),
                ],
                &["genreId", "sourceId"],
            ),
        ),
        tool(
            "searchGenreSourceText",
            "ジャンル資料本文を検索します。",
            object(
                [
                    ("genreId", string()),
                    ("query", string()),
                    ("sourceIds", json!({"type":"array","items":{"type":"string"}})),
                    ("maxResults", integer()),
                ],
                &["genreId", "query"],
            ),
        ),
        tool(
            "listGenreAnalyses",
            "ジャンル資料の分析履歴を一覧します。",
            object(
                [("genreId", string()), ("sourceId", string())],
                &["genreId"],
            ),
        ),
        tool(
            "getGenreAnalysis",
            "ジャンル分析結果を読みます。",
            object(
                [
                    ("genreId", string()),
                    ("analysisRunId", string()),
                    ("maxSegments", integer()),
                ],
                &["genreId", "analysisRunId"],
            ),
        ),
        tool(
            "getProjectGenres",
            "現在の作品プロジェクトに紐づけられているジャンル一覧を取得します。",
            object([], &[]),
        ),
        tool(
            "setProjectGenres",
            "現在の作品プロジェクトにジャンル（1件以上または空配列で解除）を紐づけ、執筆・推敲・査読プロンプトへ反映します。",
            object(
                [(
                    "genreIds",
                    json!({"type":"array","items":{"type":"string"},"maxItems":5}),
                )],
                &["genreIds"],
            ),
        ),
        tool(
            "createGenreFromTexts",
            "渡された1件以上の文章（代表例・部分例・対比例・解説など）から新規ジャンルを作成し、セグメント分割・3段階構造分析・実測文体指紋計測・6層ジャンル設計図（Blueprint）統合まで一括実行します。",
            object(
                [
                    ("name", string()),
                    ("description", string()),
                    ("userDefinition", string()),
                    ("notes", string()),
                    (
                        "sources",
                        json!({
                            "type": "array",
                            "minItems": 1,
                            "maxItems": 10,
                            "items": source_input_item_schema()
                        }),
                    ),
                    ("bindToProject", boolean()),
                ],
                &["name", "sources"],
            ),
        ),
        tool(
            "addTextToGenre",
            "既存ジャンルに新しい参考文章（第2の代表作や対比例など）を追加し、分析およびジャンル設計図の再統合を行います。",
            object(
                [
                    ("genreId", string()),
                    ("title", string()),
                    ("content", string()),
                    ("author", string()),
                    ("sourceType", enum_string(SOURCE_TYPES)),
                    ("sourceRole", enum_string(SOURCE_ROLES)),
                    ("preference", enum_string(SOURCE_PREFERENCES)),
                    ("sourceNote", string()),
                    ("analyzeAndSynthesize", boolean()),
                ],
                &["genreId", "title", "content"],
            ),
        ),
        tool(
            "synthesizeGenreBlueprint",
            "指定ジャンルの分析済み資料群と採用済み知識から、6層ジャンル設計図（Blueprint）を統合・再生成します。",
            object(
                [
                    ("genreId", string()),
                    ("applyDescriptionIfEmpty", boolean()),
                ],
                &["genreId"],
            ),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_genre_main_tools_match_names_and_strict_schema() {
        let defs = definitions();
        assert_eq!(defs.len(), NAMES.len());
        for def in &defs {
            let name = def["name"].as_str().unwrap();
            assert!(handles(name), "{name} missing from NAMES");
            assert_eq!(def["inputSchema"]["additionalProperties"], json!(false));
        }
    }
}
