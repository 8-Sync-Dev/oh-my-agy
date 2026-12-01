<div align="center">
  <img src="plugins/oh-my-agy/assets/logo.svg" alt="oh-my-agy logo" width="96" height="96" />
  <h1>⚡ oh-my-agy</h1>
  <p><strong>Official Autonomous Long-Horizon Harness &amp; Real-Time Usage / 5h-Weekly Quota / Cost HUD for Google Antigravity CLI (<code>agy</code>)</strong></p>

  <p>
    <a href="https://github.com/8-Sync-Dev/oh-my-agy/releases"><img src="https://img.shields.io/badge/release-v1.2.2-38BDF8?style=flat-square" alt="Release v1.2.2" /></a>
    <img src="https://img.shields.io/badge/rust-pure%20std%20(0%20deps)-F97316?style=flat-square&logo=rust" alt="Zero-Dependency Rust" />
    <img src="https://img.shields.io/badge/startup-%3C1ms-34D399?style=flat-square" alt="Sub-millisecond startup" />
    <img src="https://img.shields.io/badge/agy%20plugin-8%20skills%20%C2%B7%205%20agents%20%C2%B7%20hooks-A855F7?style=flat-square" alt="Antigravity Plugin" />
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-818CF8?style=flat-square" alt="MIT License" /></a>
  </p>
</div>

---

**`oh-my-agy` v1.2.2** turns **Google Antigravity CLI (`agy`)** into an unstoppable **Full-YOLO Autonomous Long-Horizon Engineering Harness** paired with a blazing-fast (`<1ms`, zero-dependency Rust) **real-time HUD**, **Bot-First pure-chat coordination & Claude/AGY primary model discipline (`GLM` strictly `429`-only fallback)**, **live `agy` + `omp` session inspector (`ls` / `agy ls` + `/agy-ls`)**, **fail-closed workspace & scratch cleaner (`clean` / `gc` + `/agent-clean` across `D1..D6` with cross-engine `LIVE_SESSION` guard & merged-PR patch backups)**, **eco disk & WSL2/Docker optimizer (`eco` + `/agy-eco`)**, **Zero-Litter Scratch Rule (`$TEMP/oh-my-agy-scratch/`) + Zero-I/O throttled Anti-Litter hooks + 6h gated background conversation DB compaction**, **5-hour & weekly quotas (`/usage`) + `0%` exhaustion fallback alerts**, **USD session/subagent/daily cost**, **dynamic terminal title**, and **zero-token budget alerts**.

## 🚀 The 6 Official Harness Pillars

| Pillar | What It Unlocks in `agy` CLI |
| :--- | :--- |
| **🎯 Ralph-Loop Long-Horizon Mission Engine** | Native `Stop` + `PreInvocation` lifecycle hooks keep `agy` autonomously iterating across multi-hour tasks (`decision: "continue"`) with compaction-proof checkpoints, hard `--verify "<cmd>"` completion gates, loop ceilings, and a live `🎯 M:3/25` HUD badge. |
| **⚡ Full Autonomous Harness & YOLO (`oh-my-agy harness`)** | One command configures `agentMode: "auto"`, `toolPermission: "always-proceed"`, `allowNonWorkspaceAccess: true`, `artifactReviewPolicy: "always-proceed"`, `enableTerminalSandbox: false`, and `queuedMessages: "send-immediately"` (mid-flight steering!). |
| **🤖 5 Official Custom Agents (`plugins/oh-my-agy/agents/`)** | `autopilot` (launchable via `agy --agent` / `/agents`), `architect-planner`, `parallel-implementer` (`Workspace: "share"`), `verifier-qa`, and `bug-hunter`. |
| **🔀 Official `run_workflow` Parallel Pipelines** | Ready-to-run Python `run_workflow` scripts (`map_reduce_implement.py`, `deep_audit_fix.py`) via `/workflow-fanout` for multi-file fan-out and 4-angle parallel code audits. |
| **🔋 Real-Time 5-Hour & Weekly Quota HUD (like `/usage`)** | Dual rolling `5h` + `weekly` quota indicators (`🔋 5h:84.2% (↻ 2h 38m) · wk:93.8% (↻ 6d 11h)`) auto-matched to Gemini vs. Claude/GPT pools, plus `oh-my-agy usage`. |
| **💰 Live USD Cost Ledger & Zero-Token Inline Alerts** | Tracks real-time session + subagent USD, multi-day idempotent spend (`ledger.json`), context bar, dynamic window title, and inline chat budget alerts (`metadata.user_markdown`, 0 model tokens). |

---

## 🎨 HUD Theme Showcase (`oh-my-agy preview`)

```text
[compact] (default — stacked cleanly under agy's built-in statusline)
🎯 M:3/25 │ 💰 $0.421 (🤖 $0.0520) │ 📅 $1.84/$10.00 │ 🧠 █░░░░░░░ 14.2% (88.2k↑ 61.1k↓/1.0M) │ 🔋 5h:84.2% (↻ 2h 38m) · wk:93.8% (↻ 6d 11h) │ 🌿 main

[dashboard] (2-line full telemetry HUD)
⚡ WORKING │ 🤖 Gemini 4 Carbon (Medium) [Pro] │ 📁 oh-my-agy (🌿 main) │ 💬 Real-time Usage & Cost HUD
💰 Session $0.421 (Sub $0.0520) │ 📅 Today $1.84/$10.00 (18%) │ 📆 30d $1.84 │ 🧠 █░░░░░░░ 14.2% (149.3k/1.0M) │ 🔋 5h:84.2% (↻ 2h 38m) · wk:93.8% (↻ 6d 11h)

[powerline] (ANSI 256-color pill badges)
 🎯 M:3/25   💰 $0.421 +🤖$0.0520   📅 $1.84/$10.00   🧠 █░░░░░ 14.2%   🔋 5h:84.2% ↻2h 38m · wk:93.8% ↻6d 11h   🌿 main

[minimal] (ASCII / NO_COLOR safe)
mission M:3/25 | cost $0.421 (sub $0.0520) | today $1.84/$10.00 | ctx [#.......] 14.2% | 5h:84.2%(2h 38m) wk:93.8%(6d 11h) | git:main
```

