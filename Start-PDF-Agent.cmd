@echo off
setlocal
powershell.exe -NoProfile -File "%~dp0scripts\start-windows.ps1"
if errorlevel 1 (
    echo Startup failed. See the message above.
    pause
    exit /b 1
)
