; The Windows installer. Build the program first (cargo build --release -p agent-room-desktop), then:
;   ISCC.exe /DVersion=0.1.0 windows.iss
; It installs for the signed-in user only, so no administrator is needed and the app can update itself.

#ifndef Version
  #error Give the version: /DVersion=0.1.0
#endif

[Setup]
AppId={{5B0C2A7E-3F0B-4E0B-9C7E-6B1E4C1D7A52}
AppName=AI Agent Room (Rust)
AppVersion={#Version}
AppPublisher=AI Agent Room
AppPublisherURL=https://github.com/bc160201983/AI-Agent-Room
DefaultDirName={autopf}\AI Agent Room Rust
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\release
OutputBaseFilename=AI-Agent-Room-Rust-{#Version}-windows-x64-setup
SetupIconFile=..\desktop\icon.ico
UninstallDisplayIcon={app}\AI Agent Room.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\target\release\agent-room-desktop.exe"; DestDir: "{app}"; DestName: "AI Agent Room.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\AI Agent Room (Rust)"; Filename: "{app}\AI Agent Room.exe"
Name: "{autodesktop}\AI Agent Room (Rust)"; Filename: "{app}\AI Agent Room.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\AI Agent Room.exe"; Description: "{cm:LaunchProgram,AI Agent Room}"; Flags: nowait postinstall skipifsilent

; Rooms and settings stay when the app is removed. Only what an update left beside the program goes.
[UninstallDelete]
Type: files; Name: "{app}\AI Agent Room.old"
Type: files; Name: "{app}\AI Agent Room.new"
