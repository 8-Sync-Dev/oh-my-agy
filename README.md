<div align="center">
  <img src="plugins/oh-my-agy/assets/logo.svg" alt="oh-my-agy logo" width="96" height="96" />
  <h1>⚡ oh-my-agy</h1>
  <p><strong>Real-Time Token Usage, 5-Hour &amp; Weekly Quota (<code>/usage</code>) &amp; USD Cost HUD + Native Plugin Suite for Google Antigravity CLI (<code>agy</code>)</strong></p>

  <p>
    <a href="https://github.com/8-Sync-Dev/oh-my-agy/releases"><img src="https://img.shields.io/badge/release-v0.2.0-38BDF8?style=flat-square" alt="Release v0.2.0" /></a>
    <img src="https://img.shields.io/badge/rust-pure%20std%20(0%20deps)-F97316?style=flat-square&logo=rust" alt="Zero-Dependency Rust" />
    <img src="https://img.shields.io/badge/startup-%3C1ms-34D399?style=flat-square" alt="Sub-millisecond startup" />
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-818CF8?style=flat-square" alt="MIT License" /></a>
  </p>
</div>

---

**`oh-my-agy`** supercharges the **Google Antigravity CLI (`agy`)** terminal UI/UX with a blazing-fast (`<1ms`, zero-dependency Rust) **real-time statusline HUD**, **5-hour & weekly quota monitor** (matching `/usage`), **dynamic terminal window title**, **multi-day USD cost ledger**, **zero-token inline budget alerts**, and **one-click Full YOLO mode**.

## ✨ Key Features

| Feature | What You Get in `agy` CLI |
| :--- | :--- |
| **💰 Real-Time Session & Subagent USD Cost** | Live session spend (`$0.0042` / `$0.421`), separate subagent spend (`🤖 $0.052`), and cumulative daily spend vs. budget (`📅 $1.84/$10.00`) updated on every stream tick. |
| **🔋 Dual 5-Hour & Weekly Quota HUD (like `/usage`)** | Shows **both** rolling `5h` and `weekly` quota limits side-by-side (`🔋 5h:84.2% (↻ 2h 38m) · wk:93.8% (↻ 6d 11h)`), automatically switching between **Gemini Models** and **Claude/GPT** pools based on your active model. |
| **🧠 Context Window Bar & Token Breakdown** | Color-coded Unicode progress bar (`██░░░░░░ 14.2%`) with live input/output token counters and cache hit ratios. |
| **📐 Stacked Mode (`stack_with_default: true`)** | Stacks cleanly directly below Antigravity CLI's default status line without losing built-in hints or shortcuts. |
| **🪟 Dynamic Terminal / Tab Title (`title`)** | Updates your terminal tab title in real time: `⚡ [$0.421 · Ctx 14%] oh-my-agy — Working` or `🟢 [$0.421 · Today $1.84] oh-my-agy — Ready`. |
| **🔔 Zero-Token Inline Budget Alerts** | Native `hooks.json` lifecycle hooks inject Markdown budget warnings (`metadata.user_markdown` with empty `systemMessage`) directly into chat — consuming **0 model tokens**. Optional `--hard-stop` cap. |
| **⚡ One-Click Full YOLO Mode (`oh-my-agy yolo`)** | Safely toggles persistent `agentMode: "auto"`, `toolPermission: "always-proceed"`, `allowNonWorkspaceAccess: true`, `artifactReviewPolicy: "always-proceed"`, and `enableTerminalSandbox: false` in `settings.json`. |
| **📊 Analytics & `/cost-hud` Skill** | Run `oh-my-agy usage`, `oh-my-agy report`, `oh-my-agy transcript`, or type `/cost-hud` right inside `agy`. |

---

## 🎨 HUD Theme Showcase (`oh-my-agy preview`)

```text
[compact] (default — stacked cleanly under agy's built-in statusline)
💰 $0.421 (🤖 $0.0520) │ 📅 $1.84/$10.00 │ 🧠 █░░░░░░░ 14.2% (88.2k↑ 61.1k↓/1.0M) │ 🔋 5h:84.2% (↻ 2h 38m) · wk:93.8% (↻ 6d 11h) │ 🌿 main

[dashboard] (2-line full telemetry HUD)
⚡ WORKING │ 🤖 Gemini 4 Carbon (Medium) [Pro] │ 📁 oh-my-agy (🌿 main) │ 💬 Real-time Usage & Cost HUD
💰 Session $0.421 (Sub $0.0520) │ 📅 Today $1.84/$10.00 (18%) │ 📆 30d $1.84 │ 🧠 █░░░░░░░ 14.2% (149.3k/1.0M) │ 🔋 5h:84.2% (↻ 2h 38m) · wk:93.8% (↻ 6d 11h)

[powerline] (ANSI 256-color pill badges)
 💰 $0.421 +🤖$0.0520   📅 $1.84/$10.00   🧠 █░░░░░ 14.2%   🔋 5h:84.2% ↻2h 38m · wk:93.8% ↻6d 11h   🌿 main

[minimal] (ASCII / NO_COLOR safe)
cost $0.421 (sub $0.0520) | today $1.84/$10.00 | ctx [#.......] 14.2% | 5h:84.2%(2h 38m) wk:93.8%(6d 11h) | git:main
```

