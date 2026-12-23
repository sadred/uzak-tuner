@echo off
rem ===========================================================================
rem  Uzak Tuner - GERI YUKLE + TEMIZLE (YONETICI GEREKIR)
rem
rem  1. D-PDU kok dosyalarini geri yukler (geri-yukle.cmd ile ayni)
rem  2. Uzak Tuner kopyalarini ve kisayollarini siler
rem     (%ProgramData%\UzakTuner, C:\UzakTuner, masaustu/baslat kisayollari)
rem ===========================================================================
setlocal
if not "%~1"=="--admin" (
  powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -ArgumentList '--admin' -Verb RunAs"
  exit /b
)
cd /d "%~dp0"
echo.
echo  === 1/2  Kok dosyalari geri yukleniyor ===
echo.
"%~dp0UzakTuner-GeriYukle.exe" drivers restore
if errorlevel 1 (
  echo [HATA] Geri yukleme basarisiz - silme yapilmadi.
  pause & exit /b 1
)
echo.
echo  === 2/2  Uzak Tuner dosyalari siliniyor ===
taskkill /F /IM UzakTuner-Operator.exe /T >nul 2>&1
taskkill /F /IM UzakTuner-Agent.exe /T >nul 2>&1
taskkill /F /IM ut-dpdu-helper.exe /T >nul 2>&1
if exist "%ProgramData%\UzakTuner" rmdir /s /q "%ProgramData%\UzakTuner"
if exist "C:\UzakTuner" rmdir /s /q "C:\UzakTuner"
del /f /q "%USERPROFILE%\Desktop\Uzak Tuner *.lnk" 2>nul
del /f /q "%APPDATA%\Microsoft\Windows\Start Menu\Programs\Uzak Tuner *.lnk" 2>nul
echo  Silindi.
echo.
echo  === Dogrulama ===
"%~dp0UzakTuner-GeriYukle.exe" drivers status
echo.
pause
