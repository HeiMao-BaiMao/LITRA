//! Source-text segmentation and UTF-8-safe segment extraction/search.
//!
//! Splits a source text into segments by detecting headings (`# …`), chapter
//! markers (`第X話/章/節`), and scene breaks (`***`, `---`, etc.), then further
//! splits overly long segments by paragraphs and merges very small ones.
//!
//! All offsets (`start_offset`, `end_offset`) are guaranteed UTF-8 byte offsets
//! into LF-normalized source text (`normalize_line_endings`).

use regex::Regex;
use wasm_bindgen::JsValue;

use crate::runtime::tauri;

use super::hash::compute_text_hash;
use super::models::SourceSegment;

/// Tuning knobs for [`segment_source_text`].
pub struct SegmentationOptions {
    /// Maximum byte-length of a single segment before paragraph splitting kicks in.
    pub max_chars: usize,
    /// Segments shorter than this (in bytes) are merged with a neighbour.
    pub min_chars: usize,
}

impl Default for SegmentationOptions {
    fn default() -> Self {
        Self {
            max_chars: 8000,
            min_chars: 100,
        }
    }
}

pub fn normalize_line_endings(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Safe UTF-8 byte-range slice with clamping and char-boundary alignment.
pub fn safe_byte_slice(text: &str, start: usize, end: usize) -> &str {
    let mut s = start.min(text.len());
    let mut e = end.min(text.len()).max(s);
    while s > 0 && !text.is_char_boundary(s) {
        s -= 1;
    }
    while e > s && !text.is_char_boundary(e) {
        e -= 1;
    }
    &text[s..e]
}

/// Extract a segment's exact text safely even if the stored file had unnormalized CRLF
/// or stale byte bounds.
pub fn extract_segment_content(source_text: &str, segment: &SourceSegment) -> String {
    if source_text.contains('\r') {
        let normalized = normalize_line_endings(source_text);
        safe_byte_slice(&normalized, segment.start_offset, segment.end_offset).to_owned()
    } else {
        safe_byte_slice(source_text, segment.start_offset, segment.end_offset).to_owned()
    }
}

/// Unicode-safe case-insensitive substring search returning a bounded snippet around the first hit.
///
/// Unlike `text.to_lowercase().find(&query_lower)`—which produces byte offsets into the
/// lowercased string that can diverge from `text`'s UTF-8 byte offsets (e.g. `İ`, `K`)—this
/// maps each lowercased `char` back to its exact `(start_byte, end_byte)` in `text`.
pub fn find_case_insensitive_snippet(
    text: &str,
    query: &str,
    context_bytes: usize,
) -> Option<String> {
    let query_chars: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if query_chars.is_empty() {
        return None;
    }
    let mut lowered_chars: Vec<char> = Vec::with_capacity(text.len() / 2 + 1);
    let mut orig_spans: Vec<(usize, usize)> = Vec::with_capacity(text.len() / 2 + 1);
    for (byte_idx, ch) in text.char_indices() {
        let end_idx = byte_idx + ch.len_utf8();
        for lc in ch.to_lowercase() {
            lowered_chars.push(lc);
            orig_spans.push((byte_idx, end_idx));
        }
    }
    if lowered_chars.len() < query_chars.len() {
        return None;
    }
    let hit_pos = lowered_chars
        .windows(query_chars.len())
        .position(|window| window == query_chars.as_slice())?;
    let match_start = orig_spans[hit_pos].0;
    let match_end = orig_spans[hit_pos + query_chars.len() - 1].1;
    let snippet_start = match_start.saturating_sub(context_bytes);
    let snippet_end = (match_end + context_bytes).min(text.len());
    Some(safe_byte_slice(text, snippet_start, snippet_end).to_owned())
}

fn find_split_positions(text: &str) -> Vec<usize> {
    let heading_re = Regex::new(r"(?m)^(#{1,6}\s+.+)$").unwrap();
    let chapter_re =
        Regex::new(r"(?m)^(第[一二三四五六七八九十百千万億0-9０-９]+[話章節].*)$").unwrap();
    let scene_break_re =
        Regex::new(r"(?m)^(={3,}|\*{3,}|-{3,}|・{3,}|…{3,}|\.{3,}|‥{3,}|\[\s*\]|◆|◇|■|□|※)\s*$")
            .unwrap();

    let mut positions = std::collections::BTreeSet::new();
    positions.insert(0usize);

    for re in [&heading_re, &chapter_re, &scene_break_re] {
        for m in re.find_iter(text) {
            positions.insert(m.start());
        }
    }

    let mut offset: usize = 0;
    let lines: Vec<&str> = text.split('\n').collect();
    for i in 0..lines.len().saturating_sub(1) {
        let line = lines[i];
        let next_line = lines[i + 1];
        if line.trim().is_empty()
            && !next_line.trim().is_empty()
            && !scene_break_re.is_match(next_line)
        {
            let candidate = offset + line.len() + 1;
            if candidate < text.len() {
                positions.insert(candidate);
            }
        }
        offset += line.len() + 1;
    }

    positions.insert(text.len());
    positions.into_iter().collect()
}

/// Split `text` into `(rel_start, rel_end)` byte spans of at most `max_chars` bytes,
/// preserving exact slice positions inside `text`.
fn split_spans_by_paragraphs(text: &str, max_chars: usize) -> Vec<(usize, usize)> {
    let para_re = Regex::new(r"\n{2,}").unwrap();
    let mut para_spans: Vec<(usize, usize)> = Vec::new();
    let mut cursor = 0usize;
    for m in para_re.find_iter(text) {
        if let Some(trimmed) = trimmed_subspan(text, cursor, m.start()) {
            para_spans.push(trimmed);
        }
        cursor = m.end();
    }
    if let Some(trimmed) = trimmed_subspan(text, cursor, text.len()) {
        para_spans.push(trimmed);
    }
    if para_spans.is_empty() {
        return trimmed_subspan(text, 0, text.len()).into_iter().collect();
    }

    let mut chunks: Vec<(usize, usize)> = Vec::new();
    let mut group: Option<(usize, usize)> = None;

    for (p_start, p_end) in para_spans {
        if p_end - p_start > max_chars {
            if let Some(g) = group.take() {
                chunks.push(g);
            }
            for (s_rel_start, s_rel_end) in
                split_long_paragraph_spans(&text[p_start..p_end], max_chars)
            {
                chunks.push((p_start + s_rel_start, p_start + s_rel_end));
            }
            continue;
        }
        match group {
            None => group = Some((p_start, p_end)),
            Some((g_start, _)) if p_end - g_start <= max_chars => {
                group = Some((g_start, p_end));
            }
            Some(g) => {
                chunks.push(g);
                group = Some((p_start, p_end));
            }
        }
    }

    if let Some(g) = group {
        chunks.push(g);
    }
    chunks
}

fn split_long_paragraph_spans(paragraph: &str, max_chars: usize) -> Vec<(usize, usize)> {
    let sentence_re = Regex::new(r"[^。！？.!?\n]+[。！？.!?]?").unwrap();
    let sentence_spans: Vec<(usize, usize)> = sentence_re
        .find_iter(paragraph)
        .filter_map(|m| trimmed_subspan(paragraph, m.start(), m.end()))
        .collect();
    if sentence_spans.is_empty() {
        return hard_split_spans(paragraph, 0, paragraph.len(), max_chars);
    }

    let mut chunks: Vec<(usize, usize)> = Vec::new();
    let mut group: Option<(usize, usize)> = None;

    for (s_start, s_end) in sentence_spans {
        if s_end - s_start > max_chars {
            if let Some(g) = group.take() {
                chunks.push(g);
            }
            chunks.extend(hard_split_spans(paragraph, s_start, s_end, max_chars));
            continue;
        }
        match group {
            None => group = Some((s_start, s_end)),
            Some((g_start, _)) if s_end - g_start <= max_chars => {
                group = Some((g_start, s_end));
            }
            Some(g) => {
                chunks.push(g);
                group = Some((s_start, s_end));
            }
        }
    }
    if let Some(g) = group {
        chunks.push(g);
    }
    chunks
}

fn hard_split_spans(
    text: &str,
    mut start: usize,
    end: usize,
    max_chars: usize,
) -> Vec<(usize, usize)> {
    let step = max_chars.max(4);
    let mut spans = Vec::new();
    while start < end {
        let mut next = (start + step).min(end);
        while next > start && !text.is_char_boundary(next) {
            next -= 1;
        }
        if next == start {
            // Single char larger than step (only possible if max_chars < 4)
            next = text[start..end]
                .chars()
                .next()
                .map(|c| start + c.len_utf8())
                .unwrap_or(end);
        }
        if let Some(trimmed) = trimmed_subspan(text, start, next) {
            spans.push(trimmed);
        }
        start = next;
    }
    spans
}

fn trimmed_subspan(text: &str, start: usize, end: usize) -> Option<(usize, usize)> {
    if start >= end || end > text.len() {
        return None;
    }
    let slice = &text[start..end];
    let trimmed = slice.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lead = slice.len() - slice.trim_start().len();
    let actual_start = start + lead;
    let actual_end = actual_start + trimmed.len();
    Some((actual_start, actual_end))
}

fn merge_small_segments(segments: Vec<SourceSegment>, min_chars: usize) -> Vec<SourceSegment> {
    if segments.len() <= 1 {
        return segments;
    }

    let mut merged: Vec<SourceSegment> = Vec::new();
    let mut pending: Option<SourceSegment> = None;

    for segment in segments {
        let length = segment.end_offset.saturating_sub(segment.start_offset);

        if length < min_chars && pending.is_none() {
            pending = Some(segment);
            continue;
        }

        if let Some(mut p) = pending.take() {
            p.end_offset = segment.end_offset;
            if p.heading.is_empty() {
                p.heading = segment.heading.clone();
            }
            p.segmentation_method = "paragraph_group".into();
            if p.end_offset.saturating_sub(p.start_offset) >= min_chars {
                merged.push(p);
            } else {
                pending = Some(p);
            }
        } else {
            merged.push(segment);
        }
    }

    if let Some(p) = pending {
        if let Some(last) = merged.last_mut() {
            last.end_offset = p.end_offset;
            if last.heading.is_empty() {
                last.heading = p.heading;
            }
        } else {
            merged.push(p);
        }
    }

    merged
}

fn extract_heading(content: &str) -> String {
    let re = Regex::new(
        r"(?m)^(?:#{1,6}\s+|第[一二三四五六七八九十百千万億0-9０-９]+[話章節]\s*)?(.+)$",
    )
    .unwrap();
    re.captures(content)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().chars().take(80).collect::<String>())
        .unwrap_or_default()
}

