#!/usr/bin/env bash
# drivers (D-PDU root XML) kurulum/geri alma demosu — registry'ye dokunmaz (--root-xml).
set -u
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
BIN=target/debug/uzak-tuner.exe
WORK="$LOCALAPPDATA/Temp/ut-drivers-demo"
rm -rf "$WORK"; mkdir -p "$WORK"
ROOT="$WORK/pdu_api_root.xml"
ROOT_WIN=$(cygpath -w "$ROOT")

cat > "$ROOT" <<'XML'
<?xml version="1.0" encoding="utf-8"?>
<MVCI_PDU_API_ROOT MVCI_PART2_STANDARD_VERSION="2.2.0">
  <MVCI_PDU_API FILE_VERSION="1.0.0">
    <SHORT_NAME>VW_D_PDU_API_OE</SHORT_NAME>
    <DESCRIPTION>VW D-PDU API for ODIS Engineering</DESCRIPTION>
    <SUPPLIER_NAME>Volkswagen AG</SUPPLIER_NAME>
    <LIBRARY_FILE>file:///C:/Program Files/VW_PDUAPI_OE/PDUAPI_VW.dll</LIBRARY_FILE>
  </MVCI_PDU_API>
  <MVCI_PDU_API FILE_VERSION="1.0.0">
    <SHORT_NAME>VW_D_PDU_API_OS</SHORT_NAME>
    <DESCRIPTION>VW D-PDU API for ODIS Service</DESCRIPTION>
    <SUPPLIER_NAME>Volkswagen AG</SUPPLIER_NAME>
    <LIBRARY_FILE>file:///C:/Program Files/VW_PDUAPI_OS/PDUAPI_VW.dll</LIBRARY_FILE>
  </MVCI_PDU_API>
</MVCI_PDU_API_ROOT>
XML
cp "$ROOT" "$WORK/orijinal.xml"

echo "=========== 1) status (kurulum öncesi)"
$BIN drivers status --root-xml "$ROOT_WIN" 2>&1 | grep -vE "^registry (x64|x86): Root File yok"

echo "=========== 2) install"
$BIN drivers install --root-xml "$ROOT_WIN" --dll "C:\\UT\\PDUAPI_Remote_x64.dll" 2>&1 | grep -vE "^registry (x64|x86): Root File yok"

echo "=========== 3) status (kurulum sonrası)"
$BIN drivers status --root-xml "$ROOT_WIN" 2>&1 | grep -vE "^registry (x64|x86): Root File yok"

echo "=========== 4) yeni XML (LIBRARY_FILE satırları)"
if ! grep -q "PDUAPI_Remote_x64.dll" "$ROOT"; then
  echo "!!! KURULUM DOSYAYA YAZILMADI (yol çevirisi?)"; exit 1
fi
grep -n "LIBRARY_FILE\|BACKUP_BEGIN\|uzak-tuner:remote" "$ROOT" | head -12

echo "=========== 5) restore"
$BIN drivers restore --root-xml "$ROOT_WIN" 2>&1 | grep -vE "^registry (x64|x86): Root File yok"

echo "=========== 6) orijinal ile fark"
if diff -q "$WORK/orijinal.xml" "$ROOT"; then
  echo "=== DRIVERS DEMO OK (birebir geri döndü)"
else
  echo "=== FARK VAR"; diff "$WORK/orijinal.xml" "$ROOT" | head -20
fi
