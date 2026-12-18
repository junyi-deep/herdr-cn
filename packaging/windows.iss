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
ChangesEnvironment=yes

[Languages]
Name: "zhcn"; MessagesFile: "inno\ChineseSimplified.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
zhcn.HcPath=将 hc 命令添加到当前用户的 PATH（新终端生效）
english.HcPath=Add hc to the current user's PATH (new terminals)

[Tasks]
Name: "hcpath"; Description: "{cm:HcPath}"

[Files]
Source: "..\target\cn-package\herdr-cn\*"; DestDir: "{app}"; Flags: recursesubdirs createallsubdirs ignoreversion

[Icons]
Name: "{userprograms}\Herdr CN"; Filename: "{app}\herdr-app.exe"; WorkingDir: "{%USERPROFILE}"

[Run]
Filename: "{app}\herdr-app.exe"; WorkingDir: "{%USERPROFILE}"; Description: "Herdr CN"; Flags: nowait postinstall skipifsilent

[Code]
const
  OwnerKey = 'Software\herdr-cn';

procedure SetHcPath(Install: Boolean);
var
  Dir, Value, Padded, Owned: String;
  I: Integer;
begin
  Dir := ExpandConstant('{app}');
  if Pos(';', Dir) > 0 then exit;
  Value := '';
  if RegValueExists(HKCU, 'Environment', 'Path') and
     not RegQueryStringValue(HKCU, 'Environment', 'Path', Value) then exit;
  Padded := ';' + Value + ';';
  I := Pos(';' + Lowercase(Dir) + ';', Lowercase(Padded));
  if Install then begin
    if I <> 0 then exit;
    if Value <> '' then Value := Value + ';';
    if RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Value + Dir) then
      RegWriteStringValue(HKCU, OwnerKey, 'PathAdded', Dir);
  end else begin
    { Do not remove an entry that was already present before installation. }
    if not RegQueryStringValue(HKCU, OwnerKey, 'PathAdded', Owned) then exit;
    if CompareText(Owned, Dir) <> 0 then exit;
    if I <> 0 then begin
      Delete(Padded, I, Length(Dir) + 1);
      if Length(Padded) <= 2 then Value := ''
      else Value := Copy(Padded, 2, Length(Padded) - 2);
      if not RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Value) then exit;
    end;
    RegDeleteValue(HKCU, OwnerKey, 'PathAdded');
    RegDeleteKeyIfEmpty(HKCU, OwnerKey);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then SetHcPath(WizardIsTaskSelected('hcpath'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then SetHcPath(False);
end;
