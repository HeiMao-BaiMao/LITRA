use js_sys::Date;
use wasm_bindgen::JsValue;

use crate::{data::genre_store, runtime::tauri};

use super::{
    models::{
        map_item_importance, normalize_category, KnowledgeCandidate, KnowledgeDocument,
        KnowledgeItem, SCHEMA_VERSION,
    },
    repository,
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

fn normalize_dedup_key(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_whitespace() && !matches!(ch, '。' | '、' | '・' | '.' | ','))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Filter out incoming candidates that duplicate already-pending candidates (same action, target,
/// and statement/title) or, for `"create"` actions, duplicate an already-active `KnowledgeItem`.
pub fn dedup_new_candidates(
    existing: &KnowledgeDocument,
    incoming: Vec<KnowledgeCandidate>,
) -> Vec<KnowledgeCandidate> {
    let mut active_statements: std::collections::HashSet<String> = existing
        .items
        .iter()
        .filter(|item| item.status == "active")
        .map(|item| normalize_dedup_key(&item.statement))
        .filter(|key| !key.is_empty())
        .collect();

    let mut pending_keys: std::collections::HashSet<(String, String, String)> = existing
        .candidates
        .iter()
        .filter(|cand| cand.status == "pending")
        .map(|cand| {
            (
                cand.action.clone(),
                cand.target_knowledge_item_id.clone().unwrap_or_default(),
                normalize_dedup_key(&cand.statement),
            )
        })
        .collect();

    let mut kept = Vec::new();
    for mut cand in incoming {
        if cand.action.trim().is_empty() {
            cand.action = "create".into();
        }
        cand.category = normalize_category(&cand.category);
        let stmt_key = normalize_dedup_key(&cand.statement);
        if stmt_key.is_empty() {
            continue;
        }
        if cand.action == "create" && active_statements.contains(&stmt_key) {
            continue;
        }
        let tuple_key = (
            cand.action.clone(),
            cand.target_knowledge_item_id.clone().unwrap_or_default(),
            stmt_key.clone(),
        );
        if !pending_keys.insert(tuple_key) {
            continue;
        }
        if cand.action == "create" {
            active_statements.insert(stmt_key);
        }
        kept.push(cand);
    }
    kept
}

/// Append deduplicated pending candidates without bumping `KnowledgeDocument.revision`.
/// Returns the number of newly added candidates.
pub async fn append_candidates(
    genre_id: &str,
    candidates: Vec<KnowledgeCandidate>,
) -> Result<usize, JsValue> {
    let mut document = load(genre_id).await?;
    let mut deduped = dedup_new_candidates(&document, candidates);
    let added = deduped.len();
    if added == 0 {
        return Ok(0);
    }
    document.candidates.append(&mut deduped);
    commit(document, false).await?;
    Ok(added)
}

pub async fn load(genre_id: &str) -> Result<KnowledgeDocument, JsValue> {
    let Some(text) = genre_store::read_text(genre_id, "knowledge/current.json").await? else {
        return Ok(KnowledgeDocument {
            schema_version: SCHEMA_VERSION,
            genre_id: genre_id.into(),
            revision: 0,
            items: Vec::new(),
            candidates: Vec::new(),
            updated_at: now(),
        });
    };
    serde_json::from_str(&text).map_err(error)
}

async fn save(document: &KnowledgeDocument) -> Result<(), JsValue> {
    let text = serde_json::to_string_pretty(document).map_err(error)?;
    genre_store::write_text(&document.genre_id, "knowledge/current.json", &text).await
}

async fn commit(mut document: KnowledgeDocument, bump: bool) -> Result<KnowledgeDocument, JsValue> {
    if bump {
        document.revision += 1;
    }
    document.updated_at = now();
    save(&document).await?;
    if bump {
        let text = serde_json::to_string_pretty(&document).map_err(error)?;
        let path = format!("knowledge/history/{}.json", document.revision);
        genre_store::write_text(&document.genre_id, &path, &text).await?;
    }
    repository::rebuild_counts(&document.genre_id).await?;
    Ok(document)
}

pub async fn create_item(genre_id: &str, title: String, statement: String) -> Result<(), JsValue> {
    create_item_with_details(
        genre_id,
        "definition",
        "core",
        title,
        statement,
        String::new(),
    )
    .await
}

pub async fn create_item_with_details(
    genre_id: &str,
    category: &str,
    importance: &str,
    title: String,
    statement: String,
    explanation: String,
) -> Result<(), JsValue> {
    let mut document = load(genre_id).await?;
    let timestamp = now();
    document.items.push(KnowledgeItem {
        id: tauri::random_uuid(),
        genre_id: genre_id.into(),
        category: normalize_category(category),
        title: title.trim().to_owned(),
        statement: statement.trim().to_owned(),
        explanation: explanation.trim().to_owned(),
        importance: map_item_importance(importance),
        status: "active".into(),
        confidence: 1.0,
        authority: "user_explicit".into(),
        source_references: Vec::new(),
        chat_references: Vec::new(),
        created_from_candidate_id: None,
        created_at: timestamp.clone(),
        updated_at: timestamp,
    });
    commit(document, true).await.map(|_| ())
}

pub async fn update_item(
    genre_id: &str,
    item_id: &str,
    title: String,
    statement: String,
) -> Result<(), JsValue> {
    let mut document = load(genre_id).await?;
    let item = document
        .items
        .iter_mut()
        .find(|item| item.id == item_id)
        .ok_or_else(|| JsValue::from_str("知識が見つかりません。"))?;
    item.title = title.trim().to_owned();
    item.statement = statement.trim().to_owned();
    item.updated_at = now();
    commit(document, true).await.map(|_| ())
}

pub async fn set_item_status(genre_id: &str, item_id: &str, status: &str) -> Result<(), JsValue> {
    let mut document = load(genre_id).await?;
    let item = document
        .items
        .iter_mut()
        .find(|item| item.id == item_id)
        .ok_or_else(|| JsValue::from_str("知識が見つかりません。"))?;
    item.status = status.into();
    item.updated_at = now();
    commit(document, true).await.map(|_| ())
}

pub async fn remove_item(genre_id: &str, item_id: &str) -> Result<(), JsValue> {
    let mut document = load(genre_id).await?;
    document.items.retain(|item| item.id != item_id);
    commit(document, true).await.map(|_| ())
}

/// Pure transition logic applying `"accepted" | "on_hold" | "rejected" | "pending"` to a candidate.
/// Returns `Ok(bumped)` indicating whether `items` changed (requiring a revision bump).
pub fn apply_candidate_decision(
    document: &mut KnowledgeDocument,
    candidate_id: &str,
    status: &str,
    timestamp: &str,
    mut mint_id: impl FnMut() -> String,
) -> Result<bool, String> {
    let position = document
        .candidates
        .iter()
        .position(|candidate| candidate.id == candidate_id)
        .ok_or_else(|| "知識候補が見つかりません。".to_owned())?;

    let mut bumped = false;
    if status == "accepted" {
        let candidate = document.candidates[position].clone();
        let authority = if candidate.created_by == "user" {
            "user_explicit".to_owned()
        } else {
            "user_approved_ai".to_owned()
        };
        match candidate.action.as_str() {
            "disable" => {
                let target_id = candidate
                    .target_knowledge_item_id
                    .as_deref()
                    .filter(|id| !id.trim().is_empty())
                    .ok_or_else(|| "無効化候補に対象知識 ID が設定されていません。".to_owned())?;
                let target = document
                    .items
                    .iter_mut()
                    .find(|item| item.id == target_id)
                    .ok_or_else(|| {
                        format!("無効化対象の知識項目 ({target_id}) が既に存在しません。")
                    })?;
                target.status = "disabled".into();
                if !candidate.explanation.trim().is_empty() {
                    if target.explanation.trim().is_empty() {
                        target.explanation = candidate.explanation.clone();
                    } else {
                        target.explanation =
                            format!("{}\n\n{}", target.explanation, candidate.explanation);
                    }
                }
                merge_unique_refs(&mut target.source_references, &candidate.source_references);
                merge_unique_refs(&mut target.chat_references, &candidate.chat_references);
                target.updated_at = timestamp.to_owned();
                bumped = true;
            }
            "update" => {
                let updated_existing = if let Some(target_id) = candidate
                    .target_knowledge_item_id
                    .as_deref()
                    .filter(|id| !id.trim().is_empty())
                {
                    if let Some(target) = document.items.iter_mut().find(|item| item.id == target_id)
                    {
                        target.statement = candidate.statement.clone();
                        if !candidate.title.trim().is_empty()
                            && !candidate.title.ends_with("（修正案）")
                        {
                            target.title = candidate.title.clone();
                        }
                        if !candidate.explanation.trim().is_empty() {
                            target.explanation = candidate.explanation.clone();
                        }
                        target.category = normalize_category(&candidate.category);
                        target.importance = map_item_importance(&candidate.proposed_importance);
                        target.confidence = candidate.confidence;
                        target.authority = authority.clone();
                        merge_unique_refs(
                            &mut target.source_references,
                            &candidate.source_references,
                        );
                        merge_unique_refs(&mut target.chat_references, &candidate.chat_references);
                        target.updated_at = timestamp.to_owned();
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if !updated_existing {
                    document.items.push(KnowledgeItem {
                        id: mint_id(),
                        genre_id: document.genre_id.clone(),
                        category: normalize_category(&candidate.category),
                        title: candidate
                            .title
                            .trim_end_matches("（修正案）")
                            .trim()
                            .to_owned(),
                        statement: candidate.statement,
                        explanation: candidate.explanation,
                        importance: map_item_importance(&candidate.proposed_importance),
                        status: "active".into(),
                        confidence: candidate.confidence,
                        authority,
                        source_references: candidate.source_references,
                        chat_references: candidate.chat_references,
                        created_from_candidate_id: Some(candidate.id),
                        created_at: timestamp.to_owned(),
                        updated_at: timestamp.to_owned(),
                    });
                }
                bumped = true;
            }
            _ => {
                document.items.push(KnowledgeItem {
                    id: mint_id(),
                    genre_id: document.genre_id.clone(),
                    category: normalize_category(&candidate.category),
                    title: candidate.title,
                    statement: candidate.statement,
                    explanation: candidate.explanation,
                    importance: map_item_importance(&candidate.proposed_importance),
                    status: "active".into(),
                    confidence: candidate.confidence,
                    authority,
                    source_references: candidate.source_references,
                    chat_references: candidate.chat_references,
                    created_from_candidate_id: Some(candidate.id),
                    created_at: timestamp.to_owned(),
                    updated_at: timestamp.to_owned(),
                });
                bumped = true;
            }
        }
    }
    document.candidates[position].status = status.into();
    document.candidates[position].updated_at = timestamp.to_owned();
    Ok(bumped)
}

fn merge_unique_refs(target: &mut Vec<serde_json::Value>, incoming: &[serde_json::Value]) {
    for value in incoming {
        if !target.contains(value) {
            target.push(value.clone());
        }
    }
}

pub async fn set_candidate_status(
    genre_id: &str,
    candidate_id: &str,
    status: &str,
) -> Result<(), JsValue> {
    let mut document = load(genre_id).await?;
    let timestamp = now();
    let bumped = apply_candidate_decision(
        &mut document,
        candidate_id,
        status,
        &timestamp,
        tauri::random_uuid,
    )
    .map_err(|msg| JsValue::from_str(&msg))?;
    commit(document, bumped).await.map(|_| ())
}

/// Accept all pending `"create"` / `"update"` candidates at or above `min_confidence` in one atomic revision.
pub async fn accept_high_confidence_candidates(
    genre_id: &str,
    min_confidence: f64,
) -> Result<usize, JsValue> {
    let mut document = load(genre_id).await?;
    let ids: Vec<String> = document
        .candidates
        .iter()
        .filter(|cand| {
            cand.status == "pending"
                && cand.confidence >= min_confidence
                && matches!(cand.action.as_str(), "create" | "update")
        })
        .map(|cand| cand.id.clone())
        .collect();
    if ids.is_empty() {
        return Ok(0);
    }
    let timestamp = now();
    let mut accepted_count = 0usize;
    for id in ids {
        if apply_candidate_decision(
            &mut document,
            &id,
            "accepted",
            &timestamp,
            tauri::random_uuid,
        )
        .unwrap_or(false)
        {
            accepted_count += 1;
        }
    }
    if accepted_count > 0 {
        commit(document, true).await?;
    }
    Ok(accepted_count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_doc() -> KnowledgeDocument {
        KnowledgeDocument {
            schema_version: 1,
            genre_id: "g1".into(),
            revision: 1,
            items: vec![KnowledgeItem {
                id: "item-1".into(),
                genre_id: "g1".into(),
                category: "reader_contract".into(),
                title: "異変の余韻を残す".into(),
                statement: "超自然現象の仕組みを科学的に説明しない。".into(),
                explanation: "初期説明".into(),
                importance: "core".into(),
                status: "active".into(),
                confidence: 0.9,
                authority: "user_explicit".into(),
                source_references: vec![],
                chat_references: vec![],
                created_from_candidate_id: None,
                created_at: "2026-01-01T00:00:00Z".into(),
                updated_at: "2026-01-01T00:00:00Z".into(),
            }],
            candidates: vec![],
            updated_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    #[test]
    fn update_candidate_mutates_existing_item_in_place_without_duplicating() {
        let mut doc = sample_doc();
        doc.candidates.push(KnowledgeCandidate {
            id: "cand-upd".into(),
            genre_id: "g1".into(),
            action: "update".into(),
            target_knowledge_item_id: Some("item-1".into()),
            category: "reader_contract".into(),
            title: "異変の余韻を残す（修正案）".into(),
            statement: "異変の原因は人物の知覚範囲に留め、体系的な種明かしを行わない。".into(),
            explanation: "第2資料との照合で精緻化".into(),
            proposed_importance: "core".into(),
            status: "pending".into(),
            confidence: 0.85,
            origin: "genre_chat".into(),
            source_references: vec![json!({"sourceId": "s2"})],
            chat_references: vec![],
            created_by: "ai".into(),
            created_at: "2026-01-02T00:00:00Z".into(),
            updated_at: "2026-01-02T00:00:00Z".into(),
        });

        let bumped =
            apply_candidate_decision(&mut doc, "cand-upd", "accepted", "2026-01-03T00:00:00Z", || {
                "minted-1".into()
            })
            .unwrap();
        assert!(bumped);
        assert_eq!(doc.items.len(), 1, "must update in place, not duplicate");
        assert_eq!(
            doc.items[0].statement,
            "異変の原因は人物の知覚範囲に留め、体系的な種明かしを行わない。"
        );
        assert_eq!(doc.items[0].title, "異変の余韻を残す");
        assert_eq!(doc.items[0].authority, "user_approved_ai");
        assert_eq!(doc.candidates[0].status, "accepted");
    }

    #[test]
    fn disable_candidate_disables_target_item_instead_of_adding_new_active_item() {
        let mut doc = sample_doc();
        doc.candidates.push(KnowledgeCandidate {
            id: "cand-dis".into(),
            genre_id: "g1".into(),
            action: "disable".into(),
            target_knowledge_item_id: Some("item-1".into()),
            category: "failure_mode".into(),
            title: "異変の余韻を残す（無効化提案）".into(),
            statement: "既存知識「異変の余韻を残す」を無効化する提案".into(),
            explanation: "【無効化理由】SFミステリ寄りに方針転換したため".into(),
            proposed_importance: "boundary".into(),
            status: "pending".into(),
            confidence: 0.5,
            origin: "genre_chat".into(),
            source_references: vec![],
            chat_references: vec![],
            created_by: "ai".into(),
            created_at: "2026-01-02T00:00:00Z".into(),
            updated_at: "2026-01-02T00:00:00Z".into(),
        });

        let bumped =
            apply_candidate_decision(&mut doc, "cand-dis", "accepted", "2026-01-03T00:00:00Z", || {
                "minted-2".into()
            })
            .unwrap();
        assert!(bumped);
        assert_eq!(doc.items.len(), 1);
        assert_eq!(doc.items[0].status, "disabled");
        assert!(doc.items[0].explanation.contains("方針転換"));
    }

    #[test]
    fn dedup_skips_already_active_statements_and_duplicate_pending_candidates() {
        let doc = sample_doc();
        let incoming = vec![
            // Matches active item-1 statement (ignoring punctuation/whitespace) -> dropped
            KnowledgeCandidate {
                id: "c1".into(),
                genre_id: "g1".into(),
                action: "create".into(),
                target_knowledge_item_id: None,
                category: "reader_contract".into(),
                title: "重複".into(),
                statement: "超自然現象の仕組みを、科学的に説明しない".into(),
                explanation: String::new(),
                proposed_importance: "core".into(),
                status: "pending".into(),
                confidence: 0.8,
                origin: "source_analysis".into(),
                source_references: vec![],
                chat_references: vec![],
                created_by: "ai".into(),
                created_at: String::new(),
                updated_at: String::new(),
            },
            KnowledgeCandidate {
                id: "c2".into(),
                genre_id: "g1".into(),
                action: "create".into(),
                target_knowledge_item_id: None,
                category: "prose_style".into(),
                title: "感覚語による場面転換".into(),
                statement: "時間経過は説明せず光や音の変化で示す。".into(),
                explanation: String::new(),
                proposed_importance: "frequent".into(),
                status: "pending".into(),
                confidence: 0.75,
                origin: "source_analysis".into(),
                source_references: vec![],
                chat_references: vec![],
                created_by: "ai".into(),
                created_at: String::new(),
                updated_at: String::new(),
            },
            // Duplicate of c2 within the same batch -> dropped
            KnowledgeCandidate {
                id: "c3".into(),
                genre_id: "g1".into(),
                action: "create".into(),
                target_knowledge_item_id: None,
                category: "prose_style".into(),
                title: "感覚語".into(),
                statement: "時間経過は説明せず、光や音の変化で示す。".into(),
                explanation: String::new(),
                proposed_importance: "frequent".into(),
                status: "pending".into(),
                confidence: 0.7,
                origin: "source_analysis".into(),
                source_references: vec![],
                chat_references: vec![],
                created_by: "ai".into(),
                created_at: String::new(),
                updated_at: String::new(),
            },
        ];
        let deduped = dedup_new_candidates(&doc, incoming);
        assert_eq!(deduped.len(), 1);
        assert_eq!(deduped[0].id, "c2");
    }
}
