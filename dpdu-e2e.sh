#!/usr/bin/env bash
# Uzak D-PDU yolu: yerel proxy soketi -> operatör -> tünel -> ajan -> yanıt
set -u
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
BIN=target/release
PORT=18788
DPDU=127.0.0.1:27901
RELAY="ws://127.0.0.1:$PORT/ws"

cargo build --release -p ut-relay -p ut-cli >/dev/null 2>&1 || { echo "BUILD FAIL"; exit 1; }

UT_RELAY_ADDR="127.0.0.1:$PORT" $BIN/ut-relay > relay.log 2>&1 &
RELAY_PID=$!
sleep 1

$BIN/uzak-tuner operator --relay "$RELAY" --pings 1 --dpdu-listen "$DPDU" > op.log 2>&1 &
OP_PID=$!

CODE=""
for _ in $(seq 1 40); do
  CODE=$(grep -o 'PAIRING CODE: .*' op.log 2>/dev/null | head -1 | sed 's/PAIRING CODE: //')
  [ -n "$CODE" ] && break
  sleep 0.5
done
[ -z "$CODE" ] && { echo "KOD YOK"; cat op.log; kill $RELAY_PID $OP_PID 2>/dev/null; exit 1; }

$BIN/uzak-tuner agent --relay "$RELAY" --code "$CODE" --once > ag.log 2>&1 &
AG_PID=$!

sleep 2
$BIN/uzak-tuner dpdu-client --dpdu-connect "$DPDU" > client.log 2>&1
CLIENT_RC=$?

echo "--- dpdu-client (rc=$CLIENT_RC)"; cat client.log
echo "--- operator"; grep -E "D-PDU|kimlik|pong" op.log | head -6
echo "--- ajan"; grep -E "kimlik|D-PDU|operator" ag.log | head -4

wait $OP_PID 2>/dev/null
kill $AG_PID $RELAY_PID 2>/dev/null

if [ $CLIENT_RC -eq 0 ] && grep -q "firmware_version" client.log; then
  echo "=== D-PDU YOLU OK"
else
  echo "=== D-PDU YOLU BAŞARISIZ"
  exit 1
fi
