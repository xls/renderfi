@echo off
rem Pack examples\c\assets into a C array and build examples\c\assets.c with it.
rem   scripts\build_c_assets_example.cmd
rem For cmd.exe. It runs scripts\build_c_assets_example.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0build_c_assets_example.ps1" %*
exit /b %ERRORLEVEL%
