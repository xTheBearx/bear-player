param([switch]$SelfSign)
$ErrorActionPreference = "Stop"
$compiler = Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"
$newCompiler = Join-Path $env:ProgramFiles "Inno Setup 7\ISCC.exe"
if (Test-Path $newCompiler) { $compiler = $newCompiler }
if (!(Test-Path $compiler)) { $compiler = (Get-Command iscc.exe).Source }
$version = (Get-Content Cargo.toml | Select-String '^version = "([^"]+)"').Matches[0].Groups[1].Value
$options = @("/DVersion=$version")
$binary = 'target\release\bear-player.exe'
$installer = 'target\release\bear-player-setup.exe'

function Assert-Signer($path, $expected) {
    $signature = Get-AuthenticodeSignature -LiteralPath $path
    # Self-signed chains may be untrusted. Still reject a bad file digest or a different signer.
    if ($signature.Status -notin @('Valid','NotTrusted') -or
        $signature.SignerCertificate.Thumbprint -ne $expected) {
        throw "Unexpected Authenticode signature on $path"
    }
}

if ($SelfSign) {
    $tool = (Get-Command signtool.exe -CommandType Application).Source
    $subject = 'CN=Bear Player (Self-Signed)'
    $cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
        Where-Object { $_.Subject -eq $subject -and $_.Issuer -eq $subject -and
            $_.HasPrivateKey -and $_.NotBefore -le (Get-Date) -and $_.NotAfter -gt (Get-Date) } |
        Sort-Object NotAfter -Descending | Select-Object -First 1
    if (!$cert) {
        $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject `
            -CertStoreLocation Cert:\CurrentUser\My -KeyExportPolicy NonExportable `
            -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 -NotAfter (Get-Date).AddYears(3)
    }
    $id = $cert.Thumbprint
    Export-Certificate -Cert $cert -FilePath target\release\Bear-Player.cer -Force | Out-Null
    Get-FileHash target\release\Bear-Player.cer -Algorithm SHA256 | Format-List
    # Sign a copy so Cargo's cached binary isn't modified.
    $binary = 'target\release\signed\bear-player.exe'
    New-Item -ItemType Directory -Force (Split-Path $binary) | Out-Null
    Copy-Item target\release\bear-player.exe $binary -Force
    & $tool sign /s My /sha1 $id /fd SHA256 $binary
    if ($LASTEXITCODE -ne 0) { throw "Player signing failed" }
    Assert-Signer $binary $id
    $options += '/DSignedBuild', '/DWindowsSigner', ('/SBearSign=$q' + $tool + '$q sign /s My /sha1 ' + $id + ' /fd SHA256 $f')
}

& $compiler @options packaging\windows.iss
if ($LASTEXITCODE -ne 0) { throw "Inno Setup build failed" }
if ($SelfSign) { Assert-Signer $installer $id }

# An existing installation shares the AppId. Don't replace its uninstall registration.
if (Test-Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\BearPlayer.xTheBearx_is1') {
    Write-Warning 'Skipping installation test because Bear Player is already installed.'
    return
}
$testDir = Join-Path $env:TEMP ("bear-check-" + [guid]::NewGuid().ToString())
$setup = Start-Process $installer -ArgumentList "/VERYSILENT /NOICONS /SUPPRESSMSGBOXES /NORESTART /DIR=`"$testDir`"" -Wait -PassThru
if ($setup.ExitCode -ne 0) { throw "Installation failed" }
$expected = (Get-FileHash $binary).Hash
$actual = (Get-FileHash "$testDir\bear-player.exe").Hash
if ($SelfSign) { Assert-Signer "$testDir\unins000.exe" $id }
$uninstall = Start-Process "$testDir\unins000.exe" -ArgumentList "/VERYSILENT /NORESTART" -Wait -PassThru
if ($expected -ne $actual -or $uninstall.ExitCode -ne 0 -or (Test-Path "$testDir\bear-player.exe")) { throw "Installer verification failed" }
