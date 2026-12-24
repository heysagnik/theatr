; Per-user installer: no administrator rights. Built by installer/build.ps1.
#ifndef Version
  #error Run installer/build.ps1
#endif

[Setup]
AppId={{6F0B7C52-6E1D-4B0B-9C5E-2A8C1D9E7F34}
AppName=Theatr
AppVersion={#Version}
AppVerName=Theatr {#Version}
AppPublisher=Theatr contributors
DefaultDirName={localappdata}\Programs\Theatr
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.19041
OutputDir={#Out}
OutputBaseFilename=Theatr-Setup-{#Version}
SetupIconFile=..\assets\theatr.ico
UninstallDisplayIcon={app}\theatr.exe
UninstallDisplayName=Theatr
VersionInfoVersion={#Version}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=no

[Tasks]
Name: desktopicon; Description: "Add a desktop shortcut"; Flags: unchecked

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
; Microsoft's C++ runtime, which the model engine needs and a new Windows lacks.
Source: "{#Runtime}\msvcp140.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Runtime}\msvcp140_1.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Runtime}\vcruntime140.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Runtime}\vcruntime140_1.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\THIRD_PARTY.md"; DestDir: "{app}"; DestName: "THIRD_PARTY.txt"; Flags: ignoreversion
Source: "..\assets\fonts\Inter-LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\fonts\Lucide-LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Theatr"; Filename: "{app}\theatr.exe"
Name: "{userdesktop}\Theatr"; Filename: "{app}\theatr.exe"; Tasks: desktopicon

[Run]
; Through Explorer: started by Setup itself it would inherit Setup's RedirectionGuard, under
; which neither Theatr nor any app it opens can follow linked folders.
Filename: "{win}\explorer.exe"; Parameters: """{app}\theatr.exe"""; Description: "Open Theatr"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\theatr.old.exe"
Type: dirifempty; Name: "{app}"

[Code]
{ Ends only the copy in our own folder; its model servers end with it. }
procedure StopTheatr;
var
  Code: Integer;
  Script: String;
begin
  Script := ExpandConstant('{app}\theatr.exe');
  StringChangeEx(Script, '''', '''''', True);
  { Asked of Windows itself: a 32-bit PowerShell cannot see where a 64-bit program is. }
  Script := '-NoProfile -NonInteractive -Command "Get-CimInstance Win32_Process | ' +
    'Where-Object { $_.ExecutablePath -eq ''' + Script + ''' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }; ' +
    'Start-Sleep -Milliseconds 700"';
  Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), Script, '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  if FileExists(ExpandConstant('{app}\theatr.exe')) then
    StopTheatr;
  Result := '';
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Entry: String;
begin
  if Step = usUninstall then
  begin
    StopTheatr;
    { "Start with Windows", if it starts this copy. }
    if RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'theatr', Entry) then
      if Pos(Lowercase(ExpandConstant('{app}\theatr.exe')), Lowercase(Entry)) > 0 then
        RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'theatr');
  end;
  if (Step = usPostUninstall) and not UninstallSilent then
    if MsgBox('Also delete the downloaded models, logs, settings and memory?' + #13#10 +
      'Notes in your Documents folder are kept.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
    begin
      DelTree(ExpandConstant('{localappdata}\theatr\models'), True, True, True);
      DelTree(ExpandConstant('{localappdata}\theatr\logs'), True, True, True);
      DelTree(ExpandConstant('{userappdata}\theatr'), True, True, True);
    end;
end;
