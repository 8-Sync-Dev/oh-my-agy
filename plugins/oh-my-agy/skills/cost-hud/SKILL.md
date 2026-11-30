---
name: cost-hud
description: >-
  Inspect real-time Antigravity CLI (agy) token usage, 5-hour and weekly quota
  pools (/usage), session/daily/monthly USD cost reports, configure budget alerts
  or YOLO mode, and switch or preview oh-my-agy HUD statusline themes. Use this
  skill when the user asks about their agy spend, 5h/weekly quota, usage
  breakdown, budget thresholds, YOLO mode, or statusline UI/UX.
---

# oh-my-agy Cost HUD, 5h/Weekly Quota & Telemetry Skill

Use the `oh-my-agy` CLI (`~/.local/bin/oh-my-agy`) to inspect 5h/weekly quota pools, cost/usage history, adjust budget alerts, toggle YOLO mode, or customize the real-time HUD status line.

## 1. Check 5-Hour & Weekly Quota Pools (like `/usage`)

```bash
~/.local/bin/oh-my-agy usage --markdown
```

If running inside a restricted sandbox, add `--cached` to read the last synced quota snapshot.

## 2. View Usage & Cost Report

```bash
~/.local/bin/oh-my-agy report --period week --markdown
```

Supported periods: `today`, `week`, `month`, `all`.

> **Sandbox fallback**: Analyze the active session's transcript directly:
>
> ```bash
> ~/.local/bin/oh-my-agy transcript "<appDataDir>/brain/<conversation-id>/.system_generated/logs/transcript.jsonl" --markdown
> ```

## 3. Configure Budget Alerts & Inline Notifications

```bash
~/.local/bin/oh-my-agy budget
~/.local/bin/oh-my-agy budget --session 2.0 --daily 10.0 --monthly 150.0 --warn-pct 80
~/.local/bin/oh-my-agy budget --turn-footer on
~/.local/bin/oh-my-agy budget --hard-stop on
```

## 4. Toggle Full YOLO Mode

```bash
~/.local/bin/oh-my-agy yolo status
~/.local/bin/oh-my-agy yolo on
~/.local/bin/oh-my-agy yolo off
```

## 5. Switch or Preview HUD Themes & Run Doctor

```bash
~/.local/bin/oh-my-agy preview
~/.local/bin/oh-my-agy theme dashboard --stack on
~/.local/bin/oh-my-agy doctor
```
