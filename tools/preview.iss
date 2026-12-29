[Setup]
AppId=MouseDraw.Rust.Preview
AppName=MouseDraw Rust Preview
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\MouseDraw-Rust-Preview
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
CloseApplications=no
RestartApplications=no
OutputDir=..\out
OutputBaseFilename=MouseDraw-Rust-Windows-x64-setup
UninstallDisplayIcon={app}\MouseDraw-Rust.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
[Files]
Source: "..\target\release\MouseDraw-Rust.exe"; DestDir: "{app}"; Flags: ignoreversion
[Icons]
Name: "{autoprograms}\MouseDraw Rust Preview"; Filename: "{app}\MouseDraw-Rust.exe"
