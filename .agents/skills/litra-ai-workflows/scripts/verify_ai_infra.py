#!/usr/bin/env python3
"""Deterministic static verifier for LITRA's AI transport, provider catalog, and headless test harness."""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

VALID_API_TYPES = {
    "openai-chat",
    "openai-responses",
    "anthropic-messages",
    "google-generate-content",
}

AI_TAURI_PREFIXES = (
    "ai_",
    "oauth_",
    "start_copilot_",
    "cancel_copilot_",
    "start_codex_",
    "cancel_codex_",
    "secret_",
    "web_search",
    "web_fetch",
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


def check_headless_harness(root: Path, errors: list[str], advisories: list[str]) -> dict:
    ai_mod_path = root / "src-tauri" / "src" / "ai" / "mod.rs"
    build_rs_path = root / "scripts" / "ai-connection-tests" / "build.rs"

    ai_mod = ai_mod_path.read_text(encoding="utf-8")
    build_rs = build_rs_path.read_text(encoding="utf-8")

    if "use std::" not in ai_mod:
        errors.append(
            "src-tauri/src/ai/mod.rs: missing 'use std::' anchor required by scripts/ai-connection-tests/build.rs"
        )
    else:
        header = ai_mod[: ai_mod.index("use std::")]
        declared_mods = sorted(re.findall(r"(?:pub(?:\([^)]*\))?\s+)?mod\s+([a-zA-Z0-9_]+)\s*;", header))
        array_match = re.search(r"for\s+name\s+in\s*\[(.*?)\]", build_rs, re.S)
        if not array_match:
            errors.append("scripts/ai-connection-tests/build.rs: could not parse module list in 'for name in [...]'")
            harness_mods = []
        else:
            harness_mods = sorted(re.findall(r'"([a-zA-Z0-9_]+)"', array_match.group(1)))
            if declared_mods != harness_mods:
                missing_in_harness = sorted(set(declared_mods) - set(harness_mods))
                extra_in_harness = sorted(set(harness_mods) - set(declared_mods))
                errors.append(
                    f"ai-connection-tests/build.rs module drift: missing={missing_in_harness}, extra={extra_in_harness}"
                )
        for mod_name in declared_mods:
            f1 = root / "src-tauri" / "src" / "ai" / f"{mod_name}.rs"
            f2 = root / "src-tauri" / "src" / "ai" / mod_name / "mod.rs"
            if not f1.exists() and not f2.exists():
                errors.append(f"src-tauri/src/ai/mod.rs: module '{mod_name}' has neither {mod_name}.rs nor {mod_name}/mod.rs")

        if 'println!("cargo:rerun-if-changed={}", path.display());' in build_rs and "walk" not in build_rs.lower():
            advisories.append(
                "scripts/ai-connection-tests/build.rs only emits cargo:rerun-if-changed for src-tauri/src/ai/mod.rs "
                "(submodule edits still recompile via #[path], but adding/removing files under submodules does not re-run build.rs unless mod.rs or build.rs changes)."
            )
        return {"ai_submodules": declared_mods}
    return {"ai_submodules": []}


def check_default_providers(root: Path, errors: list[str], advisories: list[str]) -> dict:
    catalog_path = root / "config" / "default-providers.json"
    raw = json.loads(catalog_path.read_text(encoding="utf-8"))
    providers = raw.get("providers") if isinstance(raw, dict) else raw
    if not isinstance(providers, list) or not providers:
        errors.append("config/default-providers.json: expected non-empty provider list")
        return {"provider_count": 0, "model_count": 0}

    seen_providers: set[str] = set()
    total_models = 0
    for entry in providers:
        pid = entry.get("id")
        if not pid or not isinstance(pid, str):
            errors.append("config/default-providers.json: provider entry missing string 'id'")
            continue
        if pid in seen_providers:
            errors.append(f"config/default-providers.json: duplicate provider id '{pid}'")
        seen_providers.add(pid)

        connections = entry.get("connections") or entry.get("endpoints") or []
        conn_ids: set[str] = set()
        if connections:
            for conn in connections:
                cid = conn.get("id")
                api_type = conn.get("apiType")
                if not cid:
                    errors.append(f"default-providers.json [{pid}]: connection missing 'id'")
                elif cid in conn_ids:
                    errors.append(f"default-providers.json [{pid}]: duplicate connection id '{cid}'")
                else:
                    conn_ids.add(cid)
                if api_type not in VALID_API_TYPES:
                    errors.append(f"default-providers.json [{pid}/{cid}]: invalid apiType '{api_type}'")
            default_conn = entry.get("defaultConnection")
            if default_conn and default_conn not in conn_ids:
                errors.append(
                    f"default-providers.json [{pid}]: defaultConnection '{default_conn}' not in {sorted(conn_ids)}"
                )
        else:
            api_type = entry.get("apiType")
            if api_type not in VALID_API_TYPES:
                errors.append(f"default-providers.json [{pid}]: missing connections and invalid apiType '{api_type}'")

        models = entry.get("models") or []
        model_ids: set[str] = set()
        for m in models:
            mid = m.get("id")
            if not mid:
                errors.append(f"default-providers.json [{pid}]: model missing 'id'")
                continue
            if mid in model_ids:
                errors.append(f"default-providers.json [{pid}]: duplicate model id '{mid}'")
            model_ids.add(mid)
            total_models += 1

            if pid == "openai" and "deepseekReasoningEffort" in m:
                errors.append(f"default-providers.json [{pid}/{mid}]: leaked deepseekReasoningEffort into openai model")
            if pid == "deepseek" and "openaiReasoningEffort" in m:
                errors.append(f"default-providers.json [{pid}/{mid}]: leaked openaiReasoningEffort into deepseek model")
            if conn_ids and m.get("connection") and m["connection"] not in conn_ids:
                errors.append(
                    f"default-providers.json [{pid}/{mid}]: model connection '{m['connection']}' not in {sorted(conn_ids)}"
                )

        default_model = entry.get("defaultModel")
        if entry.get("modelSelection") == "fixed" and models and default_model and default_model not in model_ids:
            errors.append(
                f"default-providers.json [{pid}]: fixed-catalog defaultModel '{default_model}' not found in models"
            )

    return {"provider_count": len(seen_providers), "model_count": total_models}


def check_ai_ipc_parity(root: Path, errors: list[str], advisories: list[str]) -> dict:
    lib_rs = (root / "src-tauri" / "src" / "lib.rs").read_text(encoding="utf-8")
    handler_match = re.search(r"tauri::generate_handler!\[(.*?)\]", lib_rs, re.S)
    if not handler_match:
        errors.append("src-tauri/src/lib.rs: could not locate tauri::generate_handler![...]")
        return {}

    registered = {
        item.strip().split("::")[-1]
        for item in handler_match.group(1).split(",")
        if item.strip() and not item.strip().startswith("//")
    }

    ai_backend_files = [
        *(root / "src-tauri" / "src" / "ai").rglob("*.rs"),
        root / "src-tauri" / "src" / "codex_oauth.rs",
        root / "src-tauri" / "src" / "secrets.rs",
        root / "src-tauri" / "src" / "web_search.rs",
        root / "src-tauri" / "src" / "web_fetch.rs",
    ]
    declared_ai_cmds: set[str] = set()
    for path in ai_backend_files:
        if not path.exists():
            continue
        text = strip_rust_test_blocks(path.read_text(encoding="utf-8"))
        for fn_name in re.findall(
            r"#\[(?:tauri::)?command[^\]]*\]\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([a-zA-Z0-9_]+)",
            text,
        ):
            declared_ai_cmds.add(fn_name)
            if fn_name not in registered:
                errors.append(f"{path.relative_to(root)}: #[tauri::command] '{fn_name}' not registered in lib.rs")

    invoked_ai_cmds: set[str] = set()
    for path in (root / "frontend-rs" / "src").rglob("*.rs"):
        text = strip_rust_test_blocks(path.read_text(encoding="utf-8"))
        for cmd in re.findall(r'invoke(?:::<[^>]+>)?\(\s*"([a-zA-Z0-9_]+)"', text):
            if cmd.startswith(AI_TAURI_PREFIXES):
                invoked_ai_cmds.add(cmd)
                if cmd not in registered:
                    errors.append(f"{path.relative_to(root)}: invokes unregistered AI/Auth/Web command '{cmd}'")

    # Check dead TS ports still remain marked dead_code so nobody mistakes them for live wiring without noticing
    dead_ports = []
    for rel in [
        "frontend-rs/src/ai/role_settings.rs",
        "frontend-rs/src/ai/provider_options.rs",
    ]:
        p = root / rel
        if p.exists() and "#![allow(dead_code)]" in p.read_text(encoding="utf-8"):
            dead_ports.append(rel)
    if dead_ports:
        advisories.append(
            f"Unwired TS port modules present ({', '.join(dead_ports)}): live config/wire resolution is in src-tauri/src/ai/{{config,types}}.rs."
        )

    return {
        "declared_ai_commands": len(declared_ai_cmds),
        "invoked_ai_commands": len(invoked_ai_cmds),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report-advisories", action="store_true", help="Print non-fatal architectural advisories")
    parser.add_argument("--run-headless", action="store_true", help="Also run scripts/ai-connection-tests cargo test")
    parser.add_argument("--json", action="store_true", help="Emit JSON output")
    args = parser.parse_args()

    root = find_repo_root()
    errors: list[str] = []
    advisories: list[str] = []

    stats = {}
    stats.update(check_headless_harness(root, errors, advisories))
    stats.update(check_default_providers(root, errors, advisories))
    stats.update(check_ai_ipc_parity(root, errors, advisories))

    if args.run_headless and not errors:
        proc = subprocess.run(
            ["cargo", "test", "--locked", "--manifest-path", "scripts/ai-connection-tests/Cargo.toml"],
            cwd=root,
            capture_output=True,
            text=True,
        )
        stats["headless_tests_passed"] = proc.returncode == 0
        if proc.returncode != 0:
            errors.append(f"scripts/ai-connection-tests failed:\n{proc.stdout}\n{proc.stderr}".strip())

    result = {
        "check": "verify_ai_infra",
        "ok": len(errors) == 0,
        "stats": stats,
        "errors": errors,
        "advisories": advisories if args.report_advisories else [],
    }

    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        status = "PASS" if result["ok"] else "FAIL"
        print(f"[verify_ai_infra] {status} — stats={stats}")
        for err in errors:
            print(f"  [ERROR] {err}")
        if args.report_advisories:
            for adv in advisories:
                print(f"  [ADVISORY] {adv}")

    return 0 if result["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
