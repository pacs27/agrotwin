# Installs agrotwin on Windows with one command, in PowerShell:
#
#   irm https://raw.githubusercontent.com/pacs27/agrotwin/main/install.ps1 | iex
#
# It downloads the released image with Docker Desktop (the engine, GDAL and the editor inside;
# no Rust or Python needed here) and puts the command `agrotwin` on the PATH. Running it again
# updates agrotwin. From a clone, `install.cmd` does the same.
$raw = 'https://raw.githubusercontent.com/pacs27/agrotwin/main'
$image = 'ghcr.io/pacs27/agrotwin:latest'

& {
  if (-not (Get-Command docker -ErrorAction SilentlyContinue)) {
    Write-Host 'agrotwin needs Docker Desktop: install it from https://www.docker.com/products/docker-desktop/ and run this again.'
    return
  }
  docker info *> $null
  if ($LASTEXITCODE -ne 0) {
    Write-Host 'Docker is installed but not running: open Docker Desktop, wait until it says it is running, and run this again.'
    return
  }

  Write-Host "Downloading agrotwin ($image)..."
  docker pull $image
  if ($LASTEXITCODE -ne 0) { Write-Host 'The download failed: the lines above say why.'; return }
  docker tag $image agrotwin

  # The user's WindowsApps folder is on the PATH of every new terminal. cmd.exe wants CRLF.
  $bin = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps'
  try {
    $launcher = (Invoke-RestMethod "$raw/packaging/agrotwin.cmd") -replace "`r?`n", "`r`n"
    [IO.File]::WriteAllText((Join-Path $bin 'agrotwin.cmd'), $launcher, [Text.Encoding]::ASCII)
  } catch {
    Write-Host "Could not install $bin\agrotwin.cmd: $_"
    return
  }

  Write-Host ''
  Write-Host 'agrotwin is installed. Run `agrotwin` in a new terminal to open it in your browser.'
  Write-Host "Your twins, flows and functions live in $env:USERPROFILE\agrotwin."
}
