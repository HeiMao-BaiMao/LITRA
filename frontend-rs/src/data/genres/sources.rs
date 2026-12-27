use js_sys::Date;
use serde_json::{json, Value};
use wasm_bindgen::JsValue;

use crate::{data::genre_store, runtime::tauri};

use super::{
    attachments,
    hash::compute_text_hash,
    models::{
        GenreSource, SegmentDocument, SourceCreateOptions, SourceList, SourceMetadataUpdate,
        SourceSegment, SourceWithContent, SCHEMA_VERSION, SOURCE_PREFERENCES, SOURCE_ROLES,
        SOURCE_TYPES,
    },
    repository,
    segmentation::{self, normalize_line_endings, SegmentationOptions},
};

fn error(value: impl ToString) -> JsValue {
    JsValue::from_str(&value.to_string())
}
fn now() -> String {
    Date::new_0()
        .to_iso_string()
        .as_string()
        .unwrap_or_default()
}

fn sanitize_source_type(raw: Option<&str>, content: &str) -> String {
    if let Some(kind) = raw.map(str::trim).filter(|k| SOURCE_TYPES.contains(k)) {
        return kind.to_owned();
    }
    if attachments::detect_novel_text(content) {
        if content.chars().count() >= 12_000 {
            "novel".into()
        } else {
            "short_story".into()
        }
    } else {
        "other".into()
    }
}

fn sanitize_source_role(raw: Option<&str>) -> String {
    raw.map(str::trim)
        .filter(|role| SOURCE_ROLES.contains(role))
        .unwrap_or("primary_example")
        .to_owned()
}

fn sanitize_preference(raw: Option<&str>, role: &str) -> String {
    if let Some(pref) = raw.map(str::trim).filter(|p| SOURCE_PREFERENCES.contains(p)) {
        return pref.to_owned();
    }
    match role {
        "counter_example" => "avoid".into(),
        "primary_example" => "emulate".into(),
        _ => "neutral".into(),
    }
}

async fn load_list(genre_id: &str) -> Result<SourceList, JsValue> {
    let Some(text) = genre_store::read_text(genre_id, "sources/index.json").await? else {
        return Ok(SourceList {
            schema_version: SCHEMA_VERSION,
            sources: Vec::new(),
        });
    };
    serde_json::from_str(&text).map_err(error)
}

async fn save_list(genre_id: &str, list: &SourceList) -> Result<(), JsValue> {
    let text = serde_json::to_string_pretty(list).map_err(error)?;
    genre_store::write_text(genre_id, "sources/index.json", &text).await
}

pub async fn list(genre_id: &str) -> Result<Vec<GenreSource>, JsValue> {
    let mut sources = load_list(genre_id).await?.sources;
    sources.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    Ok(sources)
}

pub async fn load(genre_id: &str, source_id: &str) -> Result<SourceWithContent, JsValue> {
    let metadata = load_list(genre_id)
        .await?
        .sources
        .into_iter()
        .find(|item| item.id == source_id)
        .ok_or_else(|| JsValue::from_str("資料が見つかりません。"))?;
    let raw_content = genre_store::read_text(genre_id, &format!("sources/{source_id}.md"))
        .await?
        .unwrap_or_default();
    // Always normalize to LF in memory so segment byte offsets remain exact even on legacy CRLF files.
    let content = normalize_line_endings(&raw_content);
    let segment_text =
        genre_store::read_text(genre_id, &format!("sources/segments/{source_id}.json")).await?;
    let segments = match segment_text {
        Some(text) => {
            serde_json::from_str::<SegmentDocument>(&text)
                .map_err(error)?
                .segments
        }
        None => Vec::new(),
    };
    Ok(SourceWithContent {
        metadata,
        content,
        segments,
    })
}

pub async fn create(
    genre_id: &str,
    title: &str,
    content: &str,
) -> Result<SourceWithContent, JsValue> {
    create_with_options(genre_id, title, content, SourceCreateOptions::default()).await
}

pub async fn create_with_options(
    genre_id: &str,
    title: &str,
    content: &str,
    options: SourceCreateOptions,
) -> Result<SourceWithContent, JsValue> {
    let normalized = normalize_line_endings(content.trim());
    if normalized.is_empty() {
        return Err(JsValue::from_str("資料の本文が空です。"));
    }
    let clean_title = if title.trim().is_empty() {
        "無題の資料"
    } else {
        title.trim()
    };
    let id = tauri::random_uuid();
    let timestamp = now();
    let content_hash = compute_text_hash(&normalized).await?;
    let segments =
        segmentation::segment_source_text(&id, &normalized, SegmentationOptions::default()).await?;
    let segments = if segments.is_empty() {
        vec![SourceSegment {
            id: tauri::random_uuid(),
            source_id: id.clone(),
            ordinal: 0,
            heading: clean_title.to_owned(),
            start_offset: 0,
            end_offset: normalized.len(),
            content_hash: content_hash.clone(),
            segmentation_method: "manual".into(),
        }]
    } else {
        segments
    };
    let source_type = sanitize_source_type(options.source_type.as_deref(), &normalized);
    let source_role = sanitize_source_role(options.source_role.as_deref());
    let preference = sanitize_preference(options.preference.as_deref(), &source_role);

    let metadata = GenreSource {
        id: id.clone(),
        genre_id: genre_id.into(),
        title: clean_title.into(),
        author: options.author.trim().to_owned(),
        source_type,
        source_role,
        preference,
        source_note: options.source_note.trim().to_owned(),
        user_interpretation: options.user_interpretation.trim().to_owned(),
        media_type: "text/markdown".into(),
        language: "ja".into(),
        content_file_name: format!("{id}.md"),
        content_hash,
        character_count: normalized.chars().count(),
        segment_count: segments.len(),
        analysis_status: "not_analyzed".into(),
        latest_analysis_run_id: None,
        created_at: timestamp.clone(),
        updated_at: timestamp,
        extra: Default::default(),
    };
    genre_store::write_text(genre_id, &format!("sources/{id}.md"), &normalized).await?;
    write_json(
        genre_id,
        &format!("sources/segments/{id}.json"),
        &SegmentDocument {
            schema_version: SCHEMA_VERSION,
            source_id: id.clone(),
            segments: segments.clone(),
        },
    )
    .await?;
    let mut list = load_list(genre_id).await?;
    list.sources.push(metadata.clone());
    save_list(genre_id, &list).await?;
    repository::rebuild_counts(genre_id).await?;
    Ok(SourceWithContent {
        metadata,
        content: normalized,
        segments,
    })
}

