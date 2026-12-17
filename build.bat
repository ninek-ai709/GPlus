@echo off
setlocal
cd /d "%~dp0"

set "CARGO=%USERPROFILE%\.cargo\bin\cargo.exe"
if not exist "%CARGO%" set "CARGO=cargo"

"%CARGO%" build --release
if errorlevel 1 exit /b 1

copy /Y "target\release\game-color-profiles.exe" "GPlus.exe" >nul
if errorlevel 1 exit /b 1

echo Built GPlus.exe
