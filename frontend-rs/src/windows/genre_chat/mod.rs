mod events;
mod render;
mod tools;

use std::{cell::RefCell, rc::Rc};

use serde_json::{json, Value};
use wasm_bindgen::prelude::*;
use web_sys::Document;

use crate::{
    ai::prompt_data,
    data::genres::{
        attachments,
        chat::{self, Message, Thread},
        knowledge,
        models::Genre,
        repository,
    },
    runtime::{ai, tauri},
};

const MAX_HISTORY_MESSAGES: usize = 24;
const ATTACHED_INLINE_PREVIEW_CHARS: usize = 1_600;

#[wasm_bindgen(
    inline_js = r#"export function genreIdFromLocation(){return new URLSearchParams(location.search).get('genreId') || '';}"#
)]
extern "C" {
    #[wasm_bindgen(js_name = genreIdFromLocation)]
    fn genre_id_from_location() -> String;
}

#[derive(Default)]
struct State {
    genre_id: Option<String>,
    genre: Option<Genre>,
    threads: Vec<Thread>,
    current_thread_id: Option<String>,
    messages: Vec<Message>,
    /// ストリーミング中の再描画をフレーム単位にまとめるための状態。
    render_scheduled: bool,
    is_streaming: bool,
    chat_in_flight: bool,
    catalog: Vec<ai::CatalogProvider>,
    selected_provider: Option<String>,
    selected_model: Option<String>,
}

pub async fn mount(document: &Document) -> Result<(), JsValue> {
    tauri::listen_dpi_zoom();
    let state = Rc::new(RefCell::new(State::default()));
    events::bind(document, Rc::clone(&state))?;
    events::listen(document.clone(), Rc::clone(&state)).await?;
    bind_resizer(document)?;
    let catalog = ai::catalog().await.unwrap_or_default();
    state.borrow_mut().catalog = catalog;
    if let Ok((provider, model)) = ai::selection("chat").await {
        let mut current = state.borrow_mut();
        current.selected_provider = Some(provider);
        current.selected_model = Some(model);
    }
    let genre_id = genre_id_from_location();
    if !genre_id.is_empty() {
        load_genre(document, &state, genre_id).await?;
    }
    Ok(())
}

fn bind_resizer(document: &Document) -> Result<(), JsValue> {
    use crate::data::layout_store;
    use crate::ui::resizable::{
        apply_stored_ratio, create_vertical_resizer, ResizerConfig, ResizerPosition,
    };
    use wasm_bindgen::JsCast;

    let Some(el) = document
        .get_element_by_id("genre-chat-app")
        .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        return Ok(());
    };
    apply_stored_ratio(
        el.clone(),
        "--genre-chat-sidebar-width",
        layout_store::PANEL_GENRE_CHAT_SIDEBAR,
        0.22,
    );
    let _ = create_vertical_resizer(
        document,
        ResizerConfig::new(
            el,
            "--genre-chat-sidebar-width",
            ResizerPosition::Left,
            layout_store::PANEL_GENRE_CHAT_SIDEBAR,
        ),
    )?;
    Ok(())
}

async fn load_genre(
    document: &Document,
    state: &Rc<RefCell<State>>,
    genre_id: String,
) -> Result<(), JsValue> {
    let genre = repository::load(&genre_id).await?;
    let threads = chat::list(&genre_id).await?;
    let current_id = state
        .borrow()
        .current_thread_id
        .clone()
        .filter(|id| threads.iter().any(|thread| &thread.id == id))
        .or_else(|| threads.first().map(|thread| thread.id.clone()));
    let messages = match current_id.as_deref() {
        Some(id) => chat::load(&genre_id, id).await?.messages,
        None => Vec::new(),
    };
    let mut current = state.borrow_mut();
    current.genre_id = Some(genre_id);
    current.genre = Some(genre);
    current.threads = threads;
    current.current_thread_id = current_id;
    current.messages = messages;
    render::all(document, &current)
}

async fn refresh(document: &Document, state: &Rc<RefCell<State>>) -> Result<(), JsValue> {
    let Some(genre_id) = state.borrow().genre_id.clone() else {
        return Ok(());
    };
    load_genre(document, state, genre_id).await
}

const LENGTH_CONTINUATION_PROMPT: &str =
    "前の応答は出力上限で途中で切れています。すでに書いた内容を繰り返さず、直前の文から自然に続きを書いてください。前置き、見出し、注釈は不要です。";
const MAX_LENGTH_CONTINUATIONS: usize = 2;

fn is_length_finish(reason: Option<&str>) -> bool {
    reason.is_some_and(|r| {
        matches!(
            r.trim().to_ascii_lowercase().as_str(),
            "length" | "max_tokens" | "max_output_tokens"
        )
    })
}

