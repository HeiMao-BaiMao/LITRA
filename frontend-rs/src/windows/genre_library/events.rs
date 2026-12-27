use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use js_sys::Reflect;
use serde::Serialize;
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Document, Element, Event, HtmlInputElement, HtmlSelectElement, HtmlTextAreaElement,
};

use crate::{
    data::genres::{
        analyzer::{self, AnalyzeOptions},
        knowledge,
        models::{GenreUpdate, SourceCreateOptions},
        repository, sources,
    },
    runtime::{ai, invoke, tauri},
};

use super::{
    load_latest_analysis_for_source, refresh_current, refresh_list, report_error, select, State,
    Tab,
};

pub fn bind(document: &Document, state: Rc<RefCell<State>>) -> Result<(), JsValue> {
    bind_click(document, Rc::clone(&state))?;
    bind_change(document, state)
}

pub async fn listen_sync(document: Document, state: Rc<RefCell<State>>) -> Result<(), JsValue> {
    let sync_document = document.clone();
    let sync_state = Rc::clone(&state);
    tauri::listen(
        "genre-chat-sync",
        Closure::wrap(Box::new(move |_payload: JsValue| {
            let document = sync_document.clone();
            let state = Rc::clone(&sync_state);
            spawn_local(async move {
                if let Err(error) = refresh_current(&document, &state).await {
                    report_error(error);
                }
            });
        }) as Box<dyn FnMut(JsValue)>),
    )
    .await?;
    let selected_document = document;
    tauri::listen(
        "genre-selected",
        Closure::wrap(Box::new(move |payload: JsValue| {
            let Ok(id) = Reflect::get(&payload, &"genreId".into()) else {
                return;
            };
            let Some(id) = id.as_string() else {
                return;
            };
            let document = selected_document.clone();
            let state = Rc::clone(&state);
            spawn_local(async move {
                if let Err(error) = select(&document, &state, id).await {
                    report_error(error);
                }
            });
        }) as Box<dyn FnMut(JsValue)>),
    )
    .await
}

fn bind_click(document: &Document, state: Rc<RefCell<State>>) -> Result<(), JsValue> {
    let document_for_event = document.clone();
    let handler = Closure::wrap(Box::new(move |event: Event| {
        let Some(target) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
        else {
            return;
        };
        let Ok(Some(action_target)) = target.closest("[data-action]") else {
            return;
        };
        let Some(action) = action_target.get_attribute("data-action") else {
            return;
        };
        let id = action_target.get_attribute("data-id");
        let document = document_for_event.clone();
        let state = Rc::clone(&state);
        spawn_local(async move {
            let result = handle_action(&document, &state, &action, id, &action_target).await;
            if let Err(error) = result {
                report_error(error);
            }
        });
    }) as Box<dyn FnMut(Event)>);
    document.add_event_listener_with_callback("click", handler.as_ref().unchecked_ref())?;
    handler.forget();
    Ok(())
}

