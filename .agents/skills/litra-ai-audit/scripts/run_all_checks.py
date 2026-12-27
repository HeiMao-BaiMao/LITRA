#!/usr/bin/env python3
"""Unified runner for LITRA's static AI/prompt/tool contract checks and offline Rust regression suites."""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
import time
from pathlib import Path


def find_repo_root() -> Path:
    here = Path(__file__).resolve()
    for parent in [here, *here.parents]:
        if (parent / "frontend-rs" / "Cargo.toml").exists() and (parent / "src-tauri" / "Cargo.toml").exists():
            return parent
    raise RuntimeError("Could not locate LITRA repository root")


def run_step(name: str, cmd: list[str], cwd: Path, parse_json: bool = False) -> dict:
    started = time.monotonic()
    proc = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, encoding="utf-8", errors="replace")
    elapsed = round(time.monotonic() - started, 2)
    payload = None
    if parse_json and proc.stdout.strip():
        try:
            payload = json.loads(proc.stdout)
        except json.JSONDecodeError:
            payload = None
    return {
        "name": name,
        "command": " ".join(cmd),
        "ok": proc.returncode == 0,
        "exit_code": proc.returncode,
        "duration_sec": elapsed,
        "report": payload,
        "stdout": "" if payload is not None else proc.stdout.strip(),
        "stderr": proc.stderr.strip(),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report-advisories", action="store_true", help="Include architectural/drift advisories")
    parser.add_argument("--cargo", action="store_true", help="Also run frontend unit tests, wasm check, and headless AI tests")
    parser.add_argument("--tauri", action="store_true", help="Also run src-tauri clippy (-D warnings) and cargo test")
    parser.add_argument("--licenses", action="store_true", help="Also verify third-party license files have no drift")
    parser.add_argument("--json", action="store_true", help="Emit aggregated JSON report")
    args = parser.parse_args()

    root = find_repo_root()
    skills_dir = root / ".agents" / "skills"
    py = sys.executable

    adv_flag = ["--report-advisories"] if args.report_advisories else []
    steps: list[tuple[str, list[str], bool]] = [
        (
            "ai_infra_contracts",
            [py, str(skills_dir / "litra-ai-workflows/scripts/verify_ai_infra.py"), "--json", *adv_flag],
            True,
        ),
        (
            "prompt_and_craft_contracts",
            [py, str(skills_dir / "litra-prompts-and-craft/scripts/verify_prompt_contracts.py"), "--json", *adv_flag],
            True,
        ),
        (
            "agent_tools_contracts",
            [py, str(skills_dir / "litra-agent-tools/scripts/verify_agent_tools.py"), "--json", *adv_flag],
            True,
        ),
        (
            "genre_induction_contracts",
            [py, str(skills_dir / "litra-genre-workflows/scripts/verify_genre_contracts.py"), "--json", *adv_flag],
            True,
        ),
        ("git_diff_whitespace", ["git", "diff", "--check"], False),
    ]

    if args.cargo:
        steps.extend(
            [
                (
                    "frontend_unit_tests",
                    ["cargo", "test", "--locked", "--manifest-path", "frontend-rs/Cargo.toml", "--lib"],
                    False,
                ),
                (
                    "frontend_wasm_check",
                    [
                        "cargo",
                        "check",
                        "--locked",
                        "--manifest-path",
                        "frontend-rs/Cargo.toml",
                        "--target",
                        "wasm32-unknown-unknown",
                    ],
                    False,
                ),
                (
                    "headless_ai_connection_tests",
                    ["cargo", "test", "--locked", "--manifest-path", "scripts/ai-connection-tests/Cargo.toml"],
                    False,
                ),
            ]
        )

    if args.tauri:
        steps.extend(
            [
                (
                    "tauri_backend_clippy",
                    [
                        "cargo",
                        "clippy",
                        "--locked",
                        "--manifest-path",
                        "src-tauri/Cargo.toml",
                        "--all-targets",
                        "--",
                        "-D",
                        "warnings",
                    ],
                    False,
                ),
                (
                    "tauri_backend_tests",
                    ["cargo", "test", "--locked", "--manifest-path", "src-tauri/Cargo.toml"],
                    False,
                ),
            ]
        )

    if args.licenses:
        steps.extend(
            [
                ("generate_licenses", ["node", "scripts/generate-licenses.mjs"], False),
                (
                    "license_drift_diff",
                    [
                        "git",
                        "diff",
                        "--exit-code",
                        "--",
                        "public/third-party-licenses.json",
                        "legal/THIRD_PARTY_LICENSES.json",
                        "legal/THIRD_PARTY_LICENSES.md",
                    ],
                    False,
                ),
            ]
        )

    results = [run_step(name, cmd, root, parse_json=is_json) for name, cmd, is_json in steps]
    overall_ok = all(r["ok"] for r in results)

    summary = {
        "ok": overall_ok,
        "total_steps": len(results),
        "passed_steps": sum(1 for r in results if r["ok"]),
        "results": results,
    }

    if args.json:
        print(json.dumps(summary, ensure_ascii=False, indent=2))
    else:
        banner = "ALL CHECKS PASSED" if overall_ok else "CHECKS FAILED"
        print(f"=== LITRA AI Verification Suite: {banner} ({summary['passed_steps']}/{summary['total_steps']}) ===")
        for r in results:
            mark = "PASS" if r["ok"] else "FAIL"
            print(f"- [{mark}] {r['name']} ({r['duration_sec']}s)")
            rep = r.get("report")
            if rep:
                if rep.get("stats"):
                    print(f"    stats: {rep['stats']}")
                for err in rep.get("errors", []):
                    print(f"    [ERROR] {err}")
                if args.report_advisories:
                    for adv in rep.get("advisories", []):
                        print(f"    [ADVISORY] {adv}")
            elif not r["ok"]:
                if r["stdout"]:
                    print(f"    stdout: {r['stdout'][:1200]}")
                if r["stderr"]:
                    print(f"    stderr: {r['stderr'][:1200]}")

    return 0 if overall_ok else 1


if __name__ == "__main__":
    sys.exit(main())