/// Build structured `[{"role": "user"|"assistant", "content": ...}]` messages from thread history.
/// Long/novel user messages that were auto-saved as attachments are compacted with `<reference_data>`
/// preview + exact `(messageId, attachmentId)` pointers so multi-turn conversations never overflow
/// context while preserving 1-call full-text access via `registerGenreSource` / `readGenreChatAttachment`.
fn collect_genre_chat_messages(messages: &[Message]) -> Vec<Value> {
    messages
        .iter()
        .filter(|m| !m.content.trim().is_empty() && matches!(m.role.as_str(), "user" | "assistant"))
        .rev()
        .take(MAX_HISTORY_MESSAGES)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|message| {
            if message.role == "user"
                && !message.attachments.is_empty()
                && message.content.chars().count() > 2_400
            {
                let att = &message.attachments[0];
                let att_id = att.get("id").and_then(Value::as_str).unwrap_or_default();
                let att_type = att
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("long_text");
                let total_chars = message.content.chars().count();
                let preview =
                    attachments::extract_preview(&message.content, ATTACHED_INLINE_PREVIEW_CHARS);
                let framed = prompt_data::format_reference_data("attached_user_text_preview", &preview);
                json!({
                    "role": "user",
                    "content": format!(
                        "【長文添付メッセージ: messageId={mid}, attachmentId={att_id}, 種別={att_type}, 全{total_chars}文字】\n全文をジャンル資料として登録する場合は `registerGenreSource(title, fromMessageId=\"{mid}\", attachmentId=\"{att_id}\")`、全文を読む場合は `readGenreChatAttachment(messageId=\"{mid}\", attachmentId=\"{att_id}\")` を呼び出してください。\n\n{framed}",
                        mid = message.id
                    ),
                })
            } else {
                json!({
                    "role": message.role,
                    "content": message.content,
                })
            }
        })
        .collect()
}