---

## ⚡ Quick Install

### Full Harness + Binary + Statusline + Title + Plugin (Recommended)

**Linux / macOS:**

```bash
git clone https://github.com/8-Sync-Dev/oh-my-agy.git
cd oh-my-agy
./install.sh --harness
```

**Windows (PowerShell):**

```powershell
git clone https://github.com/8-Sync-Dev/oh-my-agy.git
cd oh-my-agy
.\install.ps1 -Harness
```

### Install Plugin Only via `agy` CLI

```bash
agy plugin install https://github.com/8-Sync-Dev/oh-my-agy/tree/main/plugins/oh-my-agy
```

---

## 🛠️ CLI Commands Reference

### Long-Horizon Autonomous Missions & Runner

```bash
# Launch a Full-YOLO autonomous marathon session with an objective verification gate
oh-my-agy run "Migrate all services to v2 and pass all tests" --verify "cargo test" --max-loops 25 --effort high

# Headless autonomous run (-p)
oh-my-agy run "Fix all failing unit tests" --verify "npm test" --headless

# Manage workspace mission manually
oh-my-agy mission start "Refactor auth module" --verify "pytest" --max-loops 25
oh-my-agy mission checkpoint "Auth middleware refactored and unit tests green"
oh-my-agy mission status --markdown
oh-my-agy mission done "All auth modules migrated and pytest passed"
oh-my-agy mission pause | resume | clear
```

### Harness, YOLO, Quota & Cost Controls

```bash
# Toggle Full Autonomous Harness (Full YOLO + send-immediately steering)
oh-my-agy harness status
oh-my-agy harness on
oh-my-agy harness off

# Live 5-Hour & Weekly quota pools (matching /usage)
oh-my-agy usage
oh-my-agy usage --markdown

# Multi-day USD spend, cache hit ratio, top projects & sessions
oh-my-agy report --period week
oh-my-agy report --period month --markdown

# Preview & switch HUD themes (compact | dashboard | powerline | minimal)
oh-my-agy preview
oh-my-agy theme dashboard --stack on

# Configure USD budgets & zero-token inline chat alerts
oh-my-agy budget --session 2.0 --daily 10.0 --weekly 50.0 --monthly 150.0 --warn-pct 80
oh-my-agy budget --turn-footer on --hard-stop off

# Diagnostics & clean uninstall
oh-my-agy doctor
oh-my-agy uninstall

# Live Antigravity (`agy`) & `omp` session list (skill: `/agy-ls`)
oh-my-agy ls --all
oh-my-agy agy ls --dir . --json

# Fail-closed workspace & scratch cleanup (alias: `gc`, skill: `/agent-clean`)
oh-my-agy clean scan --markdown
oh-my-agy clean apply --token <8hex>
oh-my-agy clean undo <token>
oh-my-agy clean purge-trash --older-than 7d

# Eco disk, conversation DB & WSL2/Docker optimizer (skill: `/agy-eco`)
oh-my-agy eco
oh-my-agy eco --json
oh-my-agy eco --apply
oh-my-agy eco --apply --delete-backups
```

---

## 🇻🇳 Hướng Dẫn Nhanh (Tiếng Việt)

- **Chạy tác vụ tự hành dài hạn Full YOLO (không dừng giữa chừng)**:
  - Chạy `oh-my-agy run "<mục tiêu lớn>" --verify "cargo test" --effort high`, hoặc gõ `/long-horizon` ngay trong phiên chat `agy`.
  - Khi agent dừng sớm trước khi pass lệnh `--verify`, `Stop` hook tự động trả về `{"decision": "continue"}` kèm các `checkpoint` đã lưu (không sợ quên sau `/compact`), đồng thời hiện badge `🎯 M:loop/max` trên HUD và tiêu đề tab terminal.
- **Chạy song song nhiều agent**: Gõ `/workflow-fanout` để chạy pipeline `run_workflow` chia việc song song (`map_reduce_implement.py`) hoặc kiểm toán & tự sửa lỗi 4 góc độ (`deep_audit_fix.py`), hoặc gọi trực tiếp 5 custom agent: `autopilot`, `architect-planner`, `parallel-implementer`, `verifier-qa`, `bug-hunter`.
- **Full Harness & Steering tức thì**: `oh-my-agy harness on` bật `always-proceed` toàn phần + `queuedMessages: "send-immediately"` để bạn có thể gửi chỉ đạo bổ sung ngay giữa lúc agent đang chạy dài mà không phải chờ hết lượt.
- **Theo dõi quota `5h`/`weekly` & chi phí USD**: Luôn hiển thị real-time dưới khung chat và trên tab terminal; dùng `oh-my-agy usage`, `oh-my-agy report` hoặc `/cost-hud` bất kỳ lúc nào.

---

<sub>Keywords & Topics: `#antigravity` `#antigravity-cli` `#google-antigravity` `#agy` `#agy-cli` `#gemini` `#ai-agents` `#coding-agent` `#statusline` `#tui` `#hud` `#cost-tracker` `#token-usage` `#quota-monitor` `#rust` `#terminal-ui` `#llm-ops` `#agentic-ai` `#long-horizon` `#ralph-loop`</sub>
