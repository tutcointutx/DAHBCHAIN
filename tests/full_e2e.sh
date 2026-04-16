#!/usr/bin/env bash
set -euo pipefail

# ==========================
# DAHB Full E2E Test Script (FINAL)
# ==========================

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
NODE_DIR="$ROOT_DIR"
WALLET_DIR="$ROOT_DIR/../dahb-wallet"

RPC="http://127.0.0.1:8545/rpc"
SNAP_DIR="$NODE_DIR/snapshots/full_e2e_snap"
STATE_DIR_NAME="dahb-state"

CONTRACT="0x0000000000000000000000000000000000000000000000000000000000000000"
SLOT="100"

NODE_BIN="$NODE_DIR/target/release/dahb-node"
WALLET_BIN="$WALLET_DIR/target/debug/dahb-wallet"

LOG="$NODE_DIR/snapshots/full_e2e_node.log"
PID_FILE="$NODE_DIR/snapshots/full_e2e_node.pid"

# --------------------------
# helpers
# --------------------------
need_cmd() { command -v "$1" >/dev/null 2>&1 || { echo "❌ missing command: $1"; exit 1; }; }

rpc() {
  local method="$1"
  local params="${2:-[]}"
  curl -s -X POST "$RPC" -H "Content-Type: application/json" \
    -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$method\",\"params\":$params}"
}

tick_n() { for _ in $(seq 1 "$1"); do rpc "dahb_tick" "[]" >/dev/null; done; }

head_state_root() { rpc "dahb_getHead" "[]" | jq -r '.result.state_root'; }
head_height()     { rpc "dahb_getHead" "[]" | jq -r '.result.height'; }

native_balance() { rpc "dahb_getBalance" "[\"$1\"]" | jq -r '.result'; }
token_is_init()  { rpc "dahb_tokenIsInitialized" "[\"$CONTRACT\"]" | jq -r '.result'; }
token_total()    { rpc "dahb_tokenTotalSupply"   "[\"$CONTRACT\"]" | jq -r '.result'; }
token_bal()      { rpc "dahb_tokenBalance" "[\"$CONTRACT\",\"$1\"]" | jq -r '.result.balance'; }

wallet_tx_hash() {
  local out
  out="$("$@" 2>&1)"
  echo "$out"
  echo "$out" | sed -nE 's/.*(tx_hash|hash)[^0-9]*(0x[0-9a-f]{64}).*/\2/p' | head -n1
}

receipt_ok() {
  rpc "dahb_getReceipt" "[\"$1\"]" | jq -r '.result.success'
}

# --------------------------
# node lifecycle
# --------------------------
start_node() {
  mkdir -p "$NODE_DIR/snapshots"
  (RUST_LOG=info "$NODE_BIN" > "$LOG" 2>&1 & echo $! > "$PID_FILE")
  sleep 1

  for _ in {1..40}; do
    if rpc "dahb_getHead" "[]" | jq -e '.result.height' >/dev/null 2>&1; then
      echo "✅ Node up"
      return
    fi
    sleep 0.25
  done

  echo "❌ Node failed"
  tail -n 80 "$LOG"
  exit 1
}

stop_node() {
  if [[ -f "$PID_FILE" ]]; then
    kill "$(cat "$PID_FILE")" >/dev/null 2>&1 || true
    sleep 0.5
    rm -f "$PID_FILE"
  fi
}

snapshot_state() {
  rm -rf "$SNAP_DIR"
  mkdir -p "$SNAP_DIR"
  cp -r "$NODE_DIR/$STATE_DIR_NAME" "$SNAP_DIR/"
}

restore_state() {
  rm -rf "$NODE_DIR/$STATE_DIR_NAME"
  cp -r "$SNAP_DIR/$STATE_DIR_NAME" "$NODE_DIR/"
}

cleanup() { stop_node || true; }
trap cleanup EXIT

# --------------------------
# build
# --------------------------
need_cmd cargo
need_cmd jq
need_cmd curl

(cd "$NODE_DIR" && cargo build --release --bin dahb-node)
(cd "$WALLET_DIR" && cargo build --bin dahb-wallet)

# --------------------------
# run
# --------------------------
start_node

echo "=== HEAD BEFORE ==="
S1="$(head_state_root)"
H1="$(head_height)"
echo "height=$H1"
echo "state_root=$S1"

OWNER_JSON="$("$WALLET_BIN" gen)"
A_JSON="$("$WALLET_BIN" gen)"
B_JSON="$("$WALLET_BIN" gen)"

OWNER="$(echo "$OWNER_JSON" | jq -r .address)"
SK_OWNER="$(echo "$OWNER_JSON" | jq -r .private_key)"
A="$(echo "$A_JSON" | jq -r .address)"
SK_A="$(echo "$A_JSON" | jq -r .private_key)"
B="$(echo "$B_JSON" | jq -r .address)"

rpc "dahb_faucet" "[\"$OWNER\",1000000000]" >/dev/null
rpc "dahb_faucet" "[\"$A\",1000000000]" >/dev/null
tick_n 1

echo "=== TOKEN INIT ==="
INIT_HASH="$(wallet_tx_hash "$WALLET_BIN" token-init \
  --rpc "$RPC" --sk "$SK_OWNER" --contract "$CONTRACT" --slot "$SLOT")"
tick_n 1
echo "init_ok=$(receipt_ok "$INIT_HASH")"
echo "initialized=$(token_is_init)"

echo "=== TOKEN MINT ==="
MINT_HASH="$(wallet_tx_hash "$WALLET_BIN" token-mint \
  --rpc "$RPC" --sk "$SK_OWNER" --contract "$CONTRACT" \
  --to "$A" --amount 1000 --slot "$SLOT")"
tick_n 1
echo "mint_ok=$(receipt_ok "$MINT_HASH")"
echo "A_balance=$(token_bal "$A")"

snapshot_state

echo "=== TRANSFER ==="
TX1="$(wallet_tx_hash "$WALLET_BIN" token-transfer \
  --rpc "$RPC" --sk "$SK_A" --contract "$CONTRACT" \
  --from "$A" --to "$B" --amount 123 --slot "$SLOT")"
tick_n 1
S2="$(head_state_root)"

stop_node
restore_state
start_node

echo "=== REPLAY TRANSFER ==="
TX2="$(wallet_tx_hash "$WALLET_BIN" token-transfer \
  --rpc "$RPC" --sk "$SK_A" --contract "$CONTRACT" \
  --from "$A" --to "$B" --amount 123 --slot "$SLOT")"
tick_n 1
S3="$(head_state_root)"

echo "S2=$S2"
echo "S3=$S3"

if [[ "$S2" == "$S3" ]]; then
  echo "✅ DETERMINISM CONFIRMED"
else
  echo "❌ STATE ROOT MISMATCH"
  exit 1
fi
