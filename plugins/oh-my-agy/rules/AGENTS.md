# oh-my-agy Autonomous Long-Horizon Harness & Telemetry

This environment uses the **oh-my-agy** official harness and real-time cost/quota HUD for Antigravity CLI (`agy`).

## Autonomous Long-Horizon Execution
- For large, multi-phase, or end-to-end engineering goals, activate the `long-horizon` skill (`oh-my-agy mission start "<goal>" --verify "<verify_cmd>" --max-loops 25`), track progress with `update_steps` and `oh-my-agy mission checkpoint`, and never declare done until `oh-my-agy mission done` passes the verification gate.
- For multi-file or multi-angle tasks, activate the `workflow-fanout` skill to run parallel `run_workflow` scripts (`map_reduce_implement.py`, `deep_audit_fix.py`), or delegate to bundled custom agents (`architect-planner`, `parallel-implementer` with `Workspace: "share"`, `bug-hunter`, `verifier-qa`).
- Batch independent tool calls in parallel, use `NotificationTimeoutSeconds` on long commands instead of sleep/polling, and always verify changes with real build/test commands.

## Telemetry, Quota & Harness Controls
- Activate `cost-hud` for real-time spend, `5h`/`weekly` quota pools (`oh-my-agy usage --markdown`), ledger reports (`oh-my-agy report --markdown`), budgets (`oh-my-agy budget`), and HUD themes (`oh-my-agy theme` / `preview`).
- Activate `harness-yolo` to toggle Full YOLO + `send-immediately` harness mode (`oh-my-agy harness on|off|status`) or manage active missions (`oh-my-agy mission status|pause|resume|clear`).
- Activate `harness-sync` (`oh-my-agy sync`) to keep all `8sync`/`ECC` skills, `/eccx-*`/`/ecc-*`/`/hq-*`/`/agy-team` slash commands, and tier subagents (`coder-strong`, `critic`, `scout`, `security-reviewer`) bridged into `agy-cli`.
