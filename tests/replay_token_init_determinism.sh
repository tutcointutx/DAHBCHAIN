#!/usr/bin/env bash
set -e

RPC="http://127.0.0.1:8545/rpc"
WALLET="../dahb-wallet/target/release/dahb-wallet"
SNAP="snapshots/token_init_snap"
CONTRACT="0x0000000000000000000000000000000000000000000000000000000000000000"
SUPPLY=1000

# ⚠️ لازم يطابق مسار الـ State الحقيقي الذي يستخدمه dahb-node في main.rs
STATE_DIR="dahb-state"

rpc() {
  curl -s -X POST "$RPC" -H "Content-Type: application/json" -d "$1"
}

get_head() {
  rpc '{"jsonrpc":"2.0","id":1,"method":"dahb_getHead","params":[]}'
}

is_init() {
  rpc "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_tokenIsInitialized\",\"params\":[\"$CONTRACT\"]}" | jq -r '.result'
}

total_supply() {
  rpc "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_tokenTotalSupply\",\"params\":[\"$CONTRACT\"]}" | jq -r '.result'
}

token_bal() {
  local addr="$1"
  rpc "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_tokenBalance\",\"params\":[\"$CONTRACT\",\"$addr\"]}" | jq -r '.result.balance'
}

receipt_success() {
  local h="$1"
  rpc "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_getReceipt\",\"params\":[\"$h\"]}" | jq -r '.result.success'
}

tick() {
  rpc '{"jsonrpc":"2.0","id":1,"method":"dahb_tick","params":[]}' > /dev/null
}

echo "================================================="
echo "🔁 Determinism Test – Token INIT (Mint)"
echo "STATE_DIR=$STATE_DIR"
echo "================================================="

echo
echo "0) Sanity: check token initialized right now?"
echo "isInitialized(now)=$(is_init)"
echo "totalSupply(now)=$(total_supply)"

echo
echo "1) Read head BEFORE"
HEAD1=$(get_head)
echo "$HEAD1"
S1=$(echo "$HEAD1" | jq -r '.result.state_root')
H1=$(echo "$HEAD1" | jq -r '.result.height')
echo "height=$H1"
echo "state_root S1=$S1"

echo
echo "2) Generate OWNER wallet"
OUT=$($WALLET gen)
ADDR=$(echo "$OUT" | jq -r .address)
SK=$(echo "$OUT" | jq -r .private_key)
echo "OWNER=$ADDR"

echo
echo "3) Faucet OWNER"
rpc "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_faucet\",\"params\":[\"$ADDR\",1000000000]}" > /dev/null

echo
echo "4) SNAPSHOT BEFORE INIT (must match node state dir)"
rm -rf "$SNAP"
cp -r "$STATE_DIR" "$SNAP"
echo "snapshot saved → $SNAP"

echo
echo "5) TOKEN INIT (mint $SUPPLY)"
$WALLET token-init --rpc "$RPC" --sk "$SK" --contract "$CONTRACT" --supply "$SUPPLY"
# block include
tick

echo
echo "5b) Check state AFTER init"
echo "isInitialized(after)=$(is_init)"
echo "totalSupply(after)=$(total_supply)"
echo "ownerTokenBalance(after)=$(token_bal "$ADDR")"

echo
echo "6) Read head AFTER init"
HEAD2=$(get_head)
echo "$HEAD2"
S2=$(echo "$HEAD2" | jq -r '.result.state_root')
H2=$(echo "$HEAD2" | jq -r '.result.height')
echo "height=$H2"
echo "state_root S2=$S2"

echo
echo "7) STOP NODE NOW (Ctrl+C في ترمينال النود) ثم اضغط ENTER هنا"
read

echo
echo "8) Rollback state (restore snapshot)"
rm -rf "$STATE_DIR"
cp -r "$SNAP" "$STATE_DIR"
echo "restored $STATE_DIR from $SNAP"

echo
echo "8b) IMPORTANT: after rollback, token must be UN-initialized if snapshot was before init"
echo "Now start node then we'll re-check."

echo
echo "9) START NODE AGAIN ثم اضغط ENTER هنا"
read

echo
echo "9b) Re-check after restart (should match snapshot state)"
echo "isInitialized(post-rollback)=$(is_init)"
echo "totalSupply(post-rollback)=$(total_supply)"

echo
echo "10) Re-execute SAME TOKEN INIT"
$WALLET token-init --rpc "$RPC" --sk "$SK" --contract "$CONTRACT" --supply "$SUPPLY"
tick

echo
echo "10b) Check state AFTER replay init"
echo "isInitialized(replay)=$(is_init)"
echo "totalSupply(replay)=$(total_supply)"
echo "ownerTokenBalance(replay)=$(token_bal "$ADDR")"

echo
echo "11) Read FINAL head"
HEAD3=$(get_head)
echo "$HEAD3"
S3=$(echo "$HEAD3" | jq -r '.result.state_root')
H3=$(echo "$HEAD3" | jq -r '.result.height')
echo "height=$H3"
echo "state_root S3=$S3"

echo
echo "Compare:"
echo "S2=$S2"
echo "S3=$S3"

if [ "$S2" = "$S3" ]; then
  echo "✅ TOKEN INIT (MINT) DETERMINISM CONFIRMED"
else
  echo "❌ TOKEN INIT STATE ROOT MISMATCH"
  echo
  echo "Most likely causes:"
  echo "1) STATE_DIR is not the one used by node."
  echo "2) Token was already initialized after rollback (rollback didn't apply)."
fi
