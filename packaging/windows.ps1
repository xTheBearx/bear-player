# Package and sign the Windows player and installer.
param([switch]$SelfSign, [switch]$ReleaseSign)
$ErrorActionPreference = "Stop"
if ($ReleaseSign) {
    # Keep the signing secrets out of Cargo and other child processes.
    $encoded = $env:WINDOWS_CERTIFICATE
    $passphrase = $env:WINDOWS_CERTIFICATE_PASSWORD
    $env:WINDOWS_CERTIFICATE = $null
    $env:WINDOWS_CERTIFICATE_PASSWORD = $null
    if (!$encoded -or !$passphrase) {
        throw 'Missing Windows signing certificate or password'
    }
    if ($SelfSign -or $env:GITHUB_ACTIONS -ne 'true' -or
        $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
        $env:GITHUB_EVENT_NAME -cne 'push' -or
        $env:GITHUB_REPOSITORY -cne 'xTheBearx/bear-player' -or
        $env:GITHUB_REF_TYPE -cne 'tag' -or
        $env:GITHUB_REF_PROTECTED -cne 'true') {
        throw 'Signing requires a protected tag push on a hosted runner'
    }
}
$compiler = Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"
$newCompiler = Join-Path $env:ProgramFiles "Inno Setup 7\ISCC.exe"
if (Test-Path $newCompiler) { $compiler = $newCompiler }
if (!(Test-Path $compiler)) { $compiler = (Get-Command iscc.exe).Source }
$json = & cargo metadata --locked --no-deps --format-version 1
if ($LASTEXITCODE -ne 0) { throw "Cannot read Cargo metadata" }
$packages = ($json | ConvertFrom-Json).packages
$player = @($packages | Where-Object { $_.name -eq 'bear-player' })
$version = $player[0].version
if ($player.Count -ne 1 -or
    $version -cnotmatch '^[0-9]+\.[0-9]+\.[0-9]+(-rc\.[1-9][0-9]*)?$') {
    throw "Cargo.toml must provide a release version"
}
if ($ReleaseSign -and ($env:GITHUB_REF_NAME -cne "v$version" -or
    $env:GITHUB_REF -cne "refs/tags/v$version")) {
    throw "The release tag must match Cargo.toml"
}
$numeric = ($version -split '-')[0]
$options = @("/DVersion=$version", "/DNumericVersion=$numeric")
$binary = 'target\release\bear-player.exe'
$installer = 'target\release\bear-player-setup.exe'

function Assert-Signer($path, $expected) {
    $signature = Get-AuthenticodeSignature -LiteralPath $path
    # Allow local self-signing but always check the digest and signer.
    if ($ReleaseSign -and ($signature.Status -ne 'Valid' -or
        !$signature.TimeStamperCertificate)) {
        throw "Missing valid timestamped release signature on $path"
    }
    if ($signature.Status -notin @('Valid','NotTrusted') -or
        $signature.SignerCertificate.Thumbprint -ne $expected) {
        throw "Unexpected Authenticode signature on $path"
    }
}

