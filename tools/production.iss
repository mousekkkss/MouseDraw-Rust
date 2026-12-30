#ifndef AppVersion
  #error AppVersion is required
#endif
#ifndef PayloadFile
  #error PayloadFile is required
#endif
#ifndef ReleasePath
  #error ReleasePath is required
#endif

[Setup]
AppId=MouseDraw.Rust.Official
AppName=MouseDraw Rust
AppVersion={#AppVersion}
VersionInfoVersion={#AppVersion}.0
VersionInfoProductName=MouseDraw Rust
VersionInfoDescription=MouseDraw Rust Setup
DefaultDirName={localappdata}\Programs\MouseDraw-Rust
UsePreviousAppDir=no
DisableDirPage=yes
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
CloseApplications=no
RestartApplications=no
AlwaysRestart=no
OutputDir={#ReleasePath}
OutputBaseFilename=MouseDraw-Rust-Windows-x64-setup
UninstallDisplayIcon={app}\MouseDraw-Rust.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "{#PayloadFile}"; DestDir: "{app}"; DestName: "MouseDraw-Rust.exe"; Flags: onlyifdoesntexist

[Icons]
Name: "{autoprograms}\MouseDraw Rust"; Filename: "{app}\MouseDraw-Rust.exe"

[Code]
function NativeAttributes(FileName: String): Cardinal;
  external 'GetFileAttributesW@kernel32.dll stdcall';

function Redirected(const Name: String): Boolean;
var
  Attr: Cardinal;
begin
  Attr := NativeAttributes(Name);
  Result := (Attr <> $FFFFFFFF) and ((Attr and $400) <> 0);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Location, Parent, ProgramFile: String;
begin
  Location := ExpandConstant('{localappdata}\Programs\MouseDraw-Rust');
  Result := 'Please install in the dedicated local MouseDraw Rust directory.';
  if CompareText(RemoveBackslashUnlessRoot(ExpandConstant('{app}')), Location) <> 0 then
    Exit;
  Parent := Location;
  while Length(Parent) > 3 do
  begin
    if Redirected(Parent) then
      Exit;
    if CompareText(Parent, ExtractFileDir(Parent)) = 0 then
      Exit;
    Parent := ExtractFileDir(Parent);
  end;
  ProgramFile := Location + '\MouseDraw-Rust.exe';
  if FileExists(ProgramFile) or DirExists(ProgramFile) or Redirected(ProgramFile) then
  begin
    Result := 'A program already exists here. Back up your work and use the verified MouseDraw Rust updater.';
    Exit;
  end;
  Result := '';
end;
