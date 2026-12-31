; Build with Inno Setup (https://jrsoftware.org/isinfo.php) after `cargo build --release`
; and after copying libmpv-2.dll into target\release. ffmpeg is installed separately.
[Setup]
AppName=GCP Player
AppVersion=0.1.0
DefaultDirName={autopf}\GCP Player
DefaultGroupName=GCP Player
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\gcpplayer.exe
OutputBaseFilename=GCPPlayer-Setup
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest

[Files]
Source: "..\target\release\gcpplayer.exe"; DestDir: "{app}"
Source: "..\target\release\libmpv-2.dll"; DestDir: "{app}"
Source: "..\target\release\ffmpeg.exe"; DestDir: "{app}"; Flags: skipifsourcedoesntexist

[Icons]
Name: "{group}\GCP Player"; Filename: "{app}\gcpplayer.exe"
Name: "{autodesktop}\GCP Player"; Filename: "{app}\gcpplayer.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"

[Registry]
Root: HKA; Subkey: "Software\Classes\Applications\gcpplayer.exe\shell\open\command"; ValueType: string; ValueData: """{app}\gcpplayer.exe"" ""%1"""; Flags: uninsdeletekey
