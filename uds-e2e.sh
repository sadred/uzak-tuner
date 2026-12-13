#!/usr/bin/env bash
# C ABI testi: harness (pdu_api.h yapılarıyla) -> PDUAPI_Remote_x64.dll -> operatör -> ajan -> vendor
set -u
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
BIN=target/debug
PORT=18793
RELAY="ws://127.0.0.1:$PORT/ws"
DPDU=127.0.0.1:27900

cargo build --workspace --all-targets >/dev/null 2>&1 || { echo "BUILD FAIL"; exit 1; }
[ -f refs/abi-harness.exe ] || { echo "harness yok (refs/build-harness.bat)"; exit 1; }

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
  --vendor "$(cygpath -w "$BIN/fake_pduapi.dll")" > ag.log 2>&1 &
AG_PID=$!
sleep 2

refs/abi-harness.exe "$(cygpath -w "$BIN/PDUAPI_Remote_x64.dll")" > uds.log 2>&1
ABI_RC=$?
cat uds.log

kill $AG_PID $RELAY_PID $OP_PID 2>/dev/null
if [ $ABI_RC -eq 0 ] && grep -q "62 F1 90" uds.log && grep -q "WVWZZZ1JZX000001" uds.log && grep -q "C ABI TESTİ GEÇTİ" uds.log; then
  echo "=== UDS YOLU OK (C ABI üzerinden)"
else
  echo "=== UDS YOLU BAŞARISIZ (rc=$ABI_RC)"
  exit 1
fi
