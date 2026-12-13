#!/usr/bin/env bash
# KOPMADA DEVAM: operatör "KURTARMA" satırıyla aynı lobiye geri döner.
# Senaryo: operatör lobi açar → öldürülür (çökme) → ajan kodla bağlanır ve bekler →
#          operatör --resume ile döner → tünel kurulur, ping'ler geçer.
set -u
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
BIN=target/debug
PORT=18799
RELAY="ws://127.0.0.1:$PORT/ws"

cargo build --workspace --all-targets >/dev/null 2>&1 || { echo "BUILD FAIL"; exit 1; }

UT_RELAY_ADDR="127.0.0.1:$PORT" $BIN/ut-relay > relay2.log 2>&1 &
RELAY_PID=$!
sleep 1.5

# 1) Operatör lobi açar
$BIN/uzak-tuner.exe operator --relay "$RELAY" --pings 1 > opA.log 2>&1 &
OP_A=$!
CODE=""; RECOV=""
for _ in $(seq 1 40); do
  CODE=$(grep -o 'PAIRING CODE: .*' opA.log 2>/dev/null | head -1 | sed 's/PAIRING CODE: //')
  RECOV=$(grep -o 'KURTARMA: .*' opA.log 2>/dev/null | head -1 | sed 's/KURTARMA: //')
  [ -n "$CODE" ] && [ -n "$RECOV" ] && break
  sleep 0.5
done
if [ -z "$RECOV" ]; then echo "KURTARMA satırı yok"; cat opA.log; kill $RELAY_PID 2>/dev/null; exit 1; fi
echo "1) lobi açıldı · kurtarma bilgisi alındı"

# 2) Operatör çöküyor (sert öldürme)
kill -9 $OP_A 2>/dev/null; wait $OP_A 2>/dev/null
sleep 1
echo "2) operatör öldürüldü (çökme simülasyonu)"

# 3) Ajan kodla bağlanır ve operatörü bekler
$BIN/uzak-tuner.exe agent --relay "$RELAY" --code "$CODE" --once > agB.log 2>&1 &
AG=$!
sleep 2
echo "3) ajan bağlandı, operatör bekleniyor"

# 4) Operatör kurtarma bilgisiyle dönüyor
$BIN/uzak-tuner.exe operator --relay "$RELAY" --resume "$RECOV" --pings 3 > opC.log 2>&1
RC=$?

echo "--- yeni operatör"; grep -E "oturum devam|eşleşti|kimlik|pong|toplam" opC.log | head -8
echo "--- ajan"; grep -E "eşleşti|kimlik|istek" agB.log | head -4

kill $AG $RELAY_PID 2>/dev/null
if [ $RC -eq 0 ] && grep -q "pong 3" opC.log; then
  echo "=== KOPMADA DEVAM OK"
else
  echo "=== BAŞARISIZ (rc=$RC)"; exit 1
fi
