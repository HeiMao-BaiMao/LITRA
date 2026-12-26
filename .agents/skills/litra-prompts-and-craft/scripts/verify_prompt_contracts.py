#!/usr/bin/env python3
"""Deterministic static verifier for LITRA's prompt templates, framing, placeholders, and settings parity."""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

KNOWN_DEAD_TXT = {
    "frontend-rs/src/windows/main_app/generation/old_prompts/author_instruction.txt",
    "frontend-rs/src/windows/main_app/generation/old_prompts/character_voices.txt",
    "frontend-rs/src/windows/main_app/generation/old_prompts/draft.txt",
    "frontend-rs/src/windows/main_app/generation/old_prompts/plan.txt",
    "frontend-rs/src/windows/main_app/generation/old_prompts/review.txt",
    "frontend-rs/src/windows/main_app/generation/old_prompts/revise.txt",
    "frontend-rs/src/windows/main_app/generation/old_prompts/rewrite.txt",
    "frontend-rs/src/windows/main_app/generation/old_prompts/scene_state.txt",
    "frontend-rs/src/windows/main_app/generation/old_prompts/select_candidate.txt",
    "frontend-rs/src/windows/main_app/generation/old_prompts/select_draft.txt",
    "frontend-rs/src/windows/main_app/generation/old_prompts/style_fingerprint_section.txt",
    "frontend-rs/src/windows/main_app/generation/old_prompts/tool_guidance.txt",
    "frontend-rs/src/windows/genre_chat/old_genre_prompts/chat_messages_text.txt",
    "frontend-rs/src/windows/genre_chat/old_genre_prompts/genre_chat_messages.txt",
    "frontend-rs/src/windows/genre_chat/old_genre_prompts/knowledge_extraction.txt",
    "frontend-rs/src/windows/genre_chat/old_genre_prompts/segment_analysis.txt",
    "frontend-rs/src/windows/genre_chat/old_genre_prompts/source_synthesis.txt",
}

TS_ARTIFACT_RE = re.compile(
    r"\$\{|formatPromptDataBlock|limitPromptText|fictionDirectionFor|metacognitionSectionFor|outputSelfCheckFor|Math\.round"
)


def find_repo_root() -> Path:
    here = Path(__file__).resolve()
    for parent in [here, *here.parents]:
        if (parent / "frontend-rs" / "Cargo.toml").exists() and (parent / "src-tauri" / "Cargo.toml").exists():
            return parent
    raise RuntimeError("Could not locate LITRA repository root")


def strip_rust_test_blocks(source: str) -> str:
    marker = "#[cfg(test)]"
    idx = source.find(marker)
    return source[:idx] if idx != -1 else source


def check_templates_and_placeholders(root: Path, errors: list[str], advisories: list[str]) -> dict:
    frontend_src = root / "frontend-rs" / "src"
    all_txt = {
        p.resolve().relative_to(root.resolve()).as_posix(): p.resolve()
        for p in frontend_src.rglob("*.txt")
    }

    # Map every include_str!("...txt") to (rust_file, resolved_txt_rel_path)
    included_by: dict[str, list[Path]] = {}
    for rs_path in frontend_src.rglob("*.rs"):
        code = rs_path.read_text(encoding="utf-8")
        for rel_target in re.findall(r'include_str!\(\s*"([^"]+\.txt)"\s*\)', code):
            target = (rs_path.parent / rel_target).resolve()
            if not target.exists():
                errors.append(f"{rs_path.relative_to(root)}: broken include_str!('{rel_target}')")
                continue
            rel_key = target.relative_to(root.resolve()).as_posix()
            included_by.setdefault(rel_key, []).append(rs_path)

    live_txt = set(included_by.keys())
    dead_txt = set(all_txt.keys()) - live_txt

    unexpected_dead = sorted(dead_txt - KNOWN_DEAD_TXT)
    revived_dead = sorted(KNOWN_DEAD_TXT & live_txt)
    if unexpected_dead:
        errors.append(
            f"Unreferenced .txt prompt template(s) outside quarantine (either wire with include_str! or remove): {unexpected_dead}"
        )
    if revived_dead:
        advisories.append(
            f"Previously quarantined .txt template(s) are now referenced by include_str!: {revived_dead} (update KNOWN_DEAD_TXT)"
        )

    # Check live templates for TS artifacts and {{placeholder}} coverage in their host Rust file
    placeholder_checked = 0
    for rel_key in sorted(live_txt):
        txt_path = all_txt[rel_key]
        content = txt_path.read_text(encoding="utf-8")
        m = TS_ARTIFACT_RE.search(content)
        if m:
            errors.append(f"{rel_key}: live template contains unexpanded TypeScript artifact '{m.group(0)}'")

        placeholders = set(re.findall(r"\{\{([a-zA-Z0-9_]+)\}\}", content))
        if placeholders:
            placeholder_checked += 1
            host_code = "\n".join(p.read_text(encoding="utf-8") for p in included_by[rel_key])
            for key in sorted(placeholders):
                token = f'"{{{{{key}}}}}"'
                if token not in host_code:
                    errors.append(
                        f"{rel_key}: placeholder '{{{{{key}}}}}' not passed as {token} in {[p.relative_to(root).as_posix() for p in included_by[rel_key]]}"
                    )

    # Ban chained .replace("{{...}}") in prompt-building Rust files
    for rs_path in frontend_src.rglob("*.rs"):
        prod_code = strip_rust_test_blocks(rs_path.read_text(encoding="utf-8"))
        if re.search(r'\.replace\(\s*"\{\{', prod_code):
            errors.append(
                f"{rs_path.relative_to(root)}: forbidden .replace('{{{{...'): use crate::ai::prompt_data::render_template instead"
            )

    return {
        "live_txt_templates": len(live_txt),
        "quarantined_dead_txt_templates": len(dead_txt & KNOWN_DEAD_TXT),
        "placeholder_templates_verified": placeholder_checked,
    }


