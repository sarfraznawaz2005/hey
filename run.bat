@echo off
rem Runs the DEV version of Hey. No arguments: the dev engine runs in this window (Ctrl+C stops it).
rem With arguments: runs the dev CLI, for example:  run.bat how does rain form
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\run.ps1" %*
