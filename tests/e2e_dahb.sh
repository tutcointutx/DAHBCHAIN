#!/usr/bin/env bash
set -e

RPC="http://127.0.0.1:8545/rpc"
WALLET="../dahb-wallet/target/release/dahb-wallet"
CONTRACT="0x0000000000000000000000000000000000000000000000000000000000000000"
SUPPLY=1000000

echo "=============================="
echo "🧪 DAHB End-to-End Test Start"
echo "=============================="

echo "1️⃣ Tick chain"
curl -s -X POST $RPC \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"dahb_tick","params":[]}' >/dev/null

echo "2️⃣ Generate wallet"
OUT=$($WALLET gen)
ADDR=$(echo "$OUT" | jq -r .address)
SK=$(echo "$OUT" | jq -r .private_key)
echo "Address = $ADDR"

echo "3️⃣ Faucet"
curl -s -X POST $RPC \
  -H "Content-Type: application/json" \
  -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_faucet\",\"params\":[\"$ADDR\",1000000000]}" >/dev/null

echo "4️⃣ Check token initialized?"
INIT=$(curl -s -X POST $RPC \
  -H "Content-Type: application/json" \
  -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_tokenIsInitialized\",\"params\":[\"$CONTRACT\"]}" \
  | jq -r .result)

if [ "$INIT" = "true" ]; then
  echo "ℹ️ Token already initialized – skipping init"
else
  echo "🚀 Token init"
  $WALLET token-init \
    --rpc $RPC \
    --sk $SK \
    --contract $CONTRACT \
    --supply $SUPPLY
fi

echo "5️⃣ Tick"
curl -s -X POST $RPC \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"dahb_tick","params":[]}' >/dev/null

echo "6️⃣ Check total supply"
TOTAL=$(curl -s -X POST $RPC \
  -H "Content-Type: application/json" \
  -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_tokenTotalSupply\",\"params\":[\"$CONTRACT\"]}" \
  | jq -r .result)

echo "totalSupply = $TOTAL"

if [ "$TOTAL" != "$SUPPLY" ]; then
  echo "❌ E2E FAILED: totalSupply mismatch"
  exit 1
fi

echo "✅ E2E Test Finished SUCCESSFULLY"