pub async fn update_metadata(
    genre_id: &str,
    source_id: &str,
    changes: SourceMetadataUpdate,
) -> Result<GenreSource, JsValue> {
    let mut list = load_list(genre_id).await?;
    let source = list
        .sources
        .iter_mut()
        .find(|item| item.id == source_id)
        .ok_or_else(|| JsValue::from_str("資料が見つかりません。"))?;
    if let Some(title) = changes.title.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()) {
        source.title = title;
    }
    if let Some(author) = changes.author {
        source.author = author.trim().to_owned();
    }
    if let Some(kind) = changes
        .source_type
        .as_deref()
        .map(str::trim)
        .filter(|k| SOURCE_TYPES.contains(k))
    {
        source.source_type = kind.to_owned();
    }
    if let Some(role) = changes
        .source_role
        .as_deref()
        .map(str::trim)
        .filter(|r| SOURCE_ROLES.contains(r))
    {
        source.source_role = role.to_owned();
    }
    if let Some(pref) = changes
        .preference
        .as_deref()
        .map(str::trim)
        .filter(|p| SOURCE_PREFERENCES.contains(p))
    {
        source.preference = pref.to_owned();
    }
    if let Some(note) = changes.source_note {
        source.source_note = note.trim().to_owned();
    }
    if let Some(interp) = changes.user_interpretation {
        source.user_interpretation = interp.trim().to_owned();
    }
    source.updated_at = now();
    let updated = source.clone();
    save_list(genre_id, &list).await?;
    Ok(updated)
}

pub async fn remove(genre_id: &str, source_id: &str) -> Result<(), JsValue> {
    let mut list = load_list(genre_id).await?;
    list.sources.retain(|item| item.id != source_id);
    save_list(genre_id, &list).await?;
    let _ = genre_store::remove_path(genre_id, &format!("sources/{source_id}.md"), false).await;
    let _ = genre_store::remove_path(
        genre_id,
        &format!("sources/segments/{source_id}.json"),
        false,
    )
    .await;
    repository::rebuild_counts(genre_id).await
}

pub async fn set_analysis_result(
    genre_id: &str,
    source_id: &str,
    status: &str,
    run_id: Option<&str>,
) -> Result<(), JsValue> {
    let mut list = load_list(genre_id).await?;
    let source = list
        .sources
        .iter_mut()
        .find(|source| source.id == source_id)
        .ok_or_else(|| JsValue::from_str("資料が見つかりません。"))?;
    source.analysis_status = status.into();
    if let Some(run_id) = run_id {
        source.latest_analysis_run_id = Some(run_id.into());
    }
    source.updated_at = now();
    save_list(genre_id, &list).await?;
    repository::rebuild_counts(genre_id).await
}

/// Resolve `segment_id`s across all sources in a genre so candidate `source_references`
/// carry real `sourceId` + `segmentId` + `heading` provenance instead of empty `"sourceId": ""`.
pub async fn resolve_segment_references(
    genre_id: &str,
    segment_ids: &[String],
) -> Result<Vec<Value>, JsValue> {
    if segment_ids.is_empty() {
        return Ok(Vec::new());
    }
    let sources = load_list(genre_id).await?.sources;
    let mut resolved = Vec::new();
    for seg_id in segment_ids {
        let trimmed = seg_id.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut matched = None;
        for src in &sources {
            if let Some(seg_json) =
                genre_store::read_text(genre_id, &format!("sources/segments/{}.json", src.id))
                    .await?
            {
                if let Ok(seg_doc) = serde_json::from_str::<SegmentDocument>(&seg_json) {
                    if let Some(seg) = seg_doc.segments.iter().find(|s| s.id == trimmed) {
                        matched = Some(json!({
                            "sourceId": src.id,
                            "sourceTitle": src.title,
                            "segmentId": seg.id,
                            "heading": seg.heading,
                        }));
                        break;
                    }
                }
            }
        }
        resolved.push(matched.unwrap_or_else(|| json!({"segmentId": trimmed})));
    }
    Ok(resolved)
}

async fn write_json<T: serde::Serialize>(
    genre_id: &str,
    path: &str,
    value: &T,
) -> Result<(), JsValue> {
    let text = serde_json::to_string_pretty(value).map_err(error)?;
    genre_store::write_text(genre_id, path, &text).await
}
