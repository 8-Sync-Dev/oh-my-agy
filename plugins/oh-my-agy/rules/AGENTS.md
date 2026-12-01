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

## Zero-Litter Scratch Rule & Safe Workspace Cleanup
- **Zero-Litter Scratch Rule**: Agents MUST write all temporary scripts, logs, diffs, patches, screenshots, and debug artifacts into `$TEMP/oh-my-agy-scratch/<session-id>/` (on Windows `%TEMP%\oh-my-agy-scratch\<session-id>\`), NEVER directly in drive roots (`C:\`), home (`~` / `%USERPROFILE%`), or project parent folders (`C:\Users\Projects`).
- **Proactive Anti-Litter & 12h Scratch Prune**: `PostInvocation` (throttled `>= 600s` via `proactive-scan.stamp` for `< 2ms` warm calls) & `Stop` (`>= 60s` via `proactive-stop.stamp` + `6h` gated background `agy conversations compact`) automatically quarantine newly dropped non-`BAN`/non-git litter probes in `C:\`, `~`, or `Projects` into `~/.cache/oh-my-agy/trash/` (sparing `BAN`, git repos, `kilop`, `kilop-work`, and live sessions), and `Stop` prunes `$TEMP/oh-my-agy-scratch/` subdirs older than **12h**.
- Activate `agent-clean` (`/agent-clean` or `oh-my-agy clean scan`) to audit and safely quarantine aged clutter (`SAFE` / `GUARDED` / `ASK` across `D1..D6`, including `LIVE_SESSION` protection for open `omp` + `agy` workspaces); never run `apply` without explicit user confirmation and the plan `--token`.
- Activate `agy-ls` (`/agy-ls` or `oh-my-agy ls [--all]`) to inspect live Antigravity (`agy`) sessions merged with `omp` rooms (`8sync ls`).
- Activate `agy-eco` (`/agy-eco` or `oh-my-agy eco [--apply] [--delete-backups]`) to audit conversation DBs/`conversations_precompact/`, `vmmemWSL` RAM, `docker ps -q`, and run lossless compaction + safe cleanup.

## Model Policy & Bot-First Coordination Rule
- **Primary Engines & Models**: Use **Claude** (`Opus` for planning/BA/review/debug, `Sonnet` for coding/dev/fast, `Fable` for deep architecture) and **`AGY`** (`gemini-4-neon` or Claude via AGY) as primary engines/models.
- **GLM Last-Resort `429`-Only Fallback**: **`GLM` (`zai/glm-*`) is STRICTLY last-resort fallback ONLY when Claude & AGY hit `429` quota exhaustion (`0%` remaining)** — NEVER spawn or select `GLM` by default for Dev, BA, Review, or Chat! When `5h` or `weekly` quota drops to `0%` (`<= 1%`), HUD & `PostInvocation` surface `"Quota 0% -> use fallback (GLM/other) until reset"`.
- **Bot-First Pure Chat**: Coordinate bots via HQ Group/Inbox/Staff (`hq.mjs` `send`/`tag`/`task`/`team`) pure chat messages — do NOT open multi-pane split CLI terminals inside HQ Bot rooms!
