@echo off
rem Starts the CVN miner on the development network (devnet).
rem
rem Devnet starts from a Bitcoin block height. Every machine on it must be
rem given the SAME height: the six seeds, the pool, and this miner. The first
rem time, this file asks for the height and keeps it in devnet_height.txt.
rem After that it does not ask again.
rem
rem To start from another height (devnet started afresh): delete
rem devnet_height.txt and start this file again.
rem
rem Anything you add after the file name is passed on to the miner:
rem     LaunchMinerDevnet.bat --threads 8
title Covenant Standard (CVN) Miner - devnet
cd /d "%~dp0"
setlocal

rem The six devnet seeds. Devnet has no seeds of its own in the program.
set "SEEDS=207.148.67.11,64.177.44.185,149.28.69.173,149.248.54.9,95.179.179.191,65.20.67.25"
set "HEIGHT_FILE=devnet_height.txt"
set "CHAIN=cvn_devnet.db"
set "ANCHOR=genesis_anchor_devnet.txt"

if not exist "%~dp0LaunchMiner.bat" (
    echo.
    echo  LaunchMiner.bat was not found in this folder. This file starts it.
    echo.
    pause
    exit /b 1
)

set "HEIGHT="
set "NEW_HEIGHT="
if exist "%HEIGHT_FILE%" set /p HEIGHT=<"%HEIGHT_FILE%"
if defined HEIGHT goto CHECK_HEIGHT

:ASK_HEIGHT
set "NEW_HEIGHT=yes"
set "HEIGHT="
echo.
echo ====================================================================
echo  COVENANT STANDARD (CVN) - DEVNET
echo ====================================================================
echo.
echo  Devnet starts from a Bitcoin block height. It must be the same
echo  height the seeds and the pool were given.
echo.
set /p "HEIGHT= Type that Bitcoin block height and press Enter: "
if not defined HEIGHT exit /b 0

:CHECK_HEIGHT
rem Digits only, and not starting with 0.
set "BAD="
for /f "delims=0123456789" %%a in ("%HEIGHT%") do set "BAD=yes"
if "%HEIGHT:~0,1%"=="0" set "BAD=yes"
if defined BAD (
    echo.
    echo  "%HEIGHT%" is not a Bitcoin block height. It is a whole number, for example 978200.
    goto ASK_HEIGHT
)

if not defined NEW_HEIGHT goto START
if not exist "%CHAIN%" if not exist "%ANCHOR%" goto SAVE_HEIGHT

rem A chain is already in this folder and the height was just typed in. A
rem chain begun from one Bitcoin block is not valid under another, and the
rem miner would refuse it. It is moved aside under another name, never deleted.
echo.
echo  This folder holds a devnet chain from an earlier start (%CHAIN%).
echo  A chain begun from another Bitcoin block cannot be carried on.
echo.
echo  [1] It is from an EARLIER start. Set it aside and start afresh from %HEIGHT%.
echo  [2] It was started from %HEIGHT% too. Keep it and carry on.
echo  [3] Exit
echo.
choice /c 123 /n /m " Choose 1, 2 or 3: "
if errorlevel 3 exit /b 0
if errorlevel 2 goto SAVE_HEIGHT

set "STAMP="
for /f %%i in ('powershell -NoProfile -Command "Get-Date -Format yyyyMMdd-HHmmss"') do set "STAMP=%%i"
if not defined STAMP set "STAMP=%RANDOM%%RANDOM%"
if exist "%CHAIN%" (
    ren "%CHAIN%" "%CHAIN%.before-%STAMP%"
    if exist "%CHAIN%" (
        echo.
        echo  %CHAIN% could not be set aside. Is a miner still running from this folder?
        echo  Close it and start this file again.
        echo.
        pause
        exit /b 1
    )
    echo  Set aside: %CHAIN%.before-%STAMP%
)
if exist "%ANCHOR%" (
    ren "%ANCHOR%" "%ANCHOR%.before-%STAMP%"
    echo  Set aside: %ANCHOR%.before-%STAMP%
)

:SAVE_HEIGHT
>"%HEIGHT_FILE%" echo %HEIGHT%

:START
set "CVN_DEVNET_ANCHOR_HEIGHT=%HEIGHT%"
echo.
echo  Devnet, from Bitcoin block %HEIGHT% (kept in %HEIGHT_FILE%).
echo  If that block has not been mined yet, the miner waits for it and
echo  starts by itself. Leave the window open.
echo.
call "%~dp0LaunchMiner.bat" --network devnet --seeds %SEEDS% %*
