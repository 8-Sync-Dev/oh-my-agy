#!/bin/sh
EVENT="${1:-}"

if [ -x "$HOME/.local/bin/oh-my-agy.exe" ]; then
  exec "$HOME/.local/bin/oh-my-agy.exe" hook "$EVENT"
elif [ -x "$HOME/.local/bin/oh-my-agy" ]; then
  exec "$HOME/.local/bin/oh-my-agy" hook "$EVENT"
elif command -v oh-my-agy >/dev/null 2>&1; then
  exec oh-my-agy hook "$EVENT"
elif [ -x "/home/alexng/tools/oh-my-agy/target/release/oh-my-agy" ]; then
  exec "/home/alexng/tools/oh-my-agy/target/release/oh-my-agy" hook "$EVENT"
fi

# Fallback no-op when binary is not yet built/installed so hooks never break agy
cat >/dev/null
if [ "$EVENT" = "Stop" ]; then
  printf '{"decision":"stop"}\n'
elif [ "$EVENT" = "PreToolUse" ]; then
  printf '{"decision":"allow"}\n'
else
  printf '{}\n'
fi
