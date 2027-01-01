# Verify the signed installer against a real per-user v0.6.7 installation.
param($Old, $New, $Previous, $Version, $Sample)
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Run this installer test only on a disposable Windows runner'
}
$registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$registration += '\BearPlayer.xTheBearx_is1'
$folder = Join-Path $env:RUNNER_TEMP 'Bear Player upgrade'
$exe = "$folder\bear-player.exe"
$profileDir = "$env:APPDATA\bear-player"
$capabilities = 'Software\BearPlayer\Capabilities'
$program = 'Software\Classes\BearPlayer.mp4'
$registered = 'Software\RegisteredApplications'
$root = [Microsoft.Win32.Registry]::CurrentUser
$command = "$program\shell\open\command"
$open = '"' + $exe + '" "%1"'
$homeKey = $root.CreateSubKey($registered)
foreach ($item in @($registration, $profileDir, $folder,
                    "HKCU:\$capabilities", "HKCU:\$program")) {
    if (Test-Path -LiteralPath $item) { throw "Pre-existing $item" }
}
if ($null -ne $homeKey.GetValue('Bear Player')) {
    throw 'Bear Player already registered'
}
$certificate = 'packaging\Bear-Windows.cer'
$pin = (Get-FileHash $certificate -Algorithm SHA256).Hash
$flags = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /NOICONS'

function Assert-Signed($Path) {
    $signature = Get-AuthenticodeSignature -LiteralPath $Path
    if ($signature.Status -ne 'Valid' -or !$signature.TimeStamperCertificate -or
        $signature.SignerCertificate.GetCertHashString('SHA256') -ne $pin) {
        throw "Missing or incorrect timestamped signature on $Path"
    }
}

function Invoke-Setup($Path, $Arguments) {
    $result = Start-Process $Path -ArgumentList $Arguments -Wait -PassThru
    if ($result.ExitCode -ne 0) { throw "$Path failed" }
}

function Assert-Installed($Expected) {
    $app = Get-ItemProperty -LiteralPath $registration
    if ($app.DisplayVersion -ne $Expected -or
        $app.InstallLocation.TrimEnd('\') -ne $folder -or
        !(Test-Path $exe)) {
        throw "Wrong version or install path for $Expected"
    }
}

function Save-Profile {
    New-Item -ItemType Directory -Path $profileDir | Out-Null
    $settings = "look=Light`nrecent=on`nskip=off`ncard=off`n"
    [IO.File]::WriteAllText("$profileDir\settings.txt", $settings)
    $json = '{"hidden":[],"keys":[]}'
    [IO.File]::WriteAllText("$profileDir\preferences.json", $json)
    [IO.File]::WriteAllText("$profileDir\queue.m3u8", "#EXTM3U`n$Sample`n")
    $caps = $root.CreateSubKey($capabilities)
    $caps.SetValue('ApplicationIcon', '"' + $exe + '",0')
    $caps.CreateSubKey('FileAssociations').SetValue('.mp4','BearPlayer.mp4')
    $root.CreateSubKey($command).SetValue('', $open)
    $homeKey.SetValue('Bear Player', $capabilities)
}

function Get-ProfileHashes {
    $files = 'settings.txt', 'preferences.json', 'queue.m3u8'
    $hashes = foreach ($file in $files) {
        (Get-FileHash "$profileDir\$file").Hash
    }
    return $hashes -join ','
}

function Assert-Playback {
    $env:SDL_AUDIODRIVER = 'dummy'
    $env:SDL_RENDER_DRIVER = 'software'
    $player = Start-Process $exe -ArgumentList ('"' + $Sample + '"') -PassThru
    try {
        for ($i = 0; $i -lt 100; $i++) {
            $player.Refresh()
            if ($player.HasExited) { throw 'Player exited during startup' }
            if ($player.MainWindowHandle -ne 0) { break }
            Start-Sleep -Milliseconds 200
        }
        Start-Sleep -Seconds 5
        if (!$player.CloseMainWindow() -or !$player.WaitForExit(20000) -or
            $player.ExitCode -ne 0) {
            throw 'Installed player did not shut down cleanly'
        }
    } finally {
        if (!$player.HasExited) { $player.Kill() }
    }
    $history = Get-Content "$profileDir\history.txt" -First 1
    $time, $path = $history -split "`t", 2
    if ($path -ne $Sample -or [double]$time -le 0) {
        throw 'Installed playback did not advance or save a recent file'
    }
}

# Temporary test trust stays on this runner. No signing keys are available.
$trust = Import-Certificate -FilePath $certificate `
    -CertStoreLocation Cert:\LocalMachine\Root
try {
    Assert-Signed $New
    $prior = Get-AuthenticodeSignature -LiteralPath $Old
    $expected = 'BB9A2D07A240F1B9DB037D6EACB435CC'
    $expected += 'D126DFADC01C26DF794CA750CBE9CD9D'
    if ($prior.SignerCertificate.GetCertHashString('SHA256') -ne $expected) {
        throw 'Wrong previous publisher'
    }
    Invoke-Setup $Old "$flags /DIR=`"$folder`""
    Assert-Installed $Previous
    Save-Profile
    $hashes = Get-ProfileHashes
    Invoke-Setup $New $flags
    Assert-Installed $Version
    Assert-Signed $exe
    Assert-Signed "$folder\unins000.exe"
    if ((Get-FileHash $exe).Hash -ne
        (Get-FileHash 'installers\bear-player.exe').Hash) {
        throw 'Installed binary differs from standalone player'
    }
    if ((Get-ProfileHashes) -ne $hashes -or
        $root.OpenSubKey($command).GetValue('') -ne $open -or
        $homeKey.GetValue('Bear Player') -ne $capabilities) {
        throw 'Upgrade changed user preferences or file associations'
    }
    Assert-Playback
    $hashes = Get-ProfileHashes
    Invoke-Setup "$folder\unins000.exe" $flags
    if ((Test-Path $exe) -or (Test-Path $registration) -or
        (Test-Path "HKCU:\$program") -or (Test-Path "HKCU:\$capabilities") -or
        $null -ne $homeKey.GetValue('Bear Player') -or
        (Get-ProfileHashes) -ne $hashes) {
        throw 'Uninstall changed user data or left files or associations'
    }
} finally {
    Remove-Item "Cert:\LocalMachine\Root\$($trust.Thumbprint)" -Force
}
