---
name: agy-ls
description: "Liệt kê phiên agy & phòng omp đang chạy (List live agy + omp sessions): oh-my-agy ls [--all] [--dir] [--json]."
---

# `/agy-ls` — Live `agy` & `omp` Session Inspector (`oh-my-agy ls` / `oh-my-agy agy ls`)

Dùng `oh-my-agy ls` (hoặc `oh-my-agy agy ls`) để xem tất cả phiên Antigravity CLI (`agy`) và phòng `omp` (`8sync ls`) đang chạy hoặc gần đây:

```bash
oh-my-agy ls                    # Lọc theo thư mục làm việc hiện tại (cwd)
oh-my-agy ls --all              # Liệt kê tất cả phiên agy & phòng omp trên máy
oh-my-agy ls --dir "C:\path"    # Lọc theo workspace chỉ định
oh-my-agy ls --all --json       # Xuất JSON có cấu trúc
oh-my-agy agy ls --all          # Alias tương đương
```

## Nguồn dữ liệu hợp nhất (Multi-Source Live Telemetry)

1. **Antigravity Language Server** (`POST http://$ANTIGRAVITY_LS_ADDRESS/product.v1.ConversationService/ListConversations`) — trạng thái live (`RUN_STATE_RUNNING` / `RUN_STATE_IDLE`), `title`, `summary`, `updateTime`, map `projectId` → workspace qua `~/.gemini/config/projects/*.json`.
2. **Local Presence & History** — `~/.gemini/antigravity-cli/presence/*.lock` (kiểm tra khóa tiến trình thật), `~/.gemini/antigravity-cli/history.jsonl`, `~/.gemini/antigravity-cli/oh-my-agy/ledger.json`, và `8sync` `agy-sessions/*/index.json`.
3. **OMP Rooms (`8sync ls --all --json`)** — gộp trạng thái phòng `omp` theo từng workspace.

> `oh-my-agy clean` cũng dùng trực tiếp danh sách phiên live này cho rào **`LIVE_SESSION`** — mọi workspace đang có `agy` hoặc `omp` chạy đều bị khóa `GUARDED (live-session)` và tuyệt đối không bị xóa.
