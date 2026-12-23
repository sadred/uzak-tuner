@echo off
rem ===========================================================================
rem  Uzak Tuner - GERI YUKLEME (YONETICI GEREKIR)
rem
rem  Operator kurulumunun D-PDU kok dosyalarinda yaptigi degisiklikleri
rem  birebir geri alir:
rem    C:\ProgramData\D-PDU API\rdf64.xml        (x64 kok)
rem    C:\ProgramData\D-PDU API\pdu_api_root.xml (x86 kok)
rem
rem  ODIS / VCTool tekrar VW (VAS6154 / VAS5054) saglayicisini kullanir.
rem ===========================================================================
setlocal
if not "%~1"=="--admin" (
  echo [BILGI] Bu betik yonetici hakki ister. Yeniden baslatiliyor...
  powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -ArgumentList '--admin' -Verb RunAs"
  exit /b
)
cd /d "%~dp0"
echo.
echo  === Uzak Tuner - D-PDU kok dosyalarini geri yukleme ===
echo.
"%~dp0UzakTuner-GeriYukle.exe" drivers restore
if errorlevel 1 (
  echo.
  echo  [HATA] geri yukleme tamamlanamadi. Cikti yukarida.
  pause & exit /b 1
)
echo.
echo  === Dogrulama: kok dosyalardaki saglayicilar ===
echo.
"%~dp0UzakTuner-GeriYukle.exe" drivers status
echo.
echo  Kontrol: "VW_D_PDU_API_OS / VW_D_PDU_API_OE -> PDUAPI_VW.dll" gorunmeli,
echo  "REMOTE_UDS" veya "UzakTuner\PDUAPI_Remote" satiri KALMAMIS olmali.
echo  ODIS/VCTool'u yeniden baslatmak yeterlidir (yeniden baslatma gerekmez).
echo.
pause
