param([switch]$Release)

$ErrorActionPreference = 'Stop'
Set-Location (Resolve-Path (Join-Path $PSScriptRoot '..\..'))
$config = Get-Content src-tauri/tauri.conf.json -Raw | ConvertFrom-Json
$work = New-Item (Join-Path $env:RUNNER_TEMP "avenzia-smoke-$([guid]::NewGuid())") -ItemType Directory

function Test-Startup {
    param([string]$Executable, [bool]$Portable, [bool]$Updater)

    $edition = if ($Portable) { 'Portable' } else { 'Installable' }
    $stderr = Join-Path $work.FullName "$edition-stderr.txt"
    $app = Start-Process $Executable -ArgumentList '--verify-startup' -PassThru -RedirectStandardError $stderr
    $probe = Join-Path ([System.IO.Path]::GetTempPath()) "avenzia-startup-$($app.Id).json"
    try {
        $timer = [System.Diagnostics.Stopwatch]::StartNew()
        while ($timer.Elapsed.TotalSeconds -lt 60) {
            $app.Refresh()
            if (Test-Path -LiteralPath $probe) {
                $report = Get-Content -LiteralPath $probe -Raw | ConvertFrom-Json
                if ($report.status -eq 'failed') { throw $report.message }
                if ($report.status -ne 'ready' -or
                    $report.portable -ne $Portable -or $report.updater -ne $Updater) {
                    throw "Mauvaise configuration au démarrage ($edition)."
                }
                if ($app.MainWindowHandle -ne 0 -and $app.MainWindowTitle -eq $config.productName) {
                    Write-Output "$edition : fenêtre ouverte et interface initialisée."
                    return
                }
            }
            if ($app.HasExited) { throw "$edition : processus arrêté avec le code $($app.ExitCode)." }
            Start-Sleep -Milliseconds 250
        }
        throw "$edition : délai de démarrage dépassé. Fenêtre détectée : $($app.MainWindowTitle)"
    } catch {
        if (Test-Path -LiteralPath $stderr) { Get-Content -LiteralPath $stderr }
        throw
    } finally {
        if (-not $app.HasExited) { Stop-Process -Id $app.Id -ErrorAction SilentlyContinue }
        Remove-Item -LiteralPath $probe -ErrorAction SilentlyContinue
    }
}

$portable = Join-Path $work.FullName 'portable'
$installed = Join-Path $work.FullName 'installed'
$setup = Resolve-Path "artifacts/Avenzia-SSH-$($config.version)-windows-x64-setup.exe"

# Running the NSIS installer also ensures WebView2 is available on the test machine.
$process = Start-Process $setup.Path -ArgumentList @('/S', "/D=$installed") -Wait -PassThru
if ($process.ExitCode -ne 0) { throw "Échec de l’installation NSIS ($($process.ExitCode))." }

Expand-Archive "artifacts/Avenzia-SSH-$($config.version)-windows-x64-portable.zip" $portable
Test-Startup -Executable (Join-Path $installed 'avenzia-ssh.exe') -Portable $false -Updater $Release.IsPresent
Test-Startup -Executable (Join-Path $portable 'Avenzia SSH.exe') -Portable $true -Updater $false
