#!/usr/bin/env bash
# Proxy DLL sonda testi: pdu-probe -> PDUAPI_Remote_x64 -> operator -> tünel -> ajan
set -u
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
BIN=target/debug
PORT=18789
RELAY="ws://127.0.0.1:$PORT/ws"
DPDU=127.0.0.1:27900

cargo build --workspace --bins --examples >/dev/null 2>&1 || { echo "BUILD FAIL"; exit 1; }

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

$BIN/examples/pdu-probe > probe.log 2>&1
PROBE_RC=$?
echo "--- pdu-probe (rc=$PROBE_RC)"; cat probe.log
echo "--- operator (D-PDU satırları)"; grep -E "D-PDU" op.log | head -12

kill $AG_PID $RELAY_PID $OP_PID 2>/dev/null
if [ $PROBE_RC -eq 0 ] && grep -q "PDUModuleConnect -> 0x0000" probe.log && grep -q "vendor=Denizli Garaj" probe.log && grep -q "resource ids = \[77, 78\]" probe.log && ! grep -q "0x0061" probe.log; then
  echo "=== PROXY SONDA OK"
else
  echo "=== PROXY SONDA BAŞARISIZ"
  exit 1
fi
