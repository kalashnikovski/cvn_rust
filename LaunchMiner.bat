@echo off
rem Starts the CVN miner on the CVN Testnet. Anything you add after the file
rem name is passed on to the miner, for example:   LaunchMiner.bat --threads 8
rem
rem Before the network has started, at Bitcoin block 982,000, the miner says
rem it is waiting for that block, and starts by itself when it is mined.
rem
rem With the fast miner, the CVN edition of XMRig, in a folder xmrig-cvn
rem beside cvn_miner.exe, the miner starts it by itself; the package with
rem the fast miner holds it there. Without it the miner built into the
rem program is used, a little slower (MINING_GUIDE.md, "Choosing a miner").
title Covenant Standard (CVN) Miner
cd /d "%~dp0"

rem The program is looked for in this folder first, and then where a build
rem from the source leaves it.
set "MINER=%~dp0cvn_miner.exe"
if not exist "%MINER%" if exist "%~dp0target\release\cvn_miner.exe" set "MINER=%~dp0target\release\cvn_miner.exe"
set "CONFIRMED=miner_address_confirmed.txt"
if not exist "%MINER%" (
    echo.
    echo  cvn_miner.exe was not found in this folder.
    echo  Download a release package, or build it from the source with:
    echo      cargo build --release -p cvn-miner
    echo.
    pause
    exit /b 1
)

rem A mining address given on the command line needs no saved wallet.
echo %* | findstr /i /c:"--miner-address" >nul
if not errorlevel 1 goto START_MINER

rem Once you have confirmed the saved address is yours, you are not asked
rem again, unless the saved address has changed since: the confirmation holds
rem a copy of what was confirmed, and is only good for exactly that.
if exist "%CONFIRMED%" if exist "miner_config.json" (
    fc /b "%CONFIRMED%" "miner_config.json" >nul 2>nul
    if not errorlevel 1 goto START_MINER
)

if not exist "miner_config.json" goto NO_WALLET
findstr /c:"CVN_" "miner_config.json" >nul
if errorlevel 1 goto NO_WALLET

rem A mining address is saved here that has not been confirmed on this
rem machine, or has changed since it was. Ask before mining to it.
cls
echo ====================================================================
echo  COVENANT STANDARD (CVN) - CHECK YOUR MINING ADDRESS
echo ====================================================================
echo.
echo  This folder already has a mining address saved in miner_config.json:
echo.
findstr /c:"CVN_" "miner_config.json"
echo.
echo  Everything you mine is paid to that address. Only mine to it if it
echo  is YOUR wallet and you have its private key written down.
echo.
echo  [1] Yes, that is my wallet. Mine to it.
echo  [2] No. Create a new wallet for me.
echo  [3] Exit
echo.
choice /c 123 /n /m " Choose 1, 2 or 3: "
if errorlevel 3 exit /b 0
if errorlevel 2 goto CREATE_WALLET
goto CONFIRM

:NO_WALLET
cls
echo ====================================================================
echo  COVENANT STANDARD (CVN) - THIS MACHINE HAS NO MINING ADDRESS YET
echo ====================================================================
echo.
echo  [1] Create a new wallet and mine to it
echo  [2] Exit
echo.
echo  To mine to a wallet you already have, close this window and run:
echo      LaunchMiner.bat --miner-address CVN_your_address
echo.
choice /c 12 /n /m " Choose 1 or 2: "
if errorlevel 2 exit /b 0

:CREATE_WALLET
echo.
rem The options are passed on here too: an address is written differently on
rem different networks, so the wallet must be made for the one being mined.
"%MINER%" %* --generate-wallet
if errorlevel 1 (
    pause
    exit /b 1
)
echo.
echo  WRITE THE PRIVATE KEY DOWN NOW. It is not saved anywhere, and without
echo  it the coins you mine can never be spent.
echo.
pause

:CONFIRM
copy /y "miner_config.json" "%CONFIRMED%" >nul

:START_MINER
"%MINER%" %*
rem The program's answer is handed on to whatever started this file:
rem LaunchMinerPool.bat goes by it.
set "ANSWER=%errorlevel%"
if not "%ANSWER%"=="0" pause
exit /b %ANSWER%
