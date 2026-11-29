@echo off
rem Type-check (or lint) the web build.
rem   scripts\check_web.cmd [check or clippy] [cargo arguments]
rem For cmd.exe. It runs scripts\check_web.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0check_web.ps1" %*
exit /b %ERRORLEVEL%
