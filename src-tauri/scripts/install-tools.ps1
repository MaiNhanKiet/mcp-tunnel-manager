# Local, per-user tool installer. Run by the Tauri application after the user clicks Install.
# No elevated privileges; only writes under -Target (ngrok authtoken is configured separately).
# -Target is the tool's own folder chosen in the app (node.exe / ngrok.exe / npm prefix live directly in it).
param(
  [Parameter(Mandatory=$true)][ValidateSet('node','supergateway','ngrok','cloudflared')][string]$Kind,
  [Parameter(Mandatory=$true)][string]$Target,
  [string]$NodeExe = '',
  [ValidatePattern('^(|[0-9]+\.[0-9]+\.[0-9]+)$')][string]$NodeVersion = ''
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
New-Item -ItemType Directory -Force -Path $Target | Out-Null
$StageRoot = Split-Path -Parent $Target
if (-not $StageRoot) { $StageRoot = $Target }

function Get-NodeExe {
  if ($NodeExe -and (Test-Path -LiteralPath $NodeExe)) { return $NodeExe }
  $system = Get-Command node.exe -ErrorAction SilentlyContinue
  if ($system) { return $system.Source }
  throw 'Node.js chưa có. Hãy cài Node.js trước khi cài Supergateway.'
}

function Install-Node {
  $target = $Target
  if (Test-Path (Join-Path $target 'node.exe')) {
    Write-Output "Node.js portable đã có tại $target."
    return
  }
  Write-Output 'Đang truy vấn Node.js LTS từ nodejs.org...'
  $releases = Invoke-RestMethod -Uri 'https://nodejs.org/dist/index.json'
  $release = $releases | Where-Object { $_.lts -is [string] -and $_.lts.Length -gt 0 -and (-not $NodeVersion -or $_.version -eq "v$NodeVersion") } | Select-Object -First 1
  if (-not $release) { throw 'Không tìm thấy bản Node.js LTS trong danh sách chính thức.' }
  $arch = if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() -eq 'Arm64') { 'arm64' } else { 'x64' }
  $filename = "node-$($release.version)-win-$arch.zip"
  $baseUrl = "https://nodejs.org/dist/$($release.version)"
  $archive = Join-Path $env:TEMP ("mcp-node-" + [guid]::NewGuid().ToString('N') + '.zip')
  $staging = Join-Path $StageRoot ('node-staging-' + [guid]::NewGuid().ToString('N'))
  try {
    Write-Output "Đang tải $filename..."
    Invoke-WebRequest -Uri "$baseUrl/$filename" -OutFile $archive -UseBasicParsing
    $shaList = (Invoke-WebRequest -Uri "$baseUrl/SHASUMS256.txt" -UseBasicParsing).Content
    $match = [regex]::Match($shaList, '(?m)^([a-fA-F0-9]{64})\s+' + [regex]::Escape($filename) + '\s*$')
    if (-not $match.Success) { throw 'Không tìm thấy SHA256 chính thức cho tệp Node.js.' }
    $expected = $match.Groups[1].Value.ToLowerInvariant()
    $actual = (Get-FileHash -Algorithm SHA256 -Path $archive).Hash.ToLowerInvariant()
    if ($actual -ne $expected) { throw 'SHA256 không khớp. Đã từ chối cài đặt Node.js.' }
    Write-Output 'SHA256 hợp lệ, đang giải nén...'
    Expand-Archive -LiteralPath $archive -DestinationPath $staging -Force
    $inner = Get-ChildItem -Path $staging -Directory | Select-Object -First 1
    if (-not $inner -or -not (Test-Path (Join-Path $inner.FullName 'npm.cmd'))) { throw 'Gói Node.js không hợp lệ.' }
    Get-ChildItem -LiteralPath $inner.FullName -Force | Move-Item -Destination $target -Force
    Write-Output "Đã cài Node.js $($release.version) vào $target"
  }
  finally {
    Remove-Item -LiteralPath $archive -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $staging -Force -Recurse -ErrorAction SilentlyContinue
  }
}

