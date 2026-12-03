@echo off
rem Reach an app on an Android device from the desktop tools: the app dials
rem rf-inspect-ui --listen (--wifi, or --reverse over USB), or adb forwards
rem its remote inspection port over USB.
rem   scripts\remote_android.cmd [--wifi | --reverse] [--listen-port N] [--tool PATH]
rem                              [--port N] [--local N] [--serial S] [--start ID] [--code] [--remove]
rem For cmd.exe. It runs scripts\remote_android.ps1 with the same arguments
rem and ends with its exit code; that file says what the script does. It
rem changes no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0remote_android.ps1" %*
exit /b %ERRORLEVEL%
