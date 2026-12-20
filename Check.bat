@echo off
rem Looks at this computer and this folder, and says whether the CVN miner
rem can start here and reach the CVN Testnet.
rem
rem It only looks and reports. It installs nothing, downloads nothing and
rem changes no setting of Windows, of an antivirus program or of this folder.
rem Where something is in the way, it says what, and what you can do about
rem it yourself. It writes one small file to see that this folder can be
rem written in, and removes it again.
rem
rem What it reads from outside this computer: it opens a connection to each
rem of the CVN Testnet's six seeds (the addresses below, which are the
rem program's own) and closes it again, and it asks time.windows.com for
rem the time. Before the network has started, at Bitcoin block 982,000, the
rem seeds do not answer yet, and it says so.
rem
rem What it cannot see: whether a pool you mean to mine at answers, and
rem whether an antivirus program will remove a file later.
rem
rem It answers 0 when nothing is in the way and 1 when something is. To have
rem it not wait for a key at the end:
rem     Check.bat --no-pause
title Covenant Standard (CVN) - check this computer
cd /d "%~dp0"
setlocal

set "PROBLEMS=0"
set "NOTES=0"
set "PAUSE_AT_END=yes"
if /i "%~1"=="--no-pause" set "PAUSE_AT_END="

echo.
echo ====================================================================
echo  COVENANT STANDARD (CVN) - CHECK THIS COMPUTER
echo ====================================================================
echo.
echo  This only looks and reports. It installs nothing and changes nothing.
echo.

rem --------------------------------------------------------------------
echo  WINDOWS
rem --------------------------------------------------------------------
set "ARCH=%PROCESSOR_ARCHITECTURE%"
if defined PROCESSOR_ARCHITEW6432 set "ARCH=%PROCESSOR_ARCHITEW6432%"
if /i "%ARCH%"=="AMD64" call :OK "A 64-bit Intel or AMD processor."
if /i "%ARCH%"=="ARM64" call :NOTE "An ARM processor. The programs are built for Intel and AMD. Windows 11 can run them on ARM, slowly, and the project has not tried it."
if /i "%ARCH%"=="x86" call :PROBLEM "32-bit Windows. The programs are 64-bit and do not start on it."

set "MAJOR="
for /f "tokens=4 delims=. " %%a in ('ver') do set "MAJOR=%%a"
set "OLD="
if defined MAJOR for /f "delims=0123456789" %%a in ("%MAJOR%") do set "MAJOR="
if not defined MAJOR goto VERSION_NOT_READ
if %MAJOR% LSS 10 set "OLD=yes"
if defined OLD call :PROBLEM "Windows older than Windows 10. The programs need Windows 10 or 11."
if not defined OLD call :OK "Windows 10 or later."
goto VERSION_DONE
:VERSION_NOT_READ
call :NOTE "The version of Windows could not be read. The programs need Windows 10 or 11."
:VERSION_DONE

rem --------------------------------------------------------------------
echo.
echo  THIS FOLDER
rem --------------------------------------------------------------------
set "MINER=%~dp0cvn_miner.exe"
if exist "%MINER%" goto MINER_IS_HERE
echo "%~dp0" | findstr /i /c:"AppData\Local\Temp" >nul
if not errorlevel 1 goto INSIDE_THE_ZIP
call :PROBLEM "cvn_miner.exe is not in this folder. Unpack the whole release package into one folder and start this file from there. If it was there before, an antivirus program may have removed it: Installation_Guide.md, 'Windows Defender and the fast miner'."
goto FILES_DONE
:INSIDE_THE_ZIP
call :PROBLEM "cvn_miner.exe is not beside this file, and this file is in a temporary folder. It was probably started from inside the zip. Unpack the whole package first: right-click the zip, Extract All, and start this file from the unpacked folder."
goto FILES_DONE

:MINER_IS_HERE
call :OK "cvn_miner.exe is here."
for %%f in (LaunchMiner.bat LaunchMinerPool.bat) do if not exist "%~dp0%%f" call :PROBLEM "%%f is not in this folder. Unpack the whole release package again."
if exist "%~dp0LaunchMiner.bat" if exist "%~dp0LaunchMinerPool.bat" call :OK "The two files that start the miner are here."
if not exist "%~dp0cvn_wallet.exe" call :NOTE "cvn_wallet.exe is not here. The miner does not need it. The wallet in a window does."

set "FAST="
if exist "%~dp0xmrig.exe" set "FAST=%~dp0xmrig.exe"
if exist "%~dp0xmrig-cvn\xmrig-cvn\xmrig.exe" set "FAST=%~dp0xmrig-cvn\xmrig-cvn\xmrig.exe"
if exist "%~dp0xmrig-cvn\xmrig.exe" set "FAST=%~dp0xmrig-cvn\xmrig.exe"
if not defined FAST call :NOTE "The fast miner, xmrig-cvn\xmrig.exe, is not here. The miner built into the program is used, a little slower, and mining at a pool is not possible. That is as it should be in the package without the fast miner. If your package held it, an antivirus program may have removed it: Installation_Guide.md, 'Windows Defender and the fast miner'."
if not defined FAST goto FILES_DONE
call :OK "The fast miner is here."
for %%f in ("%FAST%") do if not exist "%%~dpfWinRing0x64.sys" call :NOTE "WinRing0x64.sys is not beside the fast miner. It mines without that file, a little slower."
:FILES_DONE

