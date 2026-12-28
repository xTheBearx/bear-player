$ErrorActionPreference = "Stop"
$compiler = Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"
$newCompiler = Join-Path $env:ProgramFiles "Inno Setup 7\ISCC.exe"
if (Test-Path $newCompiler) { $compiler = $newCompiler }
if (!(Test-Path $compiler)) { $compiler = (Get-Command iscc.exe).Source }
$version = (Get-Content Cargo.toml | Select-String '^version = "([^"]+)"').Matches[0].Groups[1].Value
& $compiler "/DVersion=$version" packaging\windows.iss
if ($LASTEXITCODE -ne 0) { throw "Inno Setup build failed" }
$testDir = Join-Path $env:TEMP ("bear-check-" + [guid]::NewGuid().ToString())
$setup = Start-Process target\release\bear-player-setup.exe -ArgumentList "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR=`"$testDir`"" -Wait -PassThru
if ($setup.ExitCode -ne 0) { throw "Installation failed" }
$expected = (Get-FileHash target\release\bear-player.exe).Hash
$actual = (Get-FileHash "$testDir\bear-player.exe").Hash
$uninstall = Start-Process "$testDir\unins000.exe" -ArgumentList "/VERYSILENT /NORESTART" -Wait -PassThru
if ($expected -ne $actual -or $uninstall.ExitCode -ne 0 -or (Test-Path "$testDir\bear-player.exe")) { throw "Installer verification failed" }
