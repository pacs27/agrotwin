@echo off
rem The `agrotwin` command `install.cmd` installs: agrotwin in its Docker image.
rem   agrotwin              the editor in your browser, on %USERPROFILE%\agrotwin (Ctrl-C stops)
rem   agrotwin <command>    any other command (`agrotwin run field.twin.yaml`), on this folder
setlocal
set "HOME_DIR=%USERPROFILE%\agrotwin"
if not exist "%HOME_DIR%" mkdir "%HOME_DIR%"
docker info >nul 2>nul || (
  echo Docker is not running: open Docker Desktop and run agrotwin again.
  exit /b 1
)
if "%~1"=="" goto app
if /i "%~1"=="app" goto app

docker run --rm -i --init -v "%HOME_DIR%:/home/agrotwin/agrotwin" -v "%CD%:/twin" agrotwin %*
exit /b %errorlevel%

:app
rem `agrotwin app` listens on the container's 127.0.0.1 only; socat carries this computer's
rem 127.0.0.1:8765 (the editor) and 127.0.0.1:8766 (the twins it runs) to it, so they are
rem reachable from here and from nowhere else. socat listens on ports of its own so that 8766
rem stays free for the running twins.
docker rm -f agrotwin-app >nul 2>nul
start "" /b powershell -NoProfile -Command "for ($i = 0; $i -lt 120; $i++) { try { Invoke-WebRequest -UseBasicParsing -TimeoutSec 2 http://127.0.0.1:8765/ | Out-Null; Start-Process http://127.0.0.1:8765/; break } catch { Start-Sleep 1 } }"
docker run --rm -i --init --name agrotwin-app -p 127.0.0.1:8765:18765 -p 127.0.0.1:8766:18766 -v "%HOME_DIR%:/home/agrotwin/agrotwin" --entrypoint sh agrotwin -c "socat TCP-LISTEN:18765,fork,reuseaddr TCP:127.0.0.1:8765 & socat TCP-LISTEN:18766,fork,reuseaddr TCP:127.0.0.1:8766 & exec agrotwin app --port 8765 --no-browser"
exit /b %errorlevel%
