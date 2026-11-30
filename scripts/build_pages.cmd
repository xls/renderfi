@echo off
rem Build the website: the landing page of site\ and the web apps of site\apps.txt.
rem   scripts\build_pages.cmd [folder ... | --site-only]
rem For cmd.exe. It runs scripts\build_pages.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0build_pages.ps1" %*
exit /b %ERRORLEVEL%
