use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA_VERSION: u32 = 1;

pub const KNOWLEDGE_CATEGORIES: &[&str] = &[
    "definition",
    "core_requirement",
    "frequent_feature",
    "optional_feature",
    "boundary_condition",
    "genre_differentiator",
    "prose_style",
    "narrative_structure",
    "scene_pattern",
    "character_function",
    "worldbuilding_function",
    "reader_contract",
    "emotional_effect",
    "generation_guidance",
    "prohibition",
    "failure_mode",
    "evaluation_criterion",
];

pub const PROPOSED_IMPORTANCE_VALUES: &[&str] = &[
    "core",
    "frequent",
    "optional",
    "boundary",
    "work_specific",
];

pub const CANDIDATE_ACTIONS: &[&str] = &["create", "update", "disable"];

pub const SOURCE_TYPES: &[&str] = &[
    "novel",
    "short_story",
    "essay",
    "review",
    "interview",
    "manual",
    "other",
];

pub const SOURCE_ROLES: &[&str] = &[
    "primary_example",
    "partial_example",
    "counter_example",
    "reference",
];

pub const SOURCE_PREFERENCES: &[&str] = &["emulate", "neutral", "avoid"];

pub fn normalize_category(raw: &str) -> String {
    let trimmed = raw.trim();
    if KNOWLEDGE_CATEGORIES.contains(&trimmed) {
        trimmed.to_owned()
    } else {
        "optional_feature".to_owned()
    }
}

pub fn normalize_proposed_importance(raw: &str) -> String {
    let trimmed = raw.trim();
    if PROPOSED_IMPORTANCE_VALUES.contains(&trimmed) {
        trimmed.to_owned()
    } else {
        "optional".to_owned()
    }
}

pub fn map_item_importance(proposed: &str) -> String {
    match proposed.trim() {
        "core" => "core".into(),
        "frequent" => "frequent".into(),
        "boundary" => "boundary".into(),
        "optional" | "work_specific" => "optional".into(),
        _ => "optional".into(),
    }
}

