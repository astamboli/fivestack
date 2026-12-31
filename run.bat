@echo off
cd /d "%~dp0"
if exist fivestack.exe (fivestack.exe %* & exit /b)
where cargo >nul 2>nul
if errorlevel 1 (
  echo Rust is not installed yet. Get it from https://rustup.rs and accept the defaults,
  echo then double-click this file again.
  pause
  exit /b 1
)
echo The first start builds the app and takes a few minutes.
cargo run --release -- %*
if errorlevel 1 pause
