@echo off
rem ===========================================================================
rem  Uzak Tuner · Ajan — Windows kurulum (kullanıcı seviyesi, yönetici GEREKMEZ)
rem  Yaptığı: exe'yi %LOCALAPPDATA%\UzakTuner'a kopyalar, Başlat menüsü +
rem  masaüstü kısayolu oluşturur, "kaldır" betiğini de bırakır.
rem ===========================================================================
setlocal EnableDelayedExpansion

set "SRC=%~dp0UzakTuner-Agent.exe"
set "DEST=%LOCALAPPDATA%\UzakTuner"
set "EXE=%DEST%\UzakTuner-Agent.exe"

if not exist "%SRC%" (
  echo [HATA] UzakTuner-Agent.exe bulunamadi: %SRC%
  echo        Kurulum dosyasini exe ile ayni klasorden calistirin.
  pause
  exit /b 1
)

echo.
echo  Uzak Tuner - Ajan kurulumu
echo  --------------------------
echo  Hedef: %DEST%
echo.

if not exist "%DEST%" mkdir "%DEST%"
copy /Y "%SRC%" "%EXE%" >nul || (echo [HATA] kopyalanamadi & pause & exit /b 1)
rem 32-bit D-PDU helper: x86 vendor saglayicilari (Softing EDIC) icin ajan yaninda bulunmali
if exist "%~dp0ut-dpdu-helper.exe" copy /Y "%~dp0ut-dpdu-helper.exe" "%DEST%\ut-dpdu-helper.exe" >nul

rem --- kisa yollar (.lnk) ---
powershell -NoProfile -ExecutionPolicy Bypass -Command ^
  "$ws = New-Object -ComObject WScript.Shell;" ^
  "$targets = @([Environment]::GetFolderPath('Desktop'), (Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'));" ^
  "foreach ($t in $targets) { $lnk = $ws.CreateShortcut((Join-Path $t 'Uzak Tuner - Ajan.lnk')); $lnk.TargetPath = '%EXE%'; $lnk.Arguments = 'agent --gui'; $lnk.WorkingDirectory = '%DEST%'; $lnk.Description = 'Arac baglantisini teknisyene ac'; $lnk.Save() }"

if errorlevel 1 (
  echo [UYARI] Kisayol olusturulamadi; exe'yi dogrudan calistirabilirsiniz:
  echo         "%EXE%" agent --gui
)

rem --- kaldirma betigi ---
> "%DEST%\kaldir.cmd" echo @echo off
>>"%DEST%\kaldir.cmd" echo del /f /q "%%USERPROFILE%%\Desktop\Uzak Tuner - Ajan.lnk" 2^>nul
>>"%DEST%\kaldir.cmd" echo del /f /q "%%APPDATA%%\Microsoft\Windows\Start Menu\Programs\Uzak Tuner - Ajan.lnk" 2^>nul
>>"%DEST%\kaldir.cmd" echo rmdir /s /q "%DEST%"

echo.
echo  Kurulum tamam.
echo   - Masaustu ve Baslat menusunde "Uzak Tuner - Ajan" kisayolu hazir
echo   - Kaldirmak icin: "%DEST%\kaldir.cmd"
echo.
choice /C EK /N /M "  Simdi acilsin mi? [E]vet / [K]apat: "
if errorlevel 2 goto :eof
start "" "%EXE%" agent --gui
