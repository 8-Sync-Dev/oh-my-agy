"""Official oh-my-agy run_workflow template: 3-Phase Map-Reduce Implementation."""

goal = args.get("goal", "")
verify_cmd = args.get("verify_cmd", "")
if not goal:
    raise ValueError("args['goal'] is required")

phase("1. Discover & Slice")
plan_schema = {
    "type": "object",
    "properties": {
        "slices": {
            "type": "array",
            "items": {
                "type": "object",
                "properties": {
                    "title": {"type": "string"},
                    "files": {"type": "array", "items": {"type": "string"}},
                    "instructions": {"type": "string"},
                },
                "required": ["title", "files", "instructions"],
            },
        }
    },
    "required": ["slices"],
}

plan = await agent(
    f"Decompose this goal into 2 to 5 independent, non-overlapping file slices "
    f"that can be implemented in parallel:\n\n{goal}",
    schema=plan_schema,
    role="Architect Planner",
    type_name="self",
)
slices = plan["slices"]
log(f"Planned {len(slices)} parallel slice(s)")

phase("2. Parallel Implement")
impl_schema = {
    "type": "object",
    "properties": {
        "slice": {"type": "string"},
        "modified_files": {"type": "array", "items": {"type": "string"}},
        "summary": {"type": "string"},
    },
    "required": ["slice", "modified_files", "summary"],
}

results = await parallel(
    slices,
    lambda s: agent(
        f"Implement slice '{s['title']}' for overall goal: {goal}\n"
        f"Owned files: {s['files']}\n"
        f"Instructions: {s['instructions']}\n"
        f"Write clean code and unit tests, verify compilation, then call finish.",
        schema=impl_schema,
        role=f"Implement: {s['title']}",
        type_name="self",
        workspace="share",
    ),
)
for r in results:
    log(f"Completed {r['slice']}: {r['summary']}")

phase("3. Integrate & Verify")
verify_prompt = (
    f"Review and verify all implemented slices for goal: {goal}\n"
    f"Slice reports: {results}\n"
    f"Run verification command: {verify_cmd or 'appropriate build and test commands'}.\n"
    f"Return a concise PASS/FAIL summary."
)
verdict = await agent(
    verify_prompt,
    schema={"type": "string"},
    role="Verifier QA",
    type_name="self",
)
log(verdict)
verdict
