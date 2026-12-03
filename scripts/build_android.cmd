@echo off
rem Build a renderfi app for Android as an APK, and run it.
rem   scripts\build_android.cmd ^<package^> [options]
rem For cmd.exe. It runs scripts\build_android.ps1 with the same arguments
rem and ends with its exit code; that file says what the script does. It
rem changes no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0build_android.ps1" %*
exit /b %ERRORLEVEL%
