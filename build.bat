@echo off
rem Builds the PRODUCTION version of Hey into dist\Hey (portable folder, no installer).
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\build.ps1" %*
if errorlevel 1 (echo. & echo BUILD FAILED. & pause & exit /b 1)
pause
