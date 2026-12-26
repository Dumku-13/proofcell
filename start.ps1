# Builds what is missing and starts Proofcell on http://127.0.0.1:7878
param([int]$Port = 7878, [switch]$NoBrowser)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
foreach ($tool in 'cargo', 'node', 'pnpm') {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { throw "$tool is not installed. See README.md." }
}
if (-not (Get-Command docker -ErrorAction SilentlyContinue)) {
    Write-Warning 'Docker is not installed. Analysis works, sandbox tests do not.'
}
Push-Location ui
try {
    pnpm install --frozen-lockfile
    if ($LASTEXITCODE) { throw 'pnpm install failed' }
    pnpm build
    if ($LASTEXITCODE) { throw 'The UI build failed' }
} finally { Pop-Location }
cargo build --release -p pc-server
if ($LASTEXITCODE) { throw 'The server build failed' }
# The outer @() keeps one option a list. Without it PowerShell passes its letters one by one.
$open = @(if (-not $NoBrowser) { '--open' })
& .\target\release\pc-server.exe --port $Port @open
