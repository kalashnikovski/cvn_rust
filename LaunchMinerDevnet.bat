@echo off
rem Starts the CVN miner on the development network (devnet).
rem
rem Devnet starts from a Bitcoin block height, and every machine on it must
rem use the SAME height: the six seeds, the pool, and this miner. The height
rem of the network as it was begun afresh in December 2026 is written below
rem (DEVNET_HEIGHT), so this file asks for nothing. It needs release
rem candidate 16 or later: an earlier program takes none of this network's
rem blocks.
rem
rem The height this folder last started from is kept in devnet_height.txt.
rem If it is another one, or a chain is here and no height is kept, this
rem file offers to set the old chain aside.
rem
rem For a development network of your own, set CVN_DEVNET_ANCHOR_HEIGHT
rem before starting this file: that height is then used as it is, and
rem nothing in this folder is set aside.
rem
rem Anything you add after the file name is passed on to the miner:
rem     LaunchMinerDevnet.bat --threads 8
title Covenant Standard (CVN) Miner - devnet
cd /d "%~dp0"
setlocal

rem The six devnet seeds. Devnet has no seeds of its own in the program.
set "SEEDS=207.148.67.11,64.177.44.185,149.28.69.173,149.248.54.9,95.179.179.191,65.20.67.25"
rem The Bitcoin block the development network started from.
set "DEVNET_HEIGHT=979721"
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
set "KEPT="

rem A height set before this file was started is a network of your own.
if not defined CVN_DEVNET_ANCHOR_HEIGHT goto THE_NETWORKS_HEIGHT
set "HEIGHT=%CVN_DEVNET_ANCHOR_HEIGHT%"
rem Digits only, and not starting with 0.
set "BAD="
for /f "delims=0123456789" %%a in ("%HEIGHT%") do set "BAD=yes"
if "%HEIGHT:~0,1%"=="0" set "BAD=yes"
if not defined BAD goto START
echo.
echo  CVN_DEVNET_ANCHOR_HEIGHT is set to "%HEIGHT%", which is not a Bitcoin
echo  block height. It is a whole number, for example %DEVNET_HEIGHT%.
echo.
pause
exit /b 1

:THE_NETWORKS_HEIGHT
set "HEIGHT=%DEVNET_HEIGHT%"
if exist "%HEIGHT_FILE%" set /p KEPT=<"%HEIGHT_FILE%"
if "%KEPT%"=="%HEIGHT%" goto START
if not exist "%CHAIN%" if not exist "%ANCHOR%" goto SAVE_HEIGHT

rem A chain is already in this folder and it is not known to be from this
rem height. A chain begun from one Bitcoin block is not valid under another,
rem and the miner would refuse it. It is moved aside under another name,
rem never deleted.
echo.
echo ====================================================================
echo  COVENANT STANDARD (CVN) - DEVNET
echo ====================================================================
echo.
echo  Devnet was begun afresh from Bitcoin block %HEIGHT%.
if defined KEPT echo  This folder last started from Bitcoin block %KEPT%.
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
echo  Devnet, from Bitcoin block %HEIGHT%.
echo  If that block has not been mined yet, the miner waits for it and
echo  starts by itself. Leave the window open.
echo.
call "%~dp0LaunchMiner.bat" --network devnet --seeds %SEEDS% %*