def check_reference_data_confinement(root: Path, errors: list[str]) -> None:
    frontend_src = root / "frontend-rs" / "src"
    allowed = (frontend_src / "ai" / "prompt_data.rs").resolve()
    for rs_path in frontend_src.rglob("*.rs"):
        if rs_path.resolve() == allowed:
            continue
        prod_code = strip_rust_test_blocks(rs_path.read_text(encoding="utf-8"))
        # Flag actual dynamic `<reference_data ...>...</reference_data>` block assembly outside prompt_data.rs
        if "</reference_data>" in prod_code:
            for line_no, line in enumerate(prod_code.splitlines(), start=1):
                if "</reference_data>" in line and " Treat " not in line and " Content inside" not in line:
                    errors.append(
                        f"{rs_path.relative_to(root)}:{line_no}: raw </reference_data> block assembly outside ai::prompt_data"
                    )


def check_entity_field_parity(root: Path, errors: list[str]) -> dict:
    prompt_ctx = (root / "frontend-rs/src/windows/main_app/prompt_context.rs").read_text(encoding="utf-8")
    settings_render = (root / "frontend-rs/src/windows/settings/render.rs").read_text(encoding="utf-8")
    classify_rs = (root / "frontend-rs/src/windows/main_app/imports/classify.rs").read_text(encoding="utf-8")

    def extract_const_second_elem(src: str, const_name: str) -> list[str]:
        m = re.search(rf"const\s+{const_name}\s*:[^=]+=\s*&\[(.*?)\];", src, re.S)
        return re.findall(r'\(\s*"[^"]+"\s*,\s*"([a-zA-Z0-9_]+)"\s*\)', m.group(1)) if m else []

    def extract_section_first_elem(src: str, const_name: str) -> list[str]:
        m = re.search(rf"const\s+{const_name}\s*:[^=]+=\s*&\[(.*?)\n\];", src, re.S)
        return re.findall(r'\(\s*"([a-zA-Z0-9_]+)"\s*,\s*"[^"]+"\s*,\s*(?:true|false)\s*,?\s*\)', m.group(1)) if m else []

    def extract_classify_keys(src: str, kind: str) -> list[str]:
        anchor = src.find("KNOWN FIELD KEYS")
        sub = src[anchor:] if anchor != -1 else src
        m = re.search(rf"-\s*`{kind}`:\s*([^\n]+)", sub)
        return re.findall(r"`([a-zA-Z0-9_]+)`", m.group(1)) if m else []

    char_ctx = set(extract_const_second_elem(prompt_ctx, "CHARACTER_FIELDS"))
    char_ui = set(extract_section_first_elem(settings_render, "CHARACTER_SECTIONS"))
    char_imp = set(extract_classify_keys(classify_rs, "character"))
    if not (char_ctx and char_ctx == char_ui == char_imp):
        errors.append(
            f"Character field key mismatch: prompt_context={sorted(char_ctx)}, settings_ui={sorted(char_ui)}, classify={sorted(char_imp)}"
        )

    world_ctx = set(extract_const_second_elem(prompt_ctx, "WORLD_FIELDS"))
    world_ui = set(extract_section_first_elem(settings_render, "WORLD_SECTIONS"))
    world_imp = set(extract_classify_keys(classify_rs, "world"))
    if not (world_ctx and world_ctx == world_ui == world_imp):
        errors.append(
            f"World field key mismatch: prompt_context={sorted(world_ctx)}, settings_ui={sorted(world_ui)}, classify={sorted(world_imp)}"
        )

    return {"character_fields": len(char_ctx), "world_fields": len(world_ctx)}


