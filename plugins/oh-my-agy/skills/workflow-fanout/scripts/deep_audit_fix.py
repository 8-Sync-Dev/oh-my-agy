"""Official oh-my-agy run_workflow template: 4-Angle Parallel Audit & Fix."""

scope = args.get("scope", ".")
verify_cmd = args.get("verify_cmd", "")
apply_fixes = bool(args.get("apply_fixes", True))

angles = [
    ("Correctness & Edge Cases", "Inspect logic bugs, error handling, race conditions, and boundary cases."),
    ("Security & Permissions", "Inspect command injection, path traversal, secret leaks, and unsafe writes."),
    ("Performance & Memory", "Inspect hot loops, unnecessary allocations, O(N^2) paths, and blocking I/O."),
    ("Test Coverage", "Inspect missing unit/integration tests and flaky assertions."),
]

phase("1. Parallel 4-Angle Audit")
finding_schema = {
    "type": "array",
    "items": {
        "type": "object",
        "properties": {
            "severity": {"type": "string"},
            "file": {"type": "string"},
            "issue": {"type": "string"},
            "fix": {"type": "string"},
        },
        "required": ["severity", "file", "issue", "fix"],
    },
}

audit_results = await parallel(
    angles,
    lambda item: agent(
        f"Audit `{scope}` focusing strictly on {item[0]}: {item[1]}\n"
        f"Return only concrete, high-signal findings (empty array if clean).",
        schema=finding_schema,
        role=f"Audit: {item[0]}",
        type_name="self",
        model="flash",
    ),
)

all_findings = [f for batch in audit_results for f in batch]
log(f"Audit complete: {len(all_findings)} total finding(s)")

if apply_fixes and all_findings:
    phase("2. Apply Fixes & Verify")
    summary = await agent(
        f"Deduplicate and fix the valid high/medium severity findings below in `{scope}`, "
        f"then run `{verify_cmd or 'project tests'}` to prove everything passes:\n\n{all_findings}",
        schema={"type": "string"},
        role="Bug Hunter & Verifier",
        type_name="self",
    )
    log(summary)
    summary
else:
    all_findings