async fn handle_action(
    document: &Document,
    state: &Rc<RefCell<State>>,
    action: &str,
    id: Option<String>,
    element: &Element,
) -> Result<(), JsValue> {
    match action {
        "toggle-sidebar" => {
            if let Some(sidebar) = document.get_element_by_id("sidebar") {
                let open = !sidebar.class_list().contains("open");
                sidebar.class_list().toggle_with_force("open", open)?;
            }
        }
        "new-genre" => {
            if let Some(name) = prompt("新しいジャンル名を入力してください", None) {
                let genre = repository::create(name.trim()).await?;
                refresh_list(document, state).await?;
                select(document, state, genre.id).await?;
                // 作成直後はすぐ文章を貼り付けられるよう資料タブを開く
                state.borrow_mut().current_tab = Tab::Sources;
                state.borrow_mut().show_import_form = true;
                super::render::all(document, &state.borrow())?;
            }
        }
        "select" => {
            if let Some(id) = id {
                select(document, state, id).await?;
            }
        }
        "rename" => {
            if let Some(id) = id {
                let old = state
                    .borrow()
                    .genres
                    .iter()
                    .find(|item| item.id == id)
                    .map(|item| item.name.clone())
                    .unwrap_or_default();
                if let Some(name) = prompt("ジャンル名を変更", Some(&old)) {
                    repository::update(
                        &id,
                        GenreUpdate {
                            name: Some(name.trim().into()),
                            ..Default::default()
                        },
                    )
                    .await?;
                    refresh_current(document, state).await?;
                }
            }
        }
        "delete" => {
            if let Some(id) = id {
                if confirm("このジャンルと関連する資料・知識をすべて削除しますか？")
                {
                    repository::remove(&id).await?;
                    {
                        let mut current = state.borrow_mut();
                        current.current_genre_id = None;
                        current.genre = None;
                        current.sources.clear();
                        current.knowledge = None;
                        current.blueprint = None;
                        current.latest_analysis = None;
                    }
                    refresh_list(document, state).await?;
                }
            }
        }
        "tab-overview" => set_tab(document, state, Tab::Overview)?,
        "tab-sources" => set_tab(document, state, Tab::Sources)?,
        "tab-analysis" => set_tab(document, state, Tab::Analysis)?,
        "tab-knowledge" => set_tab(document, state, Tab::Knowledge)?,
        "import-source" => {
            if state.borrow().current_genre_id.is_some() {
                let mut current = state.borrow_mut();
                current.current_tab = Tab::Sources;
                current.show_import_form = true;
                super::render::all(document, &current)?;
            }
        }
        "cancel-import-source" => {
            state.borrow_mut().show_import_form = false;
            super::render::all(document, &state.borrow())?;
        }
        "save-imported-source" => {
            let _ = save_source_from_form(document, state).await?;
        }
        "save-and-analyze-source" => {
            if let Some(source_id) = save_source_from_form(document, state).await? {
                state.borrow_mut().current_source_id = Some(source_id.clone());
                state.borrow_mut().current_tab = Tab::Analysis;
                super::render::all(document, &state.borrow())?;
                run_single_analysis_and_blueprint(document, state, Some(source_id), true).await?;
            }
        }
        "choose-source" => {
            if let Some(source_id) = id {
                let (genre_id, source_list) = {
                    let current = state.borrow();
                    (current.current_genre_id.clone(), current.sources.clone())
                };
                let latest = if let Some(gid) = genre_id.as_deref() {
                    load_latest_analysis_for_source(gid, &source_list, Some(&source_id)).await
                } else {
                    None
                };
                let mut current = state.borrow_mut();
                current.current_source_id = Some(source_id);
                current.latest_analysis = latest;
                current.current_tab = Tab::Analysis;
                super::render::all(document, &current)?;
            }
        }
        "view-source" => {
            let genre_id = { state.borrow().current_genre_id.clone() };
            if let (Some(genre_id), Some(source_id)) = (genre_id, id) {
                let source = sources::load(&genre_id, &source_id).await?;
                alert(&format!(
                    "{}（{} / {}セグメント / {}文字）\n\n{}",
                    source.metadata.title,
                    source.metadata.source_role,
                    source.segments.len(),
                    source.metadata.character_count,
                    source.content.chars().take(2000).collect::<String>()
                ));
            }
        }
        "delete-source" => {
            let genre_id = { state.borrow().current_genre_id.clone() };
            if let (Some(genre_id), Some(source_id)) = (genre_id, id) {
                if confirm("この資料を削除しますか？") {
                    sources::remove(&genre_id, &source_id).await?;
                    refresh_current(document, state).await?;
                }
            }
        }
        "create-knowledge" => create_knowledge(document, state).await?,
        "edit-knowledge" => {
            if let Some(id) = id {
                edit_knowledge(document, state, &id).await?;
            }
        }
        "toggle-knowledge" => {
            let genre_id = { state.borrow().current_genre_id.clone() };
            let status = element.get_attribute("data-status");
            if let (Some(genre_id), Some(id), Some(status)) = (genre_id, id, status) {
                knowledge::set_item_status(&genre_id, &id, &status).await?;
                refresh_current(document, state).await?;
            }
        }
        "delete-knowledge" => {
            let genre_id = { state.borrow().current_genre_id.clone() };
            if let (Some(genre_id), Some(id)) = (genre_id, id) {
                if confirm("この知識を削除しますか？") {
                    knowledge::remove_item(&genre_id, &id).await?;
                    refresh_current(document, state).await?;
                }
            }
        }
        "accept-candidate" | "hold-candidate" | "reject-candidate" => {
            let genre_id = { state.borrow().current_genre_id.clone() };
            if let (Some(genre_id), Some(id)) = (genre_id, id) {
                let status = match action {
                    "accept-candidate" => "accepted",
                    "hold-candidate" => "on_hold",
                    _ => "rejected",
                };
                knowledge::set_candidate_status(&genre_id, &id, status).await?;
                refresh_current(document, state).await?;
            }
        }
        "accept-high-confidence" => {
            let genre_id = { state.borrow().current_genre_id.clone() };
            if let Some(genre_id) = genre_id {
                let accepted = knowledge::accept_high_confidence_candidates(&genre_id, 0.75).await?;
                refresh_current(document, state).await?;
                set_status(
                    document,
                    &format!("確信度 75% 以上の知識候補を {accepted} 件採用しました。"),
                );
            }
        }
        "open-chat" => open_chat(state).await?,
        "cancel-analysis" => {
            let cancel_cell = state.borrow().analysis_cancel.clone();
            cancel_cell.set(true);
            ai::cancel_active();
            state.borrow_mut().is_analyzing = false;
            set_status(document, "分析を停止しました。");
            super::render::all(document, &state.borrow())?;
        }
        "analyze-source" => {
            run_single_analysis_and_blueprint(document, state, id, false).await?;
        }
        "synthesize-blueprint" => {
            run_blueprint_only(document, state).await?;
        }
        "build-blueprint-all" => {
            run_batch_analysis_and_blueprint(document, state).await?;
        }
        _ => {}
    }
    Ok(())
}

