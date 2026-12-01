---
name: agent-clean
description: "Dọn rác an toàn (Safe workspace cleanup): scan SAFE/GUARDED/ASK, quarantine apply --token, undo & 6 rails."
---

# `/agent-clean` — Safe Workspace & Scratch Cleanup (`oh-my-agy clean` / `gc`)

Dùng `oh-my-agy clean` (alias `gc`) để rà soát và thu hồi dung lượng từ file tạm, shell-bug folders, thư mục e2e/mkdtemp, worktree đã merge và scratch trình duyệt cũ — **an toàn tuyệt đối, không bao giờ tự xóa mù**.

## Quy trình bắt buộc (Dry-Run → Confirm → Quarantine → Rollback)

1. **Bước 1 — Luôn quét dry-run trước (`scan`)**:
   ```bash
   oh-my-agy clean scan --markdown
   # Hoặc quét thư mục cụ thể / ngưỡng tuổi tùy chỉnh:
   oh-my-agy clean scan --roots "C:\,C:\Users\Admin,C:\Users\Projects,C:\wt" --min-age 24h --temp-age 6h --e2e-age 1h --ego-age 7d
   oh-my-agy clean scan --json
   ```
   - Lệnh `scan` **KHÔNG sửa/xóa bất kỳ file nào**; nó in bảng phân loại `SAFE` / `GUARDED` / `ASK`, tạo token `<8hex>`, và lưu plan JSON vào `~/.cache/oh-my-agy/clean-plans/<token>.json`.
   - Hỗ trợ đủ 6 detector `D1..D6` (`D6_UAT_SANDBOX_LITTER`: `test-bot/*`, `*-uat*`, `pwqa`, `hq-uat*.png`, `%TEMP%/kilop-e2e-*` > `1h`). Worktree đã merge/squash-merge hợp lệ tự động backup `git diff` vào `~/.cache/oh-my-agy/merged-wt-patches/<name>-<ts>.patch` trước khi phân loại `SAFE`.

2. **Bước 2 — Kiểm tra kỹ 3 nhóm & hỏi xác nhận người dùng**:
   - **`SAFE`**: Đủ điều kiện dọn (qua toàn bộ rào an toàn, không có `live-session`, đủ tuổi, và nếu là git worktree thì `dirty=0`, `stash=0`, `unpushed=0`, đã merge vào `origin/main`/`main` hoặc squash-merged PR).
   - **`GUARDED`**: Bị khóa kèm lý do rõ ràng (`live-session`, `dirty=N`, `stash=N`, `unpushed=N`, `unmerged`, `detached-head`, `open-pid`, `age<threshold`, `protected-ban`, `reparse-point`). **KHÔNG BAO GIỜ chạm vào**.
   - **`ASK`**: Mục mơ hồ hoặc dung lượng lớn `>= 500 MB` (ví dụ `C:\tmp_godot`) — cần người dùng tự xem xét/xác nhận riêng, `apply` tự động bỏ qua.
   - **LUẬT CỨNG**: KHÔNG BAO GIỜ chạy `apply` tự động khi chưa có xác nhận rõ ràng của người dùng và đúng `--token <8hex>` từ bước `scan`.

3. **Bước 3 — Quarantine an toàn với `--token` (`apply`)**:
   ```bash
   oh-my-agy clean apply --token <8hex>
   ```
   - Mặc định chuyển mục `SAFE` vào khu cách ly `~/.cache/oh-my-agy/trash/<YYYYMMDD-HHMMSS>-<token>/` kèm `manifest.jsonl` (và chạy `git -C <parent_repo> worktree prune` cho git worktree).
   - Ngay trước khi đụng từng mục, `apply` kiểm tra lại toàn bộ 6 rào (**fail-closed**); nếu có thay đổi kể từ lúc `scan`, bỏ qua và ghi `SKIPPED_RECHECK`.
   - Chỉ thêm `--hard` khi người dùng yêu cầu xóa thẳng không qua trash.

4. **Bước 4 — Khôi phục (`undo`) hoặc dọn trash cũ (`purge-trash`)**:
   ```bash
   oh-my-agy clean undo <token>
   oh-my-agy clean purge-trash --older-than 7d
   ```
   - `undo <token>` khôi phục toàn bộ mục trong `manifest.jsonl` về đúng `original_path` ban đầu (báo lỗi và không ghi đè nếu đường dẫn đích đã tồn tại).

## 6 Rào An Toàn Fail-Closed (6 Mandatory Safety Rails)

1. **ReparsePoint / Junction / Symlink Guard**: Kiểm tra `symlink_metadata` (và `FILE_ATTRIBUTE_REPARSE_POINT` trên Windows) cho cả mục lẫn đường dẫn cha trước khi mở/duyệt/di chuyển/xóa (`GUARDED: reparse-point`).
2. **Hard `BAN` Denylist**: Bảo vệ `C:\Windows`, `Program Files*`, `ProgramData`, `$RECYCLE.BIN`, mọi `*.dll`/`*.sys`/`*.exe`/`*.msi`/`bootmgr`/`pagefile.sys`/`hiberfil.sys`/`swapfile.sys` ở `C:\` (gồm `appverifUI.dll`, `vfcompat.dll`), `NTUSER*`, `AppData\Local\ego-lite\User Data`, `.ssh`, `.gnupg`, `.omp\agent\models.yml`, `.encore`, `.gemini\antigravity-cli`, `.8sync`, `su-code`, `works`, `Documents`/`Desktop`/`Downloads`, `.env*`, `*.pem`/`*.key`, `*.db` ngoài scratch, model weights (`*.gguf`, `*.safetensors`, `*.onnx`), và repo workspace chính (`kilop`, `kilop-work`).
3. **Age Gate**: Tôn trọng `--temp-age` (`6h`), `--min-age` (`24h`), `--ego-age` (`7d`) theo **mtime mới nhất đệ quy** bên trong thư mục.
4. **Live Process / Open-Lock Guard**: Phát hiện file/thư mục đang bị tiến trình khóa (`open-pid`).
5. **Worktree Git Guard & `LIVE_SESSION` Cross-Engine Guard**: Chặn mọi git checkout có `dirty > 0`, `stash > 0`, `unpushed > 0`, `unmerged`, detached HEAD, HOẶC đang có phiên `agy` / phòng `omp` live trỏ vào thư mục (`GUARDED: live-session`).
6. **Fail-Closed Re-Check**: Re-verify từng mục ngay trước khi quarantine/delete trong `apply`.

## Zero-Litter Scratch Rule

- Agent PHẢI ghi script tạm, log, diff, patch, ảnh debug vào `$TEMP/oh-my-agy-scratch/<session-id>/` (`%TEMP%\oh-my-agy-scratch\...`), TUYỆT ĐỐI KHÔNG tạo rác ở `C:\`, `~`, hoặc `C:\Users\Projects`. Hook `PostInvocation` & `Stop` chủ động cách ly rác mới rơi ở root/home vào trash (giữ `manifest.jsonl`) và tự động dọn thư mục con quá `12h` trong `$TEMP/oh-my-agy-scratch/`.
