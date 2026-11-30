#!/usr/bin/env bash
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CARGO_BIN="${CARGO:-$(command -v cargo || echo "$HOME/.cargo/bin/cargo")}"

echo "==> Building oh-my-agy (release, zero-dependency Rust)..."
"$CARGO_BIN" build --release --manifest-path "$REPO_DIR/Cargo.toml"

BIN="$REPO_DIR/target/release/oh-my-agy"

INSTALL_ARGS=()
for arg in "$@"; do
  if [ "$arg" = "--yolo" ] || [ "$arg" = "--harness" ]; then
    INSTALL_ARGS+=(--harness)
  fi
done

echo "==> Installing binary & configuring Antigravity CLI settings.json..."
"$BIN" install "${INSTALL_ARGS[@]}"

if command -v agy >/dev/null 2>&1; then
  echo "==> Validating & installing oh-my-agy plugin..."
  agy plugin validate "$REPO_DIR/plugins/oh-my-agy" --strict
  if agy plugin install "$REPO_DIR/plugins/oh-my-agy"; then
    echo "✓ Plugin oh-my-agy installed."
  else
    echo "• Plugin install returned non-zero (may already be installed); ensuring enabled..."
    agy plugin enable oh-my-agy || true
  fi
else
  echo "• 'agy' binary not found in PATH; skipped plugin install."
fi

echo ""
"$BIN" preview
echo ""
"$BIN" doctor
echo ""
echo "Done! Restart or open 'agy' to see your real-time usage & cost HUD."
