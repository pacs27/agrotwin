@echo off
rem Installs agrotwin on Windows with one command: `install.cmd` from this folder.
rem It builds the image with Docker (the engine, GDAL and the editor inside; no Rust or Python
rem needed here) and puts the command `agrotwin` on the PATH. Running it again updates agrotwin.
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

rem The build needs BuildKit, which is Docker's buildx plugin. Docker Desktop ships it, but some
rem installs leave it where the docker command does not look: copy it to the user's plugins.
docker buildx version >nul 2>nul || (
  if not exist "%USERPROFILE%\.docker\cli-plugins" mkdir "%USERPROFILE%\.docker\cli-plugins"
  copy /y "%ProgramFiles%\Docker\Docker\resources\cli-plugins\docker-buildx.exe" "%USERPROFILE%\.docker\cli-plugins\" >nul 2>nul
)
docker buildx version >nul 2>nul || (
  echo Docker's buildx plugin is missing: reinstall or update Docker Desktop and run install.cmd again.
  exit /b 1
)

echo Building agrotwin (the first time takes a while: it compiles the engine)...
set DOCKER_BUILDKIT=1
docker build -t agrotwin . || (
  echo The build failed: the lines above say why.
  exit /b 1
)

rem The user's WindowsApps folder is on the PATH of every new terminal.
set "BIN=%LOCALAPPDATA%\Microsoft\WindowsApps"
copy /y packaging\agrotwin.cmd "%BIN%\agrotwin.cmd" >nul || (
  echo Could not write %BIN%\agrotwin.cmd
  exit /b 1
)

echo.
echo agrotwin is installed. Run `agrotwin` in any terminal to open it in your browser.
echo Your twins, flows and functions live in %USERPROFILE%\agrotwin.
