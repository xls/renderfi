@echo off
rem Compile the shaders (UI and built-in 3D) to SPIR-V.
rem   scripts\compile_shaders.cmd
rem For cmd.exe. It runs scripts\compile_shaders.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0compile_shaders.ps1" %*
exit /b %ERRORLEVEL%
