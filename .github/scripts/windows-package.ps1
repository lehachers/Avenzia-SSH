param(
    [switch]$Release
)

$ErrorActionPreference = 'Stop'
Set-Location (Resolve-Path (Join-Path $PSScriptRoot '..\..'))
$config = Get-Content src-tauri/tauri.conf.json -Raw | ConvertFrom-Json
$version = $config.version
$target = 'x86_64-pc-windows-msvc'
$buildDir = "target/$target/release"
$output = New-Item 'artifacts' -ItemType Directory -Force
$arguments = @('--ci', '--target', $target, '--bundles', 'nsis', '--', '--locked')

if ($Release) {
    if ($env:GITHUB_REPOSITORY -notmatch '^[A-Za-z0-9-]+/[A-Za-z0-9._-]+$') {
        throw 'GITHUB_REPOSITORY doit contenir le propriétaire et le nom du dépôt.'
    }
    $releaseBase = "https://github.com/$env:GITHUB_REPOSITORY/releases"
    if ($env:GITHUB_REF_NAME -ne "v$version") {
        throw "Le tag doit correspondre à la version v$version."
    }
    if (-not $env:AVENZIA_UPDATER_PUBLIC_KEY -or -not $env:TAURI_SIGNING_PRIVATE_KEY) {
        throw 'Configurez AVENZIA_UPDATER_PUBLIC_KEY et TAURI_SIGNING_PRIVATE_KEY avant de publier.'
    }
    @{
        bundle = @{ createUpdaterArtifacts = $true }
        plugins = @{
            updater = @{
                pubkey = $env:AVENZIA_UPDATER_PUBLIC_KEY.Trim()
                endpoints = @("$releaseBase/latest/download/latest.json")
                windows = @{ installMode = 'passive' }
            }
        }
    } | ConvertTo-Json -Depth 8 | Set-Content src-tauri/.tauri-ci.json -Encoding utf8NoBOM
    $arguments = @('--config', 'src-tauri/.tauri-ci.json') + $arguments
}

npm run tauri -- build @arguments
if ($LASTEXITCODE -ne 0) { throw 'Échec de la compilation Windows.' }

$installers = @(Get-ChildItem "$buildDir/bundle/nsis" -Filter '*setup.exe')
if ($installers.Count -ne 1) { throw 'Un installateur NSIS était attendu.' }
$setupName = "Avenzia-SSH-$version-windows-x64-setup.exe"
$setupPath = Join-Path $output.FullName $setupName
Copy-Item $installers[0].FullName $setupPath

$portableDir = New-Item -Path (Join-Path $env:RUNNER_TEMP 'avenzia-portable') -ItemType Directory -Force
Copy-Item "$buildDir/avenzia-ssh.exe" (Join-Path $portableDir.FullName 'Avenzia SSH.exe')
New-Item (Join-Path $portableDir.FullName 'portable.flag') -ItemType File -Force | Out-Null
Set-Content (Join-Path $portableDir.FullName 'LISEZ-MOI.txt') @'
Extrayez le ZIP complet dans un dossier accessible en écriture et lancez Avenzia SSH.exe.
Gardez portable.flag avec l’exécutable. Les profils et clés d’hôte sont stockés dans data.
Pour mettre à jour l’édition portable, fermez Avenzia et remplacez les fichiers du ZIP en conservant data.
WebView2 Runtime doit être disponible sur le PC.
'@ -Encoding utf8
$zip = Join-Path $output.FullName "Avenzia-SSH-$version-windows-x64-portable.zip"
Compress-Archive -Path (Join-Path $portableDir.FullName '*') -DestinationPath $zip -Force

$packagePaths = @($setupPath, $zip)
if ($Release) {
    $signature = (Get-Content "$($installers[0].FullName).sig" -Raw).Trim()
    if (-not $signature) { throw 'Signature de mise à jour introuvable.' }
    $signaturePath = Join-Path $output.FullName "$setupName.sig"
    $manifestPath = Join-Path $output.FullName 'latest.json'
    Set-Content $signaturePath $signature -Encoding ascii
    @{
        version = $version
        platforms = @{
            'windows-x86_64' = @{
                signature = $signature
                url = "$releaseBase/download/v$version/$setupName"
            }
        }
    } | ConvertTo-Json -Depth 8 | Set-Content $manifestPath -Encoding utf8NoBOM
    $packagePaths += @($signaturePath, $manifestPath)
}

Get-Item -LiteralPath $packagePaths | Sort-Object Name | ForEach-Object {
    "$((Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant())  $($_.Name)"
} | Set-Content (Join-Path $output.FullName 'SHA256SUMS.txt') -Encoding ascii
