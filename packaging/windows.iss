#ifndef Version
  #error Set Version from Cargo.toml using packaging/windows.ps1
#endif
[Setup]
#ifdef SignedBuild
SignedUninstaller=yes
#ifdef WindowsSigner
SignTool=BearSign
#endif
#endif
#if VER >= 0x07000000
SetupArchitecture=x64
#endif
AppPublisher=xTheBearx
AppUpdatesURL=https://github.com/xTheBearx/bear-player/releases
VersionInfoVersion={#NumericVersion}
VersionInfoTextVersion={#Version}
VersionInfoProductTextVersion={#Version}
CloseApplications=yes
RestartApplications=no
UsePreviousAppDir=yes
AppId=BearPlayer.xTheBearx
AppName=Bear Player
AppVersion={#Version}
DefaultDirName={localappdata}\Programs\Bear Player
PrivilegesRequired=lowest
OutputDir=..\target\release
OutputBaseFilename=bear-player-setup
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2
SolidCompression=yes
SetupIconFile=icon.ico
UninstallDisplayIcon={app}\bear-player.exe
WizardStyle=modern
[Files]
#ifdef WindowsSigner
Source: "..\target\release\signed\bear-player.exe"; DestDir: "{app}"; Flags: ignoreversion
#else
Source: "..\target\release\bear-player.exe"; DestDir: "{app}"; Flags: ignoreversion
#endif
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"
Source: "..\THIRD-PARTY.txt"; DestDir: "{app}"
Source: "..\README.md"; DestDir: "{app}"
Source: "..\docs\DECODERS.md"; DestDir: "{app}\docs"
Source: "..\docs\STANDARDS.md"; DestDir: "{app}\docs"
Source: "..\docs\ROADMAP.md"; DestDir: "{app}\docs"
Source: "..\docs\HELP.md"; DestDir: "{app}\docs"
Source: "..\docs\images\player-dark.png"; DestDir: "{app}\docs\images"
Source: "icon.png"; DestDir: "{app}\packaging"
Source: "bindings.txt"; DestDir: "{app}\examples"
[Icons]
Name: "{userprograms}\Bear Player"; Filename: "{app}\bear-player.exe"
Name: "{userdesktop}\Bear Player"; Filename: "{app}\bear-player.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Run]
Filename: "{app}\bear-player.exe"; Description: "Launch Bear Player"; Flags: nowait postinstall skipifsilent

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Icon, ProgID, OpenCommand, Key: String;
  Extensions: TArrayOfString;
  I: Integer;
begin
  if CurUninstallStep <> usUninstall then Exit;
  Key := 'Software\BearPlayer\Capabilities';
  if not RegQueryStringValue(HKCU, Key, 'ApplicationIcon', Icon) then Exit;
  if CompareText(Icon, ExpandConstant('"{app}\bear-player.exe",0')) <> 0 then Exit;
  if RegGetValueNames(HKCU, Key + '\FileAssociations', Extensions) then
    for I := 0 to GetArrayLength(Extensions) - 1 do begin
      ProgID := 'Software\Classes\BearPlayer' + Extensions[I];
      if (Pos('.', Extensions[I]) = 1) and (Pos('\', Extensions[I]) = 0) and
         RegQueryStringValue(HKCU, ProgID + '\shell\open\command', '', OpenCommand) and
         (CompareText(OpenCommand, ExpandConstant('"{app}\bear-player.exe" "%1"')) = 0) then
        RegDeleteKeyIncludingSubkeys(HKCU, ProgID);
    end;
  RegDeleteValue(HKCU, 'Software\RegisteredApplications', 'Bear Player');
  RegDeleteKeyIncludingSubkeys(HKCU, Key);
end;
