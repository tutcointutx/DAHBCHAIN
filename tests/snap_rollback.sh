#!/usr/bin/env bash
set -euo pipefail

RPC="http://127.0.0.1:8545/rpc"
STATE_DIR="./state_db"           # عدّلها لو مسارك مختلف
SNAP_DIR="./snapshots/snap1"

jq_get() { jq -r "$1"; }

get_head() {
  curl -s -X POST "$RPC" -H "Content-Type: application/json" \
    -d '{"jsonrpc":"2.0","id":1,"method":"dahb_getHead","params":[]}'
}

tick() {
  curl -s -X POST "$RPC" -H "Content-Type: application/json" \
    -d '{"jsonrpc":"2.0","id":1,"method":"dahb_tick","params":[]}' >/dev/null
}

faucet() {
  local to="$1"; local amt="${2:-100000000}"
  curl -s -X POST "$RPC" -H "Content-Type: application/json" \
    -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"dahb_faucet\",\"params\":[\"$to\",$amt]}" >/dev/null
}

echo "=============================="
echo "📸 Snapshot / 🔁 Rollback test"
echo "=============================="

echo "1) قراءة head الأساسي"
H0_JSON=$(get_head)
S0=$(echo "$H0_JSON" | jq_get '.result.state_root')
HEIGHT0=$(echo "$H0_JSON" | jq_get '.result.height')
echo "   height=$HEIGHT0"
echo "   state_root S0=$S0"

echo "2) أخذ Snapshot (يُنصح توقف النود لنسخة filesystem نظيفة)"
# لو النود شغال foreground اضغط Ctrl+C مؤقتاً وخليه واقف للحظة النسخ
# هنا هنستخدم نسخة filesystem مباشرة:
rm -rf "$SNAP_DIR"
mkdir -p "$(dirname "$SNAP_DIR")"
cp -a "$STATE_DIR" "$SNAP_DIR"

echo "   ✅ snapshot -> $SNAP_DIR"

echo "3) تشغيل/استمرار النود ثم تغيير الحالة"
# إنشاء عنوان جديد سريع (هاك بسيط: hash للوقت كـ عنوان 32 بايت)
# الأفضل تستخدم عنوان حقيقي من المحفظة؛ هنا للمجرد تغيير الحالة بأي طريقة
NEWADDR="0x$(date +%s%N | sha256sum | awk '{print $1}')00000000000000000000000000000000"
NEWADDR=${NEWADDR:0:66} # قصّه لـ 0x + 64
echo "   faucet -> $NEWADDR"
faucet "$NEWADDR" 1000000
tick

echo "4) قراءة head بعد التعديل"
H1_JSON=$(get_head)
S1=$(echo "$H1_JSON" | jq_get '.result.state_root')
HEIGHT1=$(echo "$H1_JSON" | jq_get '.result.height')
echo "   height=$HEIGHT1"
echo "   state_root S1=$S1"

if [ "$S0" = "$S1" ]; then
  echo "   ⚠️ لم يتغير state_root — زوّد حجم التعديل (فوسيت أكبر أو معاملات أكثر) وجرب تاني."
  exit 1
fi

echo "5) إيقاف النود ثم Rollback من الـ Snapshot"
# ❗ لازم توقف النود هنا قبل الاسترجاع (Ctrl+C لو شغال foreground)
# بعد التوقف:
rm -rf "$STATE_DIR"
cp -a "$SNAP_DIR" "$STATE_DIR"
echo "   ✅ restored $STATE_DIR من $SNAP_DIR"

echo "6) شغّل النود تاني وانتظر ثانية…"
sleep 1

echo "7) قراءة head بعد الاسترجاع"
H2_JSON=$(get_head)
S2=$(echo "$H2_JSON" | jq_get '.result.state_root')
HEIGHT2=$(echo "$H2_JSON" | jq_get '.result.height')
echo "   height=$HEIGHT2"
echo "   state_root S2=$S2"

if [ "$S0" = "$S2" ]; then
  echo "🎉 نجاح: state_root رجع تماماً إلى قيمة الـ Snapshot (S0)."
  exit 0
else
  echo "❌ فشل: S2 != S0"
  exit 2
fi
