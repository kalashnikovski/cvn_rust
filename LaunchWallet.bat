@echo off
rem Opens the CVN wallet in a window on the CVN Testnet. Anything you add
rem after the file name is passed on to the wallet. For another network:
rem     LaunchWallet.bat --network devnet
title Covenant Standard (CVN) Wallet
cd /d "%~dp0"

rem The program is looked for in this folder first, and then where a build
rem from the source leaves it.
set "WALLET=%~dp0cvn_wallet.exe"
if not exist "%WALLET%" if exist "%~dp0wallet-window\src-tauri\target\release\cvn_wallet.exe" set "WALLET=%~dp0wallet-window\src-tauri\target\release\cvn_wallet.exe"

if exist "%WALLET%" (
    start "Covenant Standard Wallet" "%WALLET%" %*
) else (
    echo.
    echo  cvn_wallet.exe was not found in this folder.
    echo  Download a release package, or build it from the source
    echo  ^(Installation_Guide.md, section 8^).
    echo.
    echo  The text wallet needs no separate program:  cvn_miner.exe --wallet
    echo.
    pause
)
