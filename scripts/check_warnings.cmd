@echo off
rem Build everything with warnings as errors, and fail on any warning.
rem   scripts\check_warnings.cmd [step...]
rem For cmd.exe. It runs scripts\check_warnings.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0check_warnings.ps1" %*
exit /b %ERRORLEVEL%
