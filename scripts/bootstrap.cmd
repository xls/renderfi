@echo off
rem Get the third-party code renderfi builds with (Windows cmd.exe): today only
rem fatmap, the CPU renderer (C). The same as scripts/bootstrap.sh and
rem bootstrap.ps1: clone the repository named in third_party\fatmap.lock into
rem third_party\fatmap and check out the pinned commit. Run it once after
rem cloning renderfi, and again after the lock file changes.
setlocal enableextensions

set "ROOT=%~dp0.."
set "LOCK=%ROOT%\third_party\fatmap.lock"
set "DIR=%ROOT%\third_party\fatmap"
set "URL="
set "COMMIT="

rem lines look like "url = https://..." and "commit = <sha>"; # lines are comments
for /f "usebackq eol=# tokens=1,2,* delims== " %%a in ("%LOCK%") do (
    if /i "%%a"=="url" set "URL=%%b"
    if /i "%%a"=="commit" set "COMMIT=%%b"
)
if "%URL%"=="" (
    echo bootstrap: no url in %LOCK% 1>&2
    exit /b 1
)
if "%COMMIT%"=="" (
    echo bootstrap: no commit in %LOCK% 1>&2
    exit /b 1
)

if not exist "%DIR%\.git" (
    git clone --quiet "%URL%" "%DIR%" || exit /b 1
)

rem local changes in the clone stop the script
set "DIRTY="
for /f "delims=" %%s in ('git -C "%DIR%" status --porcelain') do set "DIRTY=1"
if defined DIRTY (
    echo third_party\fatmap has local changes; commit or remove them first 1>&2
    exit /b 1
)

git -C "%DIR%" cat-file -e "%COMMIT%^{commit}" 2>nul
if errorlevel 1 (
    git -C "%DIR%" fetch --quiet origin || exit /b 1
)
git -C "%DIR%" checkout --quiet --detach "%COMMIT%" || exit /b 1
for /f "delims=" %%l in ('git -C "%DIR%" log -1 --format^="%%h %%s"') do echo fatmap at %%l
endlocal