set "WRITES="
>"%~dp0check_writes_here.tmp" echo x
if exist "%~dp0check_writes_here.tmp" set "WRITES=yes"
if exist "%~dp0check_writes_here.tmp" del "%~dp0check_writes_here.tmp" >nul 2>nul
if defined WRITES call :OK "This folder can be written in. The miner keeps its chain and its wallet's address here."
if not defined WRITES call :PROBLEM "This folder cannot be written in, and the miner keeps its files here. Move the whole folder somewhere of your own, such as your Documents folder."

set "FREE_MB="
for /f %%m in ('powershell -NoProfile -Command "[math]::Floor((Get-Item -LiteralPath .).PSDrive.Free / 1MB)" 2^>nul') do set "FREE_MB=%%m"
if defined FREE_MB for /f "delims=0123456789" %%a in ("%FREE_MB%") do set "FREE_MB="
if not defined FREE_MB goto DISK_DONE
set "LITTLE="
if %FREE_MB% LSS 1024 set "LITTLE=yes"
if defined LITTLE call :NOTE "Less than 1 GB is free on this drive: %FREE_MB% MB. The chain grows with every block."
if not defined LITTLE call :OK "%FREE_MB% MB free on this drive."
:DISK_DONE

if not exist "%MINER%" goto PROGRAMS_DONE
rem --------------------------------------------------------------------
echo.
echo  THE PROGRAMS
rem --------------------------------------------------------------------
rem A program built before the release after candidate 17 asks Windows for
rem vcruntime140.dll as it starts, which Windows does not have by itself.
rem Later ones hold that code themselves. The name is looked for in the file.
findstr /m /i /c:"vcruntime140.dll" "%MINER%" >nul 2>nul
if errorlevel 1 goto STARTS
if exist "%SystemRoot%\System32\vcruntime140.dll" goto STARTS
if exist "%~dp0vcruntime140.dll" goto STARTS
call :PROBLEM "This cvn_miner.exe needs vcruntime140.dll, and this computer does not have it, so the miner would not start. Either download a newer release, which needs nothing installed, or install Microsoft's 'Visual C++ Redistributable' for x64 from https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist"
goto FAST_STARTS

:STARTS
rem Two different networks are named, which the program refuses before it
rem opens a file or a connection: it says so and answers 1. Anything else
rem means that it did not start.
"%MINER%" --network cvn_testnet --network another >nul 2>nul
set "ANSWER=%errorlevel%"
if "%ANSWER%"=="1" call :OK "cvn_miner.exe starts."
if "%ANSWER%"=="1" goto FAST_STARTS
if "%ANSWER%"=="-1073741515" call :PROBLEM "cvn_miner.exe does not start: Windows says a library it needs is missing. Download the newest release."
if not "%ANSWER%"=="-1073741515" call :PROBLEM "cvn_miner.exe does not start, and Windows answered %ANSWER%. An antivirus program may be stopping it, or the file is damaged: unpack the package again, and see Installation_Guide.md, 'Windows Defender and the fast miner'."

:FAST_STARTS
if not defined FAST goto PROGRAMS_DONE
"%FAST%" --version >nul 2>nul
set "ANSWER=%errorlevel%"
if "%ANSWER%"=="0" call :OK "The fast miner starts."
if not "%ANSWER%"=="0" call :PROBLEM "The fast miner is here and does not start, and Windows answered %ANSWER%. An antivirus program may be stopping it: Installation_Guide.md, 'Windows Defender and the fast miner'. To mine without it, add --miner builtin after the launcher's name."
:PROGRAMS_DONE

rem --------------------------------------------------------------------
echo.
echo  THIS COMPUTER
rem --------------------------------------------------------------------
set "FREE_MEMORY="
for /f %%m in ('powershell -NoProfile -Command "[math]::Floor((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1024)" 2^>nul') do set "FREE_MEMORY=%%m"
if defined FREE_MEMORY for /f "delims=0123456789" %%a in ("%FREE_MEMORY%") do set "FREE_MEMORY="
if not defined FREE_MEMORY goto MEMORY_DONE
set "LITTLE="
if %FREE_MEMORY% LSS 2400 set "LITTLE=yes"
if defined LITTLE call :NOTE "%FREE_MEMORY% MB of memory is free. Mining at full speed needs about 2.3 GB free: with less the miner still runs, very much slower. Close other programs first."
if not defined LITTLE call :OK "%FREE_MEMORY% MB of memory free, enough to mine at full speed."
:MEMORY_DONE

rem A node that is running already holds the ports a second one would need.
netstat -an | findstr /r /c:":18080 .*LISTENING" >nul 2>nul
if not errorlevel 1 call :NOTE "A program on this computer is already listening where a CVN Testnet node listens, port 18080. If that is your miner, it is running. A second one cannot start beside it."