function Install-Supergateway {
  $nodeExe = Get-NodeExe
  $npm = Join-Path (Split-Path -Parent $nodeExe) 'npm.cmd'
  if (-not (Test-Path $npm)) {
    $command = Get-Command npm.cmd -ErrorAction SilentlyContinue
    if (-not $command) { throw 'Không tìm thấy npm.cmd. Hãy cài lại Node.js.' }
    $npm = $command.Source
  }
  $prefix = $Target
  New-Item -ItemType Directory -Force -Path $prefix | Out-Null
  $env:PATH = (Split-Path -Parent $nodeExe) + ';' + $env:PATH
  Write-Output "Đang cài supergateway@^4.2.0 qua npm vào $prefix..."
  & $npm install '--prefix' $prefix 'supergateway@^4.2.0' '--no-audit' '--no-fund'
  if ($LASTEXITCODE -ne 0) { throw "npm install thất bại (exit $LASTEXITCODE)" }
  $manifest = Join-Path $prefix 'node_modules\supergateway\package.json'
  if (-not (Test-Path $manifest)) { throw 'Không tìm thấy package.json sau khi cài.' }
  $version = (Get-Content $manifest -Raw | ConvertFrom-Json).version
  Write-Output "Đã cài Supergateway $version"
}

function Install-Ngrok {
  $targetDir = $Target
  $targetExe = Join-Path $targetDir 'ngrok.exe'
  if (Test-Path $targetExe) { Write-Output 'ngrok portable đã có. Không ghi đè.'; return }
  $arch = if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() -eq 'Arm64') { 'arm64' } else { 'amd64' }
  $url = "https://bin.ngrok.com/c/bNyj1mQVY4c/ngrok-v3-stable-windows-$arch.zip"
  $archive = Join-Path $env:TEMP ('mcp-ngrok-' + [guid]::NewGuid().ToString('N') + '.zip')
  $stage = Join-Path $StageRoot ('ngrok-staging-' + [guid]::NewGuid().ToString('N'))
  try {
    Write-Output "Đang tải ngrok v3 từ $url ..."
    Invoke-WebRequest -Uri $url -OutFile $archive -UseBasicParsing
    Expand-Archive -LiteralPath $archive -DestinationPath $stage -Force
    $binary = Get-ChildItem -Path $stage -Recurse -Filter 'ngrok.exe' -File | Select-Object -First 1
    if (-not $binary) { throw 'Không tìm thấy ngrok.exe trong file tải về.' }
    New-Item -ItemType Directory -Force -Path $targetDir | Out-Null
    Copy-Item -LiteralPath $binary.FullName -Destination $targetExe -Force
    & $targetExe version
    if ($LASTEXITCODE -ne 0) { throw 'ngrok vừa tải không chạy được.' }
    Write-Output "Đã cài ngrok vào $targetExe"
  }
  finally {
    Remove-Item -LiteralPath $archive -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $stage -Force -Recurse -ErrorAction SilentlyContinue
  }
}

function Install-Cloudflared {
  $targetExe = Join-Path $Target 'cloudflared.exe'
  if (Test-Path -LiteralPath $targetExe) { Write-Output 'cloudflared portable da co. Khong ghi de.'; return }
  $arch = if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() -eq 'Arm64') { 'arm64' } else { 'amd64' }
  $name = "cloudflared-windows-$arch.exe"
  $release = Invoke-RestMethod -Uri 'https://api.github.com/repos/cloudflare/cloudflared/releases/latest' -Headers @{'User-Agent'='MCP-Tunnel-Manager'}
  $asset = $release.assets | Where-Object { $_.name -eq $name } | Select-Object -First 1
  if (-not $asset -or $asset.browser_download_url -notmatch '^https://github\.com/cloudflare/cloudflared/releases/download/[^/]+/cloudflared-windows-(amd64|arm64)\.exe$' -or $asset.digest -notmatch '^sha256:[a-fA-F0-9]{64}$') {
    throw 'Khong co goi Windows hoac checksum chinh thuc. Cai cloudflared tu trang Cloudflare hoac winget.'
  }
  $tmp = Join-Path $Target ('cloudflared-' + [guid]::NewGuid().ToString('N') + '.exe')
  try {
    Invoke-WebRequest -UseBasicParsing -Uri $asset.browser_download_url -OutFile $tmp
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $tmp).Hash.ToLowerInvariant() -ne $asset.digest.Substring(7).ToLowerInvariant()) { throw 'Cloudflared SHA256 mismatch.' }
    & $tmp --version
    if ($LASTEXITCODE -ne 0) { throw 'Cloudflared binary failed version check.' }
    Move-Item -LiteralPath $tmp -Destination $targetExe
    Write-Output "Da cai cloudflared vao $targetExe"
  } finally { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue }
}

switch ($Kind) {
  'node' { Install-Node }
  'supergateway' { Install-Supergateway }
  'ngrok' { Install-Ngrok }
  'cloudflared' { Install-Cloudflared }
}