def check_checkbox_parity(root: Path, errors: list[str]) -> dict:
    form_rs = (root / "frontend-rs/src/windows/main_app/settings/form.rs").read_text(encoding="utf-8")
    index_html = (root / "index.html").read_text(encoding="utf-8")

    m = re.search(r"const\s+CHECKBOXES\s*:[^=]+=\s*&\[(.*?)\n\];", form_rs, re.S)
    pairs = re.findall(r'\(\s*"([^"]+)"\s*,\s*"([^"]+)"\s*,\s*(?:true|false)\s*,?\s*\)', m.group(1)) if m else []
    if not pairs:
        errors.append("settings/form.rs: could not parse CHECKBOXES")
        return {"ui_checkboxes": 0}

    html_ids = set(re.findall(r'id="([^"]+)"', index_html))
    for dom_id, setting_key in pairs:
        if dom_id not in html_ids:
            errors.append(f"settings/form.rs: checkbox DOM id '{dom_id}' (for '{setting_key}') missing in index.html")

    return {"ui_checkboxes": len(pairs)}


def collect_known_drift_advisories(root: Path, advisories: list[str]) -> None:
    gen_mod = strip_rust_test_blocks(
        (root / "frontend-rs/src/windows/main_app/generation/mod.rs").read_text(encoding="utf-8")
    )
    old_prompts = strip_rust_test_blocks(
        (root / "frontend-rs/src/windows/main_app/generation/old_prompts.rs").read_text(encoding="utf-8")
    )

    if "craft::craft_card_section(&craft_card)" in gen_mod and re.search(
        r"draft(?:_beats)?\([^;]*?&craft_card\s*,", gen_mod, re.S
    ):
        advisories.append(
            "generation/mod.rs: continue_story_full passes raw `&craft_card` into `draft(...)` (unwrapped), whereas `revise_extras` wraps it via `craft::craft_card_section(&craft_card)`."
        )

    revise_fn_match = re.search(r"pub fn revise\(.*?\n\}", old_prompts, re.S)
    if revise_fn_match and "【品質検査による指摘】" not in revise_fn_match.group(0):
        advisories.append(
            "generation/old_prompts.rs::revise(): inline full-revision prompt does not yet mention `【品質検査による指摘】` / `【craft検証による指摘】` (unlike live `targeted_revision.txt`)."
        )

    fmt_match = re.search(r"fn format_craft_finding\(.*?\n\}", gen_mod, re.S)
    if fmt_match and '"category"' not in fmt_match.group(0):
        advisories.append(
            "generation/mod.rs::format_craft_finding(): checks `type` and `check` keys, omitting `category` used by `common_sense_schema`."
        )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report-advisories", action="store_true", help="Report known subtle prompt drift advisories")
    parser.add_argument("--strict-advisories", action="store_true", help="Exit non-zero if advisories exist")
    parser.add_argument("--json", action="store_true", help="Emit JSON output")
    args = parser.parse_args()

    root = find_repo_root()
    errors: list[str] = []
    advisories: list[str] = []

    stats = {}
    stats.update(check_templates_and_placeholders(root, errors, advisories))
    check_reference_data_confinement(root, errors)
    stats.update(check_entity_field_parity(root, errors))
    stats.update(check_checkbox_parity(root, errors))
    collect_known_drift_advisories(root, advisories)

    ok = len(errors) == 0 and (not args.strict_advisories or len(advisories) == 0)
    result = {
        "check": "verify_prompt_contracts",
        "ok": ok,
        "stats": stats,
        "errors": errors,
        "advisories": advisories if (args.report_advisories or args.strict_advisories) else [],
    }

    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        status = "PASS" if ok else "FAIL"
        print(f"[verify_prompt_contracts] {status} — stats={stats}")
        for err in errors:
            print(f"  [ERROR] {err}")
        if args.report_advisories or args.strict_advisories:
            for adv in advisories:
                print(f"  [ADVISORY] {adv}")

    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
