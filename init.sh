#!/usr/bin/env bash
set -euo pipefail

# --- Parallel Orca Worktree Isolation (uncomment & customize if running local servers/DBs) ---
# WORKTREE_HASH=$(printf '%s' "$PWD" | cksum | awk '{print $1 % 1000}')
# export WORKTREE_PORT="${WORKTREE_PORT:-$((4000 + WORKTREE_HASH))}"
# export TEST_DB_SCHEMA="${TEST_DB_SCHEMA:-test_wt_${WORKTREE_HASH}}"

# --- Browser QA Safety (web-ui profile) ---
# export AGENT_BROWSER_ALLOWED_DOMAINS="localhost,127.0.0.1"
# export AGENT_BROWSER_ACTION_POLICY=".agents/browser-action-policy.json"

# --- Nested Claude Subprocess Safety ---
# If this script ever invokes `claude -p` from inside an active Claude Code session:
# unset CLAUDECODE ANTHROPIC_API_KEY

echo "[init.sh] Running baseline smoke check in $PWD..."
bun typecheck
echo "[init.sh] Baseline OK."
