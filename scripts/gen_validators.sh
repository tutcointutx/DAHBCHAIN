#!/usr/bin/env bash
set -e

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT_DIR/validators.json"

echo "🔧 Generating validators.json ..."
echo "[" > "$OUT"

FIRST=1

for NODE in node1 node2 node3; do
  SK="/opt/dahb/$NODE/validator_sk.hex"

  if [ ! -f "$SK" ]; then
    echo "❌ Missing $SK"
    exit 1
  fi

  INFO=$(cargo run --release --bin show_validator -- "$SK" 2>/dev/null)

  ADDR=$(echo "$INFO" | grep addr32 | awk '{print $3}')
  PUB=$(echo "$INFO" | grep pubkey33 | awk '{print $3}')

  if [ "$FIRST" = 0 ]; then
    echo "," >> "$OUT"
  fi
  FIRST=0

  cat >> "$OUT" <<EOF
  {
    "address": "$ADDR",
    "pubkey33": "$PUB",
    "power": 1
  }
EOF

done

echo "]" >> "$OUT"

echo "✅ validators.json generated at:"
echo "$OUT"
