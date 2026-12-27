# Antigravity dynamic workflow script (`run_workflow` tool).
# Performs a full-surface audit across LITRA's 5 AI, prompt, craft, and agent-tool subsystems.

import json
import subprocess
import sys

_args = globals().get("args") or {}
focus = str(_args.get("focus") or "").strip()
max_tokens = int(_args.get("max_tokens") or 900_000)
max_seconds = int(_args.get("max_seconds") or 600)
reviewer_model = _args.get("model") or "inherit"

phase("1. Deterministic Static Contract Verification")

static_proc = subprocess.run(
    [sys.executable, ".agents/skills/litra-ai-audit/scripts/run_all_checks.py", "--report-advisories", "--json"],
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
)
static_json = static_proc.stdout.strip() or static_proc.stderr.strip()
log(f"run_all_checks.py exit_code={static_proc.returncode}")

SLICE_SCHEMA = {
    "type": "object",
    "properties": {
        "slice": {"type": "string"},
        "findings": {
            "type": "array",
            "items": {
                "type": "object",
                "properties": {
                    "severity": {"type": "string", "enum": ["critical", "major", "minor", "advisory"]},
                    "location": {"type": "string"},
                    "title": {"type": "string"},
                    "details": {"type": "string"},
                    "recommendation": {"type": "string"},
                },
                "required": ["severity", "location", "title", "details", "recommendation"],
            },
        },
    },
    "required": ["slice", "findings"],
}

SLICES = [
    (
        "Backend Config, Wire Types & Effort Control",
        ".agents/skills/litra-ai-workflows/SKILL.md",
        "`src-tauri/src/ai/{config,types,effort_control,models,transport}.rs`, `src-tauri/src/ai/providers/*.rs`, "
        "`config/default-providers.json`, and `frontend-rs/src/ai/capability.rs`",
    ),
    (
        "SSE Stream State, Multi-Turn Replay & OAuth Store",
        ".agents/skills/litra-ai-workflows/SKILL.md",
        "`src-tauri/src/ai/stream/*.rs`, `src-tauri/src/ai/messages/*.rs`, `src-tauri/src/ai/auth/store.rs`, "
        "`src-tauri/src/ai/oauth/*.rs`, `src-tauri/src/codex_oauth.rs`, and `frontend-rs/src/runtime/ai.rs`",
    ),
    (
        "Fiction Generation Pipelines, Craft & Prompt Framing",
        ".agents/skills/litra-prompts-and-craft/SKILL.md",
        "`frontend-rs/src/ai/{prompt_data,draft_checks,plan_beats,style_fingerprint,structured_output}.rs`, "
        "`frontend-rs/src/windows/main_app/prompt_context.rs`, and `frontend-rs/src/windows/main_app/generation/**`",
    ),
    (
        "Main Chat Agent Loop, Tool Validation & Hashline",
        ".agents/skills/litra-agent-tools/SKILL.md",
        "`frontend-rs/src/ai/tool_validation.rs`, `frontend-rs/src/hashline/**`, "
        "`frontend-rs/src/windows/main_app/{ai_actions,agent_tools,hashline_tools}.rs`, and `agent_tools/*.rs`",
    ),
    (
        "Genre Induction, Blueprint & Folder Import Reconciliation",
        ".agents/skills/litra-genre-workflows/SKILL.md",
        "`frontend-rs/src/data/genres/*.rs`, `frontend-rs/src/windows/{genre_chat,genre_library}/*.rs`, "
        "`frontend-rs/src/windows/main_app/agent_tools/genre.rs`, and `frontend-rs/src/windows/main_app/imports/*.rs`",
    ),
]

phase("2. Parallel 5-Slice AI Surface Audit")


async def audit_all_slices(scope):
    focus_clause = f"\nPriority user focus: {focus}\n" if focus else ""

    def run_slice(item):
        slice_name, skill_path, target_paths = item
        prompt = f"""READ-ONLY SURFACE AUDIT ({slice_name}):
Do NOT modify any files or run live network/credential operations.

1. Read `{skill_path}` and its `references/` files to load the intended contracts.
2. Inspect {target_paths}.{focus_clause}
3. Hunt for hidden implementation malfunctions, silent failures, contract drift between prompts/schemas/parsers/wire protocols, race/cancellation hazards, or UTF-8/UTF-16/RefCell bugs.

Static baseline output:
{static_json[:6000]}

Write `title`, `details`, and `recommendation` in concise Japanese with exact `file:line` references in `location`, then call `finish`."""
        return agent(
            prompt=prompt,
            schema=SLICE_SCHEMA,
            role=slice_name,
            type_name="self",
            workspace="inherit",
            model=reviewer_model,
        )

    results = await parallel(SLICES, run_slice)
    log("5-slice audit tokens:", tokens_used(scope))
    return results


try:
    slice_reports = await with_budget(
        audit_all_slices,
        max_tokens=max_tokens,
        max_agents=len(SLICES) + 1,
        max_seconds=max_seconds,
    )
except BudgetExceeded as exc:
    log("Surface audit stopped by budget:", exc)
    raise

phase("3. Cross-Domain Verification & Final Japanese Report")

final_markdown = await agent(
    prompt=f"""READ-ONLY SYNTHESIS:
Combine the deterministic static verifier output and the 5 subsystem audit reports below into one structured Japanese Markdown audit report.
- Verify cross-slice interactions (e.g., frontend agent_tools <-> backend messages/stream; generation/mod.rs <-> old_prompts.rs/craft.rs).
- Deduplicate findings, sort by severity (`critical` > `major` > `minor` > `advisory`), and clearly separate confirmed defects from intentional design choices.
- Call `finish` with the final Markdown string.

Static baseline:
{static_json[:6000]}

Subsystem reports:
{json.dumps(slice_reports, ensure_ascii=False, indent=2)}
""",
    schema={"type": "string"},
    role="AI Surface Synthesis Lead",
    type_name="self",
    workspace="inherit",
    model=reviewer_model,
)

log("Total workflow token usage:", tokens_used())
print(final_markdown)
