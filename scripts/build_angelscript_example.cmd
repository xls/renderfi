@echo off
rem Build the AngelScript example host and run its headless test.
rem   scripts\build_angelscript_example.cmd [--no-test] [--no-cargo] [--no-fetch]
rem For cmd.exe. It runs scripts\build_angelscript_example.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0build_angelscript_example.ps1" %*
exit /b %ERRORLEVEL%