rem --------------------------------------------------------------------
echo.
echo  THE NETWORK
rem --------------------------------------------------------------------
rem The six seeds of the CVN Testnet, as the program holds them (a test of
rem the program holds this line to its list).
set "SEEDS=207.148.67.11,64.177.44.185,149.28.69.173,149.248.54.9,95.179.179.191,65.20.67.25"
set "TOTAL=0"
for %%h in (%SEEDS%) do set /a TOTAL+=1
rem The network starts when Bitcoin block 982,000 is mined, looked for on
rem 28 December 2026. Before that day no seed answers, and that is no fault.
set "BEFORE_THE_START="
powershell -NoProfile -Command "if ((Get-Date).ToUniversalTime() -lt [datetime]::new(2026, 12, 28, 0, 0, 0, [DateTimeKind]::Utc)) { exit 7 }; exit 0" >nul 2>nul
if "%errorlevel%"=="7" set "BEFORE_THE_START=yes"
echo    Asking the %TOTAL% seeds of the CVN Testnet, a few seconds...
powershell -NoProfile -Command "$all = @(); foreach ($h in '%SEEDS%'.Split(',')) { $c = New-Object Net.Sockets.TcpClient; $all += ,@($c, $c.ConnectAsync($h, 18080)) }; try { [void][Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($all | ForEach-Object { $_[1] }), 6000) } catch {}; $n = 0; foreach ($p in $all) { if ($p[1].Status -eq 'RanToCompletion' -and $p[0].Connected) { $n++ }; $p[0].Close() }; exit (100 + $n)" >nul 2>nul
rem 100 and the number that answered, so that an answer of PowerShell's own
rem when it could not run is not read as a number of seeds.
set /a REACHED=%errorlevel%-100
set "ASKED=yes"
if %REACHED% LSS 0 set "ASKED="
if %REACHED% GTR %TOTAL% set "ASKED="
if not defined ASKED call :NOTE "The seeds could not be asked: PowerShell did not run on this computer. The miner does not need PowerShell."
if not defined ASKED goto SEEDS_DONE
if "%REACHED%"=="%TOTAL%" call :OK "All %TOTAL% seeds answer."
if "%REACHED%"=="%TOTAL%" goto SEEDS_DONE
if not "%REACHED%"=="0" call :NOTE "%REACHED% of the %TOTAL% seeds answer. One is enough to join."
if not "%REACHED%"=="0" goto SEEDS_DONE
if defined BEFORE_THE_START call :NOTE "None of the %TOTAL% seeds answers, which is as it should be today: the CVN Testnet starts when Bitcoin block 982,000 is mined, looked for on 28 December 2026, and its seeds answer from then. Whether this computer can reach them cannot be seen before. A miner started now waits for that block by itself."
if not defined BEFORE_THE_START call :PROBLEM "None of the %TOTAL% seeds answers. The CVN Testnet may not have started yet: it starts when Bitcoin block 982,000 is mined, and the miner's window says whether it is still waiting for that block. If it has started, this computer may have no connection to the internet, or a firewall or an antivirus program stops connections going out to port 18080. The miner cannot join the network until one answers."
:SEEDS_DONE

rem A block dated more than two minutes ahead of a node's clock is refused
rem by that node, so a clock far off has this computer refuse the network's
rem blocks, or the network refuse this computer's.
powershell -NoProfile -Command "$said = w32tm /stripchart /computer:time.windows.com /samples:1 /dataonly 2>$null | Select-String ', ([+-][0-9.]+)s'; if (-not $said) { exit 2 }; if ([math]::Abs([double]$said.Matches[0].Groups[1].Value) -gt 100) { exit 1 }; exit 0" >nul 2>nul
set "CLOCK=%errorlevel%"
if "%CLOCK%"=="0" call :OK "This computer's clock is right, by time.windows.com."
if "%CLOCK%"=="1" call :PROBLEM "This computer's clock is more than 100 seconds off, by time.windows.com. Blocks dated more than two minutes ahead of a node's clock are refused. Set the clock: Settings, Time and language, Date and time, Sync now."
if not "%CLOCK%"=="0" if not "%CLOCK%"=="1" call :NOTE "The clock could not be compared with time.windows.com. It should be right to within two minutes."

rem --------------------------------------------------------------------
echo.
echo ====================================================================
if "%PROBLEMS%"=="0" echo  Nothing is in the way. Start the miner with LaunchMiner.bat.
if not "%PROBLEMS%"=="0" echo  In the way: %PROBLEMS%. Each is marked [PROBLEM] above, with what to do.
if not "%NOTES%"=="0" echo  Worth knowing: %NOTES%, marked [NOTE] above. None of them stops the miner.
echo ====================================================================
echo.
echo  Not looked at: whether a pool you mean to mine at answers, and
echo  whether an antivirus program will remove a file later.
echo.
if defined PAUSE_AT_END pause
if "%PROBLEMS%"=="0" exit /b 0
exit /b 1

:OK
echo    [OK]      %~1
goto :eof

:NOTE
set /a NOTES+=1
echo    [NOTE]    %~1
goto :eof

:PROBLEM
set /a PROBLEMS+=1
echo    [PROBLEM] %~1
goto :eof
