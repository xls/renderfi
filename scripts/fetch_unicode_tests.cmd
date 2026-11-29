@echo off
rem Fetch the Unicode bidi conformance files for the tests of rf-text.
rem   scripts\fetch_unicode_tests.cmd
rem For cmd.exe. It runs scripts\fetch_unicode_tests.ps1 with the same arguments and
rem ends with its exit code; that file says what the script does. It changes
rem no setting of PowerShell: the Bypass is for this one run only.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0fetch_unicode_tests.ps1" %*
exit /b %ERRORLEVEL%