fn default_candidate_action() -> String {
    "create".into()
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Genre {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub user_definition: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub status: String,
    #[serde(default)]
    pub revision: u32,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenreIndexEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub status: String,
    #[serde(default)]
    pub revision: u32,
    #[serde(default)]
    pub source_count: usize,
    #[serde(default)]
    pub accepted_knowledge_count: usize,
    #[serde(default)]
    pub candidate_knowledge_count: usize,
    #[serde(default)]
    pub chat_thread_count: usize,
    pub created_at: String,
    pub updated_at: String,
}

impl GenreIndexEntry {
    pub fn from_genre(genre: &Genre) -> Self {
        Self {
            id: genre.id.clone(),
            name: genre.name.clone(),
            description: genre.description.clone(),
            status: genre.status.clone(),
            revision: genre.revision,
            source_count: 0,
            accepted_knowledge_count: 0,
            candidate_knowledge_count: 0,
            chat_thread_count: 0,
            created_at: genre.created_at.clone(),
            updated_at: genre.updated_at.clone(),
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenreIndex {
    #[serde(default = "schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub genres: Vec<GenreIndexEntry>,
}

fn schema_version() -> u32 {
    SCHEMA_VERSION
}

#[derive(Default)]
pub struct GenreUpdate {
    pub name: Option<String>,
    pub aliases: Option<Vec<String>>,
    pub description: Option<String>,
    pub user_definition: Option<String>,
    pub notes: Option<String>,
    pub tags: Option<Vec<String>>,
    pub status: Option<String>,
}

#[derive(Clone, Default)]
pub struct SourceCreateOptions {
    pub author: String,
    pub source_type: Option<String>,
    pub source_role: Option<String>,
    pub preference: Option<String>,
    pub source_note: String,
    pub user_interpretation: String,
}

#[derive(Clone, Default)]
pub struct SourceMetadataUpdate {
    pub title: Option<String>,
    pub author: Option<String>,
    pub source_type: Option<String>,
    pub source_role: Option<String>,
    pub preference: Option<String>,
    pub source_note: Option<String>,
    pub user_interpretation: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenreSource {
    pub id: String,
    pub genre_id: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    pub source_type: String,
    pub source_role: String,
    pub preference: String,
    #[serde(default)]
    pub source_note: String,
    #[serde(default)]
    pub user_interpretation: String,
    pub media_type: String,
    pub language: String,
    pub content_file_name: String,
    pub content_hash: String,
    pub character_count: usize,
    pub segment_count: usize,
    pub analysis_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_analysis_run_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceList {
    pub schema_version: u32,
    #[serde(default)]
    pub sources: Vec<GenreSource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceSegment {
    pub id: String,
    pub source_id: String,
    pub ordinal: usize,
    pub heading: String,
    pub start_offset: usize,
    pub end_offset: usize,
    pub content_hash: String,
    pub segmentation_method: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentDocument {
    pub schema_version: u32,
    pub source_id: String,
    #[serde(default)]
    pub segments: Vec<SourceSegment>,
}

pub struct SourceWithContent {
    pub metadata: GenreSource,
    pub content: String,
    pub segments: Vec<SourceSegment>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeCandidate {
    pub id: String,
    pub genre_id: String,
    #[serde(default = "default_candidate_action")]
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_knowledge_item_id: Option<String>,
    pub category: String,
    pub title: String,
    pub statement: String,
    #[serde(default)]
    pub explanation: String,
    pub proposed_importance: String,
    pub status: String,
    #[serde(default)]
    pub confidence: f64,
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub source_references: Vec<serde_json::Value>,
    #[serde(default)]
    pub chat_references: Vec<serde_json::Value>,
    #[serde(default)]
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeItem {
    pub id: String,
    pub genre_id: String,
    pub category: String,
    pub title: String,
    pub statement: String,
    #[serde(default)]
    pub explanation: String,
    pub importance: String,
    pub status: String,
    #[serde(default)]
    pub confidence: f64,
    pub authority: String,
    #[serde(default)]
    pub source_references: Vec<serde_json::Value>,
    #[serde(default)]
    pub chat_references: Vec<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_from_candidate_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeDocument {
    pub schema_version: u32,
    pub genre_id: String,
    pub revision: u32,
    #[serde(default)]
    pub items: Vec<KnowledgeItem>,
    #[serde(default)]
    pub candidates: Vec<KnowledgeCandidate>,
    pub updated_at: String,
}

/// 複数の資料分析と採用済み知識から帰納・統合されたジャンル設計図 (`blueprint.json`)。
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenreBlueprint {
    #[serde(default = "schema_version")]
    pub schema_version: u32,
    pub genre_id: String,
    /// 1〜3文のジャンル要約定義
    pub summary: String,
    /// 読者との約束（求める体験・感情報酬と裏切ってはいけない境界）
    pub reader_contract: String,
    /// 物語構造・場面進行・情報開示の必須メカニクス
    #[serde(default)]
    pub structural_mechanics: Vec<String>,
    /// 文体・語り・視点・リズムの運用指針（実測文体指紋との統合）
    #[serde(default)]
    pub prose_and_voice: String,
    /// 隣接ジャンルとの境界条件・禁則（これを破ると別ジャンルに変質する一線）
    #[serde(default)]
    pub boundaries_and_prohibitions: Vec<String>,
    /// AIがこのジャンルを書くと陥る典型的な劣化パターンと回避策
    #[serde(default)]
    pub ai_failure_modes: Vec<String>,
    /// 現時点の資料群だけでは根拠が薄い箇所・追加推奨資料の提案
    #[serde(default)]
    pub coverage_gaps: Vec<String>,
    /// 代表手本資料から機械計測した文体指紋の要約（存在する場合）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_profile_summary: Option<String>,
    #[serde(default)]
    pub analyzed_source_ids: Vec<String>,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    pub updated_at: String,
}

/// 作品プロジェクトに紐づけられたジャンルの執筆・査読コンテキストスナップショット。
#[derive(Clone)]
pub struct BoundGenreSnapshot {
    pub genre: Genre,
    pub blueprint: Option<GenreBlueprint>,
    pub active_items: Vec<KnowledgeItem>,
}
