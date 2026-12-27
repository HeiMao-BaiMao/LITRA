use js_sys::Date;
use wasm_bindgen::JsValue;

use crate::{data::genre_store, runtime::tauri};

use super::models::{
    BoundGenreSnapshot, Genre, GenreBlueprint, GenreIndex, GenreIndexEntry, GenreUpdate,
    KnowledgeDocument, SCHEMA_VERSION,
};

fn json_error(error: impl ToString) -> JsValue {
    JsValue::from_str(&error.to_string())
}

fn now() -> String {
    Date::new_0()
        .to_iso_string()
        .as_string()
        .unwrap_or_default()
}

fn emit_genre_updated(genre_id: &str) {
    let payload = serde_wasm_bindgen::to_value(&serde_json::json!({ "genreId": genre_id }))
        .unwrap_or(JsValue::NULL);
    tauri::emit("genre-updated", &payload);
}

async fn load_index() -> Result<GenreIndex, JsValue> {
    let Some(text) = genre_store::read_index().await? else {
        return Ok(GenreIndex {
            schema_version: SCHEMA_VERSION,
            genres: Vec::new(),
        });
    };
    serde_json::from_str(&text).map_err(json_error)
}

async fn save_index(index: &GenreIndex) -> Result<(), JsValue> {
    let text = serde_json::to_string_pretty(index).map_err(json_error)?;
    genre_store::write_index(&text).await
}

pub async fn list() -> Result<Vec<GenreIndexEntry>, JsValue> {
    let mut genres = load_index().await?.genres;
    genres.retain(|genre| genre.status != "archived");
    genres.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    Ok(genres)
}

pub async fn load(genre_id: &str) -> Result<Genre, JsValue> {
    let text = genre_store::read_text(genre_id, "genre.json")
        .await?
        .ok_or_else(|| JsValue::from_str(&format!("ジャンル {genre_id} が見つかりません。")))?;
    serde_json::from_str(&text).map_err(json_error)
}

pub async fn load_blueprint(genre_id: &str) -> Result<Option<GenreBlueprint>, JsValue> {
    let Some(text) = genre_store::read_text(genre_id, "blueprint.json").await? else {
        return Ok(None);
    };
    serde_json::from_str(&text).map(Some).map_err(json_error)
}

pub async fn save_blueprint(genre_id: &str, blueprint: &GenreBlueprint) -> Result<(), JsValue> {
    write_json(genre_id, "blueprint.json", blueprint).await
}

