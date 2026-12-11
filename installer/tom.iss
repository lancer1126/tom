; Tom - Inno Setup 6 Installer Script
; Per-user modern installation (no admin/UAC required), graceful upgrade & clean uninstall.

#ifndef MyAppVersion
  #define MyAppVersion "0.2.2"
#endif

#define MyAppName "Tom"
#define MyAppDisplayName "Tom - 摇晃鼠标放大定位"
#define MyAppPublisher "Tom"
#define MyAppExeName "tom.exe"

[Setup]
AppId={{8E94A2F3-4D62-4C71-A95B-54F9B8C20123}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
; Per-user install under %LOCALAPPDATA%\Programs\Tom (no UAC prompt)
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Tom-Setup-{#MyAppVersion}-x64
SetupIconFile=..\assets\tom.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppDisplayName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
VersionInfoVersion={#MyAppVersion}.0
VersionInfoProductName={#MyAppName}
VersionInfoDescription=Tom Installer

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
LaunchAfterInstall=安装完成后立即启动 Tom
AutostartTask=开机自动启动 Tom
DesktopShortcutTask=创建桌面快捷方式

[Tasks]
Name: "autostart"; Description: "{cm:AutostartTask}"; Flags: checkedonce
Name: "desktopicon"; Description: "{cm:DesktopShortcutTask}"; Flags: unchecked

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Comment: "{#MyAppDisplayName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon; Comment: "{#MyAppDisplayName}"

[Registry]
; Optional autostart entry matching Tom's built-in Settings checkbox
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "TomMouseFinder"; ValueData: """{app}\{#MyAppExeName}"""; Flags: uninsdeletevalue; Tasks: autostart
; Clean up Tom settings & autostart value completely on uninstall
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "TomMouseFinder"; Flags: uninsdeletevalue dontcreatekey
Root: HKCU; Subkey: "Software\TomMouseFinder"; Flags: uninsdeletekey dontcreatekey

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchAfterInstall}"; Flags: nowait postinstall skipifsilent

[Code]
const
  WM_CLOSE = $0010;

procedure CloseRunningTom();
var
  Hwnd: Longint;
  Retries: Integer;
begin
  Hwnd := FindWindowByClassName('TomControllerWindowClass');
  if Hwnd <> 0 then
  begin
    PostMessage(Hwnd, WM_CLOSE, 0, 0);
    Retries := 0;
    while (FindWindowByClassName('TomControllerWindowClass') <> 0) and (Retries < 25) do
    begin
      Sleep(100);
      Retries := Retries + 1;
    end;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseRunningTom();
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    CloseRunningTom();
  end;
end;
