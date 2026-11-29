@echo off
rem Used by the web builds, for cmd.exe: find a Rust toolchain that has the
rem standard library for wasm32-unknown-unknown. The same as scripts/web_env.sh
rem and web_env.ps1. It sets WEB_TARGET and RUSTC and puts the toolchain first
rem in PATH, in the cmd.exe session that runs it:
rem   scripts\web_env.cmd
rem When there is no such toolchain it prints why and ends with 1.
rem
rem The toolchain: RF_TOOLCHAIN_BIN (the bin folder of one), else the one in
rem PATH, else rustup's 1.98.0. scripts\web_env.ps1 does the search and prints
rem the bin folder (--print); a program cannot change the variables of the
rem cmd.exe that started it, so this file sets them.
set "WEB_BIN="
for /f "usebackq delims=" %%b in (`powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0web_env.ps1" --print`) do set "WEB_BIN=%%b"
if not defined WEB_BIN exit /b 1
set "WEB_TARGET=wasm32-unknown-unknown"
set "PATH=%WEB_BIN%;%PATH%"
set "RUSTC=%WEB_BIN%\rustc.exe"
set "WEB_BIN="
exit /b 0
