use std::{cell::RefCell, rc::Rc};

use js_sys::Reflect;
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Document, Element, Event, HtmlSelectElement, HtmlTextAreaElement};

use crate::{
    data::genres::{chat, sources},
    runtime::{ai, tauri},
};

use super::{load_genre, refresh, report, send, State};

pub fn bind(document: &Document, state: Rc<RefCell<State>>) -> Result<(), JsValue> {
    let click_document = document.clone();
    let click_state = Rc::clone(&state);
    let click = Closure::wrap(Box::new(move |event: Event| {
        let Some(target) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
        else {
            return;
        };
        let Ok(Some(target)) = target.closest("[data-action]") else {
            return;
        };
        let Some(action) = target.get_attribute("data-action") else {
            return;
        };
        let id = target.get_attribute("data-id");
        let document = click_document.clone();
        let state = Rc::clone(&click_state);
        spawn_local(async move {
            if let Err(error) = action_click(&document, &state, &action, id).await {
                report(error);
            }
        });
    }) as Box<dyn FnMut(Event)>);
    document.add_event_listener_with_callback("click", click.as_ref().unchecked_ref())?;
    click.forget();

    let form = document
        .get_element_by_id("chat-form")
        .ok_or_else(|| JsValue::from_str("chat form is missing"))?
        .dyn_into::<web_sys::HtmlFormElement>()
        .map_err(|_| JsValue::from_str("chat-form is not a form element"))?;
    let submit_document = document.clone();
    let submit_state = Rc::clone(&state);
    let submit = Closure::wrap(Box::new(move |event: Event| {
        event.prevent_default();
        let Some(input) = submit_document
            .get_element_by_id("chat-input")
            .and_then(|item| item.dyn_into::<HtmlTextAreaElement>().ok())
        else {
            return;
        };
        let content = input.value().trim().to_owned();
        if start_send(&submit_document, &submit_state, content) {
            input.set_value("");
            resize_chat_input(&input);
        }
    }) as Box<dyn FnMut(Event)>);
    form.add_event_listener_with_callback("submit", submit.as_ref().unchecked_ref())?;
    submit.forget();

    // キーボードショートカット: Ctrl+Enter で送信（ジャンルチャットは Ctrl+Enter 固定）
    if let Some(input) = document
        .get_element_by_id("chat-input")
        .and_then(|item| item.dyn_into::<HtmlTextAreaElement>().ok())
    {
        let form = form.clone();
        let on_keydown = Closure::wrap(Box::new(move |event: web_sys::KeyboardEvent| {
            if event.key() != "Enter" || event.is_composing() {
                return;
            }
            if !event.shift_key() && (event.ctrl_key() || event.meta_key()) {
                event.prevent_default();
                let _ = form.request_submit();
            }
        }) as Box<dyn FnMut(web_sys::KeyboardEvent)>);
        input.add_event_listener_with_callback("keydown", on_keydown.as_ref().unchecked_ref())?;
        on_keydown.forget();
    }

    // チャット入力欄の自動リサイズ
    if let Some(input) = document
        .get_element_by_id("chat-input")
        .and_then(|item| item.dyn_into::<HtmlTextAreaElement>().ok())
    {
        let input_for_resize = input.clone();
        let on_input = Closure::wrap(Box::new(move |_event: Event| {
            resize_chat_input(&input_for_resize);
        }) as Box<dyn FnMut(Event)>);
        input.add_event_listener_with_callback("input", on_input.as_ref().unchecked_ref())?;
        on_input.forget();
        resize_chat_input(&input);
    }

    let change_document = document.clone();
    let change_state = Rc::clone(&state);
    let change = Closure::wrap(Box::new(move |event: Event| {
        let Some(select) = event
            .target()
            .and_then(|target| target.dyn_into::<HtmlSelectElement>().ok())
        else {
            return;
        };
        if select.id() == "chat-provider" {
            let provider = select.value();
            let model = change_state
                .borrow()
                .catalog
                .iter()
                .find(|item| item.id == provider)
                .and_then(|item| item.models.first())
                .map(|item| item.id.clone());
            {
                let mut current = change_state.borrow_mut();
                current.selected_provider = Some(provider);
                current.selected_model = model;
            }
        } else if select.id() == "chat-model" {
            change_state.borrow_mut().selected_model = Some(select.value());
        } else {
            return;
        }
        let _ = super::render::all(&change_document, &change_state.borrow());
    }) as Box<dyn FnMut(Event)>);
    document.add_event_listener_with_callback("change", change.as_ref().unchecked_ref())?;
    change.forget();
    Ok(())
}