fn begin_analysis_guard(
    document: &Document,
    state: &Rc<RefCell<State>>,
) -> Result<Option<(String, String, Rc<Cell<bool>>)>, JsValue> {
    let mut current = state.borrow_mut();
    if current.is_analyzing {
        return Ok(None);
    }
    let Some(genre_id) = current.current_genre_id.clone() else {
        return Ok(None);
    };
    let genre_name = current
        .genre
        .as_ref()
        .map(|g| g.name.clone())
        .unwrap_or_default();
    let cancel = Rc::new(Cell::new(false));
    current.is_analyzing = true;
    current.analysis_cancel = Rc::clone(&cancel);
    super::render::all(document, &current)?;
    Ok(Some((genre_id, genre_name, cancel)))
}

async fn finish_analysis_guard(document: &Document, state: &Rc<RefCell<State>>) -> Result<(), JsValue> {
    state.borrow_mut().is_analyzing = false;
    refresh_current(document, state).await
}

async fn run_single_analysis_and_blueprint(
    document: &Document,
    state: &Rc<RefCell<State>>,
    explicit_source_id: Option<String>,
    also_synthesize_blueprint: bool,
) -> Result<(), JsValue> {
    let source_id = explicit_source_id.or_else(|| {
        let current = state.borrow();
        current
            .current_source_id
            .clone()
            .or_else(|| current.sources.first().map(|s| s.id.clone()))
    });
    let Some(source_id) = source_id else {
        return Ok(());
    };
    let Some((genre_id, genre_name, cancel)) = begin_analysis_guard(document, state)? else {
        return Ok(());
    };

    set_status(document, "資料を3段階構造分析＋文体指紋計測中…");
    let mut on_progress = |completed: usize, total: usize, failed: usize| {
        let label = if failed > 0 {
            format!("セグメント分析中 ({completed}/{total}, 失敗 {failed})…")
        } else {
            format!("セグメント分析中 ({completed}/{total})…")
        };
        set_status(document, &label);
    };

    let res = analyzer::analyze(&genre_id, &source_id, &genre_name, &mut on_progress, &cancel).await;
    match res {
        Ok(mut count) => {
            if also_synthesize_blueprint && !cancel.get() {
                set_status(document, "全分析済み資料からジャンル設計図（Blueprint）を統合中…");
                if let Ok((_, bp_added)) = analyzer::synthesize_blueprint(
                    &genre_id,
                    true,
                    AnalyzeOptions::default(),
                    &cancel,
                )
                .await
                {
                    count += bp_added;
                }
            }
            finish_analysis_guard(document, state).await?;
            set_status(
                document,
                &format!("分析完了: 新規知識候補 {count} 件（「知識」タブで確認・採用できます）"),
            );
            Ok(())
        }
        Err(err) => {
            let _ = finish_analysis_guard(document, state).await;
            Err(err)
        }
    }
}

