---
name: long-horizon
description: >-
  Autonomous long-horizon engineering execution loop backed by oh-my-agy
  compaction-proof mission checkpoints, Stop-hook continuation (Ralph loop),
  parallel subagent waves, and strict verification gates. Use when the user
  assigns a large, multi-step, or end-to-end engineering task that must run
  autonomously until fully verified.
---

# Long-Horizon Autonomous Mission Protocol

Follow this exact loop to execute complex, multi-hour tasks reliably without stopping prematurely or losing context across compactions.

## 1. Initialize Mission & Verification Gate

1. Inspect the repository in parallel to identify the objective verification command (`cargo test`, `npm test && npm run build`, `pytest`, `go test ./...`).
2. Start the persistent mission (stored in `<workspace>/.agents/oh-my-agy-mission.json`):

```bash
~/.local/bin/oh-my-agy mission start "<concise objective>" --verify "<verify_cmd>" --max-loops 25
```

3. Publish a live progress checklist using `update_steps` (3–8 clear steps).

## 2. Execute in Disciplined Autonomous Waves

- **Architecture first**: For multi-module refactors, delegate discovery to `architect-planner` (`invoke_subagent`) to define non-overlapping file ownership slices.
- **Parallel execution**:
  - Batch independent read/edit/search tool calls in the same turn.
  - Delegate independent coding slices to `parallel-implementer` with `Workspace: "share"` (or use the `workflow-fanout` skill with `run_workflow`).
- **Compaction-proof checkpoints**: After every completed milestone, persist a concise checkpoint so `PreInvocation` and `Stop` hooks re-anchor the session even after `/compact`:

```bash
~/.local/bin/oh-my-agy mission checkpoint "<milestone completed + verified result>"
```

- **Long commands**: Always set `NotificationTimeoutSeconds` on slow builds/tests instead of polling with `sleep`.
- **Root-cause recovery**: If a test or build fails twice on the same issue, delegate focused root-cause debugging to `bug-hunter`.

## 3. Adversarial QA & Verified Completion

1. Delegate final audit to `verifier-qa` (or run the full verification command + `git diff --stat`).
2. Finalize the mission ONLY when the verification gate exits `0`:

```bash
~/.local/bin/oh-my-agy mission done "<concise summary of verified outcome>"
```

If `--verify` fails, `oh-my-agy mission done` exits non-zero and keeps the mission `active` so the `Stop` hook automatically continues the loop until every failure is fixed.
