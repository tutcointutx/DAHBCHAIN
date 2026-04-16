#!/usr/bin/env bash
set -e

RPC="http://127.0.0.1:8545/rpc"
WALLET="../dahb-wallet/target/debug/dahb-wallet"
SNAP="snapshots/token_replay_snap"
CONTRACT="0x0000000000000000000000000000000000000000000000000000000000000000"

token_balance () {
  curl -s -X POST $RPC -H "Content-Type: application/json" \
   -d "{
     \"jsonrpc\":\"2.0\",
     \"id\":1,
     \"method\":\"dahb_tokenBalance\",
     \"params\":[\"$CONTRACT\",\"$1\"]
   }" | jq -r '.result.balance'
}

echo "================================================="
echo "🔁 Determinism Test – Token Transfer"
echo "================================================="

echo
echo "1) Read head BEFORE"
HEAD1=$(curl -s -X POST $RPC -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"dahb_getHead","params":[]}')
echo "$HEAD1"
S1=$(echo "$HEAD1" | jq -r '.result.state_root')
H1=$(echo "$HEAD1" | jq -r '.result.height')
echo "height=$H1"
echo "state_root S1=$S1"

echo
echo "2) Generate wallets A and B"
OUT1=$($WALLET gen)
ADDR1=$(echo "$OUT1" | jq -r .address)
SK1=$(echo "$OUT1" | jq -r .private_key)

OUT2=$($WALLET gen)
ADDR2=$(echo "$OUT2" | jq -r .address)

echo "A=$ADDR1"
echo "B=$ADDR2"

echo
echo "3) Faucet wallet A (native coin)"
curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_faucet\",\"params\":[\"$ADDR1\",1000000000]}" > /dev/null

echo
echo "4) Init token (if not initialized)"
INIT=$(curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_tokenIsInitialized\",\"params\":[\"$CONTRACT\"]}" \
 | jq -r '.result')

if [ "$INIT" = "false" ]; then
  $WALLET token-init \
    --rpc $RPC \
    --sk $SK1 \
    --contract $CONTRACT \
    --supply 1000000
fi

curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d '{"jsonrpc":"2.0","id":1,"method":"dahb_tick","params":[]}' > /dev/null

echo
echo "🔎 Balances BEFORE transfer"
BA1=$(token_balance "$ADDR1")
BB1=$(token_balance "$ADDR2")
echo "A balance = $BA1"
echo "B balance = $BB1"

echo
echo "5) Take SNAPSHOT"
rm -rf "$SNAP"
cp -r dahb-state "$SNAP"
echo "snapshot saved → $SNAP"

echo
echo "6) Execute TOKEN TRANSFER (A → B : 123)"
$WALLET token-transfer \
  --rpc $RPC \
  --sk $SK1 \
  --contract $CONTRACT \
  --from $ADDR1 \
  --to $ADDR2 \
  --amount 123

curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d '{"jsonrpc":"2.0","id":1,"method":"dahb_tick","params":[]}' > /dev/null

echo
echo "🔎 Balances AFTER transfer (before rollback)"
BA2=$(token_balance "$ADDR1")
BB2=$(token_balance "$ADDR2")
echo "A balance = $BA2"
echo "B balance = $BB2"

echo
echo "7) Read head AFTER transfer"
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
rm -rf dahb-state
cp -r "$SNAP" dahb-state

echo
echo "10) START NODE AGAIN ثم اضغط ENTER"
read

echo
echo "11) Re-execute SAME transfer (A → B : 123)"
$WALLET token-transfer \
  --rpc $RPC \
  --sk $SK1 \
  --contract $CONTRACT \
  --from $ADDR1 \
  --to $ADDR2 \
  --amount 123

curl -s -X POST $RPC -H "Content-Type: application/json" \
 -d '{"jsonrpc":"2.0","id":1,"method":"dahb_tick","params":[]}' > /dev/null

echo
echo "🔎 Balances AFTER replay"
BA3=$(token_balance "$ADDR1")
BB3=$(token_balance "$ADDR2")
echo "A balance = $BA3"
echo "B balance = $BB3"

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
  echo "✅ TOKEN DETERMINISM CONFIRMED"
else
  echo "❌ TOKEN STATE ROOT MISMATCH"
fi
