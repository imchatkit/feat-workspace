$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

cargo +stable-x86_64-pc-windows-msvc build --release --bin feat --bin feat-gui

New-Item -ItemType Directory -Force -Path (Join-Path $PSScriptRoot 'bin') | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'target\release\feat.exe') -Destination (Join-Path $PSScriptRoot 'bin\feat.exe') -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'target\release\feat-gui.exe') -Destination (Join-Path $PSScriptRoot 'bin\feat-gui.exe') -Force

Write-Host 'Built bin\feat.exe and bin\feat-gui.exe'

