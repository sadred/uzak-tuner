#!/usr/bin/env bash
# 32-bit helper yolu: proxy -> operator -> tünel -> ajan(x64) -> helper(x86) -> vendor DLL(x86)
set -u
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
BIN=target/debug
XBIN=target/i686-pc-windows-msvc/debug
PORT=18791
RELAY="ws://127.0.0.1:$PORT/ws"
DPDU=127.0.0.1:27900
HELPER="$XBIN/ut-dpdu-helper.exe"
VENDOR="$XBIN/fake_pduapi.dll"

cargo build --workspace --all-targets >/dev/null 2>&1 || { echo "HOST BUILD FAIL"; exit 1; }
[ -f "$HELPER" ] || { echo "x86 helper yok: $HELPER"; exit 1; }
[ -f "$VENDOR" ] || { echo "x86 vendor yok: $VENDOR"; exit 1; }
echo "--- helper: $(ls -l "$HELPER" | awk '{print $5}') B · vendor: $(ls -l "$VENDOR" | awk '{print $5}') B"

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

$BIN/uzak-tuner.exe agent --relay "$RELAY" --code "$CODE" --once \
  --helper "$(cygpath -w "$HELPER")" --vendor "$(cygpath -w "$VENDOR")" > ag.log 2>&1 &
AG_PID=$!
sleep 2

$BIN/examples/pdu-probe.exe > probe.log 2>&1
PROBE_RC=$?
echo "--- pdu-probe (rc=$PROBE_RC)"; cat probe.log
echo "--- ajan"; grep -E "helper|kimlik" ag.log | head -4

kill $AG_PID $RELAY_PID $OP_PID 2>/dev/null
if [ $PROBE_RC -eq 0 ] && grep -q "FAKE-VENDOR-HW-32" probe.log && grep -q "module_type=0x0E" probe.log && grep -q "helper süreci başlatıldı" ag.log; then
  echo "=== 32-BIT HELPER YOLU OK"
else
  echo "=== 32-BIT HELPER YOLU BAŞARISIZ"
  exit 1
fi
