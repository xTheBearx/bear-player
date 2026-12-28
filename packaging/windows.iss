#ifndef Version
  #define Version "0.5.0"
#endif
[Setup]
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
UninstallDisplayIcon={app}\bear-player.exe
WizardStyle=modern
[Files]
Source: "..\target\release\bear-player.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"
Source: "..\DECODERS.md"; DestDir: "{app}"
Source: "..\STANDARDS.md"; DestDir: "{app}"
Source: "..\ROADMAP.md"; DestDir: "{app}"
Source: "bindings.txt"; DestDir: "{app}\examples"
[Icons]
Name: "{userprograms}\Bear Player"; Filename: "{app}\bear-player.exe"
