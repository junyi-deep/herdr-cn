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

zhcn.Busy=此安装目录中的 Herdr CN 或 Core 正在运行。退出应用并停止 Core 会中断正在运行的终端和角色会话，未保存的内容可能丢失。请先保存工作。%n%n是否退出并继续安装？
english.Busy=Herdr CN or Core is running from this installation. Closing the app and stopping Core interrupts terminals and role sessions. Unsaved work may be lost. Save your work first.%n%nExit and continue installation?
zhcn.WaitExit=尚未确认程序已退出。请手动关闭此安装的应用和 Core，再重试。取消将停止安装。
english.WaitExit=Setup could not confirm shutdown. Close this installation's app and Core manually and retry, or cancel setup.
zhcn.StopSetup=已停止安装，没有替换程序文件。
english.StopSetup=Setup stopped without replacing application files.

[Tasks]
Name: "hcpath"; Description: "{cm:HcPath}"

[Files]
Source: "..\target\cn-package\herdr-cn-setup.exe"; Flags: dontcopy
Source: "..\target\cn-package\herdr-cn\*"; DestDir: "{app}"; Flags: recursesubdirs createallsubdirs ignoreversion

[Icons]
Name: "{userprograms}\Herdr CN"; Filename: "{app}\herdr-app.exe"; WorkingDir: "{%USERPROFILE}"

[Run]
Filename: "{app}\herdr-app.exe"; WorkingDir: "{%USERPROFILE}"; Description: "Herdr CN"; Flags: nowait postinstall skipifsilent

[Code]
const
  OwnerKey = 'Software\herdr-cn';

function SetupCheck(Confirmed: Boolean): Integer;
var
  Args: String;
  Code: Integer;
begin
  Args := '"' + ExpandConstant('{app}') + '"';
  if Confirmed then Args := Args + ' --close-confirmed';
  Result := 11;
  if Exec(ExpandConstant('{tmp}\herdr-cn-setup.exe'), Args, '', SW_HIDE,
      ewWaitUntilTerminated, Code) then Result := Code;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
  Confirmed: Boolean;
begin
  Result := '';
  ExtractTemporaryFile('herdr-cn-setup.exe');
  Confirmed := False;
  repeat
    Code := SetupCheck(Confirmed);
    if Code = 0 then exit;
    if WizardSilent then begin
      Result := CustomMessage('WaitExit');
      exit;
    end;
    if (Code = 10) and not Confirmed then begin
      if MsgBox(CustomMessage('Busy'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) <> IDYES then begin
        Result := CustomMessage('StopSetup');
        exit;
      end;
      Confirmed := True;
    end else if MsgBox(CustomMessage('WaitExit'), mbError, MB_RETRYCANCEL or MB_DEFBUTTON2) <> IDRETRY then begin
      Result := CustomMessage('StopSetup');
      exit;
    end;
  until False;
end;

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
