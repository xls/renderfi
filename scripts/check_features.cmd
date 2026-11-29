@echo off
rem Build the important combinations of Cargo features.
rem   scripts\check_features.cmd [size or size-only]
rem For cmd.exe. It runs scripts\check_features.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0check_features.ps1" %*
exit /b %ERRORLEVEL%
