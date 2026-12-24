#!/usr/bin/env bash
# ===========================================================================
#  Uzak Tuner · Ajan — Windows dağıtım paketi üretir (tek klasör, kurulum +
#  çalıştırılabilir exe + README). Yönetici gerekmez, ek DLL gerekmez.
#
#  Kullanım:  ./packaging/make-agent-package.sh
#  Çıktı:     dist/ajan/  →  zip'lenecek tek klasör
# ===========================================================================
set -euo pipefail
cd "$(dirname "$0")/.."

export PATH="$HOME/.cargo/bin:$PATH"

echo "== 1/4  sürüm =="
VER=$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')
echo "   sürüm: $VER"

echo "== 2/4  release derlemesi (gui) =="
cargo build --release -p ut-cli --features gui

OUT="dist/ajan"
rm -rf "$OUT"
mkdir -p "$OUT"

EXE="target/release/uzak-tuner.exe"
[ -f "$EXE" ] || { echo "[HATA] exe yok: $EXE"; exit 1; }

echo "== 3/4  paket içeriği =="
# x86 vendor sağlayıcısı (Softing EDIC) için 32-bit helper — ajan x64 onu yükleyemez
rustup target list --installed 2>/dev/null | grep -q i686-pc-windows-msvc \
  || rustup target add i686-pc-windows-msvc
cargo build --release -p ut-dpdu-helper --target i686-pc-windows-msvc
HLP=target/i686-pc-windows-msvc/release/ut-dpdu-helper.exe
cp "$EXE" "$OUT/UzakTuner-Agent.exe"
cp "$HLP" "$OUT/ut-dpdu-helper.exe"
cp packaging/agent/kur.cmd "$OUT/kur.cmd"
cp packaging/agent/OKUBENI.txt "$OUT/OKUBENI.txt"

# sürüm damgası (destek için)
printf 'surum=%s\ninsa=%s\n' "$VER" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$OUT/surum.txt"

echo "== 4/4  özet =="
( cd "$OUT" && sha256sum UzakTuner-Agent.exe ut-dpdu-helper.exe > SHA256.txt )
ls -la "$OUT"
echo
echo "   exe boyutu : $(du -h "$OUT/UzakTuner-Agent.exe" | cut -f1)"
echo "   paket      : $PWD/$OUT"
echo "   zip        : ( cd dist && zip -r ajan-$VER.zip ajan )"
