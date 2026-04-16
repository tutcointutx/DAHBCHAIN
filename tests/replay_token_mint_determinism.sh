#!/usr/bin/env bash
set -e

RPC="http://127.0.0.1:8545/rpc"
WALLET="../dahb-wallet/target/release/dahb-wallet"
SNAP="snapshots/token_mint_snap"
CONTRACT="0x0000000000000000000000000000000000000000000000000000000000000000"
MINT_AMOUNT=1000

echo "================================================="
echo "🔁 Determinism Test – Token MINT"
echo "================================================="

echo
echo "1) Read head BEFORE"
HEAD1=$(curl -s -X POST $RPC -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"dahb_getHead","params":[]}')
echo "$HEAD1"
S1=$(echo "$HEAD1" | jq -r '.result.state_root')
echo "state_root S1=$S1"

echo
echo "2) Generate wallet OWNER"
OUT=$($WALLET gen)
ADDR=$(echo "$OUT" | jq -r .address)
SK=$(echo "$OUT" | jq -r .private_key)
echo "OWNER=$ADDR"

echo
echo "3) Faucet OWNER (native coin)"
curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_faucet\",\"params\":[\"$ADDR\",1000000000]}" > /dev/null

echo
echo "4) Init token (if not initialized)"
INIT=$(curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_tokenIsInitialized\",\"params\":[\"$CONTRACT\"]}" \
 | jq -r '.result')

if [ "$INIT" = "false" ]; then
  echo "→ token-init"
  $WALLET token-init \
    --rpc $RPC \
    --sk $SK \
    --contract $CONTRACT \
    --supply 0
fi

curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d '{"jsonrpc":"2.0","id":1,"method":"dahb_tick","params":[]}' > /dev/null

echo
echo "🔎 Token balance BEFORE mint"
BAL_BEFORE=$(curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_tokenBalance\",\"params\":[\"$CONTRACT\",\"$ADDR\"]}" \
 | jq -r '.result.balance')
echo "balance_before=$BAL_BEFORE"

echo
echo "5) Take SNAPSHOT"
rm -rf "$SNAP"
cp -r dahb-state.db "$SNAP"
echo "snapshot saved → $SNAP"

echo
echo "6) Execute TOKEN MINT ($MINT_AMOUNT)"
$WALLET token-mint \
  --rpc $RPC \
  --sk $SK \
  --contract $CONTRACT \
  --to $ADDR \
  --amount $MINT_AMOUNT

curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d '{"jsonrpc":"2.0","id":1,"method":"dahb_tick","params":[]}' > /dev/null

echo
echo "🔎 Token balance AFTER mint"
BAL_AFTER=$(curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_tokenBalance\",\"params\":[\"$CONTRACT\",\"$ADDR\"]}" \
 | jq -r '.result.balance')
echo "balance_after=$BAL_AFTER"

echo
echo "7) Read head AFTER mint"
HEAD2=$(curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d '{"jsonrpc":"2.0","id":1,"method":"dahb_getHead","params":[]}')
echo "$HEAD2"
S2=$(echo "$HEAD2" | jq -r '.result.state_root')
echo "state_root S2=$S2"

echo
echo "8) STOP NODE NOW (Ctrl+C) ثم اضغط ENTER"
read

echo
echo "9) Rollback state"
rm -rf dahb-state.db
cp -r "$SNAP" dahb-state.db

echo
echo "10) START NODE AGAIN ثم اضغط ENTER"
read

echo
echo "11) Re-execute SAME TOKEN MINT"
$WALLET token-mint \
  --rpc $RPC \
  --sk $SK \
  --contract $CONTRACT \
  --to $ADDR \
  --amount $MINT_AMOUNT

curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d '{"jsonrpc":"2.0","id":1,"method":"dahb_tick","params":[]}' > /dev/null

echo
echo "🔎 Token balance AFTER replay"
BAL_REPLAY=$(curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_tokenBalance\",\"params\":[\"$CONTRACT\",\"$ADDR\"]}" \
 | jq -r '.result.balance')
echo "balance_replay=$BAL_REPLAY"

echo
echo "12) Read FINAL head"
HEAD3=$(curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d '{"jsonrpc":"2.0","id":1,"method":"dahb_getHead","params":[]}')
echo "$HEAD3"
S3=$(echo "$HEAD3" | jq -r '.result.state_root')

echo
echo "Compare:"
echo "S2=$S2"
echo "S3=$S3"

if [ "$S2" = "$S3" ]; then
  echo "✅ TOKEN MINT DETERMINISM CONFIRMED"
else
  echo "❌ TOKEN MINT STATE ROOT MISMATCH"
fi
