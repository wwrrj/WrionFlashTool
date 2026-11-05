param([int]$Port = 5180)
$ErrorActionPreference = "Stop"

if (-not (Test-Path (Join-Path $PSScriptRoot "app\index.html"))) {
    & (Join-Path $PSScriptRoot "build.ps1")
}

Push-Location $PSScriptRoot
try {
    npx.cmd --yes -- http-server $PSScriptRoot -a 127.0.0.1 -p $Port -c-1
} finally {
    Pop-Location
}
