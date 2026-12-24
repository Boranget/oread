param(
  [string]$Root,
  [string]$TargetDir,
  [string]$DataDir
)

$ErrorActionPreference = 'Continue'
if ([string]::IsNullOrWhiteSpace($Root)) {
  $Root = Split-Path -Parent $PSScriptRoot
}
$cacheRoot = Join-Path $Root 'cache'
if ([string]::IsNullOrWhiteSpace($TargetDir)) {
  $TargetDir = Join-Path $cacheRoot 'runtime'
}
if ([string]::IsNullOrWhiteSpace($DataDir)) {
  $DataDir = Join-Path $cacheRoot 'runtime\boranlib-golden'
}
$LogDir = Join-Path $cacheRoot 'logs'
New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
$BuildLog = Join-Path $LogDir 'golden-build.log'
$ServerOut = Join-Path $LogDir 'golden-server.out'
$ServerErr = Join-Path $LogDir 'golden-server.err'

$env:CARGO_TARGET_DIR = $TargetDir
Push-Location $Root
try {
  cargo build --manifest-path server/Cargo.toml --locked *> $BuildLog
  if ($LASTEXITCODE -ne 0) { Write-Output 'build failed'; Get-Content $BuildLog -Tail 30; exit 1 }

  if (Test-Path $DataDir) { Remove-Item -Recurse -Force $DataDir }
  $env:BORANLIB_HOST = '127.0.0.1'
  $env:BORANLIB_PORT = '18082'
  $env:BORANLIB_DATA_DIR = $DataDir
  $env:BORANLIB_WEB_DIR = Join-Path $Root 'server\web\dist'
  $env:BORANLIB_ENV = 'development'

  $proc = Start-Process -FilePath (Join-Path $TargetDir 'debug\boranlib.exe') -PassThru -RedirectStandardOutput $ServerOut -RedirectStandardError $ServerErr
  try {
    $ready = $false
    for ($i = 0; $i -lt 80; $i++) {
      try {
        $r = Invoke-WebRequest -UseBasicParsing http://127.0.0.1:18082/healthz -TimeoutSec 2
        if ($r.StatusCode -eq 200) { $ready = $true; break }
      } catch {}
      Start-Sleep -Milliseconds 500
    }
    if (-not $ready) { Write-Output 'server not ready'; Get-Content $ServerErr -Tail 30; exit 1 }

    node scripts/golden.mjs snapshot --base-url http://127.0.0.1:18082 --out scripts/golden/current 2>&1 | Select-Object -Last 3
    node scripts/golden.mjs diff --expected scripts/golden/baseline --actual scripts/golden/current 2>&1 | Select-Object -Last 5
    if ($LASTEXITCODE -ne 0) { exit 1 }
  } finally {
    if ($proc -and -not $proc.HasExited) { Stop-Process -Id $proc.Id -Force }
    Start-Sleep -Milliseconds 300
    if (Test-Path $DataDir) { Remove-Item -Recurse -Force $DataDir }
    if (Test-Path scripts\golden\current) { Remove-Item -Recurse -Force scripts\golden\current }
  }
} finally {
  Pop-Location
}
