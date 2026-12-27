param([Parameter(Mandatory=$true)][string]$InstallRoot)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$helper = Join-Path (Split-Path -Parent $PSScriptRoot) 'src-tauri\scripts\install-tools.ps1'
$node = Join-Path $InstallRoot 'node\node.exe'
$globalNode = Get-Command node.exe -ErrorAction SilentlyContinue
if (-not (Test-Path $node) -and -not $globalNode) {
    Write-Host 'STEP 1/3 - Installing Node.js LTS...' -ForegroundColor Cyan
    & $helper -Kind node -InstallRoot $InstallRoot
    if ($LASTEXITCODE -and $LASTEXITCODE -ne 0) { throw 'Node installer failed.' }
} else { Write-Host 'STEP 1/3 - Node.js exists. Skipped.' -ForegroundColor Green }
$sg = Join-Path $InstallRoot 'supergateway\node_modules\supergateway\package.json'
if (-not (Test-Path $sg)) {
    Write-Host 'STEP 2/3 - Installing Supergateway...' -ForegroundColor Cyan
    & $helper -Kind supergateway -InstallRoot $InstallRoot
    if ($LASTEXITCODE -and $LASTEXITCODE -ne 0) { throw 'Supergateway installer failed.' }
} else { Write-Host 'STEP 2/3 - Supergateway exists. Skipped.' -ForegroundColor Green }
$ng = Join-Path $InstallRoot 'ngrok\ngrok.exe'
$globalNg = Get-Command ngrok.exe -ErrorAction SilentlyContinue
if (-not (Test-Path $ng) -and -not $globalNg) {
    Write-Host 'STEP 3/3 - Installing ngrok...' -ForegroundColor Cyan
    & $helper -Kind ngrok -InstallRoot $InstallRoot
    if ($LASTEXITCODE -and $LASTEXITCODE -ne 0) { throw 'ngrok installer failed.' }
} else { Write-Host 'STEP 3/3 - ngrok exists. Skipped.' -ForegroundColor Green }
Write-Host 'All checks completed. Return to MCP Tunnel Manager and click CHECK TOOLS.' -ForegroundColor Green
Read-Host 'Press ENTER to close this terminal'
