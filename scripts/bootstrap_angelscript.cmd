@echo off
rem Get AngelScript for the example script host (examples\angelscript).
rem   scripts\bootstrap_angelscript.cmd
rem For cmd.exe. It runs scripts\bootstrap_angelscript.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bootstrap_angelscript.ps1" %*
exit /b %ERRORLEVEL%
