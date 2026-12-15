#ifndef Version
#error Missing version
#endif
[Setup]
; Preserve the installation identity, Run value and executable names across upgrades.
AppId=NodeWatch.Windows
AppName=NekoWatch
AppVersion={#Version}
AppPublisher=NekoWatch
VersionInfoVersion={#Version}.0
VersionInfoDescription=NekoWatch Setup
VersionInfoProductName=NekoWatch
DefaultDirName={localappdata}\NekoWatch
UsePreviousAppDir=yes
DefaultGroupName=NekoWatch
UsePreviousGroup=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern dynamic
WizardSmallImageFile=..\assets\brand\app\NekoWatch-128.png
DisableProgramGroupPage=yes
DisableDirPage=no
AllowNoIcons=yes
ShowLanguageDialog=no
SetupIconFile=..\assets\brand\NekoWatch.ico
UninstallDisplayIcon={app}\app\ClashNodeWatchUI.exe
UninstallDisplayName=NekoWatch
UninstallFilesDir={app}\uninstall
OutputDir=..\dist
OutputBaseFilename=NekoWatch-{#Version}-Setup-x64
Compression=lzma2
SolidCompression=yes
UsePreviousTasks=no
ChangesAssociations=no
CloseApplications=no
AppMutex=Local\ClashNodeWatch,Local\ClashNodeWatchUI
[Languages]
Name: "zhcn"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
[Tasks]
Name: "desktop"; Description: "创建桌面快捷方式"; GroupDescription: "快捷方式"; Flags: unchecked
Name: "startup"; Description: "登录 Windows 时启动后台（迁移时备份并接替旧快捷方式）"; GroupDescription: "启动选项"; Flags: unchecked; Check: CanOfferStartup
Name: "migrate"; Description: "导入 3.2 配置与历史，保留原目录"; GroupDescription: "旧版数据"; Flags: unchecked; Check: CanMigrate
[Files]
Source: "..\target\release\ClashNodeWatchRust.exe"; DestDir: "{app}\app"; Flags: ignoreversion
Source: "..\target\release\ClashNodeWatchUI.exe"; DestDir: "{app}\app"; Flags: ignoreversion
Source: "..\dist\build\Guide.html"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
[Icons]
Name: "{group}\NekoWatch"; Filename: "{app}\app\ClashNodeWatchUI.exe"; WorkingDir: "{app}\app"
Name: "{group}\启动托盘后台"; Filename: "{app}\app\ClashNodeWatchRust.exe"; WorkingDir: "{app}\app"
Name: "{group}\图文使用说明"; Filename: "{app}\Guide.html"
Name: "{autodesktop}\NekoWatch"; Filename: "{app}\app\ClashNodeWatchUI.exe"; Tasks: desktop
[Run]
Filename: "{app}\app\ClashNodeWatchRust.exe"; Description: "启动 NekoWatch"; Flags: nowait postinstall skipifsilent
Filename: "{app}\Guide.html"; Description: "打开图文使用说明"; Flags: shellexec nowait postinstall unchecked skipifsilent
[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
function LegacyDir(): String;
begin
  Result := ExpandConstant('{localappdata}\ClashNodeWatch\Rust');
end;
function OldShortcut(): String;
begin
  Result := ExpandConstant('{userstartup}\ClashNodeWatch.lnk');
end;
function AutoCommand(): String;
begin
  Result := '"' + ExpandConstant('{app}\app\ClashNodeWatchRust.exe') + '" --autostart';
end;
function CanMigrate(): Boolean;
begin
  Result := FileExists(LegacyDir() + '\config.toml') and
    (not DirExists(WizardDirValue + '\data')) and (not DirExists(WizardDirValue + '\logs'));
end;
function CanOfferStartup(): Boolean;
begin
  Result := not RegValueExists(HKCU,RunKey,'NodeWatch');
end;
function LegacyOwned(): Boolean;
var Shell, Lnk: Variant;
begin
  Result := False;
  try
    Shell := CreateOleObject('WScript.Shell');
    Lnk := Shell.CreateShortcut(OldShortcut());
    Result := CompareText(Lnk.TargetPath,LegacyDir() + '\ClashNodeWatchRust.exe')=0;
  except
    Result := False;
  end;
end;
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if WizardIsTaskSelected('migrate') then begin
    if not CanMigrate() then
      Result := '目标位置已有数据。请取消导入或选择空目录。'
    else if FindWindowByClassName('ClashNodeWatchRust') <> 0 then
      Result := '请先在旧版托盘退出本次监测，关闭管理窗口，再重试。';
  end;
  if WizardIsTaskSelected('migrate') and FileExists(OldShortcut()) and (not WizardIsTaskSelected('startup')) then
    Result := '已检测到 3.2 登录快捷方式。请同时勾选登录启动以备份旧快捷方式并改用新版，或先手动移出旧快捷方式。';
  if WizardIsTaskSelected('startup') and FileExists(OldShortcut()) then begin
    if not (WizardIsTaskSelected('migrate') and LegacyOwned()) then
      Result := '已有其他后台登录快捷方式。请取消登录启动，或同时选择旧版导入。';
  end;
end;
// Only retire the old default shortcut after the replacement exists. Never
// touch a shortcut with arguments or one targeting another installation.
procedure RetireShortcut(OldPath, NewPath, Target: String);
var Shell, OldLink, NewLink: Variant;
begin
  OldPath := ExpandConstant(OldPath);
  NewPath := ExpandConstant(NewPath);
  Target := ExpandConstant(Target);
  if CompareText(OldPath,NewPath)=0 then exit;
  if not (FileExists(OldPath) and FileExists(NewPath)) then exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    OldLink := Shell.CreateShortcut(OldPath);
    NewLink := Shell.CreateShortcut(NewPath);
    if (CompareText(OldLink.TargetPath,Target)=0) and (OldLink.Arguments='') and
       (CompareText(NewLink.TargetPath,Target)=0) and (NewLink.Arguments='') then
      DeleteFile(OldPath);
  except
    Log('Kept legacy shortcut ' + OldPath);
  end;
end;
procedure CurStepChanged(CurStep: TSetupStep);
var Code: Integer; Ready, Moved: Boolean; Backup: String;
begin
  if CurStep=ssDone then begin
    RetireShortcut('{userprograms}\NodeWatch\NodeWatch.lnk', '{group}\NekoWatch.lnk', '{app}\app\ClashNodeWatchUI.exe');
    RetireShortcut('{userprograms}\NodeWatch\启动托盘后台.lnk', '{group}\启动托盘后台.lnk', '{app}\app\ClashNodeWatchRust.exe');
    RetireShortcut('{userprograms}\NodeWatch\图文使用说明.lnk', '{group}\图文使用说明.lnk', '{app}\Guide.html');
    if WizardIsTaskSelected('desktop') then
      RetireShortcut('{autodesktop}\NodeWatch.lnk', '{autodesktop}\NekoWatch.lnk', '{app}\app\ClashNodeWatchUI.exe');
    exit;
  end;
  if CurStep<>ssPostInstall then exit;
  Ready := True;
  if WizardIsTaskSelected('migrate') then begin
    Ready := Exec(ExpandConstant('{app}\app\ClashNodeWatchRust.exe'),
      '--migrate-from "' + LegacyDir() + '"', '', SW_HIDE, ewWaitUntilTerminated,Code) and (Code=0);
    if not Ready then
      RaiseException('旧版数据导入失败。请检查源配置、历史库和目标目录。旧版数据未删除。');
  end;
  if Ready and WizardIsTaskSelected('startup') and CanOfferStartup() then begin
    Moved := False;
    Backup := ExpandConstant('{app}\data\ClashNodeWatch.lnk.bak');
    if FileExists(OldShortcut()) then begin
      if not (WizardIsTaskSelected('migrate') and LegacyOwned()) then
        RaiseException('登录快捷方式已变化，未替换。');
      Moved := RenameFile(OldShortcut(),Backup);
      if not Moved then RaiseException('旧登录快捷方式无法备份，未启用新启动项。');
    end;
    if not RegWriteStringValue(HKCU,RunKey,'NodeWatch',AutoCommand()) then begin
      if Moved then RenameFile(Backup,OldShortcut());
      RaiseException('无法设置当前用户登录启动。');
    end;
  end;
end;
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var Existing: String;
begin
  if CurUninstallStep=usUninstall then begin
    if RegQueryStringValue(HKCU,RunKey,'NodeWatch',Existing) and
       (CompareText(Existing,AutoCommand())=0) then RegDeleteValue(HKCU,RunKey,'NodeWatch');
  end;
end;
