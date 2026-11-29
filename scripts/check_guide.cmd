@echo off
rem Build and run the C, C++ and Python code of the guide.
rem   scripts\check_guide.cmd
rem For cmd.exe. It runs scripts\check_guide.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0check_guide.ps1" %*
exit /b %ERRORLEVEL%
