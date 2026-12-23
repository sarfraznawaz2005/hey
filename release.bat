@echo off
rem Makes and publishes a release: asks for the version, tests, builds, zips, writes the notes,
rem asks "Publish?", then commits, pushes and makes the GitHub release. Or: release.bat 0.2.0
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\release.ps1" %*
if errorlevel 1 (echo. & echo RELEASE FAILED. & pause & exit /b 1)
pause
