mod events;
mod render;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use serde_json::Value;
use wasm_bindgen::JsValue;
use web_sys::Document;

use crate::{
    data::{
        genre_store,
        genres::{
            knowledge,
            models::{Genre, GenreBlueprint, GenreIndexEntry, GenreSource, KnowledgeDocument},
            repository, sources,
        },
    },
    runtime::tauri,
};

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Overview,
    Sources,
    Analysis,
    Knowledge,
}

struct State {
    genres: Vec<GenreIndexEntry>,
    current_genre_id: Option<String>,
    current_source_id: Option<String>,
    current_tab: Tab,
    genre: Option<Genre>,
    sources: Vec<GenreSource>,
    knowledge: Option<KnowledgeDocument>,
    blueprint: Option<GenreBlueprint>,
    latest_analysis: Option<Value>,
    show_import_form: bool,
    is_analyzing: bool,
    analysis_cancel: Rc<Cell<bool>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            genres: Vec::new(),
            current_genre_id: None,
            current_source_id: None,
            current_tab: Tab::Overview,
            genre: None,
            sources: Vec::new(),
            knowledge: None,
            blueprint: None,
            latest_analysis: None,
            show_import_form: false,
            is_analyzing: false,
            analysis_cancel: Rc::new(Cell::new(false)),
        }
    }
}

pub async fn mount(document: &Document) -> Result<(), JsValue> {
    tauri::listen_dpi_zoom();
    let state = Rc::new(RefCell::new(State::default()));
    refresh_list(document, &state).await?;
    events::bind(document, Rc::clone(&state))?;
    events::listen_sync(document.clone(), Rc::clone(&state)).await?;
    bind_resizer(document)?;
    tauri::emit("genre-library-ready", &js_sys::Object::new());
    Ok(())
}

fn bind_resizer(document: &Document) -> Result<(), JsValue> {
    use crate::data::layout_store;
    use crate::ui::resizable::{
        apply_stored_ratio, create_vertical_resizer, ResizerConfig, ResizerPosition,
    };
    use wasm_bindgen::JsCast;

    let Some(el) = document
        .get_element_by_id("genre-library-main")
        .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        return Ok(());
    };
    apply_stored_ratio(
        el.clone(),
        "--genre-sidebar-width",
        layout_store::PANEL_GENRE_SIDEBAR,
        0.22,
    );
    let _ = create_vertical_resizer(
        document,
        ResizerConfig::new(
            el,
            "--genre-sidebar-width",
            ResizerPosition::Left,
            layout_store::PANEL_GENRE_SIDEBAR,
        ),
    )?;
    Ok(())
}

async fn load_latest_analysis_for_source(
    genre_id: &str,
    source_list: &[GenreSource],
    selected_source_id: Option<&str>,
) -> Option<Value> {
    let target = selected_source_id
        .and_then(|id| source_list.iter().find(|s| s.id == id))
        .or_else(|| source_list.first())?;
    let run_id = target.latest_analysis_run_id.as_deref()?;
    let text = genre_store::read_text(genre_id, &format!("analyses/{run_id}.json"))
        .await
        .ok()??;
    serde_json::from_str(&text).ok()
}

async fn refresh_list(document: &Document, state: &Rc<RefCell<State>>) -> Result<(), JsValue> {
    let genres = repository::list().await?;
    state.borrow_mut().genres = genres;
    render::all(document, &state.borrow())
}

async fn select(
    document: &Document,
    state: &Rc<RefCell<State>>,
    genre_id: String,
) -> Result<(), JsValue> {
    let genre = repository::load(&genre_id).await?;
    let source_list = sources::list(&genre_id).await?;
    let knowledge_doc = knowledge::load(&genre_id).await?;
    let blueprint = repository::load_blueprint(&genre_id).await.ok().flatten();
    let default_source_id = source_list.first().map(|s| s.id.clone());
    let latest_analysis =
        load_latest_analysis_for_source(&genre_id, &source_list, default_source_id.as_deref())
            .await;

    let mut current = state.borrow_mut();
    current.current_genre_id = Some(genre_id);
    current.current_source_id = default_source_id;
    current.genre = Some(genre);
    current.show_import_form = source_list.is_empty();
    current.sources = source_list;
    current.knowledge = Some(knowledge_doc);
    current.blueprint = blueprint;
    current.latest_analysis = latest_analysis;
    render::all(document, &current)
}

async fn refresh_current(document: &Document, state: &Rc<RefCell<State>>) -> Result<(), JsValue> {
    let (maybe_id, current_source_id) = {
        let current = state.borrow();
        (
            current.current_genre_id.clone(),
            current.current_source_id.clone(),
        )
    };
    let Some(id) = maybe_id else {
        return refresh_list(document, state).await;
    };
    let genre = repository::load(&id).await?;
    let source_list = sources::list(&id).await?;
    let knowledge_doc = knowledge::load(&id).await?;
    let blueprint = repository::load_blueprint(&id).await.ok().flatten();
    let genres = repository::list().await?;
    let effective_source_id = current_source_id
        .filter(|sid| source_list.iter().any(|s| &s.id == sid))
        .or_else(|| source_list.first().map(|s| s.id.clone()));
    let latest_analysis =
        load_latest_analysis_for_source(&id, &source_list, effective_source_id.as_deref()).await;

    let mut current = state.borrow_mut();
    current.genres = genres;
    current.genre = Some(genre);
    current.current_source_id = effective_source_id;
    current.sources = source_list;
    current.knowledge = Some(knowledge_doc);
    current.blueprint = blueprint;
    current.latest_analysis = latest_analysis;
    render::all(document, &current)
}

fn report_error(error: JsValue) {
    if crate::runtime::ai::is_cancelled_error(&error) {
        return;
    }
    let message = error.as_string().unwrap_or_else(|| format!("{error:?}"));
    if let Some(window) = web_sys::window() {
        let _ = window.alert_with_message(&format!("エラー: {message}"));
    }
}
