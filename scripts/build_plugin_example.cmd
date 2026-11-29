@echo off
rem Build the example plugins both ways and run the example app.
rem   scripts\build_plugin_example.cmd [--no-test] [--no-cargo]
rem For cmd.exe. It runs scripts\build_plugin_example.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0build_plugin_example.ps1" %*
exit /b %ERRORLEVEL%
