#!/usr/bin/env bash
# ===========================================================================
#  Uzak Tuner — GERI YUKLEME paketi
#
#  Operator kurulumunun D-PDU kok dosyalarinda (rdf64.xml / pdu_api_root.xml)
#  yaptigi degisiklikleri geri alan tek tiklik paket.
#
#  Cikti:
#    dist/geri-yukle/                       klasor
#    dist/uzak-tuner-geri-yukle-<surum>.zip
#
#  Kullanim:  ./packaging/make-restore.sh
# ===========================================================================
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

VER=$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')
STAMP=$(date -u +%Y-%m-%dT%H:%M:%SZ)
echo "== geri yukleme paketi: surum $VER ($STAMP) =="

echo "== 1/3  CLI release (drivers restore/status) =="
cargo build --release -p ut-cli

R=dist/geri-yukle
rm -rf "$R"; mkdir -p "$R"
cp target/release/uzak-tuner.exe "$R/UzakTuner-GeriYukle.exe"
cp packaging/restore/geri-yukle.cmd "$R/geri-yukle.cmd"
cp packaging/restore/temizle.cmd    "$R/temizle.cmd"
cp packaging/restore/ODIS-eski-haline-getir.cmd "$R/ODIS-eski-haline-getir.cmd"
cp packaging/restore/OKUBENI.txt    "$R/OKUBENI.txt"
printf 'surum=%s\ninsa=%s\n' "$VER" "$STAMP" > "$R/surum.txt"
( cd "$R" && sha256sum UzakTuner-GeriYukle.exe geri-yukle.cmd temizle.cmd ODIS-eski-haline-getir.cmd OKUBENI.txt > SHA256.txt )

echo "== 2/3  zip =="
ZIP="uzak-tuner-geri-yukle-$VER.zip"
rm -f "dist/$ZIP"
if command -v zip >/dev/null 2>&1; then
  ( cd dist && zip -qr "$ZIP" geri-yukle )
else
  powershell -NoProfile -Command "Compress-Archive -Path '$(cygpath -w "$PWD/dist/geri-yukle")' -DestinationPath '$(cygpath -w "$PWD/dist/$ZIP")' -Force" >/dev/null
fi

echo "== 3/3  ozet =="
ls -la "$R" | tail -n +2 | awk '{printf "   %8s  %s\n", $5, $9}'
ls -la "dist/$ZIP" | awk '{printf "   %8s  %s\n", $5, $9}'
