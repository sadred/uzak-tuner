#!/usr/bin/env bash
# Gerçek DLL zinciri + sahte vendor DLL: proxy -> operator -> tünel -> ajan -> vendor
set -u
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
BIN=target/debug
PORT=18790
RELAY="ws://127.0.0.1:$PORT/ws"
DPDU=127.0.0.1:27900
VENDOR="$BIN/fake_pduapi.dll"

cargo build --workspace --all-targets >/dev/null 2>&1 || { echo "BUILD FAIL"; exit 1; }
[ -f "$VENDOR" ] || { echo "sahte vendor DLL yok: $VENDOR"; ls "$BIN" | head; exit 1; }

echo "--- vendor DLL: $(ls -l "$VENDOR" | awk '{print $5}') bayt"
echo "--- devices"; $BIN/uzak-tuner.exe devices 2>&1 | head -8

UT_RELAY_ADDR="127.0.0.1:$PORT" $BIN/ut-relay > relay.log 2>&1 &
RELAY_PID=$!
sleep 1
$BIN/uzak-tuner.exe operator --relay "$RELAY" --pings 1 --dpdu-listen "$DPDU" > op.log 2>&1 &
OP_PID=$!
CODE=""
for _ in $(seq 1 40); do
  CODE=$(grep -o 'PAIRING CODE: .*' op.log 2>/dev/null | head -1 | sed 's/PAIRING CODE: //')
  [ -n "$CODE" ] && break
  sleep 0.5
done
[ -z "$CODE" ] && { echo "KOD YOK"; cat op.log; kill $RELAY_PID $OP_PID 2>/dev/null; exit 1; }

$BIN/uzak-tuner.exe agent --relay "$RELAY" --code "$CODE" --vendor "$(cygpath -w "$VENDOR")" --once > ag.log 2>&1 &
AG_PID=$!
sleep 2

$BIN/examples/pdu-probe.exe > probe.log 2>&1
PROBE_RC=$?
echo "--- pdu-probe (rc=$PROBE_RC)"; cat probe.log
echo "--- ajan"; grep -E "vendor|kimlik" ag.log | head -4

kill $AG_PID $RELAY_PID $OP_PID 2>/dev/null
if [ $PROBE_RC -eq 0 ] && grep -q "9.9.9" probe.log && grep -qi "FAKE-VENDOR-HW" probe.log && grep -q "module_type=0x0E" probe.log && grep -q "vendor DLL yüklendi" ag.log; then
  echo "=== VENDOR ZİNCİRİ OK (runner -> proxy -> tünel -> ajan -> vendor DLL)"
else
  echo "=== VENDOR ZİNCİRİ BAŞARISIZ"
  exit 1
fi
