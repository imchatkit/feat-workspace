$exe = Join-Path $PSScriptRoot 'bin\feat.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    throw "找不到 $exe，请先运行 build.ps1"
}
& $exe @args
exit $LASTEXITCODE

