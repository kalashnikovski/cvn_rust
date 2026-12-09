@echo off
rem Starts the CVN miner as a PUBLIC node.
rem
rem LaunchMiner.bat starts a private node. Nobody is told this computer's
rem internet address but the seed nodes it connects to, and the router is not
rem asked to open anything. That is right for most people, and you mine and
rem earn exactly the same.
rem
rem This file starts a public node. Other nodes are told this computer's
rem internet address and may connect to it, and the router is asked to open
rem the network's two ports. A network needs some public nodes: they are how
rem nodes still find each other, and blocks still travel, when the seed nodes
rem cannot be reached. Use this file if you want to be one of them and do not
rem mind your internet address being known.
rem
rem Which to use is explained in Installation_Guide.md, section 5,
rem "Private or public".
rem
rem Anything you add after the file name is passed on, as with LaunchMiner.bat:
rem     LaunchMinerPublic.bat --threads 8
cd /d "%~dp0"
if not exist "%~dp0LaunchMiner.bat" (
    echo.
    echo  LaunchMiner.bat was not found in this folder. This file starts it.
    echo.
    pause
    exit /b 1
)
call "%~dp0LaunchMiner.bat" --public %*
