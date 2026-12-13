#!/usr/bin/env bash
# DoIP yolu: istemci (ODIS/ISTA gibi) -> operatör DoIP varlığı (13450) -> tünel -> ajan -> sahte DoIP geçidi (13451)
set -u
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
BIN=target/debug
PORT=18795
RELAY="ws://127.0.0.1:$PORT/ws"
DOIP_LOCAL=127.0.0.1:13450
DOIP_CAR=127.0.0.1:13451

cargo build --workspace --all-targets >/dev/null 2>&1 || { echo "BUILD FAIL"; exit 1; }

UT_RELAY_ADDR="127.0.0.1:$PORT" $BIN/ut-relay > relay.log 2>&1 &
RELAY_PID=$!
sleep 1
$BIN/uzak-tuner.exe fake-doip --listen "$DOIP_CAR" --vin WVWZZZ1JZX000001 > cardoip.log 2>&1 &
CAR_PID=$!
$BIN/uzak-tuner.exe operator --relay "$RELAY" --pings 1 --doip-listen "$DOIP_LOCAL" > op.log 2>&1 &
OP_PID=$!
CODE=""
for _ in $(seq 1 40); do
  CODE=$(grep -o 'PAIRING CODE: .*' op.log 2>/dev/null | head -1 | sed 's/PAIRING CODE: //')
  [ -n "$CODE" ] && break
  sleep 0.5
done
[ -z "$CODE" ] && { echo "KOD YOK"; cat op.log; kill $RELAY_PID $CAR_PID $OP_PID 2>/dev/null; exit 1; }

$BIN/uzak-tuner.exe agent --relay "$RELAY" --code "$CODE" --doip-target "$DOIP_CAR" --once > ag.log 2>&1 &
AG_PID=$!
sleep 2

$BIN/uzak-tuner.exe doip-client --addr "$DOIP_LOCAL" --uds 22F190 > client.log 2>&1
RC=$?
cat client.log
echo "--- operatör"; grep -E "DoIP" op.log | head -4
echo "--- ajan"; grep -E "DoIP" ag.log | head -3

kill $AG_PID $RELAY_PID $CAR_PID $OP_PID 2>/dev/null
if [ $RC -eq 0 ] && grep -q "WVWZZZ1JZX000001" client.log && grep -q "kod=0x10" client.log; then
  echo "=== DoIP YOLU OK"
else
  echo "=== DoIP YOLU BAŞARISIZ (rc=$RC)"
  exit 1
fi
