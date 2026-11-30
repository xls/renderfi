@echo off
rem Build and test the templates (templates\app and templates\plugin).
rem   scripts\check_templates.cmd [clippy]
rem For cmd.exe. It runs scripts\check_templates.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0check_templates.ps1" %*
exit /b %ERRORLEVEL%
