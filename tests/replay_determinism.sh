#!/usr/bin/env bash
set -euo pipefail

RPC="http://127.0.0.1:8545/rpc"

# detect sled state dir name
STATE_DIR="dahb-state.db"
if [ ! -d "$STATE_DIR" ]; then
  STATE_DIR="dahb-state"
fi

SNAP_DIR="snapshots"
SNAP="$SNAP_DIR/replay_snap"

TICKS=10

echo "==============================================="
echo "🔁 Rollback + Re-execute blocks (Determinism)"
echo "==============================================="

command -v jq >/dev/null 2>&1 || { echo "❌ jq not installed"; exit 1; }
mkdir -p "$SNAP_DIR"

echo "1) Read head from RPC"
HEAD1=$(curl -s -X POST "$RPC" \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"dahb_getHead","params":[]}')
echo "$HEAD1"

H1=$(echo "$HEAD1" | jq -r '.result.height')
S1=$(echo "$HEAD1" | jq -r '.result.state_root')
echo "   height=$H1"
echo "   state_root S1=$S1"

echo
echo "2) Take snapshot of state dir: $STATE_DIR -> $SNAP"
if [ ! -d "$STATE_DIR" ]; then
  echo "❌ State dir not found: $STATE_DIR"
  echo "   موجود عندك: $(ls -1 | tr '\n' ' ')"
  exit 1
fi

rm -rf "$SNAP"
cp -a "$STATE_DIR" "$SNAP"

echo
echo "3) Produce $TICKS new blocks"
for i in $(seq 1 "$TICKS"); do
  curl -s -X POST "$RPC" \
    -H "Content-Type: application/json" \
    -d '{"jsonrpc":"2.0","id":1,"method":"dahb_tick","params":[]}' > /dev/null
done

echo
echo "4) Read head after new blocks"
HEAD2=$(curl -s -X POST "$RPC" \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"dahb_getHead","params":[]}')
echo "$HEAD2"

H2=$(echo "$HEAD2" | jq -r '.result.height')
S2=$(echo "$HEAD2" | jq -r '.result.state_root')
echo "   height=$H2"
echo "   state_root S2=$S2"

echo
echo "5) STOP NODE NOW (Ctrl+C في ترمينال النود) ثم اضغط ENTER هنا"
read -r _

echo
echo "6) Rollback state (restore snapshot)"
rm -rf "$STATE_DIR"
cp -a "$SNAP" "$STATE_DIR"

echo
echo "7) START NODE NOW ثم اضغط ENTER هنا"
echo "   شغلها مثلاً: cargo run --bin dahb-node"
read -r _

echo
echo "8) Re-execute $TICKS blocks again (same number of ticks)"
for i in $(seq 1 "$TICKS"); do
  curl -s -X POST "$RPC" \
    -H "Content-Type: application/json" \
    -d '{"jsonrpc":"2.0","id":1,"method":"dahb_tick","params":[]}' > /dev/null
done

echo
echo "9) Read final head"
HEAD3=$(curl -s -X POST "$RPC" \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"dahb_getHead","params":[]}')
echo "$HEAD3"

H3=$(echo "$HEAD3" | jq -r '.result.height')
S3=$(echo "$HEAD3" | jq -r '.result.state_root')
echo "   height=$H3"
echo "   state_root S3=$S3"

echo
echo "Compare:"
echo "S2=$S2"
echo "S3=$S3"

if [ "$S2" = "$S3" ]; then
  echo "✅ DETERMINISM CONFIRMED (rollback + re-execute produced same state_root)"
else
  echo "❌ STATE ROOT MISMATCH (not deterministic OR snapshot/restore inconsistent)"
  exit 2
fi
