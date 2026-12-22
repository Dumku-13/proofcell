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
if (-not $NoBrowser) {
    # Opens once the server answers, without holding it up.
    Start-Job -ArgumentList $Port {
        param($Port)
        foreach ($i in 1..60) {
            try { Invoke-RestMethod "http://127.0.0.1:$Port/api/health" | Out-Null; Start-Process "http://127.0.0.1:$Port"; break }
            catch { Start-Sleep -Milliseconds 500 }
        }
    } | Out-Null
}
& .\target\release\pc-server.exe --port $Port