async fn run_blueprint_only(
    document: &Document,
    state: &Rc<RefCell<State>>,
) -> Result<(), JsValue> {
    let Some((genre_id, _, cancel)) = begin_analysis_guard(document, state)? else {
        return Ok(());
    };
    set_status(document, "分析済み資料と採用済み知識からジャンル設計図（Blueprint）を統合中…");
    let res =
        analyzer::synthesize_blueprint(&genre_id, true, AnalyzeOptions::default(), &cancel).await;
    let _ = finish_analysis_guard(document, state).await;
    let (_, added) = res?;
    set_status(
        document,
        &format!("ジャンル設計図を更新しました（横断候補 {added} 件追加）。"),
    );
    Ok(())
}

async fn run_batch_analysis_and_blueprint(
    document: &Document,
    state: &Rc<RefCell<State>>,
) -> Result<(), JsValue> {
    let Some((genre_id, _, cancel)) = begin_analysis_guard(document, state)? else {
        return Ok(());
    };
    state.borrow_mut().current_tab = Tab::Analysis;
    super::render::all(document, &state.borrow())?;

    let mut on_stage = |stage: &str| set_status(document, stage);
    let res = analyzer::build_genre_from_texts(
        &genre_id,
        Vec::new(),
        true,
        AnalyzeOptions::default(),
        &mut on_stage,
        &cancel,
    )
    .await;
    let _ = finish_analysis_guard(document, state).await;
    let report = res?;
    set_status(
        document,
        &format!(
            "一括分析・設計図統合が完了しました（分析資料 {} 件 / 新規候補 {} 件）。",
            report.analyzed_sources, report.total_candidates_added
        ),
    );
    Ok(())
}

