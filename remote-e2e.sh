#!/usr/bin/env bash
# UZAK UÇTAN UCA: C ABI harness -> PDUAPI_Remote_x64.dll -> tünel -> CANLIDA relay -> ajan -> sahte vendor
# Yerel relay yok; gerçek dağıtımdaki wss://relay.denizligaraj.com/ws kullanılır.
#   RELAY_URL=ws://127.0.0.1:8787/ws bash remote-e2e.sh   # yerel relay ile de çalışır
set -u
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
BIN=target/debug
RELAY="${RELAY_URL:-wss://relay.denizligaraj.com/ws}"
LOCAL=127.0.0.1:27900
TAG="$(date +%H%M%S)"

cargo build --workspace --all-targets >/dev/null 2>&1 || { echo "BUILD FAIL"; exit 1; }
[ -f refs/abi-harness.exe ] || { echo "harness yok (refs/build-harness.bat)"; exit 1; }

echo "relay: $RELAY"
$BIN/uzak-tuner.exe operator --relay "$RELAY" --pings 0 --dpdu-listen "$LOCAL" > "op-remote.log" 2>&1 &
OP_PID=$!
CODE=""
for _ in $(seq 1 60); do
  CODE=$(grep -o 'PAIRING CODE: .*' "op-remote.log" 2>/dev/null | head -1 | sed 's/PAIRING CODE: //')
  [ -n "$CODE" ] && break
  sleep 0.5
done
if [ -z "$CODE" ]; then
  echo "KOD YOK (operator çıktısı):"; tail -12 op-remote.log
  kill $OP_PID 2>/dev/null; exit 1
fi
echo "eşleşme kodu alındı"

$BIN/uzak-tuner.exe agent --relay "$RELAY" --code "$CODE" --once \
  --vendor "$(cygpath -w "$BIN/fake_pduapi.dll")" > "ag-remote.log" 2>&1 &
AG_PID=$!
sleep 3

refs/abi-harness.exe "$(cygpath -w "$BIN/PDUAPI_Remote_x64.dll")" > "remote-harness-$TAG.log" 2>&1
RC=$?
sed -n '1,24p' "remote-harness-$TAG.log"
echo "--- operator"; grep -E "kimlik|bağlandı" op-remote.log | head -3
echo "--- ajan"; grep -E "kimlik|vendor|eşleş" ag-remote.log | head -3

kill $AG_PID $OP_PID 2>/dev/null
if [ $RC -eq 0 ] && grep -q "62 F1 90" "remote-harness-$TAG.log"; then
  echo "=== UZAK UDS YOLU OK ($RELAY)"
else
  echo "=== UZAK UDS YOLU BAŞARISIZ (rc=$RC)"
  exit 1
fi
