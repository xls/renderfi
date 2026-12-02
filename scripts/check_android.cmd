@echo off
rem Type-check (or lint) the Android code.
rem   scripts\check_android.cmd [check or clippy]
rem For cmd.exe. It runs scripts\check_android.ps1 with the same arguments
rem and ends with its exit code; that file says what the script does. It
rem changes no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0check_android.ps1" %*
exit /b %ERRORLEVEL%
