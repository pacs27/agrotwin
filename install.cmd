@echo off
rem Installs agrotwin on Windows with one command: `install.cmd` from this folder.
rem It downloads the released image (the engine, GDAL and the editor inside; no Rust or Python
rem needed here) and puts the command `agrotwin` on the PATH. Running it again updates agrotwin.
rem `install.cmd --build` builds the image from this folder instead (it compiles the engine).
setlocal
cd /d "%~dp0"

where docker >nul 2>nul || (
  echo agrotwin needs Docker Desktop: install it from https://www.docker.com/products/docker-desktop/ and run install.cmd again.
  exit /b 1
)
docker info >nul 2>nul || (
  echo Docker is installed but not running: open Docker Desktop, wait until it says it is running, and run install.cmd again.
  exit /b 1
)

set "IMAGE=ghcr.io/pacs27/agrotwin:latest"
if /i "%~1"=="--build" goto build
echo Downloading agrotwin (%IMAGE%)...
docker pull %IMAGE% || (
  echo The download failed: the lines above say why. install.cmd --build builds the image here instead.
  exit /b 1
)
docker tag %IMAGE% agrotwin
goto installed

:build
rem The build needs BuildKit, which is Docker's buildx plugin. Docker Desktop ships it, but some
rem installs leave it where the docker command does not look: copy it to the user's plugins.
docker buildx version >nul 2>nul || (
  if not exist "%USERPROFILE%\.docker\cli-plugins" mkdir "%USERPROFILE%\.docker\cli-plugins"
  copy /y "%ProgramFiles%\Docker\Docker\resources\cli-plugins\docker-buildx.exe" "%USERPROFILE%\.docker\cli-plugins\" >nul 2>nul
)
docker buildx version >nul 2>nul || (
  echo Docker's buildx plugin is missing: reinstall or update Docker Desktop and run install.cmd --build again.
  exit /b 1
)
echo Building agrotwin (this takes a while: it compiles the engine)...
set DOCKER_BUILDKIT=1
docker build -t agrotwin . || (
  echo The build failed: the lines above say why.
  exit /b 1
)

:installed
rem The user's WindowsApps folder is on the PATH of every new terminal.
set "BIN=%LOCALAPPDATA%\Microsoft\WindowsApps"
copy /y packaging\agrotwin.cmd "%BIN%\agrotwin.cmd" >nul || (
  echo Could not write %BIN%\agrotwin.cmd
  exit /b 1
)

echo.
echo agrotwin is installed. Run `agrotwin` in any terminal to open it in your browser.
echo Your twins, flows and functions live in %USERPROFILE%\agrotwin.
