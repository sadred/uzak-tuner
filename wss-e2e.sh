#!/usr/bin/env bash
# wss (TLS) yolu: relay kendi TLS'ini açar, operator + agent özel CA ile bağlanır.
# Üretimde bu TLS'i nginx sonlandırır; bu betik relay'in TLS desteğini ve istemcinin
# özel CA doğrulamasını (UT_CA_FILE) kanıtlar.
set -u
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
BIN=target/debug
PORT=18796
RELAY="wss://127.0.0.1:$PORT/ws"
mkdir -p certs

# Test CA + yaprak sertifika: rustls, kök olarak CA olmayan sertifikayı kabul etmez.
if [ ! -f certs/cert.pem ] || [ ! -f certs/key.pem ] || [ ! -f certs/ca.pem ]; then
  rm -f certs/*.pem certs/*.csr certs/*.srl
  openssl req -x509 -newkey rsa:2048 -nodes -days 3650 \
    -keyout certs/ca-key.pem -out certs/ca.pem \
    -subj "/CN=UzakTuner Test CA" \
    -addext "basicConstraints=critical,CA:TRUE" \
    -addext "keyUsage=critical,keyCertSign,cRLSign" >/dev/null 2>&1 || { echo "CA üretilemedi"; exit 1; }
  openssl req -newkey rsa:2048 -nodes \
    -keyout certs/key.pem -out certs/leaf.csr \
    -subj "/CN=127.0.0.1" >/dev/null 2>&1 || { echo "CSR üretilemedi"; exit 1; }
  printf "subjectAltName=IP:127.0.0.1,DNS:localhost\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\n" > certs/leaf.ext
  openssl x509 -req -in certs/leaf.csr -CA certs/ca.pem -CAkey certs/ca-key.pem \
    -CAcreateserial -days 825 -out certs/cert.pem -extfile certs/leaf.ext >/dev/null 2>&1 \
    || { echo "yaprak sertifika imzalanamadı"; exit 1; }
  echo "test CA + yaprak sertifika üretildi (SAN: IP:127.0.0.1, DNS:localhost)"
fi

cargo build --workspace --all-targets >/dev/null 2>&1 || { echo "BUILD FAIL"; exit 1; }

UT_RELAY_ADDR="127.0.0.1:$PORT" \
UT_RELAY_TLS_CERT=certs/cert.pem \
UT_RELAY_TLS_KEY=certs/key.pem \
  $BIN/ut-relay.exe > relay.log 2>&1 &
RELAY_PID=$!
sleep 2
grep -E "TLS açık|relay dinliyor" relay.log

UT_CA_FILE=certs/ca.pem $BIN/uzak-tuner.exe operator --relay "$RELAY" --pings 3 > op.log 2>&1 &
OP_PID=$!
sleep 2
CODE=$(grep -o 'PAIRING CODE: .*' op.log 2>/dev/null | head -1 | sed 's/PAIRING CODE: //')
if [ -z "$CODE" ]; then
  echo "KOD YOK"; cat op.log
  kill $RELAY_PID $OP_PID 2>/dev/null; exit 1
fi
UT_CA_FILE=certs/ca.pem $BIN/uzak-tuner.exe agent --relay "$RELAY" --code "$CODE" --once > ag.log 2>&1 &
AG_PID=$!

wait $OP_PID 2>/dev/null
RC_OP=$?
sleep 1
echo "--- operator"; grep -E "TLS|kimlik|pong|toplam" op.log | head -6
echo "--- ajan"; grep -E "TLS|kimlik|lobiye|eşleşti" ag.log | head -4

kill $AG_PID $RELAY_PID 2>/dev/null
if grep -q "pong 3" op.log && grep -q "kimlik doğrulandı" op.log && grep -q "kimlik doğrulandı" ag.log; then
  echo "=== WSS YOLU OK (TLS 1.3 + özel CA doğrulama)"
else
  echo "=== WSS YOLU BAŞARISIZ (op rc=$RC_OP)"
  exit 1
fi
