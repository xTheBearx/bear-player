# Write and sign the list of installers that the player checks before it
# installs an update. src/desktop/signature.rs describes and reads it.
param(
    [Parameter(Mandatory)]
    [Security.Cryptography.X509Certificates.X509Certificate2]$Certificate,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Folder,
    # The certificate that is built into the player.
    [string]$Public = (Join-Path $PSScriptRoot 'Bear-Player.cer')
)
$ErrorActionPreference = 'Stop'
if ($Version -cnotmatch '^[0-9]+\.[0-9]+\.[0-9]+(-rc\.[1-9][0-9]*)?$') {
    throw 'Expected a version'
}
$publicPath = (Resolve-Path -LiteralPath $Public).Path
$known = [Convert]::ToBase64String([IO.File]::ReadAllBytes($publicPath))
if ([Convert]::ToBase64String($Certificate.RawData) -ne $known) {
    throw 'Players would reject updates signed with this certificate'
}
$text = "Bear Player update $Version`n"
$installers = @(
    'bear-player-setup.exe', "bear-player_${Version}_amd64.deb",
    "bear-player_${Version}_arm64.deb"
)
foreach ($name in $installers) {
    $file = Join-Path $Folder $name
    $hash = Get-FileHash -LiteralPath $file -Algorithm SHA256
    $sum = $hash.Hash.ToLowerInvariant()
    $text += "$sum  $name`n"
}
$sha = [Security.Cryptography.HashAlgorithmName]::SHA256
$padding = [Security.Cryptography.RSASignaturePadding]::Pkcs1
$rsa = [Security.Cryptography.X509Certificates.RSACertificateExtensions]
$key = $rsa::GetRSAPrivateKey(
    $Certificate
)
if (!$key) { throw 'The certificate has no RSA key' }
try {
    $bytes = [Text.Encoding]::ASCII.GetBytes($text)
    $signature = $key.SignData($bytes, $sha, $padding)
} finally {
    $key.Dispose()
}
$resolved = (Resolve-Path -LiteralPath $Folder).Path
$path = Join-Path $resolved 'bear-player-update.txt'
$text += 'signature ' + [Convert]::ToBase64String($signature) + "`n"
[IO.File]::WriteAllText($path, $text, [Text.Encoding]::ASCII)
