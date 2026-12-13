#!/usr/bin/env bash
# J2534 yolu: C harness -> PassThru_Remote_x64.dll -> operator -> tünel -> ajan -> fake PassThru DLL
set -u
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
BIN=target/debug
PORT=18794
RELAY="ws://127.0.0.1:$PORT/ws"
LOCAL=127.0.0.1:27900

cargo build --workspace --all-targets >/dev/null 2>&1 || { echo "BUILD FAIL"; exit 1; }
[ -f refs/j2534-harness.exe ] || { echo "harness yok (refs/build-j2534.bat)"; exit 1; }

UT_RELAY_ADDR="127.0.0.1:$PORT" $BIN/ut-relay > relay.log 2>&1 &
RELAY_PID=$!
sleep 1
$BIN/uzak-tuner.exe operator --relay "$RELAY" --pings 1 --dpdu-listen "$LOCAL" > op.log 2>&1 &
OP_PID=$!
CODE=""
for _ in $(seq 1 40); do
  CODE=$(grep -o 'PAIRING CODE: .*' op.log 2>/dev/null | head -1 | sed 's/PAIRING CODE: //')
  [ -n "$CODE" ] && break
  sleep 0.5
done
[ -z "$CODE" ] && { echo "KOD YOK"; cat op.log; kill $RELAY_PID $OP_PID 2>/dev/null; exit 1; }

$BIN/uzak-tuner.exe agent --relay "$RELAY" --code "$CODE" --once \
  --passthru "$(cygpath -w "$BIN/fake_passthru.dll")" > ag.log 2>&1 &
AG_PID=$!
sleep 2

refs/j2534-harness.exe "$(cygpath -w "$BIN/PassThru_Remote_x64.dll")" > j2534.log 2>&1
RC=$?
cat j2534.log
echo "--- ajan"; grep -E "PassThru|kimlik" ag.log | head -3

kill $AG_PID $RELAY_PID $OP_PID 2>/dev/null
if [ $RC -eq 0 ] && grep -q "62 F1 90" j2534.log && grep -q "12450 mV" j2534.log; then
  echo "=== J2534 YOLU OK"
else
  echo "=== J2534 YOLU BAŞARISIZ (rc=$RC)"
  exit 1
fi
