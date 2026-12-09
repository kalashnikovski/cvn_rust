@echo off
rem Opens the CVN wallet in a window on the development network (devnet).
rem
rem LaunchWallet.bat opens the wallet on the CVN Testnet. This file starts it
rem with the development network named, and with the six devnet seeds, so
rem that the wallet can show a balance and send when no node is running on
rem this machine. With a node running here, the wallet asks that node first.
rem
rem Anything you add after the file name is passed on to the wallet.
cd /d "%~dp0"

rem The six devnet seeds. Devnet has no seeds of its own in the program.
set "SEEDS=207.148.67.11,64.177.44.185,149.28.69.173,149.248.54.9,95.179.179.191,65.20.67.25"

if not exist "%~dp0LaunchWallet.bat" (
    echo.
    echo  LaunchWallet.bat was not found in this folder. This file starts it.
    echo.
    pause
    exit /b 1
)
call "%~dp0LaunchWallet.bat" --network devnet --seeds %SEEDS% %*
