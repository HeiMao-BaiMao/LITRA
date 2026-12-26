#!/usr/bin/env python3
"""Deterministic static verifier for LITRA's agent tool definitions, JSON Schema subset, mode gating, and Tauri IPC."""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

FORBIDDEN_SCHEMA_KEYS = (
    "anyOf",
    "oneOf",
    "allOf",
    "$ref",
    "$defs",
    "nullable",
    "minLength",
    "maxLength",
    "pattern",
    "uniqueItems",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "multipleOf",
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


def extract_tool_defs(code: str) -> list[str]:
    return re.findall(r'\btool\(\s*"([a-zA-Z0-9_]+)"\s*,', code)


def extract_names_const(code: str) -> list[str]:
    m = re.search(r"const\s+NAMES\s*:\s*&\[&str\]\s*=\s*&\[(.*?)\];", code, re.S)
    return re.findall(r'"([a-zA-Z0-9_]+)"', m.group(1)) if m else []


def extract_execute_arms(code: str) -> set[str]:
    fn_idx = code.find("async fn execute(")
    if fn_idx == -1:
        fn_idx = code.find("pub async fn execute(")
    if fn_idx == -1:
        return set()
    # Slice up to the next top-level fn after execute
    body = code[fn_idx:]
    next_fn = re.search(r"\n(?:pub\s+)?(?:async\s+)?fn\s+[a-zA-Z0-9_]+\s*\(", body[25:])
    if next_fn:
        body = body[: 25 + next_fn.start()]
    arms: set[str] = set()
    for group in re.findall(r'((?:"[a-zA-Z0-9_]+"\s*\|\s*)*"[a-zA-Z0-9_]+")\s*=>', body):
        arms.update(re.findall(r'"([a-zA-Z0-9_]+)"', group))
    return arms


def check_tool_catalogs(root: Path, errors: list[str]) -> dict:
    main_root_path = root / "frontend-rs/src/windows/main_app/agent_tools.rs"
    main_root = strip_rust_test_blocks(main_root_path.read_text(encoding="utf-8"))

    root_defs = extract_tool_defs(main_root)
    root_arms = extract_execute_arms(main_root)
    if set(root_defs) != root_arms:
        errors.append(
            f"main_app/agent_tools.rs root tool mismatch: defs_only={sorted(set(root_defs)-root_arms)}, execute_only={sorted(root_arms-set(root_defs))}"
        )

    all_main_tools: list[str] = list(root_defs)
    submodules = ["project", "genre", "writing", "craft", "common_sense"]
    for sub in submodules:
        sub_path = root / f"frontend-rs/src/windows/main_app/agent_tools/{sub}.rs"
        sub_code = strip_rust_test_blocks(sub_path.read_text(encoding="utf-8"))
        defs = extract_tool_defs(sub_code)
        names = extract_names_const(sub_code)
        arms = extract_execute_arms(sub_code)
        if len(defs) != len(set(defs)):
            errors.append(f"agent_tools/{sub}.rs: duplicate tool definition in {defs}")
        if set(defs) != set(names) or set(defs) != arms:
            errors.append(
                f"agent_tools/{sub}.rs parity mismatch: defs={sorted(defs)}, NAMES={sorted(names)}, execute={sorted(arms)}"
            )
        all_main_tools.extend(defs)

    if len(all_main_tools) != len(set(all_main_tools)):
        seen: set[str] = set()
        dups = sorted({t for t in all_main_tools if t in seen or seen.add(t)})
        errors.append(f"Duplicate tool names across main_app agent_tools modules: {dups}")

    # Mode & episode gating checks in agent_tools.rs
    avail_match = re.search(r"fn available_definitions\(.*?\n\}", main_root, re.S)
    if not avail_match:
        errors.append("main_app/agent_tools.rs: missing fn available_definitions")
    else:
        avail_body = avail_match.group(0)
        for gated in ("continuePassage", "rewritePassage", "lineEditPassage", "editEpisode", "editEpisodeBatch"):
            if f'"{gated}"' not in avail_body:
                errors.append(f"main_app/agent_tools.rs::available_definitions: missing gating for '{gated}'")

    # Genre chat tools
    genre_chat_path = root / "frontend-rs/src/windows/genre_chat/tools.rs"
    genre_chat = strip_rust_test_blocks(genre_chat_path.read_text(encoding="utf-8"))
    genre_defs = extract_tool_defs(genre_chat)
    genre_arms = extract_execute_arms(genre_chat)
    if len(genre_defs) != len(set(genre_defs)):
        errors.append(f"genre_chat/tools.rs: duplicate tool definition in {genre_defs}")
    if set(genre_defs) != genre_arms:
        errors.append(
            f"genre_chat/tools.rs parity mismatch: defs_only={sorted(set(genre_defs)-genre_arms)}, execute_only={sorted(genre_arms-set(genre_defs))}"
        )

    return {
        "main_chat_tools": len(all_main_tools),
        "genre_chat_tools": len(genre_defs),
    }


def check_schema_subset(root: Path, errors: list[str]) -> None:
    tool_files = [
        root / "frontend-rs/src/windows/main_app/agent_tools.rs",
        *(root / "frontend-rs/src/windows/main_app/agent_tools").glob("*.rs"),
        root / "frontend-rs/src/windows/genre_chat/tools.rs",
    ]
    for path in tool_files:
        code = strip_rust_test_blocks(path.read_text(encoding="utf-8"))
        rel = path.relative_to(root).as_posix()
        for key in FORBIDDEN_SCHEMA_KEYS:
            if f'"{key}"' in code:
                errors.append(
                    f"{rel}: tool schema uses unsupported JSON Schema keyword '\"{key}\"' (not enforced by ai::tool_validation)"
                )
        if re.search(r'"type"\s*:\s*\[', code):
            errors.append(
                f"{rel}: tool schema uses array-valued '\"type\": [...]' (bypasses ai::tool_validation and breaks Gemini)"
            )
        if re.search(r'"additionalProperties"\s*:\s*true', code) and path.name != "project.rs":
            errors.append(
                f"{rel}: '\"additionalProperties\": true' is only permitted in agent_tools/project.rs (updateCharacter/updateWorldEntry)"
            )


def check_full_tauri_command_parity(root: Path, errors: list[str], advisories: list[str]) -> dict:
    lib_rs = (root / "src-tauri/src/lib.rs").read_text(encoding="utf-8")
    handler_match = re.search(r"tauri::generate_handler!\[(.*?)\]", lib_rs, re.S)
    registered = {
        item.strip().split("::")[-1]
        for item in (handler_match.group(1).split(",") if handler_match else [])
        if item.strip() and not item.strip().startswith("//")
    }

    invoked: set[str] = set()
    for rs_path in (root / "frontend-rs/src").rglob("*.rs"):
        code = strip_rust_test_blocks(rs_path.read_text(encoding="utf-8"))
        rel = rs_path.relative_to(root).as_posix()
        for cmd in re.findall(r'(?:invoke::(?:invoke|call)|core\.invoke)(?:::<[^>]+>)?\(\s*"([a-zA-Z0-9_]+)"', code):
            invoked.add(cmd)
            if cmd not in registered:
                errors.append(f"{rel}: invokes unregistered Tauri command '{cmd}'")
        for lit in re.findall(r'"([a-z][a-z0-9_]+)"', code):
            if lit in registered:
                invoked.add(lit)
    for html_path in root.glob("*.html"):
        html_code = html_path.read_text(encoding="utf-8")
        for lit in re.findall(r'"([a-z][a-z0-9_]+)"', html_code):
            if lit in registered:
                invoked.add(lit)

    unreferenced_backend = sorted(registered - invoked)
    if unreferenced_backend:
        advisories.append(
            f"Registered Tauri commands with zero Rust/JS callers in frontend-rs: {unreferenced_backend}"
        )

    return {
        "registered_tauri_commands": len(registered),
        "frontend_invoked_commands": len(invoked),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report-advisories", action="store_true", help="Report unreferenced backend commands")
    parser.add_argument("--json", action="store_true", help="Emit JSON output")
    args = parser.parse_args()

    root = find_repo_root()
    errors: list[str] = []
    advisories: list[str] = []

    stats = {}
    stats.update(check_tool_catalogs(root, errors))
    check_schema_subset(root, errors)
    stats.update(check_full_tauri_command_parity(root, errors, advisories))

    ok = len(errors) == 0
    result = {
        "check": "verify_agent_tools",
        "ok": ok,
        "stats": stats,
        "errors": errors,
        "advisories": advisories if args.report_advisories else [],
    }

    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        status = "PASS" if ok else "FAIL"
        print(f"[verify_agent_tools] {status} — stats={stats}")
        for err in errors:
            print(f"  [ERROR] {err}")
        if args.report_advisories:
            for adv in advisories:
                print(f"  [ADVISORY] {adv}")

    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
