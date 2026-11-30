---
name: workflow-fanout
description: >-
  Run official Antigravity Python run_workflow scripts for parallel multi-agent
  map-reduce implementation and multi-angle codebase audit-and-fix pipelines.
  Use when a task fans out across many files, modules, or review angles.
---

# Parallel Multi-Agent Workflows (`run_workflow`)

This skill bundles two ready-to-run official `run_workflow` Python scripts under `./scripts/`:

1. **`./scripts/map_reduce_implement.py`** — 3-phase `Discover & Slice` → `Parallel Implement` (`workspace="share"`) → `Verify` pipeline.
2. **`./scripts/deep_audit_fix.py`** — 4-angle parallel audit (`Correctness`, `Security`, `Performance`, `Tests`) → deduplicated surgical fixes → verification.

## How to Run

### 1. Map-Reduce Parallel Implementation

Call `run_workflow` with `ScriptPath` pointing to `./scripts/map_reduce_implement.py` (resolved to its absolute path) and `Args`:

```json
{
  "goal": "Implement and test feature X across all backend modules",
  "verify_cmd": "cargo test"
}
```

### 2. Multi-Angle Deep Audit & Fix

Call `run_workflow` with `ScriptPath` pointing to `./scripts/deep_audit_fix.py` and `Args`:

```json
{
  "scope": "src/",
  "verify_cmd": "cargo test",
  "apply_fixes": true
}
```

## Notes

- Ensure Full YOLO / Harness mode is active (`oh-my-agy harness on`) before launching unattended `run_workflow` scripts, because workflow agents cannot prompt interactively for tool permissions.
- Results from each phase are logged via `log()` and returned in the `run_workflow` output.
