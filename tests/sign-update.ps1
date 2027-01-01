# Exercise both signing gates with disposable certificates and no PFX.
using namespace System.Security.Cryptography
using namespace System.Security.Cryptography.X509Certificates
param([string]$Folder, [string]$Version)

$ErrorActionPreference = 'Stop'
$script = Join-Path $Folder 'update.ps1'
$pin = Join-Path $Folder 'Bear-Windows.cer'
$list = Join-Path $Folder 'bear-player-update.txt'

function Assert-Rejected($certificate, $reason) {
    try {
        & $script -Certificate $certificate -Folder $Folder -Version $Version
        throw 'Signer accepted an invalid certificate'
    } catch {
        if ($_.Exception.Message -notlike $reason) { throw }
    }
    if (Test-Path $list) { throw 'Rejected signer wrote a manifest' }
}

$rsa = [RSA]::Create(3072)
$now = [DateTimeOffset]::UtcNow
$request = [CertificateRequest]::new(
    'CN=Test', $rsa, [HashAlgorithmName]::SHA256, [RSASignaturePadding]::Pkcs1
)
$valid = $request.CreateSelfSigned($now.AddDays(-1), $now.AddDays(1))
$expired = $request.CreateSelfSigned($now.AddDays(-2), $now.AddDays(-1))
$future = $request.CreateSelfSigned($now.AddDays(1), $now.AddDays(2))
$public = [X509Certificate2]::new($valid.RawData)
try {
    foreach ($bad in @($expired, $future)) {
        [IO.File]::WriteAllBytes($pin, $bad.RawData)
        Assert-Rejected $bad 'Expected a currently valid*'
        # Same RSA key and subject as the pin, different certificate.
        Assert-Rejected $valid 'Wrong publisher*'
    }
    [IO.File]::WriteAllBytes($pin, $valid.RawData)
    Assert-Rejected $public 'Expected a currently valid*'
    & $script -Certificate $valid -Folder $Folder -Version $Version
} finally {
    $public.Dispose()
    $valid.Dispose()
    $expired.Dispose()
    $future.Dispose()
    $rsa.Dispose()
}
