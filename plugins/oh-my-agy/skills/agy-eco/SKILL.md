---
name: agy-eco
description: "Eco disk & RAM cleaner: inspect/compact agy DBs, free precompact backups, drop idle WSL2 cache, purge scratch."
---

# `/agy-eco` — Disk, Conversation DB & WSL2/Docker Eco Optimizer (`oh-my-agy eco`)

Dùng `oh-my-agy eco` để kiểm tra dung lượng `~/.gemini/antigravity-cli/conversations/` + `conversations_precompact/`, đếm phiên `agy` + `omp` live, đo RAM `vmmemWSL` & container `docker ps -q`, kiểm tra trạng thái throttle hook stamps, và chạy tối ưu an toàn khi cần.

## 1. Chẩn đoán chỉ đọc (Read-Only Diagnostic — mặc định)

```bash
oh-my-agy eco
oh-my-agy eco --json
```

Báo cáo gồm:
- **Conversations & Backups**: số file `.db`, tổng MiB/GiB, `.db-wal`/`.db-shm`, phân bố tuổi `> 7d` & `> 14d`, top 5 `.db` lớn nhất, và dung lượng bản sao lưu trong `~/.gemini/antigravity-cli/conversations_precompact/`.
- **Live Sessions**: số phiên `agy` & phòng `omp` đang chạy (dùng chung logic `oh-my-agy ls`).
- **WSL2 / Docker (Windows)**: Working Set RAM của `vmmemWSL` và số container đang chạy (`docker ps -q`).
- **Hook Cooldowns, Scratch & Trash**: trạng thái `proactive-scan.stamp` (`600s`), `proactive-stop.stamp` (`60s`), `auto-compact.stamp` (`6h`), dung lượng `$TEMP/oh-my-agy-scratch` (`>12h`) và `~/.cache/oh-my-agy/trash` (`>7d`).

> Để xem thử xóa hội thoại cũ (không tự xóa): `agy conversations clean --dry-run --older-than 14d`.

## 2. Chạy tối ưu an toàn (`--apply`)

```bash
oh-my-agy eco --apply
oh-my-agy eco --apply --delete-backups   # Chỉ thêm --delete-backups khi muốn xóa bản sao lưu precompact
```

Các bước khi `--apply`:
1. **Bước A**: Chạy nén lossless `agy conversations compact --yes` (chỉ chạy thêm `--delete-backups` để giải phóng `conversations_precompact/` khi người dùng truyền `--delete-backups`; bỏ qua an toàn lỗi khóa file do phiên `agy` đang mở).
2. **Bước B**: Trên Windows, CHỈ chạy `wsl -u root -- sh -c "sync; echo 3 > /proc/sys/vm/drop_caches"` khi `docker ps -q` hoàn toàn rỗng VÀ `vmmemWSL > 2 GiB`. Nếu có bất kỳ Docker container nào đang chạy, tự động bỏ qua (`skipped: docker container(s) active`).
3. **Bước C**: Chạy `purge-trash --older-than 7d` và dọn `$TEMP/oh-my-agy-scratch/` quá `12h`.
