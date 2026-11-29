@echo off
rem Compile the HLSL shaders (shaders\hlsl) to bytecode.
rem   scripts\compile_shaders_hlsl.cmd
rem For cmd.exe. It runs scripts\compile_shaders_hlsl.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0compile_shaders_hlsl.ps1" %*
exit /b %ERRORLEVEL%
