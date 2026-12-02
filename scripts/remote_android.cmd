@echo off
rem Reach an app on an Android device from the desktop tools: forward its
rem remote inspection port over USB with adb, and say how to connect.
rem   scripts\remote_android.cmd [--port N] [--local N] [--serial S] [--start ID] [--code] [--remove]
rem For cmd.exe. It runs scripts\remote_android.ps1 with the same arguments
rem and ends with its exit code; that file says what the script does. It
rem changes no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0remote_android.ps1" %*
exit /b %ERRORLEVEL%
