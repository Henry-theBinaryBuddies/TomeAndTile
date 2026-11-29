@echo off
rem Double-click to play test Tome & Tile. Extra arguments go to tools\play.ps1 (-NoBrowser, -SkipChecks, -Seed path).
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\play.ps1" %*
if errorlevel 1 (
  echo.
  echo Something went wrong. Read the messages above.
  pause
)
