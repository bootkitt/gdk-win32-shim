@echo off
setlocal EnableExtensions DisableDelayedExpansion
title GTA VI - VIctory Launcher

if not defined VICTORY_GAME_DIR set "VICTORY_GAME_DIR=C:\Users\megao\Desktop\GTAVI"
set "GAME_EXE=%VICTORY_GAME_DIR%\game_scarlett_master.exe"
set "RUNNER=%~dp0target\release\victory.exe"
if not exist "%RUNNER%" set "RUNNER=%~dp0victory-3d-rtx-pareto-residency.exe"
set "NVIDIA_PS=%~dp0scripts\play-gta6-framegen.ps1"
set "PSH=powershell"
where pwsh >nul 2>nul && set "PSH=pwsh"

if not exist "%GAME_EXE%" (
    echo.
    echo [HATA] Oyun bulunamadi: %GAME_EXE%
    pause
    exit /b 1
)
if not exist "%RUNNER%" (
    echo.
    echo [HATA] victory.exe bulunamadi.
    echo        cargo build --release --locked -p victory
    pause
    exit /b 1
)
:menu
cls
echo.
echo  +------------------------------------------------------+
echo  ^|      GTA VI - VIctory Hizli Baslatic               ^|
echo  +------------------------------------------------------+
echo  ^|  [1] Series X 1440p  (Standart)                    ^|
echo  ^|  [2] Series X 1440p + DLSS + Frame Gen (NVIDIA)    ^|
echo  ^|  [3] Series S  (Daha hizli, daha az bellek)        ^|
echo  ^|  [4] Series X  DLSS Performance + Frame Gen        ^|
echo  ^|  [5] EXTREME Series X (Buyuk havuzlar)             ^|
echo  ^|  [D] Durum kontrol                                 ^|
echo  ^|  [C] Cargo build --release                         ^|
echo  ^|  [Q] Cikis                                         ^|
echo  +------------------------------------------------------+
echo.
choice /c 12345DCQ /n /m "  Seciminiz: "
if errorlevel 8 goto end
if errorlevel 7 goto build
if errorlevel 6 goto check
if errorlevel 5 goto mode5
if errorlevel 4 goto mode4
if errorlevel 3 goto mode3
if errorlevel 2 goto mode2
if errorlevel 1 goto mode1
goto end
:mode1
echo [*] Series X 1440p standart baslatiliyor...
set "VICTORY_AMBIENT_AIR=1.5"
set "VICTORY_AMBIENT=0.8"
set "VICTORY_TEXTURE_NO_WAIT=0"
set "VICTORY_RELAY=2"
set "VICTORY_WIDE_BACK=1"
set "VICTORY_CARD_REHASH_RUNS=1"
set "VICTORY_JOIN_COPIES=1"
set "VICTORY_INDIRECT_WINDOW=1"
set "VICTORY_RELAY_COPY=1"
set "VICTORY_CARD_STEPS=2"
set "VICTORY_INDIRECT_BATCH=2"
set "VICTORY_MAP_THREADS=1"
set "VICTORY_CARD_AWAKE=1"
set "VICTORY_SHOW_AFTER=1"
set "VICTORY_THIN=1"
set "VICTORY_JOIN_PARTS=8"
set "VICTORY_UPLOAD_AHEAD=1"
set "VICTORY_LOG=warn"
set "VICTORY_NATIVE_1440P=1"
set "VICTORY_PIPELINE_WORKERS=12"
set "VICTORY_PIPELINE_WAIT_MS=16"
set "VICTORY_TEXTURE_ROOM_PERCENT=82"
set "VICTORY_TEXTURE_STAGE_MB=256"
set "VICTORY_TEXTURE_STAGE_MS=128"
"%RUNNER%" run "%GAME_EXE%" --console series-x --execute
goto done
:mode2
echo [*] NVIDIA DLSS + Frame Gen...
if not exist "%NVIDIA_PS%" (echo [HATA] NVIDIA script yok %NVIDIA_PS% & pause & goto menu)
%PSH% -NoProfile -ExecutionPolicy Bypass -File "%NVIDIA_PS%" -Mode 1
goto done
:mode3
echo [*] Series S baslatiliyor...
set "VICTORY_AMBIENT_AIR=1.5"
set "VICTORY_AMBIENT=0.8"
set "VICTORY_TEXTURE_NO_WAIT=0"
set "VICTORY_RELAY=2"
set "VICTORY_WIDE_BACK=1"
set "VICTORY_THIN=1"
set "VICTORY_JOIN_PARTS=8"
set "VICTORY_UPLOAD_AHEAD=1"
set "VICTORY_LOG=warn"
set "VICTORY_PIPELINE_WORKERS=12"
set "VICTORY_PIPELINE_WAIT_MS=16"
if not exist "%NVIDIA_PS%" (
    "%RUNNER%" run "%GAME_EXE%" --console series-s --execute
) else (
    %PSH% -NoProfile -ExecutionPolicy Bypass -File "%NVIDIA_PS%" -Mode 3
)
goto done
:mode4
echo [*] DLSS Performance + Frame Gen...
if not exist "%NVIDIA_PS%" (echo [HATA] NVIDIA script yok %NVIDIA_PS% & pause & goto menu)
%PSH% -NoProfile -ExecutionPolicy Bypass -File "%NVIDIA_PS%" -Mode 4
goto done
:mode5
echo [*] EXTREME mod...
if not exist "%NVIDIA_PS%" (echo [HATA] NVIDIA script yok %NVIDIA_PS% & pause & goto menu)
%PSH% -NoProfile -ExecutionPolicy Bypass -File "%NVIDIA_PS%" -Mode 6
goto done
:check
echo.
echo -- Yol Kontrolu --
if exist "%GAME_EXE%"  (echo [OK]  Oyun   : %GAME_EXE%) else (echo [YOK] Oyun   : %GAME_EXE%)
if exist "%RUNNER%"    (echo [OK]  Runner : %RUNNER%)    else (echo [YOK] Runner : %RUNNER%)
if exist "%NVIDIA_PS%" (echo [OK]  NVIDIA script mevcut) else (echo [YOK] NVIDIA : %NVIDIA_PS%)
echo.
pause
goto menu
:build
echo.
echo [*] Derleniyor...
cd /d "%~dp0"
cargo build --release --locked -p victory
echo.
if %errorlevel%==0 (echo [OK] Basarili!) else (echo [HATA] Basarisiz.)
echo.
pause
goto menu
:done
echo.
echo Oyun kapandi.
timeout /t 2 >nul
:end
endlocal
