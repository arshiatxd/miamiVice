@echo off
setlocal EnableExtensions
REM 720p30 Minimum profile (i5-9400 / Ryzen 3 3100 AVX2, 16 GB RAM, 8 GB VRAM, SATA3 SSD).
REM Forces hardware ray tracing OFF and tunes memory/CPU worker budgets for 6T-8T CPUs.

set "REPO=%~dp0.."
for %%I in ("%REPO%") do set "REPO=%%~fI"
cd /d "%REPO%"

if "%VICTORY_GAME_DIR%"=="" (
    echo [MiamiVice] Set VICTORY_GAME_DIR to your title directory or launch via MiamiVice.exe.
    exit /b 1
)
set "EXE=%VICTORY_GAME_DIR%\game_scarlett_master.exe"
if not exist "%EXE%" (
    echo [MiamiVice] Missing binary: "%EXE%"
    exit /b 1
)

set "VICTORY_EXE=%REPO%\target\release\victory.exe"
if not exist "%VICTORY_EXE%" (
    cargo build --release --locked -p victory
    if errorlevel 1 exit /b 1
)

set "VENDOR=nvidia"
set "GPU_IS_AMD=0"
for /f "usebackq delims=" %%G in (`powershell -NoProfile -Command "$n=(Get-CimInstance Win32_VideoController | Where-Object { $_.Name -notmatch 'Microsoft Basic' } | Select-Object -First 1 -ExpandProperty Name); if ($n -match 'AMD|Radeon') { 'amd' } else { 'nvidia' }"`) do set "VENDOR=%%G"
if /I "%VENDOR%"=="amd" set "GPU_IS_AMD=1"

set "CACHE_ROOT=C:\miamivice-cache\%VENDOR%"
if not exist "%CACHE_ROOT%\textures" mkdir "%CACHE_ROOT%\textures"

set "VICTORY_CONFIG=%REPO%\miamivice.toml"
set "VICTORY_CACHE_DIR=%CACHE_ROOT%"
set "VICTORY_DATA_DIR=C:\miamivice-data"

set "VICTORY_DISPLAY_MODE=1280x720"
set "VICTORY_FULLSCREEN=1"
set "VICTORY_VSYNC=0"
set "VICTORY_TEARING=1"
set "VICTORY_FRAME_INTERVAL_MS=33.333"

set "VICTORY_THIN=1"
set "VICTORY_THIN_THREADS=3"
set "VICTORY_LAND_THREADS=2"
set "VICTORY_UNDER_THREADS=2"
set "VICTORY_VIEW_THREADS=2"
set "VICTORY_WIDE_THREADS=2"
set "VICTORY_DSTORAGE_WORKERS=2"
set "VICTORY_DSTORAGE_PRIORITY=high"
set "VICTORY_PLACED_ORDER=1"
set "VICTORY_PORT_CONSTANTS=1"
set "VICTORY_JOIN_PARTS=24"
set "VICTORY_JOIN_LISTS=128"
set "VICTORY_JOIN_ONE_EXEC=1"
set "VICTORY_LAND_SKIP=1"
set "VICTORY_CARD_BATCH=1"
set "VICTORY_SUBMIT_SPLIT=1"
set "VICTORY_ASK_FIRST=1"
set "VICTORY_OFF_LINE=1"
set "VICTORY_HOST_FLOAT=1"
set "VICTORY_RELAY=2"
set "VICTORY_RELAY_COPY=1"
set "VICTORY_DYNAMIC_WAIT=1"
set "VICTORY_WIDE_BACK=1"
set "VICTORY_CARD_REHASH_RUNS=1"
set "VICTORY_JOIN_COPIES=1"
set "VICTORY_CARD_STEPS=2"
set "VICTORY_CARD_AWAKE=1"
set "VICTORY_CARD_BUFFERS_MIN_KB=64"
set "VICTORY_CARD_BUFFERS_MB=1024"
set "VICTORY_INDIRECT_WINDOW=1"
set "VICTORY_INDIRECT_BATCH=2"
set "VICTORY_UPLOAD_AHEAD=1"
set "VICTORY_SHOW_AFTER=1"
set "VICTORY_MAP_THREADS=1"
set "VICTORY_WC_NO_BACK=1"
set "VICTORY_WC_NO_BACK_MIN_KB=1024"
set "VICTORY_SOFT_VIEWS=copies"

set "VICTORY_DSTORAGE_IO=handles"
set "VICTORY_DSTORAGE_HDD_ELEVATOR=0"
set "VICTORY_DSTORAGE_STAGING_MB=128"
set "VICTORY_TEXTURE_POOL=1"
set "VICTORY_POOL_SMALL=0"
set "VICTORY_RIPE_BLOCKS=0"
set "VICTORY_TEXTURE_NO_WAIT=1"
set "VICTORY_TEXTURE_CATCHUP=0"
set "VICTORY_TEXTURE_STAGE_MS=16"
set "VICTORY_LEVELS_ON_DEMAND=0"
set "VICTORY_TEXTURE_MAX_DIM=1024"
set "VICTORY_MIP_LOD_BIAS=1.0"
set "VICTORY_TEXTURE_ROOM_PERCENT=76"
set "VICTORY_PRELUDE_UPLOADS=1"
set "VICTORY_SHOW_NEW_LATER=1"
set "VICTORY_TABLED_REREAD=1"
set "VICTORY_QUEUE_HOST_TEXTURES=0"
set "VICTORY_HEAP_SYNC_FIRST=1"
set "VICTORY_SYNC_IN_PLACE=1"
set "VICTORY_SPANS_QUICK=1"
set "VICTORY_SYNC_FINE=1"
set "VICTORY_HEAP_SYNC_AT_SUBMIT=1"

set "VICTORY_AMBIENT=0.8"
set "VICTORY_AMBIENT_AIR=1.5"
set "VICTORY_AMBIENT_ONCE=1"
set "VICTORY_AMBIENT_SPECULAR=1"
set "VICTORY_EARLY_DEPTH=1"
set "VICTORY_LEAVE_OUT=02384a60fda6f2d0,731a39171b568298"
set "VICTORY_PIPELINE_BOOK=1"
set "VICTORY_PIPELINE_WORKERS=2"
set "VICTORY_PIPELINE_LOWEST=0"
set "VICTORY_PIPELINE_SLOW=0"

if "%GPU_IS_AMD%"=="0" (
    set "VICTORY_HOST_WAVE=32"
    set "VICTORY_SHADER_OPT=191"
    set "VICTORY_PORT_CBV=0"
) else (
    set "VICTORY_HOST_WAVE=64"
    set "VICTORY_SHADER_OPT=191"
    set "VICTORY_PORT_CBV=0"
)

"%VICTORY_EXE%" run "%EXE%" --console series-s --execute
exit /b %ERRORLEVEL%
