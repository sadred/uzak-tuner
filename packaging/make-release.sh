#!/usr/bin/env bash
# ===========================================================================
#  Uzak Tuner — TAM release paketi (Operatör + Ajan)
#
#  Çıktı:
#    dist/operator/   operatör exe + D-PDU/J2534 proxy DLL'leri + x86 helper
#    dist/ajan/       ajan exe + kurulum
#    dist/uzak-tuner-<sürüm>-operator.zip
#    dist/uzak-tuner-<sürüm>-ajan.zip
#
#  Kullanım:  ./packaging/make-release.sh
# ===========================================================================
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

VER=$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')
STAMP=$(date -u +%Y-%m-%dT%H:%M:%SZ)
echo "== sürüm $VER ($STAMP) =="

echo "== 1/5  x64 release (cli gui + proxy DLL'leri) =="
cargo build --release --workspace --bins
# cdylib'ler --bins ile derlenmez: proxy DLL'lerini ayrıca iste
cargo build --release -p ut-dpdu-proxy -p ut-j2534-proxy
# ÖNEMLİ: workspace derlemesi GUI'siz exe üretir; GUI'li exe en SON derlenmeli
cargo build --release -p ut-cli --features gui

echo "== 2/5  x86 helper (32-bit sürücüler için) =="
rustup target list --installed 2>/dev/null | grep -q i686-pc-windows-msvc \
  || rustup target add i686-pc-windows-msvc
cargo build --release -p ut-dpdu-helper --target i686-pc-windows-msvc

EXE=target/release/uzak-tuner.exe
PDU=target/release/PDUAPI_Remote_x64.dll
PT=target/release/PassThru_Remote_x64.dll
HLP=target/i686-pc-windows-msvc/release/ut-dpdu-helper.exe
for f in "$EXE" "$PDU" "$PT" "$HLP"; do
  [ -f "$f" ] || { echo "[HATA] eksik: $f"; exit 1; }
done

# GUI özelliği olmadan derlenen ikili ~2.6 MB, GUI'li ~5.8 MB olur.
EXE_SIZE=$(stat -c %s "$EXE")
if [ "$EXE_SIZE" -lt 4000000 ]; then
  echo "[HATA] exe GUI'siz derlenmiş görünüyor ($EXE_SIZE B) — '--features gui' ile derleyin"
  exit 1
fi
echo "   exe: $EXE_SIZE B (gui dahil)"

echo "== 3/5  operatör paketi =="
O=dist/operator
rm -rf "$O"; mkdir -p "$O"
cp "$EXE" "$O/UzakTuner-Operator.exe"
cp "$PDU" "$O/PDUAPI_Remote_x64.dll"
cp "$PT"  "$O/PassThru_Remote_x64.dll"
cp "$HLP" "$O/ut-dpdu-helper.exe"
cp packaging/operator/kur-operator.cmd  "$O/kur-operator.cmd"
cp packaging/operator/OKUBENI-OPERATOR.txt "$O/OKUBENI-OPERATOR.txt"
printf 'surum=%s\ninsa=%s\n' "$VER" "$STAMP" > "$O/surum.txt"
( cd "$O" && sha256sum UzakTuner-Operator.exe PDUAPI_Remote_x64.dll PassThru_Remote_x64.dll ut-dpdu-helper.exe > SHA256.txt )

echo "== 4/5  ajan paketi =="
A=dist/ajan
rm -rf "$A"; mkdir -p "$A"
cp "$EXE" "$A/UzakTuner-Agent.exe"
cp "$HLP"  "$A/ut-dpdu-helper.exe"   # x86 vendor saglayicisi icin (Softing EDIC)
cp packaging/agent/kur.cmd      "$A/kur.cmd"
cp packaging/agent/OKUBENI.txt  "$A/OKUBENI.txt"
printf 'surum=%s\ninsa=%s\n' "$VER" "$STAMP" > "$A/surum.txt"
( cd "$A" && sha256sum UzakTuner-Agent.exe ut-dpdu-helper.exe > SHA256.txt )

echo "== 5/5  zip =="
rm -f "dist/uzak-tuner-$VER-operator.zip" "dist/uzak-tuner-$VER-ajan.zip"
zipdir() { # $1 = klasör adı, $2 = çıktı zip (dist/ içinde)
  if command -v zip >/dev/null 2>&1; then
    ( cd dist && zip -qr "$2" "$1" )
  else
    # MSYS/git-bash'te zip yok: PowerShell ile sıkıştır
    local win_src win_dst
    win_src=$(cygpath -w "$PWD/dist/$1")
    win_dst=$(cygpath -w "$PWD/dist/$2")
    powershell -NoProfile -Command "Compress-Archive -Path '$win_src' -DestinationPath '$win_dst' -Force" >/dev/null
  fi
}
zipdir operator "uzak-tuner-$VER-operator.zip"
zipdir ajan     "uzak-tuner-$VER-ajan.zip"

echo
echo "== ÖZET =="
for d in "$O" "$A"; do
  echo "-- $d"
  ls -la "$d" | tail -n +2 | awk '{printf "   %8s  %s\n", $5, $9}'
done
ls -la dist/*.zip | awk '{printf "   %8s  %s\n", $5, $9}'
echo
echo "   operatör DLL export sayıları doğrulanmalı: PDUAPI=29, PassThru=14"