/// Load a genre's active snapshot (overview + synthesized blueprint + active knowledge items)
/// for injection into novel-writing/review prompts.
pub async fn load_bound_snapshot(genre_id: &str) -> Result<Option<BoundGenreSnapshot>, JsValue> {
    let Ok(genre) = load(genre_id).await else {
        return Ok(None);
    };
    if genre.status == "archived" {
        return Ok(None);
    }
    let blueprint = load_blueprint(genre_id).await.ok().flatten();
    let knowledge_doc: Option<KnowledgeDocument> = genre_store::read_text(genre_id, "knowledge/current.json")
        .await?
        .and_then(|text| serde_json::from_str(&text).ok());
    let mut active_items = knowledge_doc
        .map(|doc| {
            doc.items
                .into_iter()
                .filter(|item| item.status == "active")
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    // Order by operational priority: core -> frequent -> boundary -> optional
    active_items.sort_by_key(|item| match item.importance.as_str() {
        "core" => 0,
        "frequent" => 1,
        "boundary" => 2,
        _ => 3,
    });
    Ok(Some(BoundGenreSnapshot {
        genre,
        blueprint,
        active_items,
    }))
}

pub async fn create(name: &str) -> Result<Genre, JsValue> {
    let clean_name = if name.trim().is_empty() {
        "新規ジャンル"
    } else {
        name.trim()
    };
    let id = tauri::random_uuid();
    let timestamp = now();
    let genre = Genre {
        schema_version: SCHEMA_VERSION,
        id: id.clone(),
        name: clean_name.to_owned(),
        aliases: Vec::new(),
        description: String::new(),
        user_definition: String::new(),
        notes: String::new(),
        tags: Vec::new(),
        status: "active".into(),
        revision: 0,
        created_at: timestamp.clone(),
        updated_at: timestamp.clone(),
    };

    write_json(&id, "genre.json", &genre).await?;
    write_value(
        &id,
        "sources/index.json",
        serde_json::json!({"schemaVersion": SCHEMA_VERSION, "sources": []}),
    )
    .await?;
    write_value(
        &id,
        "analyses/index.json",
        serde_json::json!({"schemaVersion": SCHEMA_VERSION, "runs": []}),
    )
    .await?;
    write_value(
        &id,
        "knowledge/current.json",
        serde_json::json!({
            "schemaVersion": SCHEMA_VERSION, "genreId": id, "revision": 0,
            "items": [], "candidates": [], "updatedAt": timestamp
        }),
    )
    .await?;
    write_value(
        &id,
        "chats/index.json",
        serde_json::json!({"schemaVersion": SCHEMA_VERSION, "threads": []}),
    )
    .await?;

    let mut index = load_index().await?;
    index.genres.push(GenreIndexEntry::from_genre(&genre));
    save_index(&index).await?;
    Ok(genre)
}

pub async fn update(genre_id: &str, changes: GenreUpdate) -> Result<Genre, JsValue> {
    let mut genre = load(genre_id).await?;
    if let Some(value) = changes.name {
        genre.name = value;
    }
    if let Some(value) = changes.aliases {
        genre.aliases = value;
    }
    if let Some(value) = changes.description {
        genre.description = value;
    }
    if let Some(value) = changes.user_definition {
        genre.user_definition = value;
    }
    if let Some(value) = changes.notes {
        genre.notes = value;
    }
    if let Some(value) = changes.tags {
        genre.tags = value;
    }
    if let Some(value) = changes.status {
        genre.status = value;
    }
    genre.updated_at = now();
    write_json(genre_id, "genre.json", &genre).await?;

    let mut index = load_index().await?;
    let mut next = GenreIndexEntry::from_genre(&genre);
    if let Some(existing) = index.genres.iter().find(|entry| entry.id == genre_id) {
        next.source_count = existing.source_count;
        next.accepted_knowledge_count = existing.accepted_knowledge_count;
        next.candidate_knowledge_count = existing.candidate_knowledge_count;
        next.chat_thread_count = existing.chat_thread_count;
    }
    if let Some(position) = index.genres.iter().position(|entry| entry.id == genre_id) {
        index.genres[position] = next;
    } else {
        index.genres.push(next);
    }
    save_index(&index).await?;
    emit_genre_updated(genre_id);
    Ok(genre)
}

pub async fn remove(genre_id: &str) -> Result<(), JsValue> {
    genre_store::remove_genre(genre_id).await?;
    let mut index = load_index().await?;
    index.genres.retain(|entry| entry.id != genre_id);
    save_index(&index).await?;
    emit_genre_updated(genre_id);
    Ok(())
}

pub async fn rebuild_counts(genre_id: &str) -> Result<(), JsValue> {
    let mut genre = load(genre_id).await?;
    let mut source_count = 0usize;
    let mut accepted_knowledge_count = 0usize;
    let mut candidate_knowledge_count = 0usize;
    let mut chat_thread_count = 0usize;

    if let Some(text) = genre_store::read_text(genre_id, "sources/index.json").await? {
        source_count = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|value| value.get("sources")?.as_array().map(Vec::len))
            .unwrap_or(0);
    }
    if let Some(text) = genre_store::read_text(genre_id, "knowledge/current.json").await? {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(rev) = value.get("revision").and_then(|r| r.as_u64()) {
                let rev = rev as u32;
                if genre.revision != rev {
                    genre.revision = rev;
                    genre.updated_at = now();
                    write_json(genre_id, "genre.json", &genre).await?;
                }
            }
            accepted_knowledge_count = value
                .get("items")
                .and_then(|items| items.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter(|item| {
                            item.get("status").and_then(|status| status.as_str()) == Some("active")
                        })
                        .count()
                })
                .unwrap_or(0);
            candidate_knowledge_count = value
                .get("candidates")
                .and_then(|items| items.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter(|item| {
                            item.get("status").and_then(|status| status.as_str()) == Some("pending")
                        })
                        .count()
                })
                .unwrap_or(0);
        }
    }
    if let Some(text) = genre_store::read_text(genre_id, "chats/index.json").await? {
        chat_thread_count = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|value| {
                Some(
                    value
                        .get("threads")?
                        .as_array()?
                        .iter()
                        .filter(|t| t.get("status").and_then(|s| s.as_str()) != Some("archived"))
                        .count(),
                )
            })
            .unwrap_or(0);
    }

    let mut entry = GenreIndexEntry::from_genre(&genre);
    entry.source_count = source_count;
    entry.accepted_knowledge_count = accepted_knowledge_count;
    entry.candidate_knowledge_count = candidate_knowledge_count;
    entry.chat_thread_count = chat_thread_count;

    let mut index = load_index().await?;
    if let Some(position) = index.genres.iter().position(|item| item.id == genre_id) {
        index.genres[position] = entry;
    } else {
        index.genres.push(entry);
    }
    save_index(&index).await?;
    emit_genre_updated(genre_id);
    Ok(())
}

async fn write_json<T: serde::Serialize>(
    genre_id: &str,
    path: &str,
    value: &T,
) -> Result<(), JsValue> {
    let text = serde_json::to_string_pretty(value).map_err(json_error)?;
    genre_store::write_text(genre_id, path, &text).await
}

async fn write_value(genre_id: &str, path: &str, value: serde_json::Value) -> Result<(), JsValue> {
    write_json(genre_id, path, &value).await
}
