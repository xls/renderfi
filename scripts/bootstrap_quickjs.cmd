@echo off
rem Get QuickJS for the example script host of JavaScript and TypeScript (examples\quickjs).
rem   scripts\bootstrap_quickjs.cmd
rem For cmd.exe. It runs scripts\bootstrap_quickjs.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bootstrap_quickjs.ps1" %*
exit /b %ERRORLEVEL%
