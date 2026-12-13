@echo off
rem Starts the CVN miner at a pool.
rem
rem Mining at a pool starts no node: this computer does the work the pool
rem hands out, and the pool's blocks pay the address you mine to. It needs
rem the fast miner, in the folder xmrig-cvn beside cvn_miner.exe; a release
rem package holds it already (MINING_GUIDE.md).
rem
rem The first time, this file asks for the pool's address and which network
rem the pool is on. Both are kept in pool_mine_at.txt in this folder, and
rem from then on it asks for nothing. To mine at another pool, delete that
rem file and start this one again. An address the program refuses is not
rem kept: it is asked for again.
rem
rem Anything you add after the file name is passed on to the miner:
rem     LaunchMinerPool.bat --threads 8
rem With --pool-mine among it, nothing is asked and nothing is kept:
rem     LaunchMinerPool.bat --network devnet --pool-mine pool.example.org
title Covenant Standard (CVN) Miner - at a pool
cd /d "%~dp0"
setlocal

set "KEPT_IN=pool_mine_at.txt"

if not exist "%~dp0LaunchMiner.bat" (
    echo.
    echo  LaunchMiner.bat was not found in this folder. This file starts it.
    echo.
    pause
    exit /b 1
)

rem A pool named after the file name is used as it is.
echo %* | findstr /i /c:"--pool-mine" >nul
if not errorlevel 1 goto AS_GIVEN

rem A network named after the file name is used, and none is asked for.
set "NETWORK_GIVEN="
echo %* | findstr /i /c:"--network" >nul
if not errorlevel 1 set "NETWORK_GIVEN=yes"

set "POOL="
set "NETWORK="
if not exist "%KEPT_IN%" goto ASK_POOL
(
    set /p POOL=
    set /p NETWORK=
) <"%KEPT_IN%"
rem What is kept may have been changed by hand. It goes on a command line,
rem so it is looked at as what is typed is.
call :LOOK_AT POOL
if defined BAD goto KEPT_IS_BAD
if not defined NETWORK goto HAVE_POOL
call :LOOK_AT NETWORK
if defined BAD goto KEPT_IS_BAD
goto HAVE_POOL

:KEPT_IS_BAD
echo.
echo  %KEPT_IN% does not hold a pool's address. It is asked for again.
echo.
set "POOL="
set "NETWORK="

:ASK_POOL
echo.
echo ====================================================================
echo  COVENANT STANDARD (CVN) - MINE AT A POOL
echo ====================================================================
echo.
echo  Type the pool's address as its page or its owner gives it: the
echo  machine's name or number, with or without a port. For example
echo      pool.example.org
echo      203.0.113.5:28083
echo.
set /p "POOL= The pool's address: "
call :LOOK_AT POOL
if not defined BAD goto HAVE_POOL
echo.
echo  That is not a pool's address. It is a machine's name or number, with
echo  or without a port, and nothing else.
echo.
pause
exit /b 1

:HAVE_POOL
if defined NETWORK_GIVEN goto KEEP
if defined NETWORK goto KEEP
echo.
echo  Which network is the pool on? The pool's page says, at the top.
echo.
echo  [1] The development network (devnet)
echo  [2] The CVN Testnet (cvn_testnet)
echo  [3] Exit
echo.
choice /c 123 /n /m " Choose 1, 2 or 3: "
if errorlevel 3 exit /b 0
if errorlevel 2 goto ON_THE_TESTNET
set "NETWORK=devnet"
goto KEEP

:ON_THE_TESTNET
set "NETWORK=cvn_testnet"

:KEEP
>"%KEPT_IN%" echo %POOL%
if defined NETWORK >>"%KEPT_IN%" echo %NETWORK%

set "NETWORK_OPTION="
if not defined NETWORK_GIVEN set "NETWORK_OPTION=--network %NETWORK%"
echo.
echo  Mining at the pool %POOL%.
if not defined NETWORK_GIVEN echo  Network: %NETWORK%.
echo  To mine at another pool, delete %KEPT_IN% in this folder and start
echo  this file again.
echo.
call "%~dp0LaunchMiner.bat" %NETWORK_OPTION% --pool-mine %POOL% %*
rem The program answers 3 when it does not take the address for a pool's:
rem what is no address, or a port that is not for mining. Such an address
rem is not kept, and another is asked for.
if not errorlevel 3 exit /b
if errorlevel 4 exit /b
del "%KEPT_IN%" >nul 2>&1
echo.
echo  The program did not take %POOL% for a pool to mine at, for the reason
echo  it gave above. That address is no longer kept. Give another.
set "POOL="
set "NETWORK="
goto ASK_POOL

:AS_GIVEN
call "%~dp0LaunchMiner.bat" %*
exit /b

rem Sets BAD if the variable named holds nothing, or anything but letters,
rem digits, and the marks a machine's name, number and port are written
rem with. What passes can be put on a command line as it is.
:LOOK_AT
setlocal EnableDelayedExpansion
set "BAD="
set "VALUE=!%~1!"
if not defined VALUE set "BAD=yes"
if defined VALUE set "PLAIN=!VALUE:"=!"
if defined VALUE if not "!PLAIN!"=="!VALUE!" set "BAD=yes"
rem A piece that begins with a semicolon is passed over unless another
rem mark is named for that. The one named is a mark no piece begins with.
if not defined BAD for /f "eol=A delims=ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789.:[]-_" %%a in ("!VALUE!") do set "BAD=yes"
endlocal & set "BAD=%BAD%"
goto :eof