---

## 🚀 Quick Install

### Option 1: Full Install (Binary + Statusline + Title + Plugin)

```bash
git clone https://github.com/8-Sync-Dev/oh-my-agy.git
cd oh-my-agy
./install.sh          # Standard mode
# or enable Full YOLO mode immediately:
./install.sh --yolo
```

### Option 2: Install Plugin Directly via `agy` CLI

```bash
agy plugin install https://github.com/8-Sync-Dev/oh-my-agy/tree/main/plugins/oh-my-agy
```

---

## 🛠️ CLI Commands Reference

```bash
# Check live 5-Hour & Weekly quota pools (matching /usage)
oh-my-agy usage
oh-my-agy usage --markdown

# View multi-day USD spend, cache hit ratio, top projects & sessions
oh-my-agy report --period week
oh-my-agy report --period month --markdown

# Toggle Full YOLO mode in ~/.gemini/antigravity-cli/settings.json
oh-my-agy yolo status
oh-my-agy yolo on
oh-my-agy yolo off

# Preview & switch HUD themes (compact | dashboard | powerline | minimal)
oh-my-agy preview
oh-my-agy theme dashboard --stack on

# Configure USD budgets & zero-token inline chat alerts
oh-my-agy budget --session 2.0 --daily 10.0 --weekly 50.0 --monthly 150.0 --warn-pct 80
oh-my-agy budget --turn-footer on
oh-my-agy budget --hard-stop on

# Analyze any agy transcript.jsonl offline (sandbox-safe)
oh-my-agy transcript ~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/transcript.jsonl --markdown

# Verify installation, settings.json, plugin & YOLO status
oh-my-agy doctor

# Cleanly remove oh-my-agy entries from settings.json
oh-my-agy uninstall
```

---

## 🇻🇳 Hướng Dẫn Nhanh (Tiếng Việt)

- **Xem quota 5 giờ & tuần real-time giống `/usage`**: Thanh statusline tự động hiển thị song song `5h` và `wk` kèm thời gian reset; gõ `oh-my-agy usage` để xem bảng thanh tiến trình đầy đủ cho cả nhóm **Gemini Models** và **Claude / GPT**.
- **Theo dõi chi phí USD & token thực tế**: Hiển thị live chi phí phiên, chi phí subagent, tổng chi tiêu hôm nay/tháng và tự động lưu sổ tại `~/.gemini/antigravity-cli/oh-my-agy/ledger.json` không bị cộng đúp khi `--continue`.
- **Bật/tắt chế độ Full YOLO cho `agy`**: Chạy `oh-my-agy yolo on` để bật tự động duyệt lệnh, file ngoài workspace và artifact (`always-proceed`), hoặc `oh-my-agy yolo off` để quay về chế độ hỏi xác nhận an toàn.
- **Dùng trực tiếp trong chat `agy`**: Gõ `/cost-hud` để xem báo cáo chi tiêu, quota `5h`/`weekly` hoặc đổi theme HUD ngay trong phiên chat.

---

## 🏗️ Architecture

Zero external Rust crates (`[dependencies]` is empty) — compiles offline in ~5 seconds into a ~650 KB stripped binary with `<1ms` cold start:

- `src/json.rs` — Pure-`std` RFC-8259 JSON parser & serializer (preserves key ordering and UTF-16 surrogate pairs).
- `src/time_util.rs` — TZif local timezone offset parser, RFC-3339 timestamp parser, and Hinnant civil calendar math.
- `src/payload.rs` — Parser for `agy` `statusLine`/`title` JSON, `agy -p "/usage"` JSON, `hooks.json` payloads, `transcript.jsonl` streaming scanner, and zero-fork `.git/HEAD` reader.
- `src/ledger.rs` — Atomic, idempotent monotonic delta ledger for multi-day sessions and cached quotas.
- `src/statusline.rs` & `src/title.rs` — Adaptive 4-theme ANSI HUD renderer & plain-text window title generator.
- `src/hooks.rs` — Lifecycle hook handler (`SessionStart`, `PreInvocation`, `PostInvocation`, `Stop`) with zero-token `metadata.user_markdown` alerts.
- `src/installer.rs` — Non-destructive `settings.json` patcher with automatic backup and Full YOLO manager.
- `plugins/oh-my-agy/` — Strict-validated native Antigravity plugin (`plugin.json`, `hooks.json`, `skills/cost-hud/SKILL.md`, `rules/AGENTS.md`, `assets/logo.svg`).

---

<sub>Keywords & Topics: `#antigravity` `#antigravity-cli` `#google-antigravity` `#agy` `#agy-cli` `#gemini` `#ai-agents` `#coding-agent` `#statusline` `#tui` `#hud` `#cost-tracker` `#token-usage` `#quota-monitor` `#rust` `#terminal-ui` `#llm-ops` `#agentic-ai`</sub>
