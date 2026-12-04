@echo off
rem Starts the analyzer. Twin of .command
rem Under 1800 bytes (crates/app/tests/update.rs). Runs the binary
setlocal
cd /d "%~dp0" || goto :eof
set "PYTHONUTF8=1"
set "TRACK_ANALYZER_LAUNCHER=1"
set "URL=http://127.0.0.1:8766/"
curl.exe -fs -o NUL "%URL%api/libraries" >NUL 2>&1
if not errorlevel 1 (
  echo Puppi3's Track Analyzer is already running: opening the page.
  start "" "%URL%"
  exit /b 0
)
set "OPEN="
rem APP below :run: a 1.x launcher this file replaced goes on from :run
:run
set "APP=bin\windows-x86_64\dj-track-analyzer.exe"
if not exist %APP% set "APP=target\release\dj-track-analyzer.exe"
set "MSG=There's no dj-track-analyzer.exe here: use the release zip, or build it with scripts/app-build.sh."
if not exist %APP% goto :fail
set "MSG=%APP% doesn't start: build it with scripts/app-build.sh."
%APP% -h >NUL 2>&1 || goto :fail
echo Starting: the page opens in your browser. Close this window to stop it.
rem One block, read whole (an update may replace this file); 75 = restart
(
  %APP% web %OPEN%
  if errorlevel 75 if not errorlevel 76 (
    set "OPEN=--no-open"
    echo Restarting with the new version...
    goto :run
  )
  exit /b
)
:fail
echo.
echo %MSG%
echo README.md, section 1, has the steps to do by hand.
pause
exit /b 1