pub async fn listen(document: Document, state: Rc<RefCell<State>>) -> Result<(), JsValue> {
    let selected_document = document.clone();
    let selected_state = Rc::clone(&state);
    tauri::listen(
        "genre-selected",
        Closure::wrap(Box::new(move |payload: JsValue| {
            let Ok(value) = Reflect::get(&payload, &"genreId".into()) else {
                return;
            };
            let Some(id) = value.as_string() else {
                return;
            };
            let document = selected_document.clone();
            let state = Rc::clone(&selected_state);
            spawn_local(async move {
                if let Err(error) = load_genre(&document, &state, id).await {
                    report(error);
                }
            });
        }) as Box<dyn FnMut(JsValue)>),
    )
    .await?;

    let updated_document = document.clone();
    let updated_state = Rc::clone(&state);
    tauri::listen(
        "genre-updated",
        Closure::wrap(Box::new(move |payload: JsValue| {
            let current_id = updated_state.borrow().genre_id.clone();
            let target_id = Reflect::get(&payload, &"genreId".into())
                .ok()
                .and_then(|v| v.as_string());
            if current_id.is_some()
                && (target_id.is_none() || target_id == current_id)
                && !updated_state.borrow().chat_in_flight
            {
                let document = updated_document.clone();
                let state = Rc::clone(&updated_state);
                spawn_local(async move {
                    let _ = refresh(&document, &state).await;
                });
            }
        }) as Box<dyn FnMut(JsValue)>),
    )
    .await?;

    let send_document = document.clone();
    let send_state = Rc::clone(&state);
    tauri::listen(
        "genre-chat-send",
        Closure::wrap(Box::new(move |payload: JsValue| {
            let Ok(value) = Reflect::get(&payload, &"content".into()) else {
                return;
            };
            let Some(content) = value.as_string() else {
                return;
            };
            start_send(&send_document, &send_state, content);
        }) as Box<dyn FnMut(JsValue)>),
    )
    .await?;
    tauri::listen(
        "genre-chat-stop",
        Closure::wrap(Box::new(move |_payload: JsValue| {
            ai::cancel_active();
            state.borrow_mut().is_streaming = false;
            let _ = super::render::all(&document, &state.borrow());
        }) as Box<dyn FnMut(JsValue)>),
    )
    .await
}

