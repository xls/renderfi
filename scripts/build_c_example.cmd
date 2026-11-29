@echo off
rem Build and run a C example against the static C library.
rem   scripts\build_c_example.cmd [name]
rem For cmd.exe. It runs scripts\build_c_example.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0build_c_example.ps1" %*
exit /b %ERRORLEVEL%