fn bind_change(document: &Document, state: Rc<RefCell<State>>) -> Result<(), JsValue> {
    let document_for_event = document.clone();
    let handler = Closure::wrap(Box::new(move |event: Event| {
        let Some(element) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
        else {
            return;
        };

        // 1. ローカルテキストファイル (.txt / .md) 選択時の自動読み込み
        if element.id() == "source-file-input" {
            if let Ok(input) = element.clone().dyn_into::<HtmlInputElement>() {
                if let Some(file) = input.files().and_then(|files| files.get(0)) {
                    let file_name = file.name();
                    let doc = document_for_event.clone();
                    spawn_local(async move {
                        if let Ok(text_val) = JsFuture::from(file.text()).await {
                            if let Some(text) = text_val.as_string() {
                                if let Some(area) = doc
                                    .get_element_by_id("import-source-content")
                                    .and_then(|e| e.dyn_into::<HtmlTextAreaElement>().ok())
                                {
                                    area.set_value(&text);
                                }
                                if let Some(title_el) = doc
                                    .get_element_by_id("import-source-title")
                                    .and_then(|e| e.dyn_into::<HtmlInputElement>().ok())
                                {
                                    if title_el.value().trim().is_empty() {
                                        let stem = file_name
                                            .rsplit_once('.')
                                            .map(|(s, _)| s)
                                            .unwrap_or(&file_name);
                                        title_el.set_value(stem);
                                    }
                                }
                            }
                        }
                    });
                }
            }
            return;
        }

        // 2. 分析タブの資料切り替えドロップダウン
        if element.id() == "analysis-source-select" {
            if let Ok(sel) = element.clone().dyn_into::<HtmlSelectElement>() {
                let source_id = sel.value();
                let doc = document_for_event.clone();
                let st = Rc::clone(&state);
                spawn_local(async move {
                    let (genre_id, source_list) = {
                        let cur = st.borrow();
                        (cur.current_genre_id.clone(), cur.sources.clone())
                    };
                    let latest = if let Some(gid) = genre_id.as_deref() {
                        load_latest_analysis_for_source(gid, &source_list, Some(&source_id)).await
                    } else {
                        None
                    };
                    let mut cur = st.borrow_mut();
                    cur.current_source_id = Some(source_id);
                    cur.latest_analysis = latest;
                    let _ = super::render::all(&doc, &cur);
                });
            }
            return;
        }

        // 3. 役割選択に応じた好み（手本 / 回避）の連動初期値
        if element.id() == "import-source-role" {
            if let Ok(role_sel) = element.clone().dyn_into::<HtmlSelectElement>() {
                if let Some(pref_sel) = document_for_event
                    .get_element_by_id("import-source-preference")
                    .and_then(|e| e.dyn_into::<HtmlSelectElement>().ok())
                {
                    match role_sel.value().as_str() {
                        "counter_example" => pref_sel.set_value("avoid"),
                        "primary_example" => pref_sel.set_value("emulate"),
                        "reference" => pref_sel.set_value("neutral"),
                        _ => {}
                    }
                }
            }
            return;
        }

        let Some(field) = element.get_attribute("data-genre-field") else {
            return;
        };
        let value = element
            .clone()
            .dyn_into::<HtmlInputElement>()
            .map(|item| item.value())
            .or_else(|_| {
                element
                    .dyn_into::<HtmlTextAreaElement>()
                    .map(|item| item.value())
            })
            .unwrap_or_default();
        let Some(genre_id) = state.borrow().current_genre_id.clone() else {
            return;
        };
        let mut update = GenreUpdate::default();
        match field.as_str() {
            "name" => update.name = Some(value),
            "aliases" => update.aliases = Some(split(&value)),
            "description" => update.description = Some(value),
            "userDefinition" => update.user_definition = Some(value),
            "notes" => update.notes = Some(value),
            "tags" => update.tags = Some(split(&value)),
            _ => return,
        }
        let document = document_for_event.clone();
        let state = Rc::clone(&state);
        spawn_local(async move {
            match repository::update(&genre_id, update).await {
                Ok(_) => {
                    if let Err(error) = refresh_current(&document, &state).await {
                        report_error(error);
                    }
                }
                Err(error) => report_error(error),
            }
        });
    }) as Box<dyn FnMut(Event)>);
    document.add_event_listener_with_callback("change", handler.as_ref().unchecked_ref())?;
    handler.forget();
    Ok(())
}

fn set_tab(document: &Document, state: &Rc<RefCell<State>>, tab: Tab) -> Result<(), JsValue> {
    state.borrow_mut().current_tab = tab;
    super::render::all(document, &state.borrow())
}

fn input_value(document: &Document, id: &str) -> String {
    document
        .get_element_by_id(id)
        .and_then(|el| {
            el.clone()
                .dyn_into::<HtmlInputElement>()
                .map(|i| i.value())
                .or_else(|_| {
                    el.clone()
                        .dyn_into::<HtmlTextAreaElement>()
                        .map(|t| t.value())
                })
                .or_else(|_| el.dyn_into::<HtmlSelectElement>().map(|s| s.value()))
                .ok()
        })
        .unwrap_or_default()
}

