# Instalador de ecad-server como servicio de Windows (ejecutar como Administrador).
param(
    [string]$InstallDir = "C:\Program Files\ECADView",
    [string]$DataDir = "C:\ProgramData\ECADView",
    [string]$ServiceName = "ECADViewServer"
)

New-Item -ItemType Directory -Force -Path $InstallDir, $DataDir | Out-Null

$configPath = Join-Path $InstallDir "ecad.toml"
if (-not (Test-Path $configPath)) {
    @"
bind = "0.0.0.0:3000"
data_dir = "$($DataDir.Replace('\', '/'))"
max_upload_mb = 256
"@ | Set-Content -Encoding UTF8 $configPath
}

$exe = Join-Path $InstallDir "ecad-server.exe"
$binPath = "`"$exe`" --config `"$configPath`" serve"

if (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) {
    Stop-Service -Name $ServiceName -Force
    sc.exe config $ServiceName binPath= $binPath | Out-Null
} else {
    New-Service -Name $ServiceName -BinaryPathName $binPath -DisplayName "ECAD View v2 Server" -StartupType Automatic | Out-Null
}

Start-Service -Name $ServiceName
Write-Host "Servicio $ServiceName iniciado. Crea el primer administrador con:"
Write-Host "  `"$exe`" --config `"$configPath`" create-admin --user admin --password CAMBIAR --role supervisor"