async fn action_click(
    document: &Document,
    state: &Rc<RefCell<State>>,
    action: &str,
    id: Option<String>,
) -> Result<(), JsValue> {
    let genre_id = state.borrow().genre_id.clone();
    match action {
        "new-thread" => {
            if let Some(genre_id) = genre_id {
                let title = prompt("新しいスレッド名", "新規スレッド")
                    .unwrap_or_else(|| "新規スレッド".into());
                let thread = chat::create(&genre_id, &title).await?;
                state.borrow_mut().current_thread_id = Some(thread.id);
                refresh(document, state).await?;
            }
        }
        "select-thread" => {
            if let (Some(genre_id), Some(id)) = (genre_id, id) {
                let chat = chat::load(&genre_id, &id).await?;
                let mut current = state.borrow_mut();
                current.current_thread_id = Some(id);
                current.messages = chat.messages;
                super::render::all(document, &current)?;
            }
        }
        "rename-thread" => {
            if let (Some(genre_id), Some(id)) = (genre_id, id) {
                let old = state
                    .borrow()
                    .threads
                    .iter()
                    .find(|thread| thread.id == id)
                    .map(|thread| thread.title.clone())
                    .unwrap_or_default();
                if let Some(title) = prompt("スレッド名を変更", &old) {
                    chat::rename(&genre_id, &id, title).await?;
                    refresh(document, state).await?;
                }
            }
        }
        "archive-thread" => {
            if let (Some(genre_id), Some(id)) = (genre_id, id) {
                chat::archive(&genre_id, &id).await?;
                let is_current_thread =
                    { state.borrow().current_thread_id.as_deref() == Some(&id) };
                if is_current_thread {
                    state.borrow_mut().current_thread_id = None;
                }
                refresh(document, state).await?;
            }
        }
        "delete-thread" => {
            if let (Some(genre_id), Some(id)) = (genre_id, id) {
                if confirm("このスレッドを削除しますか？") {
                    chat::remove(&genre_id, &id).await?;
                    let is_current_thread =
                        { state.borrow().current_thread_id.as_deref() == Some(&id) };
                    if is_current_thread {
                        state.borrow_mut().current_thread_id = None;
                    }
                    refresh(document, state).await?;
                }
            }
        }
        "cancel" => {
            ai::cancel_active();
            state.borrow_mut().is_streaming = false;
            super::render::all(document, &state.borrow())?;
        }
        "register-source" => {
            if let Some(genre_id) = genre_id {
                let Some(input) = document
                    .get_element_by_id("chat-input")
                    .and_then(|item| item.dyn_into::<HtmlTextAreaElement>().ok())
                else {
                    return Ok(());
                };
                let content = input.value().trim().to_owned();
                if !content.is_empty() {
                    if let Some(title) = prompt("資料のタイトルを入力してください", "チャット資料")
                    {
                        let created = sources::create(&genre_id, &title, &content).await?;
                        input.set_value("");
                        resize_chat_input(&input);
                        tauri::emit("genre-chat-sync", &js_sys::Object::new());
                        alert(&format!(
                            "資料「{}」として登録しました（{}セグメント）。ジャンルライブラリの「分析」タブ、またはこのチャットで「今の資料を分析してジャンルを作って」と指示すると抽出できます。",
                            created.metadata.title,
                            created.metadata.segment_count
                        ));
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn resize_chat_input(input: &HtmlTextAreaElement) {
    let max_rows: u32 = 15;
    let window = web_sys::window().unwrap();
    if let Ok(Some(computed)) = window.get_computed_style(input) {
        let line_height: f64 = computed
            .get_property_value("line-height")
            .ok()
            .and_then(|v| v.trim_end_matches("px").parse().ok())
            .unwrap_or(24.0);
        let padding_top: f64 = computed
            .get_property_value("padding-top")
            .ok()
            .and_then(|v| v.trim_end_matches("px").parse().ok())
            .unwrap_or(0.0);
        let padding_bottom: f64 = computed
            .get_property_value("padding-bottom")
            .ok()
            .and_then(|v| v.trim_end_matches("px").parse().ok())
            .unwrap_or(0.0);
        let border_top: f64 = computed
            .get_property_value("border-top-width")
            .ok()
            .and_then(|v| v.trim_end_matches("px").parse().ok())
            .unwrap_or(0.0);
        let border_bottom: f64 = computed
            .get_property_value("border-bottom-width")
            .ok()
            .and_then(|v| v.trim_end_matches("px").parse().ok())
            .unwrap_or(0.0);
        let max_height = line_height * max_rows as f64
            + padding_top
            + padding_bottom
            + border_top
            + border_bottom;
        let style = input.style();
        let _ = style.set_property("height", "auto");
        let scroll_height = input.scroll_height() as f64;
        let target = scroll_height.min(max_height);
        let _ = style.set_property("height", &format!("{target}px"));
        let _ = style.set_property(
            "overflow-y",
            if scroll_height > max_height {
                "auto"
            } else {
                "hidden"
            },
        );
    }
}

fn prompt(message: &str, default: &str) -> Option<String> {
    let value = web_sys::window()?
        .prompt_with_message_and_default(message, default)
        .ok()??;
    (!value.trim().is_empty()).then(|| value.trim().to_owned())
}
fn confirm(message: &str) -> bool {
    web_sys::window()
        .and_then(|window| window.confirm_with_message(message).ok())
        .unwrap_or(false)
}
fn alert(message: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.alert_with_message(message);
    }
}

/// Both the form and cross-window event reserve a turn synchronously.
fn start_send(document: &Document, state: &Rc<RefCell<State>>, content: String) -> bool {
    {
        let mut current = state.borrow_mut();
        if !can_submit(&content, current.chat_in_flight) {
            return false;
        }
        current.chat_in_flight = true;
    }
    let cancellation_epoch = ai::cancellation_epoch();
    let document = document.clone();
    let state = Rc::clone(state);
    spawn_local(async move {
        if let Err(error) = send(&document, &state, content, cancellation_epoch).await {
            state.borrow_mut().is_streaming = false;
            let _ = super::render::all(&document, &state.borrow());
            report(error);
        }
        state.borrow_mut().chat_in_flight = false;
    });
    true
}

fn can_submit(content: &str, in_flight: bool) -> bool {
    !in_flight && !content.trim().is_empty()
}

#[cfg(test)]
mod submission_tests {
    use super::can_submit;
    #[test]
    fn rejects_empty_and_repeated_submissions_before_any_async_work() {
        assert!(!can_submit("", false));
        assert!(!can_submit(" \n\t", false));
        assert!(!can_submit("調べて", true));
        assert!(can_submit("調べて", false));
    }
}
