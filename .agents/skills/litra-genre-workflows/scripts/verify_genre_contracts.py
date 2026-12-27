#!/usr/bin/env python3
"""Deterministic static verifier for LITRA's text-to-genre induction, schemas, candidate lifecycle, and project binding."""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path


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


def extract_str_slice_const(src: str, const_name: str) -> list[str]:
    m = re.search(rf"pub\s+const\s+{const_name}\s*:\s*&\[&str\]\s*=\s*&\[(.*?)\];", src, re.S)
    return re.findall(r'"([a-zA-Z0-9_]+)"', m.group(1)) if m else []


def check_genre_enums_and_schemas(root: Path, errors: list[str]) -> dict:
    models_rs = (root / "frontend-rs/src/data/genres/models.rs").read_text(encoding="utf-8")
    analyzer_rs = strip_rust_test_blocks(
        (root / "frontend-rs/src/data/genres/analyzer.rs").read_text(encoding="utf-8")
    )
    prompts_rs = strip_rust_test_blocks(
        (root / "frontend-rs/src/data/genres/prompts.rs").read_text(encoding="utf-8")
    )
    genre_chat_tools = strip_rust_test_blocks(
        (root / "frontend-rs/src/windows/genre_chat/tools.rs").read_text(encoding="utf-8")
    )
    main_genre_tools = strip_rust_test_blocks(
        (root / "frontend-rs/src/windows/main_app/agent_tools/genre.rs").read_text(encoding="utf-8")
    )

    categories = extract_str_slice_const(models_rs, "KNOWLEDGE_CATEGORIES")
    importances = extract_str_slice_const(models_rs, "PROPOSED_IMPORTANCE_VALUES")
    actions = extract_str_slice_const(models_rs, "CANDIDATE_ACTIONS")
    source_types = extract_str_slice_const(models_rs, "SOURCE_TYPES")
    source_roles = extract_str_slice_const(models_rs, "SOURCE_ROLES")
    preferences = extract_str_slice_const(models_rs, "SOURCE_PREFERENCES")

    expected_counts = {
        "KNOWLEDGE_CATEGORIES": (categories, 17),
        "PROPOSED_IMPORTANCE_VALUES": (importances, 5),
        "CANDIDATE_ACTIONS": (actions, 3),
        "SOURCE_TYPES": (source_types, 7),
        "SOURCE_ROLES": (source_roles, 4),
        "SOURCE_PREFERENCES": (preferences, 3),
    }
    for name, (vals, count) in expected_counts.items():
        if len(vals) != count or len(set(vals)) != count:
            errors.append(f"data/genres/models.rs: {name} expected {count} unique values, got {vals}")

    # Verify shared canonical enum constants are imported rather than drifting hardcoded copies
    for const_name in ("KNOWLEDGE_CATEGORIES", "PROPOSED_IMPORTANCE_VALUES", "CANDIDATE_ACTIONS"):
        if const_name not in analyzer_rs:
            errors.append(f"data/genres/analyzer.rs: must use canonical {const_name} from models.rs")
        if const_name not in prompts_rs:
            errors.append(f"data/genres/prompts.rs: must use canonical {const_name} from models.rs")

    for const_name in ("KNOWLEDGE_CATEGORIES", "PROPOSED_IMPORTANCE_VALUES", "SOURCE_TYPES", "SOURCE_ROLES", "SOURCE_PREFERENCES"):
        if const_name not in genre_chat_tools:
            errors.append(f"windows/genre_chat/tools.rs: must use canonical {const_name} from models.rs")

    for const_name in ("SOURCE_TYPES", "SOURCE_ROLES", "SOURCE_PREFERENCES"):
        if const_name not in main_genre_tools:
            errors.append(f"main_app/agent_tools/genre.rs: must use canonical {const_name} from models.rs")

    # Strict schema enforcement: zero additionalProperties: true in genre analyzer or genre tools
    for rel, code in [
        ("frontend-rs/src/data/genres/analyzer.rs", analyzer_rs),
        ("frontend-rs/src/windows/genre_chat/tools.rs", genre_chat_tools),
        ("frontend-rs/src/windows/main_app/agent_tools/genre.rs", main_genre_tools),
    ]:
        if re.search(r'"additionalProperties"\s*:\s*true', code):
            errors.append(f"{rel}: forbidden '\"additionalProperties\": true' in genre schema")

    # Ensure blueprint schema exists in analyzer.rs
    if "fn blueprint_synthesis_schema(" not in analyzer_rs:
        errors.append("data/genres/analyzer.rs: missing blueprint_synthesis_schema()")

    return {
        "categories": len(categories),
        "candidate_actions": len(actions),
        "source_roles": len(source_roles),
    }


def check_candidate_lifecycle_and_binding(root: Path, errors: list[str]) -> dict:
    knowledge_rs = strip_rust_test_blocks(
        (root / "frontend-rs/src/data/genres/knowledge.rs").read_text(encoding="utf-8")
    )
    for required_arm in ('"disable" =>', '"update" =>'):
        if required_arm not in knowledge_rs:
            errors.append(
                f"data/genres/knowledge.rs: apply_candidate_decision missing {required_arm} handling"
            )

    repo_rs = strip_rust_test_blocks(
        (root / "frontend-rs/src/data/genres/repository.rs").read_text(encoding="utf-8")
    )
    if 'Some("active")' not in repo_rs:
        errors.append(
            "data/genres/repository.rs: rebuild_counts must filter accepted_knowledge_count by status == 'active'"
        )

    prompt_ctx = strip_rust_test_blocks(
        (root / "frontend-rs/src/windows/main_app/prompt_context.rs").read_text(encoding="utf-8")
    )
    if "format_bound_genres_for_writing" not in prompt_ctx or "【採用ジャンル定義・ジャンル知識】" not in prompt_ctx:
        errors.append(
            "windows/main_app/prompt_context.rs: missing bound-genre writing context injection"
        )

    # Dead old_genre_prompts directory must not exist
    dead_dir = root / "frontend-rs/src/windows/genre_chat/old_genre_prompts"
    if dead_dir.exists() and any(dead_dir.iterdir()):
        errors.append(f"{dead_dir.relative_to(root)}: dead old_genre_prompts files should stay removed")

    return {"project_genre_binding_wired": True}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report-advisories", action="store_true", help="Include non-fatal advisories")
    parser.add_argument("--json", action="store_true", help="Emit JSON output")
    args = parser.parse_args()

    root = find_repo_root()
    errors: list[str] = []
    advisories: list[str] = []

    stats = {}
    stats.update(check_genre_enums_and_schemas(root, errors))
    stats.update(check_candidate_lifecycle_and_binding(root, errors))

    ok = len(errors) == 0
    result = {
        "check": "verify_genre_contracts",
        "ok": ok,
        "stats": stats,
        "errors": errors,
        "advisories": advisories if args.report_advisories else [],
    }

    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        status = "PASS" if ok else "FAIL"
        print(f"[verify_genre_contracts] {status} — stats={stats}")
        for err in errors:
            print(f"  [ERROR] {err}")
        if args.report_advisories:
            for adv in advisories:
                print(f"  [ADVISORY] {adv}")

    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
