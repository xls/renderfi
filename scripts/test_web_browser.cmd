@echo off
rem Test web builds (the modeler, the autofill probe, the audio probe) in a real browser (headless Chromium).
rem   scripts\test_web_browser.cmd [--no-build]
rem For cmd.exe. It runs scripts\test_web_browser.ps1 with the same arguments
rem and ends with its exit code; that file says what the script does. It
rem changes no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0test_web_browser.ps1" %*
exit /b %ERRORLEVEL%
