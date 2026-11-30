---
name: harness-sync
description: >-
  Sync all 8sync/OMP skills, ECC managed skills, slash commands (/eccx-*, /ecc-*,
  /agy-team, /hq-*, /rust-anything), and tier subagents into Antigravity CLI (agy)
  via `oh-my-agy sync`. Use when the user asks to sync skills, commands, or agents
  from the 8sync harness into agy-cli.
---

# 8sync / OMP Harness Sync for Antigravity CLI (`agy`)

Keep `agy-cli` 100% aligned with your local `8sync` + `ECC` harness in one command:

```bash
oh-my-agy sync          # full parity: ~/.omp/skills + ECC managed-skills + all /cmd + tier agents
oh-my-agy sync --lean   # lean mode: ~/.omp/skills + /cmd + tier agents (skips 400+ ECC managed-skills)
oh-my-agy doctor        # inspect binary, settings.json, and bridged skill/command/agent counts
```

## What `oh-my-agy sync` Does
1. Materializes every valid `~/.omp/agent/commands/*.md` and `~/.omp/commands/*.md` into `~/.gemini/config/oh-my-agy-bridge/commands/<cmd>/SKILL.md` so `/eccx-*`, `/ecc-*`, `/agy-team`, `/hq-*`, `/rust-anything`, and `/bot-all` work as native `/slash-commands` in `agy`.
2. Registers `~/.omp/skills`, `~/.omp/agent/managed-skills`, and `~/.gemini/config/oh-my-agy-bridge/commands` in `~/.gemini/config/skills.json` (preserving any custom user entries and auto-excluding non-skill files).
3. Bridges `8sync` tier subagents (`coder-fast`, `coder`, `coder-strong`, `critic`, `planner`, `planner-deep`, `scout`, `security-reviewer`) into `~/.gemini/config/plugins/oh-my-agy/agents/` while preserving `oh-my-agy`'s 5 native agents.
