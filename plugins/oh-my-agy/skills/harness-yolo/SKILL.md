---
name: harness-yolo
description: >-
  Manage oh-my-agy Full Autonomous Harness & YOLO mode settings, active
  long-horizon missions, and auto-compaction tuning for Antigravity CLI (agy).
  Use when the user asks to enable/disable YOLO or harness mode, check mission
  status, pause/resume/clear a Ralph loop, or run an unattended marathon task.
---

# oh-my-agy Full Harness & YOLO Control Center

## 1. Full Autonomous Harness (`always-proceed` + `send-immediately`)

```bash
~/.local/bin/oh-my-agy harness status
~/.local/bin/oh-my-agy harness on
~/.local/bin/oh-my-agy harness off
```

Enabling the harness configures `~/.gemini/antigravity-cli/settings.json` with:
- `agentMode: "auto"`
- `toolPermission: "always-proceed"`
- `allowNonWorkspaceAccess: true`
- `artifactReviewPolicy: "always-proceed"`
- `enableTerminalSandbox: false`
- `queuedMessages: "send-immediately"` (mid-flight user steering joins the active turn immediately)

## 2. Manage Active Long-Horizon Missions

```bash
~/.local/bin/oh-my-agy mission status --markdown
~/.local/bin/oh-my-agy mission pause
~/.local/bin/oh-my-agy mission resume
~/.local/bin/oh-my-agy mission clear
```

## 3. Launch Unattended Marathon Runs from Shell

```bash
oh-my-agy run "Migrate all services and pass tests" --verify "cargo test" --max-loops 25 --effort high
```

## 4. Long-Horizon Auto-Compaction Tuning

For extra-long sessions, set `AGY_CLI_AUTO_COMPACT_OVERRIDE=80%` in your shell profile so `agy` compacts proactively before hitting context limits while `PreInvocation` hooks automatically re-inject active mission checkpoints.
