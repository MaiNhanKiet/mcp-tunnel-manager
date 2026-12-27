param([switch]$Build)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
function Has($tool) { return [bool](Get-Command $tool -ErrorAction SilentlyContinue) }
function Ask-Install($name,$package) {
  if (-not (Has 'winget')) { throw "Thiếu $name. Windows Package Manager (winget) chưa có. Cài $name thủ công rồi chạy lại." }
  $answer = Read-Host "Thiếu $name. Cài bằng winget ngay? (Y/N)"
  if ($answer -notin @('y','Y','yes','YES')) { throw "Bạn cần cài $name để build ứng dụng Tauri." }
  & winget install --id $package --exact --source winget --accept-package-agreements --accept-source-agreements
  if ($LASTEXITCODE -ne 0) { throw "winget cài $name thất bại." }
  $env:PATH = [Environment]::GetEnvironmentVariable('PATH','Machine') + ';' + [Environment]::GetEnvironmentVariable('PATH','User')
}
Write-Host '=== MCP Tunnel Manager / Tauri 2 ===' -ForegroundColor Cyan
if (-not (Has 'node')) { Ask-Install 'Node.js LTS' 'OpenJS.NodeJS.LTS' }
if (-not (Has 'npm')) { throw 'npm chưa nhận diện được. Đóng cửa sổ này và mở lại sau khi cài Node.' }
if (-not (Has 'cargo')) { Ask-Install 'Rustup' 'Rustlang.Rustup' }
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
if (-not (Has 'cargo')) { throw 'Chưa tìm thấy cargo. Mở terminal mới rồi chạy lại.' }
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$haveVc = $false
if (Test-Path $vswhere) {
  $found = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
  $haveVc = [bool]$found
}
if (-not $haveVc) {
  Write-Host 'Chưa xác định được Microsoft C++ Build Tools (MSVC).' -ForegroundColor Yellow
  Write-Host 'Tauri cần MSVC và Windows SDK. Tải tại: https://visualstudio.microsoft.com/visual-cpp-build-tools/'
  Write-Host 'Trong Visual Studio Installer chọn: Desktop development with C++ (có Windows SDK).'
  $continue = Read-Host 'Nếu máy đã cài Build Tools, thử tiếp? (Y/N)'
  if ($continue -notin @('Y','y')) { exit 1 }
}
Write-Host 'Đang cài npm dependencies...' -ForegroundColor Cyan
& npm install
if ($LASTEXITCODE -ne 0) { throw 'npm install thất bại.' }
if ($Build) {
  Write-Host 'Đang build bản cài đặt Windows NSIS...' -ForegroundColor Cyan
  & npm run package:windows
  if ($LASTEXITCODE -ne 0) { throw 'Build lỗi. Xem thông báo trên.' }
  Write-Host 'File installer nằm trong src-tauri\target\release\bundle\nsis\' -ForegroundColor Green
} else {
  Write-Host 'Đang chạy ứng dụng Tauri...' -ForegroundColor Green
  & npm run desktop
}
