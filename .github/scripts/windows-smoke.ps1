param([switch]$Release)

$ErrorActionPreference = 'Stop'
Set-Location (Resolve-Path (Join-Path $PSScriptRoot '..\..'))
$version = (Get-Content src-tauri/tauri.conf.json -Raw | ConvertFrom-Json).version
$work = New-Item (Join-Path $env:RUNNER_TEMP "avenzia-smoke-$([guid]::NewGuid())") -ItemType Directory
$portable = Join-Path $work.FullName 'portable'
$installed = Join-Path $work.FullName 'installed'
$setup = Resolve-Path "artifacts/Avenzia-SSH-$version-windows-x64-setup.exe"

# Running the NSIS installer also ensures WebView2 is available on the test machine.
$process = Start-Process $setup.Path -ArgumentList @('/S', "/D=$installed") -Wait -PassThru
if ($process.ExitCode -ne 0) { throw "Échec de l’installation NSIS ($($process.ExitCode))." }

Expand-Archive "artifacts/Avenzia-SSH-$version-windows-x64-portable.zip" $portable
node .github/scripts/windows-smoke.mjs (Join-Path $installed 'avenzia-ssh.exe') Installed $version $Release.IsPresent
if ($LASTEXITCODE -ne 0) { throw "L’édition installable a échoué au test de démarrage." }
node .github/scripts/windows-smoke.mjs (Join-Path $portable 'Avenzia SSH.exe') Portable $version $false
if ($LASTEXITCODE -ne 0) { throw "L’édition portable a échoué au test de démarrage." }
