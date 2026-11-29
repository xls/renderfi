@echo off
rem Test the web build without a browser.
rem   scripts\test_web.cmd [app ...]
rem For cmd.exe. It runs scripts\test_web.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0test_web.ps1" %*
exit /b %ERRORLEVEL%