/// Pure synchronous span builder (used by `segment_source_text` and host unit tests).
pub fn build_segment_spans(
    normalized: &str,
    options: &SegmentationOptions,
) -> Vec<(usize, usize, String, &'static str)> {
    if normalized.trim().is_empty() {
        return Vec::new();
    }
    let split_positions = find_split_positions(normalized);
    let mut raw_spans: Vec<(usize, usize, String, &'static str)> = Vec::new();

    for pair in split_positions.windows(2) {
        let Some((actual_start, actual_end)) = trimmed_subspan(normalized, pair[0], pair[1]) else {
            continue;
        };
        let content = &normalized[actual_start..actual_end];
        let heading = extract_heading(content);
        if content.len() <= options.max_chars {
            raw_spans.push((actual_start, actual_end, heading, "heading"));
        } else {
            for (rel_start, rel_end) in split_spans_by_paragraphs(content, options.max_chars) {
                raw_spans.push((
                    actual_start + rel_start,
                    actual_start + rel_end,
                    heading.clone(),
                    "paragraph_group",
                ));
            }
        }
    }

    let temp_segments: Vec<SourceSegment> = raw_spans
        .into_iter()
        .enumerate()
        .map(|(ordinal, (start_offset, end_offset, heading, method))| SourceSegment {
            id: String::new(),
            source_id: String::new(),
            ordinal,
            heading,
            start_offset,
            end_offset,
            content_hash: String::new(),
            segmentation_method: method.to_owned(),
        })
        .collect();

    merge_small_segments(temp_segments, options.min_chars)
        .into_iter()
        .map(|seg| {
            let method = if seg.segmentation_method == "heading" {
                "heading"
            } else {
                "paragraph_group"
            };
            (seg.start_offset, seg.end_offset, seg.heading, method)
        })
        .collect()
}

/// Segment `text` into structured [`SourceSegment`]s with WebCrypto SHA-256 hashes.
pub async fn segment_source_text(
    source_id: &str,
    text: &str,
    options: SegmentationOptions,
) -> Result<Vec<SourceSegment>, JsValue> {
    let normalized = normalize_line_endings(text);
    let spans = build_segment_spans(&normalized, &options);
    let mut result = Vec::with_capacity(spans.len());
    for (ordinal, (start_offset, end_offset, heading, method)) in spans.into_iter().enumerate() {
        let slice = &normalized[start_offset..end_offset];
        let content_hash = compute_text_hash(slice).await?;
        result.push(SourceSegment {
            id: tauri::random_uuid(),
            source_id: source_id.to_owned(),
            ordinal,
            heading,
            start_offset,
            end_offset,
            content_hash,
            segmentation_method: method.to_owned(),
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leading_blank_lines_and_crlf_keep_exact_utf8_boundaries() {
        let raw = "\r\n\r\n  # 第一章 海辺の図書館\r\n灯子は返却棚のカードをそろえた。潮の音が石段を上がってきた。夜の風が窓を揺らしている。\r\n\r\n# 第二章 砂の記憶\r\n文庫本の小口に残った砂が、町の過去と今をつないだ。誰もいない閲覧室に時計の音だけが響く。\r\n";
        let normalized = normalize_line_endings(raw);
        let spans = build_segment_spans(
            &normalized,
            &SegmentationOptions {
                max_chars: 120,
                min_chars: 20,
            },
        );
        assert!(spans.len() >= 2);
        for (start, end, heading, _) in &spans {
            assert!(normalized.is_char_boundary(*start));
            assert!(normalized.is_char_boundary(*end));
            let slice = &normalized[*start..*end];
            assert!(!slice.is_empty());
            assert_eq!(slice, slice.trim());
            assert!(!heading.is_empty());
        }
        assert!(normalized[spans[0].0..spans[0].1].starts_with("# 第一章"));
    }

    #[test]
    fn oversized_japanese_paragraph_splits_cleanly_at_sentence_and_char_boundaries() {
        let sentence = "雨上がりの石畳に街灯の光が滲み、遠くで最終列車の警笛が低く鳴り響いた。";
        let long_text = sentence.repeat(12);
        let spans = build_segment_spans(
            &long_text,
            &SegmentationOptions {
                max_chars: 220,
                min_chars: 40,
            },
        );
        assert!(spans.len() >= 4);
        for (start, end, _, _) in spans {
            assert!(long_text.is_char_boundary(start));
            assert!(long_text.is_char_boundary(end));
            assert!(end - start <= 220);
        }
    }

    #[test]
    fn case_insensitive_search_handles_expanding_unicode_without_panic() {
        // 'İ' (U+0130, 2 UTF-8 bytes) lowercases to 'i' + '\u{307}' (3 UTF-8 bytes).
        let text = "序章 İSTANBUL の霧と海辺の記憶が交差する夜だった。";
        let snippet = find_case_insensitive_snippet(text, "海辺の記憶", 12).unwrap();
        assert!(snippet.contains("海辺の記憶"));

        // Out-of-bounds / mid-char safe_byte_slice snaps start back and clamps end without panicking
        assert_eq!(safe_byte_slice("あいう", 1, 999), "あいう");
        assert_eq!(safe_byte_slice("あいう", 4, 999), "いう");
    }
}