async fn send(
    document: &Document,
    state: &Rc<RefCell<State>>,
    content: String,
    cancellation_epoch: u64,
) -> Result<(), JsValue> {
    ai::ensure_not_cancelled(cancellation_epoch)?;
    let (genre_id, genre) = {
        let current = state.borrow();
        (current.genre_id.clone(), current.genre.clone())
    };
    let (Some(genre_id), Some(genre)) = (genre_id, genre) else {
        return Err(JsValue::from_str("ジャンルが選択されていません。"));
    };
    let current_thread_id = { state.borrow().current_thread_id.clone() };
    let thread_id = if let Some(id) = current_thread_id {
        id
    } else {
        let thread = chat::create(&genre_id, &content.chars().take(30).collect::<String>()).await?;
        state.borrow_mut().current_thread_id = Some(thread.id.clone());
        thread.id
    };
    let auto_attachment_type = if attachments::detect_novel_text(&content) {
        Some("novel_text")
    } else if attachments::detect_long_text(&content) {
        Some("long_text")
    } else {
        None
    };

    let mut document_data =
        chat::append(&genre_id, &thread_id, "user", content, None, None, None).await?;

    if let Some(att_type) = auto_attachment_type {
        if let Some(user_msg) = document_data.messages.last() {
            let message_id = user_msg.id.clone();
            let preview = attachments::extract_preview(&user_msg.content, 500);
            let name: String = preview.chars().take(30).collect();
            let name = format!("{name}…");
            if let Ok(attachment) = attachments::save(
                &genre_id,
                &thread_id,
                &message_id,
                &name,
                att_type,
                &user_msg.content,
            )
            .await
            {
                let attachment_value = serde_json::to_value(&attachment).unwrap_or_default();
                let _ = chat::set_message_attachments(
                    &genre_id,
                    &thread_id,
                    &message_id,
                    vec![attachment_value],
                )
                .await;
                if let Ok(reloaded) = chat::load(&genre_id, &thread_id).await {
                    document_data = reloaded;
                }
            }
        }
    }

    {
        let mut current = state.borrow_mut();
        current.messages = document_data.messages.clone();
        current.is_streaming = true;
    }
    render::all(document, &state.borrow())?;

    let knowledge = knowledge::load(&genre_id).await?;
    let blueprint = repository::load_blueprint(&genre_id).await.ok().flatten();
    ai::ensure_not_cancelled(cancellation_epoch)?;

    let mut api_messages = collect_genre_chat_messages(&document_data.messages);
    let system = crate::data::genres::prompts::chat_system(&genre, &knowledge, blueprint.as_ref());
    let (provider, model) = {
        let current = state.borrow();
        (
            current.selected_provider.clone(),
            current.selected_model.clone(),
        )
    };

    let pending_index = {
        let mut current = state.borrow_mut();
        current.messages.push(Message {
            id: String::new(),
            thread_id: thread_id.clone(),
            role: "assistant".into(),
            content: String::new(),
            thinking: None,
            provider: None,
            model: None,
            finish_reason: None,
            attachments: Vec::new(),
            created_at: String::new(),
            extra: std::collections::BTreeMap::new(),
        });
        current.messages.len() - 1
    };
    render::all(document, &state.borrow())?;

    let mut continuation_count = 0;
    let mut accumulated_text = String::new();
    let mut accumulated_thinking = String::new();
    let mut final_provider = String::new();
    let mut final_model = String::new();

    let result: Result<(), JsValue> = loop {
        if continuation_count > 0 {
            if let Some(msg) = state.borrow_mut().messages.get_mut(pending_index) {
                msg.content.clear();
                msg.thinking = None;
            }
        }
        let generated = tools::run(
            document,
            state,
            &genre_id,
            &thread_id,
            system.clone(),
            api_messages.clone(),
            provider.as_deref(),
            model.as_deref(),
            pending_index,
            cancellation_epoch,
        )
        .await;
        match generated {
            Ok(ref gen)
                if is_length_finish(gen.finish_reason.as_deref())
                    && !gen.text.trim().is_empty()
                    && continuation_count < MAX_LENGTH_CONTINUATIONS =>
            {
                continuation_count += 1;
                accumulated_text.push_str(&gen.text);
                if let Some(msg) = state.borrow().messages.get(pending_index) {
                    if let Some(thinking) = &msg.thinking {
                        accumulated_thinking.push_str(thinking);
                    }
                }
                final_provider = gen.provider.clone();
                final_model = gen.model.clone();
                api_messages.push(json!({
                    "role": "assistant",
                    "content": gen.text,
                }));
                api_messages.push(json!({
                    "role": "user",
                    "content": LENGTH_CONTINUATION_PROMPT,
                }));
                continue;
            }
            Ok(gen) => {
                accumulated_text.push_str(&gen.text);
                if let Some(msg) = state.borrow().messages.get(pending_index) {
                    if let Some(thinking) = &msg.thinking {
                        if !accumulated_thinking.is_empty() {
                            accumulated_thinking.push('\n');
                        }
                        accumulated_thinking.push_str(thinking);
                    }
                }
                final_provider = gen.provider;
                final_model = gen.model;
                break Ok(());
            }
            Err(error) => break Err(error),
        }
    };

    state.borrow_mut().messages.pop();
    state.borrow_mut().is_streaming = false;

    result?;

    let thinking = if accumulated_thinking.trim().is_empty() {
        None
    } else {
        Some(accumulated_thinking)
    };
    let document_data = chat::append(
        &genre_id,
        &thread_id,
        "assistant",
        accumulated_text,
        thinking,
        Some(final_provider),
        Some(final_model),
    )
    .await?;
    state.borrow_mut().messages = document_data.messages;
    refresh(document, state).await?;
    let payload = js_sys::Object::new();
    tauri::emit("genre-chat-sync", &payload);
    Ok(())
}

fn report(error: JsValue) {
    if crate::runtime::ai::is_cancelled_error(&error) {
        return;
    }
    if let Some(window) = web_sys::window() {
        let _ = window.alert_with_message(&format!(
            "エラー: {}",
            error.as_string().unwrap_or_else(|| format!("{error:?}"))
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_finish_recognizes_all_provider_variants() {
        assert!(is_length_finish(Some("length")));
        assert!(is_length_finish(Some("MAX_TOKENS")));
        assert!(is_length_finish(Some("max_output_tokens")));
        assert!(!is_length_finish(Some("stop")));
        assert!(!is_length_finish(None));
    }

    #[test]
    fn attached_long_user_message_compacts_to_framed_preview_with_pointers() {
        let long_novel = "「潮の音が近いね」と灯子は言った。\n\n".repeat(160);
        let msg = Message {
            id: "msg-1".into(),
            thread_id: "th-1".into(),
            role: "user".into(),
            content: long_novel,
            thinking: None,
            provider: None,
            model: None,
            finish_reason: None,
            attachments: vec![json!({"id": "att-9", "type": "novel_text", "name": "サンプル"})],
            created_at: String::new(),
            extra: Default::default(),
        };
        let built = collect_genre_chat_messages(&[msg]);
        assert_eq!(built.len(), 1);
        let content = built[0]["content"].as_str().unwrap();
        assert!(content.contains("messageId=msg-1"));
        assert!(content.contains("attachmentId=att-9"));
        assert!(content.contains("<reference_data name=\"attached_user_text_preview\">"));
    }
}
