# Antigravity dynamic workflow script (`run_workflow` tool).
# Audits uncommitted or branch AI changes across 4 specialized contract angles in parallel.

import json
import subprocess
import sys

_args = globals().get("args") or {}
base_ref = str(_args.get("base_ref") or "HEAD")
max_tokens = int(_args.get("max_tokens") or 600_000)
max_seconds = int(_args.get("max_seconds") or 420)
reviewer_model = _args.get("model") or "inherit"

phase("1. Deterministic Static Baseline & Diff Snapshot")

static_proc = subprocess.run(
    [sys.executable, ".agents/skills/litra-ai-audit/scripts/run_all_checks.py", "--report-advisories", "--json"],
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
)
static_report = static_proc.stdout.strip() or static_proc.stderr.strip()
log(f"Static contract runner exit_code={static_proc.returncode}")

diff_stat_proc = subprocess.run(
    ["git", "diff", "--stat", base_ref],
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
)
status_proc = subprocess.run(
    ["git", "status", "-sb"],
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
)
diff_overview = (
    f"git status -sb:\n{status_proc.stdout.strip()}\n\n"
    f"git diff --stat {base_ref}:\n{diff_stat_proc.stdout.strip() or '(no tracked diff against ' + base_ref + ')'}"
)
log(diff_overview)

FINDING_SCHEMA = {
    "type": "object",
    "properties": {
        "angle": {"type": "string"},
        "verdict": {"type": "string", "enum": ["pass", "warn", "fail"]},
        "findings": {
            "type": "array",
            "items": {
                "type": "object",
                "properties": {
                    "severity": {"type": "string", "enum": ["critical", "major", "minor", "advisory"]},
                    "file": {"type": "string"},
                    "summary": {"type": "string"},
                    "evidence": {"type": "string"},
                    "fix": {"type": "string"},
                },
                "required": ["severity", "file", "summary", "evidence", "fix"],
            },
        },
        "checked_files": {"type": "array", "items": {"type": "string"}},
    },
    "required": ["angle", "verdict", "findings", "checked_files"],
}

ANGLES = [
    (
        "AI Transport, Roles & OAuth Auditor",
        ".agents/skills/litra-ai-workflows/SKILL.md",
        "Check role resolution (chat/writing/judgment/background isolation), reasoning/thinking wire serialization, "
        "effort_control, SSE stream completion/replay invariants, OAuth chunks:v2 safety, dead TS ports vs live "
        "src-tauri/src/ai/{config,types}.rs, and scripts/ai-connection-tests/build.rs sync.",
    ),
    (
        "Prompt Framing, Craft & Schema Auditor",
        ".agents/skills/litra-prompts-and-craft/SKILL.md",
        "Check ai::prompt_data::format_reference_data escaping, single-pass render_template (no chained .replace), "
        "live old_prompts.rs vs dead .txt traps, English machine schema/enum keys vs Japanese prose output rules, "
        "POV Modes 1-4 Type A/B rules, and parser/heading parity.",
    ),
    (
        "Agent Tools, Hashline & State Safety Auditor",
        ".agents/skills/litra-agent-tools/SKILL.md",
        "Check available_definitions mode/episode gating, tool_validation JSON Schema subset compliance (no anyOf/oneOf/"
        "array-typed 'type'), hashline [episodeId#TAG] & seen_lines safety, UTF-16/UTF-8 editor boundaries, "
        "no RefCell<State> borrows held across .await, and character/world ID immutability.",
    ),
    (
        "Regression Tests & Verification Auditor",
        ".agents/skills/litra-ai-audit/SKILL.md",
        "Check whether every changed boundary has deterministic offline regression tests (host unit tests in frontend-rs, "
        "headless loop tests in scripts/ai-connection-tests, adversarial </reference_data> or {{placeholder}} inputs, "
        "split SSE / cancellation / error cases) and flag untested failure paths.",
    ),
]

phase("2. Parallel 4-Angle Contract Audit")


async def run_parallel_audit(scope):
    def spawn_reviewer(item):
        role_title, skill_path, checklist = item
        prompt = f"""READ-ONLY AUDIT TASK ({role_title}):
Do NOT edit, write, or delete any files, and do NOT access live credentials or external APIs.

1. Read `{skill_path}` and its linked `references/` files as needed.
2. Inspect the current repository changes against `{base_ref}` (`git diff {base_ref}` and any untracked files shown below).
3. Audit strictly for your assigned domain:
   {checklist}

Context snapshot:
{diff_overview}

Static contract check JSON output:
{static_report[:8000]}

Write all human-readable `summary`, `evidence`, and `fix` fields in concise Japanese (preserving exact file paths, symbol names, and schema keys). Report only concrete, evidence-backed issues or contract risks, and finish by calling `finish` matching the required JSON schema."""
        return agent(
            prompt=prompt,
            schema=FINDING_SCHEMA,
            role=role_title,
            type_name="self",
            workspace="inherit",
            model=reviewer_model,
        )

    reviews = await parallel(ANGLES, spawn_reviewer)
    log("Parallel audit tokens:", tokens_used(scope))
    return reviews


try:
    angle_results = await with_budget(
        run_parallel_audit,
        max_tokens=max_tokens,
        max_agents=len(ANGLES) + 1,
        max_seconds=max_seconds,
    )
except BudgetExceeded as exc:
    log("Audit stopped early due to budget:", exc)
    raise

phase("3. Synthesis & Deduplicated Report")

synthesis_prompt = f"""READ-ONLY SYNTHESIS TASK:
Aggregate and cross-check the 4 parallel LITRA AI audit results below together with the deterministic static check result.
- Deduplicate overlapping findings and discard speculative claims without code evidence.
- Rank confirmed issues in order: `critical` -> `major` -> `minor` -> `advisory`.
- Distinguish what was verified statically/offline vs what still requires desktop/live-provider QA.
- Output a clear, actionable Markdown report in Japanese via `finish`.

Static check exit code: {static_proc.returncode}
Parallel audit JSON results:
{json.dumps(angle_results, ensure_ascii=False, indent=2)}
"""

final_report = await agent(
    prompt=synthesis_prompt,
    schema={"type": "string"},
    role="Lead AI Audit Synthesizer",
    type_name="self",
    workspace="inherit",
    model=reviewer_model,
)

log("Total workflow token usage:", tokens_used())
print(final_report)
