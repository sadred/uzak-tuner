#!/usr/bin/env bash
# Uçtan uca iki/üç süreç testi: relay ayrı süreç, operator ayrı, agent ayrı.
set -u
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
BIN=target/release
PORT=18787
RELAY="ws://127.0.0.1:$PORT/ws"

cargo build --release -p ut-relay -p ut-cli >/dev/null 2>&1 || { echo "BUILD FAIL"; exit 1; }

UT_RELAY_ADDR="127.0.0.1:$PORT" $BIN/ut-relay > relay.log 2>&1 &
RELAY_PID=$!
sleep 1

$BIN/uzak-tuner operator --relay "$RELAY" --pings 3 > op.log 2>&1 &
OP_PID=$!

CODE=""
for _ in $(seq 1 40); do
  CODE=$(grep -o 'PAIRING CODE: .*' op.log 2>/dev/null | head -1 | sed 's/PAIRING CODE: //')
  [ -n "$CODE" ] && break
  sleep 0.5
done
if [ -z "$CODE" ]; then echo "KOD ALINAMADI"; cat op.log; kill $RELAY_PID $OP_PID 2>/dev/null; exit 1; fi
echo "kod: ${CODE:0:24}…"

$BIN/uzak-tuner agent --relay "$RELAY" --code "$CODE" --once > ag.log 2>&1 &
AG_PID=$!

wait $OP_PID; OP_RC=$?
wait $AG_PID; AG_RC=$?
echo "--- operator (rc=$OP_RC)"; tail -6 op.log
echo "--- agent (rc=$AG_RC)"; tail -5 ag.log

# yanlış kod testi: aynı kodun bir karakteri bozulur -> kimlik doğrulama reddi beklenir
BAD="${CODE%?}A"
$BIN/uzak-tuner operator --relay "$RELAY" --pings 1 > op2.log 2>&1 &
OP2_PID=$!
CODE2=""
for _ in $(seq 1 40); do
  CODE2=$(grep -o 'PAIRING CODE: .*' op2.log 2>/dev/null | head -1 | sed 's/PAIRING CODE: //')
  [ -n "$CODE2" ] && break
  sleep 0.5
done
$BIN/uzak-tuner agent --relay "$RELAY" --code "${CODE2%?}A" --once > ag2.log 2>&1 &
AG2_PID=$!
wait $OP2_PID; OP2_RC=$?
wait $AG2_PID; AG2_RC=$?
echo "--- yanlış kod: operator rc=$OP2_RC agent rc=$AG2_RC"
grep -h -m1 -E "doğrulanamadı|kanal kapandı|handshake|kanıt" op2.log ag2.log || true

kill $RELAY_PID 2>/dev/null
echo "=== TAMAM"
