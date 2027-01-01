# Require the signing key and certificate built into the player.
param(
    [Parameter(Mandatory)]
    [Security.Cryptography.X509Certificates.X509Certificate2]$Certificate
)
$ErrorActionPreference = 'Stop'
$path = Join-Path $PSScriptRoot 'Bear-Windows.cer'
$pin = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
$sha = [Security.Cryptography.HashAlgorithmName]::SHA256
if ($Certificate.GetCertHashString($sha) -cne $pin) {
    throw 'Wrong publisher. The signing certificate must match Bear-Windows.cer'
}
$now = Get-Date
if (!$Certificate.HasPrivateKey -or $Certificate.NotBefore -gt $now -or
    $Certificate.NotAfter -le $now) {
    throw 'Expected a currently valid release certificate with a private key'
}