async fn save_source_from_form(
    document: &Document,
    state: &Rc<RefCell<State>>,
) -> Result<Option<String>, JsValue> {
    let Some(genre_id) = state.borrow().current_genre_id.clone() else {
        return Ok(None);
    };
    let title = input_value(document, "import-source-title");
    let content = input_value(document, "import-source-content");
    if content.trim().is_empty() {
        alert("資料の本文を入力するか、テキストファイルを選択してください。");
        return Ok(None);
    }
    let effective_title = if title.trim().is_empty() {
        content
            .lines()
            .find(|l| !l.trim().is_empty())
            .map(|l| l.trim().trim_start_matches('#').trim().chars().take(40).collect())
            .unwrap_or_else(|| "参考資料".into())
    } else {
        title.trim().to_owned()
    };
    let opts = SourceCreateOptions {
        author: input_value(document, "import-source-author"),
        source_role: Some(input_value(document, "import-source-role")),
        preference: Some(input_value(document, "import-source-preference")),
        source_type: Some(input_value(document, "import-source-type")),
        source_note: input_value(document, "import-source-note"),
        user_interpretation: String::new(),
    };
    let created = sources::create_with_options(&genre_id, &effective_title, &content, opts).await?;
    let source_id = created.metadata.id;
    state.borrow_mut().show_import_form = false;
    state.borrow_mut().current_source_id = Some(source_id.clone());
    refresh_current(document, state).await?;
    set_status(
        document,
        &format!(
            "資料「{}」を登録しました（{}セグメント）。",
            created.metadata.title, created.metadata.segment_count
        ),
    );
    Ok(Some(source_id))
}

async fn create_knowledge(document: &Document, state: &Rc<RefCell<State>>) -> Result<(), JsValue> {
    let Some(genre_id) = state.borrow().current_genre_id.clone() else {
        return Ok(());
    };
    let Some(title) = prompt("知識のタイトル", None) else {
        return Ok(());
    };
    let Some(statement) = prompt("知識の内容（執筆・査読で守るべき原則）", None) else {
        return Ok(());
    };
    knowledge::create_item(&genre_id, title, statement).await?;
    refresh_current(document, state).await
}

async fn edit_knowledge(
    document: &Document,
    state: &Rc<RefCell<State>>,
    item_id: &str,
) -> Result<(), JsValue> {
    let current = state.borrow();
    let Some(genre_id) = current.current_genre_id.clone() else {
        return Ok(());
    };
    let Some(item) = current
        .knowledge
        .as_ref()
        .and_then(|doc| doc.items.iter().find(|item| item.id == item_id))
        .cloned()
    else {
        return Ok(());
    };
    drop(current);
    let Some(title) = prompt("知識のタイトル", Some(&item.title)) else {
        return Ok(());
    };
    let Some(statement) = prompt("知識の内容", Some(&item.statement)) else {
        return Ok(());
    };
    knowledge::update_item(&genre_id, item_id, title, statement).await?;
    refresh_current(document, state).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenChatArgs<'a> {
    genre_id: &'a str,
}
async fn open_chat(state: &Rc<RefCell<State>>) -> Result<(), JsValue> {
    let Some(id) = state.borrow().current_genre_id.clone() else {
        return Ok(());
    };
    invoke::invoke::<_, ()>("open_genre_chat_window", &OpenChatArgs { genre_id: &id }).await
}

fn set_status(document: &Document, text: &str) {
    if let Some(status) = document.get_element_by_id("analysis-status") {
        status.set_text_content(Some(text));
    }
}

fn prompt(message: &str, default: Option<&str>) -> Option<String> {
    let window = web_sys::window()?;
    let value = match default {
        Some(value) => window
            .prompt_with_message_and_default(message, value)
            .ok()?,
        None => window.prompt_with_message(message).ok()?,
    }?;
    (!value.trim().is_empty()).then_some(value)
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
fn split(value: &str) -> Vec<String> {
    value
        .split(['、', ','])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}
