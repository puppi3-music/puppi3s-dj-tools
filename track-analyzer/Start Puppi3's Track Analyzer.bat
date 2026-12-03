@echo off
rem Starts the analyzer (installs it the first time). Twin of .command
rem Under 1800 bytes (tests/test_update.py). Runs the binary, else Python
setlocal
cd /d "%~dp0" || goto :eof
set "PATH=%USERPROFILE%\.local\bin;%USERPROFILE%\.cargo\bin;%PATH%"
set "PYTHONUTF8=1"
set "TRACK_ANALYZER_LAUNCHER=1"
set "URL=http://127.0.0.1:8766/"
curl.exe -fs -o NUL "%URL%api/libraries" >NUL 2>&1
if not errorlevel 1 (
  echo Puppi3's Track Analyzer is already running: opening the page.
  start "" "%URL%"
  exit /b 0
)
if /i "%PROCESSOR_ARCHITECTURE%"=="ARM64" set "UV_PYTHON=cpython-3.11-windows-x86_64-none"
where uv >NUL 2>&1 || powershell -NoProfile -ExecutionPolicy ByPass -Command "irm https://astral.sh/uv/install.ps1 | iex"
set "MSG=Couldn't install uv. Check the internet connection."
where uv >NUL 2>&1 || goto :fail
set "OPEN="
set "APP=bin\windows-x86_64\dj-track-analyzer.exe"
if not exist %APP% set "APP=target\release\dj-track-analyzer.exe"
if not exist %APP% set "APP=uv run dj-track-analyzer"
set "TRACK_ANALYZER_PYTHON=%CD%\.venv\Scripts\python.exe"
:run
echo Getting the analyzer ready (the first time takes a few minutes)...
set "MSG=Couldn't install the analyzer's Python packages."
uv sync --inexact || goto :fail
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
