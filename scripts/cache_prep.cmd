@echo off
setlocal EnableExtensions
REM Vendor-aware shader & pipeline cache builder (usage: cache_prep.cmd [nvidia|amd|all]).

set "REPO=%~dp0.."
for %%I in ("%REPO%") do set "REPO=%%~fI"
cd /d "%REPO%"

set "MODE=%~1"
if "%MODE%"=="" set "MODE=nvidia"

set "VICTORY_EXE=%REPO%\target\release\victory.exe"
if not exist "%VICTORY_EXE%" (
    cargo build --release --locked -p victory
    if errorlevel 1 exit /b 1
)

set "VICTORY_CONFIG=%REPO%\miamivice.toml"
if "%VICTORY_GAME_DIR%"=="" (
    echo [MiamiVice] Set VICTORY_GAME_DIR to your title directory before running cache_prep.cmd.
    exit /b 1
)
set "VICTORY_DATA_DIR=C:\miamivice-data"
set "VICTORY_SHADER_OPT=191"
set "VICTORY_PORT_CBV=0"
set "VICTORY_EARLY_DEPTH=1"

if /I "%MODE%"=="nvidia" goto :do_nvidia
if /I "%MODE%"=="all" goto :do_nvidia
if /I "%MODE%"=="amd" goto :do_amd
echo Usage: %~nx0 [nvidia^|amd^|all]
exit /b 1

:do_nvidia
echo [MiamiVice] Translating Wave32 shaders into C:\miamivice-cache\nvidia ...
if not exist "C:\miamivice-cache\nvidia\textures" mkdir "C:\miamivice-cache\nvidia\textures"
set "VICTORY_CACHE_DIR=C:\miamivice-cache\nvidia"
set "VICTORY_HOST_WAVE=32"
set "VICTORY_TEXTURE_STORE=C:\miamivice-cache\nvidia\textures"
"%VICTORY_EXE%" shaders "%VICTORY_GAME_DIR%" --jobs 8
"%VICTORY_EXE%" warm --used --jobs 6
if /I NOT "%MODE%"=="all" exit /b %ERRORLEVEL%

:do_amd
echo [MiamiVice] Translating Wave64 shaders into C:\miamivice-cache\amd ...
if not exist "C:\miamivice-cache\amd\textures" mkdir "C:\miamivice-cache\amd\textures"
set "VICTORY_CACHE_DIR=C:\miamivice-cache\amd"
set "VICTORY_HOST_WAVE=64"
set "VICTORY_TEXTURE_STORE=C:\miamivice-cache\amd\textures"
"%VICTORY_EXE%" shaders "%VICTORY_GAME_DIR%" --jobs 8
exit /b %ERRORLEVEL%