$signing = $SelfSign -or $ReleaseSign
$timestamp = @()
$keyPath = $rootPath = $pfxPath = $null
try {
    if ($signing) {
        if ($ReleaseSign) {
            $kits = "${env:ProgramFiles(x86)}\Windows Kits"
            $sdk = "$kits\10\bin\*\x64\signtool.exe"
            $tool = Get-ChildItem $sdk |
                Sort-Object { [version]$_.Directory.Parent.Name } -Descending |
                Select-Object -First 1 -ExpandProperty FullName
            if (!$tool) { throw 'Windows SDK signing tool missing' }
            $timestamp = @('/tr','http://timestamp.digicert.com','/td','SHA256')
            $file = [guid]::NewGuid().ToString() + '.pfx'
            $pfxPath = Join-Path $env:RUNNER_TEMP $file
            $password = ConvertTo-SecureString $passphrase -AsPlainText -Force
            $passphrase = $null
            try {
                [IO.File]::WriteAllBytes(
                    $pfxPath, [Convert]::FromBase64String($encoded)
                )
                $encoded = $null
                $cert = Import-PfxCertificate -FilePath $pfxPath `
                    -Password $password `
                    -CertStoreLocation Cert:\CurrentUser\My
                $keyPath = @($cert | Where-Object HasPrivateKey |
                    ForEach-Object { "Cert:\CurrentUser\My\$($_.Thumbprint)" })
            } finally {
                $password.Dispose()
            }
            Remove-Item $pfxPath -Force
            $pfxPath = $null
            if (@($cert).Count -ne 1) {
                throw 'Expected one release certificate'
            }
            & "$PSScriptRoot/check-publisher.ps1" -Certificate $cert
        } else {
            $tool = (Get-Command signtool.exe -CommandType Application).Source
            $subject = 'CN=Bear Player (Self-Signed)'
            $cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
                Where-Object { $_.Subject -eq $subject -and
                    $_.Issuer -eq $subject -and
                    $_.HasPrivateKey -and $_.NotBefore -le (Get-Date) -and
                    $_.NotAfter -gt (Get-Date) } |
                Sort-Object NotAfter -Descending | Select-Object -First 1
            if (!$cert) {
                $cert = New-SelfSignedCertificate -Type CodeSigningCert `
                    -Subject $subject `
                    -CertStoreLocation Cert:\CurrentUser\My `
                    -KeyExportPolicy NonExportable `
                    -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 `
                    -NotAfter (Get-Date).AddYears(3)
            }
        }
        $id = $cert.Thumbprint
        $publicFile = 'target\release\Bear-Player.cer'
        Export-Certificate -Cert $cert -FilePath $publicFile -Force | Out-Null
        Get-FileHash $publicFile -Algorithm SHA256 | Format-List
        if ($ReleaseSign) {
            # Trust the pinned leaf only on this disposable runner.
            $root = Import-Certificate -FilePath $publicFile `
                -CertStoreLocation Cert:\LocalMachine\Root
            $rootPath = "Cert:\LocalMachine\Root\$($root.Thumbprint)"
        }
        # Sign a copy so Cargo's cached binary isn't modified.
        $binary = 'target\release\signed\bear-player.exe'
        New-Item -ItemType Directory -Force (Split-Path $binary) | Out-Null
        Copy-Item target\release\bear-player.exe $binary -Force
        & $tool sign /s My /sha1 $id /fd SHA256 @timestamp $binary
        if ($LASTEXITCODE -ne 0) { throw "Player signing failed" }
        Assert-Signer $binary $id
        $options += '/DSignedBuild', '/DWindowsSigner', (
            '/SBearSign=$q' + $tool + '$q sign /s My /sha1 ' + $id +
            ' /fd SHA256 ' + ($timestamp -join ' ') + ' $f'
        )
    }

    & $compiler @options packaging\windows.iss
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup build failed" }
    $file = (Resolve-Path -LiteralPath $installer).Path
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($file)
    $built = $info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart
    if (($built -join '.') -ne $numeric -or $info.FilePrivatePart -ne 0) {
        throw "Installer version differs from Cargo.toml"
    }
    if ($signing) { Assert-Signer $installer $id }
    $sum = (Get-FileHash $installer -Algorithm SHA256).Hash.ToLowerInvariant()
    $stamp = "$version  $sum`n"
    [IO.File]::WriteAllText("$file.version", $stamp, [Text.Encoding]::ASCII)
    if ($ReleaseSign) {
        # The Linux packages lie beside the installer already.
        & "$PSScriptRoot\update.ps1" -Certificate $cert `
            -Version $version -Folder target\release
        Remove-Item -LiteralPath $keyPath -DeleteKey -Force
        $keyPath = $null
    }

    # Preserve the uninstall registration of any existing installation.
    $registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
    $registration += '\BearPlayer.xTheBearx_is1'
    if (Test-Path $registration) {
        if ($ReleaseSign) { throw "Release runner must be clean" }
        Write-Warning 'Skipping install test. Bear Player is installed.'
        return
    }
    $folder = 'bear-check-' + [guid]::NewGuid().ToString()
    $testDir = Join-Path $env:TEMP $folder
    $silent = '/VERYSILENT /NOICONS /SUPPRESSMSGBOXES /NORESTART'
    $setupArgs = "$silent /DIR=`"$testDir`""
    $setup = Start-Process $installer -ArgumentList $setupArgs -Wait -PassThru
    if ($setup.ExitCode -ne 0) { throw "Installation failed" }
    $installed = Get-ItemProperty -LiteralPath $registration
    $location = $installed.InstallLocation.TrimEnd('\')
    $expected = (Get-FileHash $binary).Hash
    $actual = (Get-FileHash "$testDir\bear-player.exe").Hash
    if ($signing) { Assert-Signer "$testDir\unins000.exe" $id }
    $uninstall = Start-Process "$testDir\unins000.exe" `
        -ArgumentList "/VERYSILENT /NORESTART" -Wait -PassThru
    if ($installed.DisplayVersion -ne $version -or $location -ne $testDir -or
        $expected -ne $actual -or $uninstall.ExitCode -ne 0 -or
        (Test-Path "$testDir\bear-player.exe")) {
        throw "Installer verification failed"
    }
} finally {
    if ($pfxPath) { Remove-Item $pfxPath -Force -ErrorAction SilentlyContinue }
    if ($keyPath) { Remove-Item -LiteralPath $keyPath -DeleteKey -Force }
    if ($rootPath) { Remove-Item -LiteralPath $rootPath -Force }
}
