; Install the entire app for the current user. Keep Inno's uninstall records
; outside the versioned folder so an in-app directory swap cannot remove them.
[Setup]
AppId=io.github.junyi-deep.herdr-cn
AppName=Herdr CN
AppVersion={#Version}
AppPublisher=herdr-cn
AppPublisherURL=https://github.com/junyi-deep/herdr-cn
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
DefaultDirName={localappdata}\Programs\herdr-cn
DisableDirPage=yes
DisableProgramGroupPage=yes
UsePreviousAppDir=no
SetupIconFile=..\assets\icons\herdr-app.ico
OutputDir=..\dist
OutputBaseFilename=herdr-cn-{#Version}-windows-amd64
UninstallFilesDir={localappdata}\Programs\herdr-cn-uninstall
UninstallDisplayIcon={app}\herdr-app.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=no
RestartApplications=no
DisableWelcomePage=no

[Languages]
Name: "zhcn"; MessagesFile: "inno\ChineseSimplified.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "..\target\cn-package\herdr-cn\*"; DestDir: "{app}"; Flags: recursesubdirs createallsubdirs ignoreversion

[Icons]
Name: "{userprograms}\Herdr CN"; Filename: "{app}\herdr-app.exe"; WorkingDir: "{%USERPROFILE}"

[Run]
Filename: "{app}\herdr-app.exe"; WorkingDir: "{%USERPROFILE}"; Description: "Herdr CN"; Flags: nowait postinstall skipifsilent
